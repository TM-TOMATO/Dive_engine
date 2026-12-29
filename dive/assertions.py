"""Assertion DSL evaluator (docs/phase0/assertion_dsl.md, v2: docs/dev/assertion_dsl_v2.md).

Evaluates a JSON assertion over replay frames. A frame is the state *after* processing tick
`frame["tick"]` plus the events that tick produced.

The kernel knows paths, events, arithmetic, temporal forms and quantifiers. Geometry (box overlap,
tiles, one-way crossings, derived fields such as `bottom`) comes from the game's modules through
`game.predicates`, `game.value_forms` and `game.derived`.
"""

from __future__ import annotations

import json
import operator
import re
from bisect import bisect_right
from typing import Any

NEVER = 10**9
OPS = {"==": operator.eq, "!=": operator.ne, "<": operator.lt, "<=": operator.le,
       ">": operator.gt, ">=": operator.ge}
KINDS = ("always", "never", "eventually", "count", "after")


def div_trunc(a: int, b: int) -> int:
    """Integer division rounding toward zero (matches Rust `/`). Floats (3D games) divide exactly."""
    if isinstance(a, float) or isinstance(b, float):
        return a / b
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b >= 0) else -q


ARITH = {"+": lambda a, b: a + b, "-": lambda a, b: a - b, "*": lambda a, b: a * b,
         "/": lambda a, b: div_trunc(a, b)}
FUNCS = {"abs": abs, "min": min, "max": max}
# of a list (or an object's values, or a text's characters)
LIST_FUNCS = {"len": len, "sum": sum, "min": min, "max": max,
              "distinct": lambda v: len({json.dumps(x, sort_keys=True) for x in v})}
READS = ("path", "prev", "delta", "streak", "since_start")     # the forms that name a path
ASKS_WHO = ("overlaps_solid", "crossed_oneway", "overlaps")    # the ones that name an entity, or two
ASKS_EVENT = ("event", "count_events", "ticks_since")          # and an event
MAX_USE_DEPTH = 32
WITNESS_MOST = 200      # values a failure's witness names
WITNESS_CHARS = 6000    # and about how much text they are: a board of two hundred ticks says no more than one of three
NOTHING = object()


class AssertionError_(ValueError):
    pass


def walk(v: Any, path: str) -> Any:
    """Down into a state: by name in an object, by place in a list (from 0). NOTHING: no such place."""
    if isinstance(v, dict) and path in v:
        return v[path]
    for part in path.split("."):
        if isinstance(v, list):
            v = v[int(part)] if part.isdecimal() and int(part) < len(v) else NOTHING
        else:
            v = v.get(part, NOTHING) if isinstance(v, dict) else NOTHING
    return v


def _lives(e: dict | None) -> bool:
    return e is not None and e.get("alive", True) is not False


class Evaluator:
    def __init__(self, frames: list[dict], scene, start: int, end: int, game):
        self.frames = frames
        self.scene = scene
        self.level = scene  # v1 name, used by module predicates written against it
        self.game = game
        self.start = start  # frame index range [start, end]
        self.end = end
        self.trace: dict | None = None
        self.cut: set[str] = set()      # what there was no room for in the witness
        self._room = WITNESS_CHARS
        self.defs: dict = {}
        self._depth = 0
        self._player_id: Any = NOTHING      # (not looked for yet)
        self._ctl: frozenset = frozenset()  # the kinds that can be controlled (known once that one was looked for)
        self._lived: dict[int, int | None] = {}         # frames without that one: the player who lived last up to there
        self._at: dict[str, list[int]] = {}             # event type -> the frames that have one
        self._counts: dict[tuple, tuple] = {}           # count_events, so far
        self._streaks: dict[tuple, tuple[int, int]] = {}

    # ------------------------------------------------------------ references
    def player_id(self) -> int | None:
        """The first one who can be controlled (None: there never is one)."""
        if self._player_id is NOTHING:
            self._ctl = self.game.kinds_with("controllable")
            self._player_id = None
            for f in self.frames:
                ids = [i for i, e in f["ents"].items() if e["kind"] in self._ctl]
                if ids:
                    self._player_id = min(ids)
                    break
        return self._player_id

    def _plays(self, e: dict | None, living: bool = True) -> bool:
        """Can this one be controlled, as it is now? (An entity can change its kind and live on.)"""
        return e is not None and e["kind"] in self._ctl and (not living or _lives(e))

    def _players(self, i: int, living: bool) -> int | None:
        """The player among those of frame i: the first one, or without that one the lowest id."""
        first, ents = self.player_id(), self.frames[i]["ents"]
        if self._plays(ents.get(first), living):
            return first
        return min((j for j, e in ents.items() if self._plays(e, living)), default=None)

    def player_at(self, i: int) -> int | None:
        """Who "player" is in frame i: the first one while that one lives and can be controlled; after that (a
        game makes a new player when the old one died or went, or lets the player take over another, or there
        are two) the living one with the lowest id; and when nobody lives, the one who lived last."""
        first = self.player_id()
        if first is None or not 0 <= i < len(self.frames):
            return None
        if self._plays(self.frames[i]["ents"].get(first)):
            return first
        j = i
        while j >= 0 and j not in self._lived:      # (back to where somebody lives, or to a frame asked before)
            if (who := self._players(j, living=True)) is None:
                j -= 1
            else:
                self._lived[j] = who
        if j < i:
            self._lived.update(dict.fromkeys(range(j + 1, i + 1), self._lived.get(j)))
        who = self._lived[i]
        return self._players(i, living=False) if who is None else who       # (None: nobody has lived yet)

    def entity(self, ref: str, i: int, env: dict, now: int | None = None) -> dict | None:
        """The entity `ref` names, as it is in frame i. `now`: the frame that settles who "player" is, for a
        look back from there: what changed is asked of one entity, not of two that were the player in turn."""
        if ref == "player":
            eid = self.player_at(i if now is None else now)
        elif ref == "$e":
            eid = env.get("$e")
        elif isinstance(ref, str) and ref.startswith("e:"):
            eid = int(ref[2:])
        else:
            raise AssertionError_(f"bad entity reference {ref!r} (use 'player', 'e:<id>' or '$e')")
        if i < 0 or i >= len(self.frames):
            return None
        return self.frames[i]["ents"].get(eid)

    _entity = entity  # v1 name

    def _read(self, path: str, i: int, env: dict, now: int | None = None) -> Any:
        """What is at a path in frame i, noted for the witness. NOTHING: no such place there."""
        if i < 0 or i >= len(self.frames):
            return NOTHING
        v = self._look(path, i, env, now)
        if self.trace is not None:
            self._note(f"{path}@{self.frames[i]['tick']}", None if v is NOTHING else v)
        return v

    def _note(self, name: str, v: Any) -> None:
        """A value for the witness, while there is room. (That there was none is always worth a line. A name that
        is there already is of the entity an `any` looked at before this one: what that took is free again.)"""
        def long(v: Any) -> int:
            return len(name) + (len(json.dumps(v, default=str, ensure_ascii=False)) if isinstance(v, (str, list, dict)) else 5)
        if name in self.trace:
            self._room += long(self.trace.pop(name))
        if len(self.trace) >= WITNESS_MOST or self._room <= 0 and v is not None:
            self.cut.add(name)
            return
        self.cut.discard(name)
        self._room -= long(v)
        self.trace[name] = v

    def _mark(self, name: str, v: Any) -> None:
        """Who it was, or what happened, for the witness: told also when the values have taken all the room. (In
        one tick that is little; an `after` can go on for thousands.)"""
        if name in self.trace or len(self.trace) < 2 * WITNESS_MOST:
            self.trace[name] = v
        else:
            self.cut.add(name)

    def _path(self, path: str, i: int, env: dict, now: int | None = None) -> Any:
        v = self._read(path, i, env, now)
        return None if v is NOTHING else v

    def _look(self, path: str, i: int, env: dict, now: int | None = None) -> Any:
        frame = self.frames[i]
        if path.startswith("input."):
            return walk(frame["input"], path[6:])
        if path.startswith("world."):
            # any non-entity snapshot state, e.g. "world.tick" or a feature's own "world.<key>.<sub>"
            # (what is held is read as "input."; a game may think of it as a part of its state)
            v = walk(frame.get("world", {}), path[6:])
            return walk(frame["input"], path[12:]) if v is NOTHING and path.startswith("world.input.") else v
        ref, _, fld = path.partition(".")
        if not fld:
            raise AssertionError_(f"path {path!r} needs a field, e.g. 'player.x'")
        e = self.entity(ref, i, env, now)
        return NOTHING if e is None else self._field(e, fld, path)

    def _field(self, e: dict, fld: str, path: str) -> Any:
        """A field of an entity: one it has itself, else one that is made of others."""
        if fld in self.game.derived and fld not in e:
            try:
                return self.game.derived[fld](e)
            except KeyError as k:
                raise AssertionError_(f"{path}: a {e['kind']} has no field {k}, which {fld!r} is made of") from None
        return walk(e, fld)

    def _moments(self):
        """The frames whose entities are not the very same ones as in the frame before."""
        before = None
        for i, f in enumerate(self.frames):
            if f["ents"] is not before:
                yield i
            before = f["ents"]

    def _somewhere(self, path: str, kind: str | None) -> bool | None:
        """Has this path a value in any frame? "$e" is any entity of `kind`. None: that cannot be told, there is
        no such entity in this recording and the game declares the field for them."""
        def there(read, *args) -> bool:
            try:
                return read(*args) is not NOTHING
            except Exception:  # noqa: BLE001 - what would be refused, had it been read: the verdict stands without
                return False
        if kind is None:
            at = range(len(self.frames)) if path.startswith(("world.", "input.")) else self._moments()
            return any(there(self._look, path, i, {}) for i in at)
        fld, met = path[3:], False
        for i in self._moments():
            for e in self.frames[i]["ents"].values():
                if e["kind"] == kind:
                    met = True
                    if there(self._field, e, fld, path):
                        return True
        declared = self.game.prefabs.get(kind)
        if met or declared is None:
            return False
        known = {"id", "kind", "alive", *declared.fields, *self.game.derived}
        return None if not declared.fields or fld.split(".")[0] in known else False

    def names(self, assertion: dict) -> tuple[list[str], list[str], set[str], list[str]]:
        """The names in the assertion's text: the paths that have a value in no frame at all (misspelt, or
        never set in this recording) and the entities that are in none, the kinds that no frame has and the
        game does not know, the rest of them, and the events (and fields of events) that no frame has."""
        paths, kinds, who, events = _named(assertion)
        unknown = {k for k in kinds if k not in self.game.prefabs}
        met = {e["kind"] for i in self._moments() for e in self.frames[i]["ents"].values()} & unknown if unknown else set()
        unknown -= met
        found: dict[str, set] = {}
        for path, kind in paths:
            if kind not in unknown:     # (else it is the kind that is misspelt)
                found.setdefault(path, set()).add(self._somewhere(path, kind))
        found.update({ref: {self._somewhere(f"{ref}.id", None)} for ref in who})
        empty = {p for p, has in found.items() if False in has}
        return sorted(empty), sorted(unknown), {p for p, has in found.items() if True in has} - empty | met, self._unseen(events)

    def _unseen(self, events: dict[str, set[str]]) -> list[str]:
        """The events that no frame has, and what is asked of one ("hit.by") and none of its kind says."""
        out = []
        for type_, asked in sorted(events.items()):
            at = self._frames_with(type_)
            for j in at:
                if not asked:       # (all of it was said: a log can hold millions)
                    break
                asked = asked.difference(*(e for e in self.frames[j]["events"] if e["type"] == type_))
            out += [f"{type_}.{k}" for k in sorted(asked)] if at else [type_]
        return out

    def value(self, v: Any, i: int, env: dict) -> Any:
        if not isinstance(v, dict):
            return v
        if "path" in v:
            return self._path(v["path"], i, env)
        if "prev" in v:
            return self._path(v["prev"], i - 1, env, i)
        if "delta" in v:
            w = v.get("window", 1)
            a, b = self._path(v["delta"], i, env), self._path(v["delta"], i - w, env, i)
            return None if a is None or b is None else a - b
        if "streak" in v:
            # consecutive frames (ending at i) in which the value stayed equal to its value at i
            cur = self._path(v["streak"], i, env)
            if cur is None:
                return None
            # (the frame before was asked just now as a rule: its streak goes on)
            key = (v["streak"], env.get("$e"), self.player_at(i))
            at, so_far = self._streaks.get(key, (-9, 0))
            if at == i and self.trace is None:
                return so_far
            n, j = 1, i - 1
            while j >= 0 and self._path(v["streak"], j, env, i) == cur:
                if j == at and self.trace is None:
                    n += so_far
                    break
                n, j = n + 1, j - 1
            self._streaks[key] = (i, n)
            return n
        if "since_start" in v:
            a, b = self._path(v["since_start"], i, env), self._path(v["since_start"], self.start, env, i)
            return None if a is None or b is None else a - b
        if "ticks_since" in v:
            excl = v.get("exclude_current", False)
            at = self._frames_with(v["ticks_since"])
            for k in range(bisect_right(at, i - (1 if excl else 0)) - 1, -1, -1):
                if self._has_event(self.frames[at[k]], v["ticks_since"], v.get("where"), env):
                    return self.frames[i]["tick"] - self.frames[at[k]]["tick"]
            return NEVER
        if "count_events" in v:
            # (counted on from the frame asked last: `v` is the assertion's own object, the same each time)
            key = (id(v), env.get("$e"))
            upto, n, seen = self._counts.get(key, (self.start - 1, 0, set()))
            if upto > i:
                upto, n, seen = self.start - 1, 0, set()
            at = self._frames_with(v["count_events"])
            for k in range(bisect_right(at, upto), bisect_right(at, i)):
                for ev in self._events(self.frames[at[k]], v["count_events"], v.get("where"), env):
                    n += 1
                    if "distinct" in v:
                        x = ev.get(v["distinct"])
                        seen.add(json.dumps(x, sort_keys=True) if isinstance(x, (list, dict)) else x)
            self._counts[key] = (max(i, self.start - 1), n, seen)
            return len(seen) if "distinct" in v else n
        if "op" in v:
            if v["op"] not in ARITH:
                raise AssertionError_(f"unknown arithmetic op {v['op']!r}; use + - * / (/ truncates)")
            a, b = (self.value(x, i, env) for x in v["args"])
            if a is None or b is None:
                return None
            try:
                return ARITH[v["op"]](a, b)
            except ZeroDivisionError:
                return None
        if "fn" in v:
            if v["fn"] not in FUNCS and v["fn"] not in LIST_FUNCS:
                raise AssertionError_(f"unknown fn {v['fn']!r}; use {sorted({*FUNCS, *LIST_FUNCS})}")
            args = [self.value(x, i, env) for x in (v["args"] if "args" in v else [v["arg"]])]
            if any(a is None for a in args):
                return None
            if len(args) == 1 and v["fn"] in LIST_FUNCS:
                if not isinstance(args[0], (list, dict, str)):
                    raise AssertionError_(f"{v['fn']} of {args[0]!r}: it is no list, object or text")
                many = list(args[0].values()) if isinstance(args[0], dict) else args[0]
                return LIST_FUNCS[v["fn"]](many) if many or v["fn"] not in ("min", "max") else None
            if v["fn"] not in FUNCS:
                raise AssertionError_(f"{v['fn']} takes one \"arg\"")
            return FUNCS[v["fn"]](*args)
        if "use" in v:
            return self._use(v["use"], lambda d: self.value(d, i, env))
        for name, fn in self.game.value_forms.items():
            if name in v:
                return self._module(name, fn, v, i, env)
        raise AssertionError_(f"unknown value form {v!r}")

    def _is_null(self, v: Any, i: int, env: dict) -> bool | None:
        """Is what this form reads there, and null? None: it is not there (or nothing can be made of it)."""
        if isinstance(v, dict) and "path" in v:
            x = self._read(v["path"], i, env)
        elif isinstance(v, dict) and "prev" in v:
            x = self._read(v["prev"], i - 1, env, i)
        elif isinstance(v, dict) and "use" in v:
            return self._use(v["use"], lambda d: self._is_null(d, i, env))
        else:
            x = self.value(v, i, env)
            x = NOTHING if x is None and v is not None else x
        return None if x is NOTHING else x is None

    def _module(self, name: str, fn, spec, i: int, env: dict):
        """A form of the game's modules; an entity that lacks a field it needs is said to."""
        try:
            return fn(self, spec, i, env)
        except KeyError as k:
            raise AssertionError_(f"{name}: there is no {k} (a field of the entity, or of the game's config, that {name!r} needs)") from None

    def _frames_with(self, type_: str) -> list[int]:
        if type_ not in self._at:
            self._at[type_] = [j for j, f in enumerate(self.frames) if any(e["type"] == type_ for e in f["events"])]
        return self._at[type_]

    def _use(self, name: str, fn):
        if name not in self.defs:
            raise AssertionError_(f"'use': {name!r} is not in the assertion's \"define\"")
        self._depth += 1
        try:
            if self._depth > MAX_USE_DEPTH:
                raise AssertionError_("'use' nested too deep (recursive define?)")
            return fn(self.defs[name])
        finally:
            self._depth -= 1

    # ------------------------------------------------------------ predicates
    def _events(self, frame: dict, type_: str, where: dict | None, env: dict):
        for ev in frame["events"]:
            if ev["type"] != type_:
                continue
            ok = True
            for k, want in (where or {}).items():
                if want == "$e":
                    want = env.get("$e")
                if ev.get(k) != want:
                    ok = False
                    break
            if ok:
                yield ev

    def _has_event(self, frame, type_, where, env) -> bool:
        return next(self._events(frame, type_, where, env), None) is not None

    def pred(self, p: dict, i: int, env: dict) -> bool:
        if not isinstance(p, dict) or len(p) == 0:
            raise AssertionError_(f"predicate must be an object, got {p!r}")
        if "use" in p:
            return bool(self._use(p["use"], lambda d: self.pred(d, i, env)))
        if "cmp" in p:
            a, op, b = p["cmp"]
            if op not in OPS:
                raise AssertionError_(f"unknown operator {op!r}")
            if op in ("==", "!=") and (a is None or b is None):     # (null written out: is that what is there?)
                null = self._is_null(b if a is None else a, i, env)
                return null is not None and null == (op == "==")
            a, b = self.value(a, i, env), self.value(b, i, env)
            if a is None or b is None:
                return False
            return OPS[op](a, b)
        if "contains" in p:
            many, one = (self.value(x, i, env) for x in p["contains"])
            if p["contains"][1] is None:        # (null written out: an empty place in a list)
                return isinstance(many, list) and None in many
            if many is None or one is None:
                return False
            if not isinstance(many, (list, dict, str)):
                raise AssertionError_(f"contains: {many!r} is no list, object or text")
            return str(one) in many if isinstance(many, str) else one in many   # (an object: has that name)
        if "and" in p:
            return all(self.pred(q, i, env) for q in p["and"])
        if "or" in p:
            return any(self.pred(q, i, env) for q in p["or"])
        if "not" in p:
            return not self.pred(p["not"], i, env)
        if "event" in p:
            hit = self._has_event(self.frames[i], p["event"], p.get("where"), env)
            if self.trace is not None and hit:
                self._mark(f"event:{p['event']}@{self.frames[i]['tick']}", True)
            return hit
        if "any" in p or "all" in p:
            kind = p.get("any") or p.get("all")
            for e in [e for e in self.frames[i]["ents"].values() if e["kind"] == kind and e["alive"]]:
                if bool(self.pred(p["pred"], i, {**env, "$e": e["id"]})) == ("any" in p):
                    if self.trace is not None:      # (the one an `any` found, or the one an `all` failed on)
                        self._mark(f"$e@{self.frames[i]['tick']}", e["id"])
                    return "any" in p
            return "any" not in p
        for name, fn in self.game.predicates.items():
            if name in p:
                return self._module(name, fn, p[name], i, env)
        raise AssertionError_(f"unknown predicate {list(p)}")


def _named(assertion: dict) -> tuple[set[tuple[str, str | None]], set[str], set[str], dict[str, set[str]]]:
    """The names an assertion's text reads, also behind a condition that never held: the paths (one of "$e"
    with the kind it goes through there), the kinds, the entities it asks about as a whole, and the events,
    each with the fields it asks of it."""
    defs, paths, kinds, used = assertion.get("define"), set(), set(), set()
    who: set[str] = set()
    events: dict[str, set[str]] = {}
    todo: list[tuple[Any, str | None]] = [(assertion.get("pred"), None), (assertion.get("when"), None)]
    while todo:
        x, kind = todo.pop()
        if isinstance(x, list):
            todo += [(y, kind) for y in x]
        if not isinstance(x, dict):
            continue
        for path in (x[f] for f in READS if isinstance(x.get(f), str)):
            paths.add((path, kind if path.startswith("$e.") else None))
        for refs in (x[f] for f in ASKS_WHO if f in x):
            who.update(r for r in (refs if isinstance(refs, list) else [refs]) if isinstance(r, str) and r != "$e")
        for type_ in (x[f] for f in ASKS_EVENT if isinstance(x.get(f), str)):
            asked = events.setdefault(type_, set())
            where = x["where"] if isinstance(x.get("where"), dict) else {}
            asked.update(k for k, v in where.items() if v is not None)      # (null written out: one that does not say it)
            asked.update([x["distinct"]] if isinstance(x.get("distinct"), str) else ())
        if isinstance(x.get("use"), str) and (x["use"], kind) not in used:
            used.add((x["use"], kind))
            todo.append((defs.get(x["use"]) if isinstance(defs, dict) else None, kind))
        pair = x.get("entities_overlap")
        kinds.update(k for k in (pair if isinstance(pair, list) else ()) if isinstance(k, str))
        if isinstance(through := x.get("any") or x.get("all"), str):
            kinds.add(through)
            kind = through
        todo += [(y, kind) for f, y in x.items() if f != "where"]
    return paths, kinds, who, events


def kinds_needed(assertion: dict | list[dict], crowd: tuple[str, ...], game=None, state: dict | None = None) -> set[str]:
    """Which of the kinds `crowd` an assertion (or one of several) may look at: those it names, the solid ones
    when it asks who is in a wall, and the kind of an entity it names by its id, which is looked up in `state`
    (the snapshot the frames begin with). Of an id that is not in there, or without it, all of them."""
    text = json.dumps(assertion, ensure_ascii=False)
    need = {k for k in crowd if json.dumps(k, ensure_ascii=False)[1:-1] in text}
    if game is not None and "overlaps_solid" in text:
        need |= game.kinds_with("solid") & set(crowd)
    ids = re.findall(r'"e:([^".]*)', text)
    known = {str(e["id"]): e["kind"] for e in (state or {}).get("entities", ())} if ids else {}
    if any(i not in known for i in ids):
        return set(crowd)
    return need | {known[i] for i in ids} & set(crowd)


def _resolve_tick(spec, frames, trigger_tick) -> int:
    first, last = frames[0]["tick"], frames[-1]["tick"]
    if isinstance(spec, int):
        return spec
    if spec in (None, "keyframe", "start"):
        return first
    if spec in ("end", "last"):
        return last
    if isinstance(spec, str) and spec.startswith("trigger"):
        rest = spec[len("trigger"):]
        return trigger_tick - 1 + (int(rest) if rest else 0)
    raise AssertionError_(f"bad range bound {spec!r}")


def _asked(rng, frames: list[dict], trigger_tick: int) -> tuple[int, int]:
    """The first and the last frame of a range. One that holds no recorded tick is refused: over nothing
    `always` and `never` both hold. (Of a recording of one moment it is that one, whatever the range.)"""
    if not isinstance(rng, dict):
        raise AssertionError_(f'range must be an object such as {{"from": "keyframe", "to": "end"}}, got {rng!r}')
    first, last = frames[0]["tick"], frames[-1]["tick"]
    t0, t1 = _resolve_tick(rng.get("from"), frames, trigger_tick), _resolve_tick(rng.get("to", "end"), frames, trigger_tick)
    if len(frames) == 1:
        return 0, 0
    if t0 > t1 or t1 < first or t0 > last:
        raise AssertionError_(f"the range from tick {t0} to {t1} holds no tick of this recording: it has {first} to {last}"
                              + (", and extra_ticks plays more after them" if t0 > last else ""))
    return max(0, t0 - first), min(len(frames) - 1, t1 - first)


def evaluate(assertion: dict, frames: list[dict], scene, trigger_tick: int, game, seen: set[str] | None = None) -> dict:
    """`seen` gets the names the assertion reads that have a value somewhere in these frames ("no_value" of the
    answer are those that have none): over many plays, a name that no play has a value for is misspelt."""
    if not frames:
        raise AssertionError_("no frames to evaluate")
    kind = assertion.get("kind")
    if kind not in KINDS:
        raise AssertionError_(f"kind must be one of {KINDS}")
    i0, i1 = _asked(assertion.get("range", {}), frames, trigger_tick)
    ev = Evaluator(frames, scene, i0, i1, game)
    ev.defs = assertion.get("define", {}) or {}
    pred = assertion.get("pred")
    fail_i = None
    count = 0
    if kind in ("always", "never"):
        want = kind == "always"
        for i in range(i0, i1 + 1):
            if ev.pred(pred, i, {}) != want:
                fail_i = i
                break
        passed = fail_i is None
    elif kind == "eventually":
        passed = any(ev.pred(pred, i, {}) for i in range(i0, i1 + 1))
    elif kind == "count":
        count = sum(1 for i in range(i0, i1 + 1) if ev.pred(pred, i, {}))
        op = assertion.get("op", "==")
        passed = OPS[op](count, assertion["value"])
    else:  # after
        within = assertion.get("within", 0)
        for i in range(i0, i1 + 1):
            if ev.pred(assertion["when"], i, {}):
                hi = min(len(frames) - 1, i + within)
                if not any(ev.pred(pred, j, {}) for j in range(i, hi + 1)):
                    fail_i = i
                    break
        passed = fail_i is None
    out = {"pass": passed, "evaluated_ticks": [frames[i0]["tick"], frames[i1]["tick"]]}
    if kind == "count":
        out["count"] = count
    empty, kinds, there, unseen = ev.names(assertion)
    if seen is not None:
        seen |= there
    if empty or kinds:
        out["no_value"] = empty + kinds
        out["warning"] = ", ".join([*empty, *(f"the kind {k!r}" for k in kinds)]) + (
            ": nothing of that name in any frame of this recording (misspelt, or never set in it?). A comparison with it is always "
            "false, so a `never` passes and an `always` fails whatever the game does")
    if unseen:
        out["no_event"] = unseen
        out["note"] = "not in this recording: it did not happen, or it has another name (get_event_log)"
    if fail_i is not None:
        out["first_fail_tick"] = frames[fail_i]["tick"]
        ev.trace = {}
        if kind == "after":
            if (short := fail_i + within - (len(frames) - 1)) > 0:
                out["cut_off"] = (f"the recording ends at tick {frames[-1]['tick']}, {short} tick(s) before the {within} ticks after tick "
                                  f"{frames[fail_i]['tick']} are over: ask again with {short} more extra_ticks")
            ev.pred(assertion["when"], fail_i, {})
            for j in range(fail_i, min(len(frames) - 1, fail_i + assertion.get("within", 0)) + 1):
                ev.pred(pred, j, {})
        else:
            ev.pred(pred, fail_i, {})
        out["witness"] = ev.trace
        if ev.cut:
            out["witness_cut"] = "it goes on: only its first values are shown"
    return out
