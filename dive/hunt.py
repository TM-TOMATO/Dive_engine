"""The automatic hunt (M6-1, docs/dev/hunting.md): many plays of a game with random
commands, on its Rust rules, each checked for what must never happen. What is found becomes a
candidate for a person to look at, never a bug report by itself.

    uv run python -m dive.hunt <game>                     # 1,000 plays of 900 ticks on every level
    uv run python -m dive.hunt <game> --episodes 200 --level arena_1
    uv run python -m dive.hunt <game> --seconds 600       # ends after ten minutes with what it found
    uv run python -m dive.hunt <game> --list              # the candidates
    uv run python -m dive.hunt <game> --promote h003      # a candidate becomes a bug report
    uv run python -m dive.hunt <game> --dismiss h003      # not a bug: its rule is not raised again

Three layers, each needing a little more from the game:

  nothing     a play that crashes (a panic in the rules), rules that stop answering, the same
              commands ending in another state when played again, a state that goes on differently
              after being saved and loaded
  invariants  games/<game>/invariants.json: {"invariants": [{"name", "why", "assertion"}]}, each
              an "always" or "never" assertion (docs/dev/assertion_dsl_v2.md) that holds in any
              play. The regression tests in <home>/regression/ that are such rules are hunted too.
  a spec      <home>/docs/*.md, with the engine's AI calls on (dive/ai.py): Haiku reads some of
              the plays nothing flagged against the game's written rules (dive/judge.py)

The random player gives the commands the game declares whose fields say what they take (an enum, a
bool, a number between two ends): directions are held for a while with one favoured per play, buttons
are tapped and held. What the game does not hold (a step, a choice) is now and then given twice in a
row. Where several entities take commands at once (two players, a squad), each is given some of its
own; who they are is looked at again every PART ticks, for some come later or come back as another.
Commands with open fields (any number, any text) are left out and named in the result;
"skip_commands" in invariants.json leaves out more. A command the game refuses at that moment is this
player's miss: it is left out of the play, which goes on. The result counts what was taken and what
was refused, and names a command the game never took: those plays say nothing of what it does.

Candidates are files in <home>/candidates/: a report (the same format as bug_reports/, so the
window and the gateway replay them) with "status": candidate | promoted | dismissed and
"candidate": {"rule", "kind", "detail", "tick", "episodes_hit", "build", "found"}. A rule that
waits, was dismissed, or was promoted for this build is not raised again (a play the model judged:
that play).
"""

from __future__ import annotations

import argparse
import contextlib
import functools
import hashlib
import json
import os
import random
import re
import sys
import time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from . import assertions as A
from . import lang as L
from . import recorder as R
from . import remote as RM
from . import schema as S

EPISODES = 1000
TICKS = 900
CONTEXT = 60        # a candidate's report ends this many ticks after the finding
DEEP_EVERY = 4      # one play in four is also played again and saved-and-loaded half way
PART = 300          # ticks a play is run at a time; at the start of each who takes commands is looked at again
MOST_NAMED = 8      # entities that are given commands by their id at one time (the lowest ids)
UNNAMED = 1 / 6     # of the commands for one of several: sent without the id, as by a tool that forgets it
AGAIN = 1 / 3       # of the commands that are not held: the same values as the last time
# how the reason begins when a command was not refused, but the rules died on it while they checked it (dive_core, PANICKED)
PANIC = "the rules stopped with an error while they checked it (panic)"
GONE = "game process exited"    # what dive/remote.py says of a process that ended without a word
NOBODY = f"nobody who takes commands was there when the hunt looked, at the start of every {PART} ticks"
SKIPPED, MAKERS = "(skip_commands)", "(developer tools only)"   # why a command is left out, where that was meant
TOO_LARGE = ("not checked: too much changes for a look at every tick. Play fewer ticks, or name the kinds there are very many of "
             "in the game's MANY (docs/dev/draw_hook.md)")


class HuntError(RuntimeError):
    pass


class _TimeUp(Exception):
    """The time a hunt was given is over in the middle of a play."""


# ------------------------------------------------------------------ what to play
def player_commands(game, skip=()) -> tuple[dict[str, dict[str, list | None]], list[str]]:
    """The commands random play can give: {type: {field: [values]}}, and those left out with why.
    A field "entity" that takes any whole number means one of those who take commands. Who there is
    changes as a play goes on: the field's values are None here, and random_script is told."""
    cmds, left = {}, []
    for name, c in game.commands.items():
        if name in skip:
            left.append(f"{name} {SKIPPED}")
            continue
        if getattr(c, "dev", False):    # the maker's own (spawn, skip, cannot die): a player has no such command
            left.append(f"{name} {MAKERS}")
            continue
        fields = {}
        for f, spec in c.fields.items():
            if hasattr(spec, "values"):     # schema.Enum (by what it has: a reloaded dive.schema is another class)
                fields[f] = list(spec.values)
            elif hasattr(spec, "samples"):  # schema.Range
                fields[f] = spec.samples()
            elif spec is bool:
                fields[f] = [True, False]
            elif f == "entity" and spec is int:
                fields[f] = None
            else:
                left.append(f"{name} ({f}: any {getattr(spec, '__name__', spec)})")
                fields = None
                break
        if fields is not None:
            cmds[name] = fields
    return cmds, left


def held(game, name: str) -> bool:
    """The game keeps what this command says until the next one says otherwise: its global "input" has
    the command's fields (dx, dy) or the command itself ("jump": false). The same values given again
    say nothing new then; in a game that keeps no such thing they are another step, another choice."""
    kept, fields = game.globals.get("input"), [f for f in game.commands[name].fields if f != "entity"]
    return isinstance(kept, dict) and (name in kept or (bool(fields) and all(f in kept for f in fields)))


def commanded(w) -> list[int]:
    """Who takes commands at this moment: the living controllables."""
    return [e["id"] for e in w.query(tag="controllable", alive=True)][:MOST_NAMED]


def random_script(cmds: dict[str, dict[str, list | None]], rng: random.Random, ticks: int, whose=(), loose=()) -> list[list]:
    """[[tick, command], ...]; of what is held only the changes, as a recording has them.
    `whose`: who takes commands (`commanded`). Of several each gets commands of its own ("entity"),
    all together about as many as one alone; with one or none nothing is said of it.
    `loose`: the commands that are not `held`."""
    out = []
    for name, fields in cmds.items():
        values = {f: v for f, v in fields.items() if v is not None}
        must = len(values) < len(fields)    # the command has a field "entity" for any of them: always given
        several = list(whose) if must or (len(whose) > 1 and "entity" not in fields) else [None]
        for who in several:
            out += _commands_of(name, values, rng, ticks, who, must, len(several), name in loose)
    out.sort(key=lambda x: x[0])
    return out


def _commands_of(name: str, fields: dict[str, list], rng: random.Random, ticks: int,
                 who: int | None, must: bool, share: int, loose: bool) -> list[list]:
    """The commands of one type over a play, for one entity (None: whom the game takes when nothing is
    said). `share`: among how many the play is divided. For one player and what is held `rng` is asked
    for nothing more than that needs, so a seed goes on giving the play it always gave."""
    out: list[list] = []

    def to() -> dict:
        return {} if who is None or (not must and rng.random() < UNNAMED) else {"entity": who}

    def again() -> bool:
        return loose and rng.random() < AGAIN

    values = next(iter(fields.values()), [])
    if len(fields) == 1 and len(values) == 2 and values[0] is True and values[1] is False:  # a button (1 and 0 are numbers)
        f, down = next(iter(fields)), False
        often = rng.choice((0.1, 0.35, 0.7))
        k = share * rng.randint(0, 60)
        while k < ticks:
            if rng.random() < often:
                e = to()    # (let go for whom it was pressed)
                down = down if again() else not down
                out.append([k, {"type": name, **e, f: down}])
                k += rng.randint(1, 30)
                if k < ticks:
                    down = down if again() else not down
                    out.append([k, {"type": name, **e, f: down}])
            k += share * rng.randint(1, 40)
    elif fields:    # held values (a direction): one favoured per play, so plays go somewhere
        favoured = {f: rng.choice(v) for f, v in fields.items()}

        def draw() -> dict:
            return {f: favoured[f] if rng.random() < 0.5 else rng.choice(v) for f, v in fields.items()}

        k, last = 0, {}     # (what was given last: with the name, and without)
        while k < ticks:
            e = to()
            now = last.get("entity" in e)
            if now is not None and again():
                val = now
            else:
                val = draw()
                for _ in range(20 if loose else 0):     # (again() alone says how often the same comes twice)
                    if val != now:
                        break
                    val = draw()
            if val != now or loose:
                out.append([k, {"type": name, **e, **val}])
                last["entity" in e] = val
            k += share * rng.randint(3, 90)
    else:           # no fields: given now and then
        k = share * rng.randint(0, 120)
        while k < ticks:
            out.append([k, {"type": name, **to()}])
            k += share * rng.randint(20, 240)
    return out


def script_for(cmds: dict[str, dict[str, list | None]], seed: int, ticks: int, loose=()):
    """The commands of a random play, for `episode` to ask for part by part: what is given depends on
    who is there when the part begins. With one or none the parts are the pieces of one script. With
    several, and where a command has to say whose it is, a part has commands of its own for them; they
    depend on the seed and the part alone."""
    whole = random_script(cmds, random.Random(seed), ticks, (), loose)
    must = any(None in fields.values() for fields in cmds.values())

    def part(n: int, start: int, end: int, whose: list[int]) -> list[list]:
        if len(whose) < 2 and not must:
            return [x for x in whole if start <= x[0] < end]
        return [[start + t, c] for t, c in random_script(cmds, random.Random(f"{seed}/{n}"), end - start, whose, loose)]
    return part


def level_files(game, home: Path, only: list[str] | None = None, bad: list[str] | None = None) -> dict[str, str]:
    """name -> text of every level the game can be played on (the home's folders first). `bad`: gets
    the files that cannot be read as text, with why; without it such a file is an error."""
    ext = game.config.get("level_ext", ".txt")
    dirs = [home / d for d in game.config.get("level_dirs", ("levels", "rooms"))] + [RM.ROOT / "games" / game.name / "levels"]
    out: dict[str, str] = {}
    for d in dirs:
        for p in sorted(d.glob(f"*{ext}")) if d.is_dir() else []:
            if p.stem not in out and (not only or p.stem in only):
                try:
                    out[p.stem] = p.read_text(encoding="utf-8-sig")
                except (OSError, UnicodeDecodeError) as e:
                    if bad is None:
                        raise
                    bad.append(f"{p.name}: {e}")
    return out


def _whole_run(a: dict) -> bool:
    rng = a.get("range") or {}
    return a.get("kind") in ("always", "never") and rng.get("from") in (None, "keyframe", "start") \
        and rng.get("to", "end") in ("end", "last")


def load_invariants(game, home: Path) -> tuple[list[dict], list[str], list[str]]:
    """(invariants, skip_commands, what could not be used and why)."""
    inv, skip, bad = [], [], []
    p = RM.ROOT / "games" / game.name / "invariants.json"
    if p.is_file():
        try:
            d = json.loads(p.read_text(encoding="utf-8-sig"))
            names = d.get("skip_commands", [])
            if isinstance(names, list):
                skip = [str(x) for x in names]
                bad += [f"invariants.json skip_commands: there is no command {x!r}, there are {', '.join(game.commands)}"
                        for x in skip if x not in game.commands]
            else:
                bad.append("invariants.json skip_commands: must be a list of command names")
            for a in d.get("invariants", []):
                if isinstance(a.get("assertion"), dict) and _whole_run(a["assertion"]) and a.get("name"):
                    inv.append({"name": str(a["name"]), "why": str(a.get("why", "")), "assertion": a["assertion"]})
                else:
                    bad.append(f"invariants.json {a.get('name')!r}: needs a name and an always/never assertion over the whole play")
        except (ValueError, AttributeError, TypeError) as e:
            bad.append(f"invariants.json: {e}")
    reg = home / "regression"
    for f in sorted(reg.glob("*.json")) if reg.is_dir() else []:
        try:
            t = json.loads(f.read_text(encoding="utf-8"))
            rep = t.get("report")
            if isinstance(rep, dict) and rep.get("game", "tilerun") != game.name:
                continue    # (games share a home; what holds in one says nothing of another)
            if _whole_run(t["assertion"]):
                inv.append({"name": f"regression:{t['name']}", "why": "a regression test's rule", "assertion": t["assertion"]})
        except (ValueError, KeyError, TypeError, AttributeError):
            continue
    return inv, skip, bad


def _reads(x) -> list[tuple[str, int]]:
    """The paths a condition reads, each with how many ticks back it is read."""
    if isinstance(x, list):
        return [r for v in x for r in _reads(v)]
    out: list[tuple[str, int]] = []
    for k, v in x.items() if isinstance(x, dict) else ():
        if not isinstance(v, str):
            out += _reads(v)
        elif k in ("path", "streak", "since_start"):
            out.append((v, 0))
        elif k == "prev":
            out.append((v, 1))
        elif k == "delta":
            out += [(v, 0), (v, x.get("window", 1))]
    return out


def _without_value(assertion: dict, res: dict, frames: list[dict], game) -> str:
    """The paths of a rule that had no value on the tick it failed (`res`: what the evaluator said),
    in words. A comparison with nothing is false: "always player.hp >= 0" fails when the player is
    gone, whatever the hp was."""
    t0, at, read = frames[0]["tick"], res["first_fail_tick"], res["witness"]
    kinds = game.kinds_with("controllable")
    said: dict[str, str] = {}
    for path, back in _reads([assertion.get("pred"), *(assertion.get("define") or {}).values()]):
        t = at - back
        if path in said or (t >= t0 and read.get(f"{path}@{t}", "") is not None):   # (or it was not read at all)
            continue
        who, why = path.partition(".")[0], ""
        if t < t0:
            why = " (the play begins here)"
        elif who == "player" and not any(e["kind"] in kinds for e in frames[t - t0]["ents"].values()):
            why = " (no player)"
        elif who.startswith("e:") and int(who[2:]) not in frames[t - t0]["ents"]:
            why = f" (no entity {who[2:]})"
        said[path] = f"{path} had no value " + (f"{back} tick{'s' if back > 1 else ''} before" if back else "at this tick") + why
    return "; ".join(said.values())


# ------------------------------------------------------------------ one play
def _by_tick(script: list[list]) -> dict[int, list[dict]]:
    out: dict[int, list[dict]] = {}
    for t, cmd in script:
        out.setdefault(t, []).append(cmd)
    return out


def _taken(script: list[list], skipped: list) -> list[list]:
    """The script without what the game refused (as a recording is: only what was done). `skipped`:
    [tick, command, why] and, from rules that say it, the command's place among those given for that
    tick: the same command can be there twice and only one of them be refused."""
    if not skipped:
        return script
    places = {(e[0], e[3]) for e in skipped if len(e) > 3}
    alike = [[e[0], e[1]] for e in skipped if len(e) < 4]
    out, given = [], {}
    for t, cmd in script:
        n = given[t] = given.get(t, -1) + 1
        if (t, n) not in places and [t, cmd] not in alike:
            out.append([t, cmd])
    return out


def _counted(script: list[list], skipped: list, end: int) -> dict[str, dict]:
    """How often each command given before tick `end` was taken and refused, with the first reason why not."""
    out: dict[str, dict] = {}
    for t, cmd in script:
        if t < end:
            out.setdefault(cmd["type"], {"taken": 0, "refused": 0})["taken"] += 1
    for e in skipped:
        n = out[e[1]["type"]]
        n["taken"] -= 1
        n["refused"] += 1
        n.setdefault("why", str(e[2])[:300])
    return out


def _late() -> bool:
    """The time this hunt was given is over. (Asked before whatever may take long.)"""
    return bool(_W.get("until")) and time.time() > _W["until"]


class _Run:
    """A world played on, and what its rules said on the way. They are asked in parts: one answer for a
    whole play is gigabytes where there are thousands of things, and rules that take their time would
    look stuck (one answer is waited for only so long)."""

    def __init__(self, w, watch: bool = False, without: tuple[str, ...] = ()):
        self.w, self.without = w, without
        self.refused, self.hashes, self.events = [], [], []
        # the state at every tick, for the rules of the game; None: not asked for, or too much to keep
        self.frames = R._Frames() if watch else None
        self.part = min(60, _at_once(len(w.entities))) if watch else PART

    def to(self, end: int, by: dict[int, list[dict]]) -> _Run:
        w = self.w
        while w.tick < end:
            if _late():
                raise _TimeUp
            t, watch = w.tick, self.frames is not None
            n = min(end - t, self.part)
            r = w.run(n, {k: by[k] for k in range(t, t + n) if k in by}, hash_every=R.HASH_INTERVAL, frames=watch,
                      skip_refused=True, frames_without=self.without)
            self.refused += r.get("skipped", [])
            self.hashes += r["hashes"]
            self.events += r.get("events") or []
            for i, f in enumerate(r["frames"] if watch else ()):
                self.frames.add(RM.frame_of_snapshot(f["snapshot"], f["events"], t + i))
                self.part = _at_once(len(f["snapshot"]["entities"]))
            if watch and self.frames.kept > R.MOST_ENTITIES:
                self.frames, self.part = None, PART
        return self


def _at_once(entities: int) -> int:
    """How many ticks to ask for at once when the state at each is wanted (as recorder.replay does)."""
    return max(10, min(PART, R.PART_ENTITIES // max(1, entities)))


def _without(game, invariants, state: dict) -> tuple[str, ...]:
    """The kinds there are very many of (Game::MANY) that none of the rules looks at."""
    many = R.crowd(game) if invariants else ()
    return R.crowd(game, A.kinds_needed([a["assertion"] for a in invariants], many, game, state)) if many else ()


def _reaches(game, scene, seed: int, by: dict, n: int) -> bool:
    try:
        _Run(RM.new_world(game, scene, seed)).to(n, by)
        return True
    except RM.RemoteError:
        return False


def _last_good(game, scene, seed: int, by: dict, lo: int, hi: int) -> int:
    """How many ticks run before the play fails: `lo` did, and somewhere before `hi` it fails."""
    while hi - lo > 1:
        mid = (lo + hi) // 2
        lo, hi = (mid, hi) if _reaches(game, scene, seed, by, mid) else (lo, mid)
    return lo


def _sig(text: str) -> str:
    """A short name for a text, the same whatever numbers are in it (line numbers, sizes, ids)."""
    return hashlib.sha1(re.sub(r"\d+", "#", text).encode("utf-8")).hexdigest()[:8]


@functools.cache
def _source(f: Path) -> list[str]:
    """What is written in the lines of a source file when they are first asked for (a hunt's workers do that
    as they begin: an edit meanwhile moves none of them)."""
    try:
        return [x.strip() for x in f.read_text(encoding="utf-8", errors="replace").split("\n")]
    except OSError:
        return []


def _crash(text: str, instead: str = "") -> str:
    """The rule that a crash is: its message without the numbers, and what is written in the line of the
    source it names, for the number of that line is another after every edit above it. (An .unwrap() alone
    on its line is written there many times: which of them it is counts, too.) Where the line cannot be
    read, the place as the message has it. `instead`: what a process that is gone without a word, and so
    names no place, is told apart by (what it was asked to do in the tick it died in)."""
    at = re.match(r".* at (.+\.rs):(\d+)$", text, re.S)
    if at:
        lines, n = _source(RM.ROOT / "native" / at[1]), int(at[2])
        line = lines[n - 1] if n <= len(lines) else ""
        instead = f"{line} {lines[:n].count(line)}" if line else f"{at[1]}:{n}"
    elif text != GONE:
        instead = ""
    return "crash:" + hashlib.sha1((re.sub(r"\d+", "#", text) + instead).encode("utf-8")).hexdigest()[:8]


def says(rule) -> str:
    """A short name for what a rule says: another one whatever is changed in it, be it a number. (It
    begins with what older builds kept of it, which was the same with other numbers.)"""
    text = json.dumps(rule, sort_keys=True)
    return _sig(text) + hashlib.sha1(text.encode("utf-8")).hexdigest()[:8]


def _report(game, scene, seed: int, snap0: dict, script: list[list], hashes: list, end: int, through: bool = False, setup=()) -> dict:
    """`through`: keep the commands of tick `end` too (the tick that is never finished: rules that fail).
    `setup`: what happened while the level was set up (the new world's events, before its first tick)."""
    return {
        "schema_version": R.REPORT_SCHEMA, "game": game.name, "build_id": R.build_id(game),
        "platform": R.platform_name(), "level": {"name": scene.name, "text": scene.text}, "seed": seed,
        "keyframe_tick": snap0["tick"], "keyframe_state": snap0,
        "input_history": [{"tick": t, "src": "hunt", "cmd": c} for t, c in script if t < end or (through and t == end)],
        "state_hashes": [[t, h] for t, h in hashes if snap0["tick"] < t <= end],
        "trigger_tick": end, "focus_entities": [e["id"] for e in snap0["entities"]
                                                if e["kind"] in game.kinds_with("controllable")][:1],
        **({"setup_events": list(setup)} if setup else {}),
    }


def copied(k: str, of: dict) -> bool:
    """A field that says nothing new beside another: where an entity came in, and what one of its fields
    was a tick ago (prev_x beside x; a flag's prev_owner alone is a field like any other)."""
    return k in ("spawn_x", "spawn_y", "spawn_z") or (k.startswith("prev_") and k[5:] in of)


def _stats(game, r: dict) -> dict:
    """Numbers that say what kind of play this was, for any game: how often each event happened and
    where the controlled entity's numbers ended. (Which plays are unusual is told from these.)"""
    out: dict[str, float] = {}
    for e in r.get("events") or []:
        out[f"ev:{e.get('type')}"] = out.get(f"ev:{e.get('type')}", 0) + 1
    kinds = game.kinds_with("controllable")
    me = next((e for e in r["snapshot"]["entities"] if e.get("kind") in kinds), None)
    if me is None:      # a game without one (a puzzle, a card game): the state it keeps apart from entities
        me = {k: v for k, v in r["snapshot"].items() if k not in ("tick", "seed", "rng", "next_id")}
    for k, v in me.items():
        if isinstance(v, (int, float)) and not isinstance(v, bool) and k != "id" and not copied(k, me):
            out[f"end:{k}"] = v
    return out


def _differing(a: dict, b: dict) -> list[str]:
    """What is not the same in two states, by name: "gold", "#3 nest.spawn_in". (As their hashes see it,
    to which 1 and 1.0 are two things.)"""
    def names(x: dict, y: dict) -> list[str]:
        return [k for k in sorted({*x, *y})
                if json.dumps([x[k]] if k in x else [], sort_keys=True) != json.dumps([y[k]] if k in y else [], sort_keys=True)]
    p, q = ({e["id"]: e for e in s["entities"]} for s in (a, b))
    out = names(*({k: v for k, v in s.items() if k != "entities"} for s in (a, b)))
    for i in sorted({*p, *q}):
        if i in p and i in q:
            out += [f"#{i} {p[i]['kind']}.{k}" for k in names(p[i], q[i])]
        else:
            out.append(f"#{i} {(p.get(i) or q[i])['kind']} (only in one of them)")
    return out


def _apart(a: _Run, b: _Run, by: dict, end: int, first: _Run, other: _Run) -> str:
    """Where two plays of the same commands part and in what, in words. `first` and `other` are two that
    did: their hashes (one every so many ticks) say up to where they were the same. `a` and `b`, begun like
    them, are played to there and on from it side by side."""
    was, same = dict(first.hashes), b.w.tick
    for t, h in other.hashes:
        if was.get(t, h) != h:
            break
        same = max(same, t)
    try:
        a.to(same, by)
        b.to(same, by)
        while a.w.state_hash() == b.w.state_hash():
            if a.w.tick >= end:     # (nothing to be seen this time)
                return f": the command of tick {other.refused[0][0]} is refused now ({other.refused[0][2]})" if other.refused else ""
            a.to(a.w.tick + 1, by)
            b.to(b.w.tick + 1, by)
    except _TimeUp:     # (that they part is known)
        return ""
    names = _differing(a.w.snapshot(), b.w.snapshot())
    return f": first at tick {a.w.tick}" + (f", in {', '.join(names[:8])}" if names else "") + (f" and {len(names) - 8} more" if len(names) > 8 else "")


def _once_more(game, scene, seed: int, by: dict, end: int, first: _Run) -> tuple[str, int, str] | None:
    """The play (`first`) again, and again with its state saved and loaded half way: (rule, tick, what is
    wrong). Rules that fail in one of them are what this looks for, too (a NaN in the state is saved as
    nothing, and nothing is not taken back)."""
    def anew() -> _Run:
        return _Run(RM.new_world(game, scene, seed))

    def loaded() -> _Run:
        return _Run(RM.restore_world(game, scene, json.loads(saved)))
    try:
        run = anew().to(end, by)
        # (every command left was taken once: one that is refused now is a difference too)
        if run.refused or run.w.state_hash() != first.w.state_hash():
            return "replay_differs", end, "the same commands ended in another state when played again" + _apart(anew(), anew(), by, end, first, run)
        saved = json.dumps(anew().to(end // 2, by).w.snapshot())
    except RM.RemoteError as e:
        return "replay_differs", end, f"the same commands failed when played again: {e}"
    try:
        run = loaded().to(end, by)
        if not run.refused and run.w.state_hash() == first.w.state_hash():
            return None
        why = "a state saved here and loaded again goes on differently from the play that was not saved" + _apart(anew(), loaded(), by, end, first, run)
    except RM.RemoteError as e:
        why = f"a state saved here cannot be loaded and played on: {e}"
    return "save_and_load_differs", end // 2, why


def episode(game, name: str, text: str, seed: int, script, ticks: int = TICKS,
            invariants: list[dict] | tuple = (), deep: bool = False, find_stuck: bool = True) -> dict:
    """One play. `script`: [[tick, command], ...], or a function that is asked for the commands of
    each part when the play gets there (`script_for`). Returns {"flags": [{"rule", "kind", "tick",
    "detail"}], "report" (whole play, when flagged and it can be replayed; a flag may have a "report"
    of its own instead), "ticks", "played", "commands" (how often each was taken and refused), "came"
    (whether anybody who takes commands was there when a part began), "hash", "errors", "stats",
    "no_value", "had_value" (by rule: what it reads that had no value in this play, and what had)}."""
    scene = game.parse_scene(text, name)
    flags: dict[str, dict] = {}
    errors: list[str] = []
    given: list[list] = []      # the script, as far as the play has come
    came, by, end = False, {}, 0

    def flag(rule: str, kind: str, tick: int, detail: str = "", **own) -> None:
        flags.setdefault(rule, {"rule": rule, "kind": kind, "tick": tick, "detail": detail, **own})

    def result(**more) -> dict:
        return {"flags": list(flags.values()), "report": None, "ticks": 0, "played": given, "commands": {}, "came": came,
                "errors": errors, **more}

    try:
        w = RM.new_world(game, scene, seed)
    except RM.RemoteError as e:     # (the level opens with seed 0, or it would not be played: `hunt`)
        flag(_crash(str(e), name), "crash", 0, f"the rules fail when the level is opened with seed {seed}: {e}")
        return result()
    snap0, setup = w.snapshot(), list(w.events)

    def report(played: list[list], hashes: list, end: int, through: bool = False) -> dict:
        return _report(game, scene, seed, snap0, played, hashes, end, through, setup)

    def check_failed(run: _Run) -> None:
        """The commands the rules died on while they only checked them: the play went on without them, but
        each way of dying is a crash. Its report ends with the first command that did it."""
        for e in run.refused:
            rule = _crash(str(e[2])) if str(e[2]).startswith(PANIC) else None
            if rule and rule not in flags:
                upto = _taken(given, [x for x in run.refused if x is not e])
                flag(rule, "crash", e[0], f"the rules fail while they check a command of this tick, "
                     f"{json.dumps(e[1], ensure_ascii=False)}: {e[2]}", report=report(upto, run.hashes, e[0], through=True))

    run = _Run(w, bool(invariants), _without(game, invariants, snap0))
    try:
        for n, start in enumerate(range(0, ticks, PART)):
            end = min(ticks, start + PART)
            if callable(script):
                whose = commanded(w)
                came = came or bool(whose)
                given += script(n, start, end, whose)
            else:
                given += [list(x) for x in script if start <= x[0] < end]
            by = _by_tick(given)
            run.to(end, by)
    except RM.RemoteError as e:
        msg, good, run, why = str(e), None, None, ""
        stuck = "did not answer" in msg
        try:
            if find_stuck or not stuck:
                good = _last_good(game, scene, seed, by, w.tick, end)
                run = _Run(RM.new_world(game, scene, seed)).to(good, by)
        except _TimeUp:     # (it is found all the same)
            why = " (the time was over before it could be recorded)"
        except RM.RemoteError:
            why = " (played again they failed sooner: there is no recording of it)"
        # (each way of failing is a rule of its own: one crash decided says nothing of another)
        last = [c["type"] for t, c in given if t == good]       # (the commands of the very tick that fails)
        rule, kind = ("stuck", "stuck") if stuck else (_crash(msg, last[-1] if last else name), "crash")
        if good is None:
            flag(rule, kind, -1, msg + why)
            return result()
        flag(rule, kind, good, ("the rules stop answering in the tick after this one: " if stuck else "the rules fail in the tick after this one: ") + msg + why)
        if run is None:
            return result(ticks=good)
        check_failed(run)
        played = _taken(given, run.refused)
        return result(report=report(played, run.hashes, good, through=True), ticks=good, played=played,
                      commands=_counted(given, run.refused, good))
    end = w.tick
    played = _taken(given, run.refused)
    check_failed(run)
    no_value, had_value = {}, {}
    if invariants and run.frames is None:
        errors.append(TOO_LARGE)
    for a in invariants if run.frames is not None else ():
        if _late():     # (what was found by now is kept)
            if flags:
                break
            raise _TimeUp
        had: set[str] = set()
        try:
            res = A.evaluate(a["assertion"], run.frames, scene, end, game, seen=had)
        except Exception as e:  # noqa: BLE001 - a broken invariant is not a bug of the game
            errors.append(f"{a['name']}: {type(e).__name__}: {e}"[:300])
            continue
        no_value[a["name"]], had_value[a["name"]] = res.get("no_value", []), sorted(had)
        if not res["pass"]:
            nothing = _without_value(a["assertion"], res, run.frames, game) if "witness" in res else ""
            flag(a["name"], "invariant", res.get("first_fail_tick", end), "; ".join(x for x in (a.get("why", ""), nothing) if x))
    wrong = None
    with contextlib.suppress(_TimeUp):      # (the play came to its end and was checked: that is kept)
        wrong = _once_more(game, scene, seed, _by_tick(played), end, run) if deep else None
    if wrong:
        flag(wrong[0], "replay", *wrong[1:])
    return result(report=report(played, run.hashes, end) if flags else None, ticks=end, played=played,
                  commands=_counted(given, run.refused, end), hash=w.state_hash(),
                  stats=_stats(game, {"events": run.events, "snapshot": w.snapshot()}), no_value=no_value, had_value=had_value)


# ------------------------------------------------------------------ many plays
_W: dict = {}


def _init(game: str, levels: dict, invariants: list, cmds: dict, ticks: int, loose=(), until: float | None = None,
          rules: tuple[str, str] | None = None) -> None:
    """What a worker plays. `until`: when the hunt's time is over. `rules`: the hash of the sources and the
    build id the hunt began with. This process is the hunt's own, so to it these are what the sources are:
    it plays the binary kept for them (dive/remote.py) and names that build, whatever is edited meanwhile."""
    import multiprocessing
    import threading
    if parent := multiprocessing.parent_process():
        # (a hunt that is killed cannot end its workers: they would stay, each with its rules program)
        threading.Thread(target=lambda: (parent.join(), os._exit(1)), daemon=True).start()
    if rules:
        RM.source_hash = lambda *_: rules[0]
        R.build_id = lambda *_: rules[1]
    g = S.load_game(game)
    _W.update(game=g, levels=levels, invariants=invariants, cmds=cmds, ticks=ticks, loose=loose, until=until, stuck=set())
    for f in RM.rust_sources(g):
        if f.suffix == ".rs":
            _source(f)


def _one(task: dict) -> dict | None:
    """One play; None when the hunt's time was over before its end."""
    if _late():
        return None
    g = _W["game"]
    script = script_for(_W["cmds"], task["id"] * 7919 + task["script_seed"], _W["ticks"], _W["loose"])
    first_stuck = task["level"] not in _W["stuck"]
    try:
        r = episode(g, task["level"], _W["levels"][task["level"]], task["seed"], script, _W["ticks"], _W["invariants"],
                    deep=task["deep"], find_stuck=first_stuck)
    except _TimeUp:
        return None
    if any(f["kind"] == "stuck" for f in r["flags"]):
        _W["stuck"].add(task["level"])   # finding where costs minutes: once per level and worker
    return {"id": task["id"], "level": task["level"], "seed": task["seed"], **r}


def tasks_for(levels: list[str], episodes: int, seed: int) -> list[dict]:
    """The plays, each in a world of its own seed (0 for a level's first): what a game leaves to chance
    (a shuffled deck) is another in each. The deep ones are whole rounds of the levels: every level has some.
    With fewer plays than levels the seed says which levels have one."""
    rng = random.Random(seed)
    if episodes < len(levels):
        levels = rng.sample(levels, episodes)
    return [{"id": i, "level": levels[i % len(levels)], "seed": 0 if i < len(levels) else rng.randrange(2**31),
             "script_seed": seed, "deep": (i // len(levels)) % DEEP_EVERY == 0} for i in range(episodes)]


def play_all(game: str, texts: dict, invariants: list, cmds: dict, tasks: list[dict], ticks: int, workers: int,
             say=lambda s: None, stop=None, loose=(), until: float | None = None, rules: tuple[str, str] | None = None) -> list[dict]:
    """Every task played and checked, in order; fewer when `stop()` turned true or the time was over
    (`until`). `loose`: see random_script; `rules`: see _init."""
    results, flagged = [], 0
    with ProcessPoolExecutor(max_workers=workers, initializer=_init, initargs=(game, texts, invariants, cmds, ticks, loose, until, rules)) as ex:
        for i, r in enumerate(ex.map(_one, tasks, chunksize=2), 1):
            if r is None:       # (one after it may have come to its end in time)
                continue
            flagged += bool(r["flags"])
            results.append(r)
            if stop is not None and stop():
                ex.shutdown(wait=False, cancel_futures=True)
                break
            if i % max(1, len(tasks) // 10) == 0 and i < len(tasks):
                say(L.t(f"  {i}/{len(tasks)}판, 걸린 판 {flagged}", f"  round {i}/{len(tasks)}, flagged {flagged}"))
    return results


def _over_all(cmds: dict[str, dict], results: list[dict]) -> tuple[dict[str, dict], list[dict]]:
    """How often the game took and refused each command in these plays, and the ones it never took: given
    and refused, with the first reason the game gave, or not given, for they name somebody and nobody came."""
    count = {n: {"taken": 0, "refused": 0} for n in cmds}
    nobody = bool(results) and not any(r.get("came") for r in results)
    why = {n: NOBODY for n, fields in cmds.items() if nobody and None in fields.values()}
    for r in results:
        for n, c in r["commands"].items():
            count[n]["taken"] += c["taken"]
            count[n]["refused"] += c["refused"]
            if c["refused"]:
                why.setdefault(n, c["why"])
    return count, [{"command": n, "why": why[n]} for n, c in count.items() if n in why and not c["taken"]]


def _blind(results: list[dict]) -> list[dict]:
    """The rules of a hunt that read something and found no value there in any play (a misspelt field):
    such a rule holds, or is broken, whatever the game does. A play in which the rule never came to
    read it says nothing of it."""
    empty: dict[str, set] = {}
    for r in results:
        for rule, names in r.get("no_value", {}).items():
            empty.setdefault(rule, set()).update(names)
    for r in results:
        for rule, names in r.get("had_value", {}).items():
            empty.get(rule, set()).difference_update(names)
    return [{"rule": rule, "no_value": sorted(names)} for rule, names in empty.items() if names]


def workers_default() -> int:
    return max(1, int(os.environ.get("DIVE_HUNT_WORKERS", "4")))


class Candidates:
    """<home>/candidates/hNNN.json (h: the review queue's changes are cNNN)."""

    def __init__(self, home: Path):
        self.home, self.dir = home, home / "candidates"

    def all(self) -> list[dict]:
        out = []
        for p in sorted(self.dir.glob("h*.json")) if self.dir.is_dir() else []:
            try:
                out.append(json.loads(p.read_text(encoding="utf-8")))
            except ValueError:
                continue
        return out

    def get(self, cid: str) -> dict:
        if not re.fullmatch(r"h\d+", cid or ""):
            raise HuntError(f"no candidate {cid!r}")
        p = self.dir / f"{cid}.json"
        if not p.is_file():
            raise HuntError(f"no candidate {cid!r}")
        return json.loads(p.read_text(encoding="utf-8"))

    def save(self, c: dict) -> None:
        self.dir.mkdir(parents=True, exist_ok=True)
        path = self.dir / f"{c['id']}.json"
        try:
            R.write_whole(path, json.dumps(c, ensure_ascii=False))
        except (OSError, ValueError):   # (a full disk, a text that cannot be written)
            if path.is_file() and not path.stat().st_size:      # (its id, as `reserve` took it)
                path.unlink()
            raise

    def next_id(self) -> str:
        taken = [int(p.stem[1:]) for p in self.dir.glob("h*.json") if p.stem[1:].isdigit()] if self.dir.is_dir() else []
        return f"h{max(taken, default=0) + 1:03d}"

    def reserve(self) -> str:
        """A new id, taken by making its (still empty) file: two hunts at once never share one."""
        self.dir.mkdir(parents=True, exist_ok=True)
        while True:
            cid = self.next_id()
            try:
                open(self.dir / f"{cid}.json", "x").close()
                return cid
            except FileExistsError:
                continue

    def known(self, game: str, build: str, sigs: dict[str, str] | None = None) -> dict[str, dict]:
        """Rules not to raise again, each with its candidate: one that waits; one promoted or dismissed
        in this build; one dismissed in another build where that still says something. A dismissed crash,
        stall or replay difference was said of its own build only (the next build's may be another fault),
        and a dismissed invariant counts no longer once the invariant was rewritten (`sigs`: what
        each invariant says now, by name)."""
        out: dict[str, dict] = {}
        for c in self.all():
            cand = c.get("candidate") or {}
            if c.get("game") != game or "rule" not in cand:
                continue
            counts, waits = cand.get("build") == build, c.get("status") == "candidate"
            if c.get("status") == "dismissed" and cand.get("kind") not in ("crash", "stuck", "replay"):
                now = (sigs or {}).get(cand["rule"])
                counts = counts or not (cand.get("sig") and now and not now.startswith(cand["sig"]))
            if waits or (counts and cand["rule"] not in out):
                out[cand["rule"]] = c
        return out

    def dismiss(self, cid: str) -> dict:
        c = self.get(cid)
        c["status"] = "dismissed"
        self.save(c)
        return c

    def promote(self, cid: str) -> str:
        """The candidate as a bug report (bug_reports/rNNN.json, open); returns the report's id."""
        c = self.get(cid)
        if c.get("status") == "promoted" and c.get("report"):
            return c["report"]
        reports = self.home / "bug_reports"
        reports.mkdir(parents=True, exist_ok=True)
        while True:     # the id is taken by making its file: a report filed at the same moment gets another
            taken = [int(p.stem[1:]) for p in reports.glob("r*.json") if p.stem[1:].isdigit()]
            rid = f"r{max(taken, default=0) + 1:03d}"
            try:
                open(reports / f"{rid}.json", "x").close()
                break
            except FileExistsError:
                continue
        try:
            rep = {k: v for k, v in c.items() if k != "candidate"}
            rep.update(id=rid, status="open", source="hunt", found_by=c["candidate"])
            R.write_whole(reports / f"{rid}.json", json.dumps(rep))
        except BaseException:   # (a full disk, Ctrl-C: the empty file that took the id goes again)
            (reports / f"{rid}.json").unlink(missing_ok=True)
            raise
        c.update(status="promoted", report=rid)
        self.save(c)
        return rid


TITLES = {"crash": L.t("규칙이 죽음", "the rules crashed"), "stuck": L.t("규칙이 대답하지 않음", "the rules do not answer"), "replay": L.t("다시 하면 결과가 다름", "played again, the result differs"), "invariant": L.t("판정식 위반", "the game breaks a check"),
          "judged": L.t("AI가 명세와 다르다고 봄", "the AI finds it differs from the spec")}


def _candidate(store: Candidates, game, build: str, flag: dict, hit: int, of: int, rep: dict, sig: str | None = None) -> dict:
    tick = flag["tick"] if flag["tick"] >= 0 else rep["trigger_tick"]
    # (a state that goes another way may show it long after: such a play is kept whole)
    end = rep["trigger_tick"] if flag["kind"] == "replay" else min(rep["trigger_tick"], max(rep["keyframe_tick"] + 1, tick + CONTEXT))
    fails = flag["kind"] in ("crash", "stuck")
    last = end + fails      # rules that fail: the commands of the tick that fails stay
    cid = store.reserve()
    title = L.t(f"자동 버그 찾기: {TITLES[flag['kind']]} ({flag['rule']}, 틱 {tick})", f"Bug hunt: {TITLES[flag['kind']]} ({flag['rule']}, tick {tick})")
    c = dict(rep, id=cid, trigger_tick=end, status="candidate", user_comment=title,
             input_history=[x for x in rep["input_history"] if x["tick"] < last],
             state_hashes=[h for h in rep["state_hashes"] if h[0] <= end],
             notes=[{"status": "candidate", "note": L.t(f"{flag['rule']}: {flag['detail']} ({of}판 중 {hit}판에서 걸림)", f"{flag['rule']}: {flag['detail']} (flagged in {hit} of {of} rounds)")}],
             candidate={"rule": flag["rule"], "kind": flag["kind"], "detail": flag["detail"], "tick": tick,
                        "episodes_hit": hit, "episodes": of, "build": build,
                        "found": time.strftime("%Y-%m-%d %H:%M:%S"), **({"sig": sig} if sig else {})})
    if fails:       # (as a report made in play says it: recorder.Session)
        c.update(failed=f"{flag['detail']} (replay with extra_ticks 1 to see it)", failed_ticks=1)
    store.save(c)
    return c


def _open_levels(game, texts: dict[str, str]) -> tuple[list[str], list[str]]:
    """Every level opened once. Those that cannot be played, each with the reason and taken out of
    `texts`: the ones that are not read (another game's in the same home, or broken), and the ones
    that are but on which no world starts (a wrong entry in the "props")."""
    unread, unmade = [], []
    for name, text in list(texts.items()):
        scene = None
        try:
            scene = game.parse_scene(text, name)
            RM.new_world(game, scene, 0)
        except (ValueError, RM.RemoteError) as e:
            (unread if scene is None else unmade).append(f"{name}: {e}")
            del texts[name]
    return unread, unmade


def _few(of: list[str], most: int, between: str) -> str:
    return between.join(of[:most]) + (L.t(f" 외 {len(of) - most}개", f" and {len(of) - most} more") if len(of) > most else "")


def _own(game: str, unread: list[str]) -> dict[str, str]:
    """Which of the levels that were not opened (as "unread_levels" has them) are the game's own, by
    name: those in its own folder and those named after it; all of them in a game that has no such folder.
    The others are in a home, and games that share one have the levels of the others in it."""
    folder = RM.ROOT / "games" / game / "levels"
    own, out = {n: p.stem for p in folder.glob("*") for n in (p.stem, p.name)}, {}
    for x in unread:
        n = x.split(": ")[0]
        if n in own or n.startswith(f"{game}_") or not folder.is_dir():
            out[x] = own.get(n, n)
    return out


def changed(game, build: str) -> bool:
    """The rules were edited since this build."""
    try:
        return R.build_id(game) != build
    except OSError:     # (one of the files is being written at this moment)
        return True


def unsaid(r: dict, why: bool = False) -> list[str]:
    """What must not be missed by who reads only the last line of a hunt (`r`: its result): what was
    found and not kept, and what these plays say nothing of. `why`: with the game's reasons."""
    out = []
    lost = [x.split("): ")[0] + ")" for x in r.get("not_replayable") or []]     # (which rule, on which level)
    if lost:
        out.append(L.t(f"녹화가 없어 후보로 남기지 못한 문제 {len(lost)}개: {_few(lost, 2, ', ')}", f"{len(lost)} problem(s) not kept as candidates for lack of a recording: {_few(lost, 2, ', ')}"))
    again = [k["id"] for k in r.get("known") or [] if k["status"] != "dismissed"]   # (what was dismissed is no problem)
    if again:
        out.append(L.t(f"이미 아는 문제 {len(again)}개가 다시 걸림: {_few(again, 6, ', ')}", f"{len(again)} known problem(s) flagged again: {_few(again, 6, ', ')}"))
    if late := r.get("time_up"):
        out.append(L.t(f"시간({late['seconds']:g}초)이 다 되어 {late['asked_for']}판 가운데 {r['episodes']}판만 해 봄", f"time ran out ({late['seconds']:g}s): only {r['episodes']} of {late['asked_for']} rounds were played"))
    if r.get("rules_changed"):
        out.append(L.t(f"도는 동안 규칙이 바뀜: 이 결과는 바뀌기 전 빌드 {r['build']}의 것", f"the rules changed during the run: this result is of build {r['build']}, before the change"))
    shut = list(dict.fromkeys(_own(r.get("game", ""), r.get("unread_levels") or []).values()))
    if shut:
        out.append(L.t(f"열지 못한 레벨: {_few(shut, 6, ', ')}", f"levels that could not be opened: {_few(shut, 6, ', ')}"))
    if missed := r.get("unplayed_levels"):
        out.append(L.t(f"한 번도 해 보지 않은 레벨 {len(missed)}개: {_few(missed, 6, ', ')}", f"{len(missed)} level(s) never played: {_few(missed, 6, ', ')}"))
    errors = r.get("invariant_errors") or []
    if any(TOO_LARGE in e for e in errors):
        out.append(L.t("너무 커서 판정식을 보지 못한 판이 있음", "some rounds were too large for the checks to be looked at"))
    rules = {b["rule"] for b in r.get("blind_rules") or []} | {e.split(": ")[0] for e in errors if TOO_LARGE not in e}
    if n := len(r.get("unusable_invariants") or []) + len(rules):
        out.append(L.t(f"판정식 문제 {n}개", f"{n} problem(s) with the checks"))
    left = [x.split(" (")[0] for x in r.get("left_out_commands") or [] if not x.endswith((SKIPPED, MAKERS))]
    if left:
        out.append(L.t(f"해 보지 못한 명령: {_few(left, 6, ', ')}", f"commands never tried: {_few(left, 6, ', ')}"))
    never = [f"{x['command']} ({x['why']})" if why else str(x["command"]) for x in r.get("never_taken") or []]
    if never:
        out.append(L.t(f"게임이 한 번도 받지 않은 명령: {_few(never, 6, ', ')}", f"commands the game never took: {_few(never, 6, ', ')}"))
    judged = r.get("judged") or {}
    if judged.get("failed"):
        read = judged["asked"] - judged["unreadable"]
        out.append(L.t(f"AI가 {f'{read}판만 읽음' if read else '읽지 못함'}: {judged['failed']}", f"the AI {f'read only {read} round(s)' if read else 'could not read'}: {judged['failed']}"))
    if judged.get("unreadable"):
        out.append(L.t(f"AI의 답을 알아볼 수 없던 판 {judged['unreadable']}개", f"{judged['unreadable']} round(s) where the AI's answer could not be made out"))
    if judged.get("not_shown"):
        out.append(L.t(f"AI에게 보여 주지 못한 판 {len(judged['not_shown'])}개", f"{len(judged['not_shown'])} round(s) that could not be shown to the AI") + (f" ({judged['not_shown'][0]})" if why else ""))
    return out


def hunt(game, home: Path, episodes: int = EPISODES, ticks: int = TICKS, seed: int = 0, workers: int | None = None,
         levels: list[str] | None = None, say=print, keep: bool = True, stop=None, extra: list[dict] | None = None,
         judge: bool | None = None, seconds: float | None = None) -> dict:
    """Play, check, and keep what is new as candidates. `say(text)` is told how it goes;
    `stop()` true ends it early with what was played so far, and so does the end of `seconds`; `extra`:
    more invariants. `judge`: have a model read some unflagged plays against the game's specification
    (dive/judge.py); None: when the user has the engine's AI calls on; True: say why when it cannot be done."""
    until = time.time() + seconds if seconds else None

    def over() -> str:
        """Why nothing more is to be done, if so."""
        if stop is not None and stop():
            return L.t("멈춤을 눌렀습니다", "Stop was pressed")
        return L.t("시간이 다 되었습니다", "Time ran out") if until and time.time() > until else ""

    if isinstance(game, str):
        game = S.load_game(game)
    if RM.backend(game) != "rust":
        raise HuntError("the hunt plays the game's Rust rules; this game has none (or DIVE_BACKEND=python is set)")
    build = R.build_id(game)    # (asked before they are built, which takes a while: what is edited meanwhile is not played)
    began = RM.process(game)    # built once here, not by every worker at the same time
    built = began.built
    with contextlib.suppress(OSError):  # (of the programs that were built the newest are kept: this one is needed to the end)
        os.utime(began.proc.args[0])
    unread: list[str] = []
    texts = level_files(game, home, levels, unread)
    ext = game.config.get("level_ext", ".txt")
    none = [n for n in levels or [] if n not in texts and not any(x.startswith(f"{n}{ext}: ") for x in unread)]
    if none:
        raise HuntError(f"no level named {', '.join(none)}")
    not_ours, unmade = _open_levels(game, texts)
    unread += not_ours
    if not texts:
        raise HuntError("no level to play on" + (f" named {levels}" if levels else "")
                        + (f" (not read: {'; '.join((unmade + unread)[:3])})" if unread or unmade else ""))
    invariants, skip, bad = load_invariants(game, home)
    invariants += list(extra or [])
    cmds, left = player_commands(game, skip)
    if not cmds:
        raise HuntError("the game declares no command random play can give (every command has an open field)")
    tasks = tasks_for(list(texts), episodes, seed)
    n = min(workers or workers_default(), len(tasks))
    say(L.t(f"버그 찾기: {game.name} (빌드 {build}), {len(tasks)}판 × {ticks}틱, 레벨 {len({t['level'] for t in tasks})}개, "
            f"판정식 {len(invariants)}개, 프로세스 {n}개",
            f"Bug hunt: {game.name} (build {build}), {len(tasks)} rounds × {ticks} ticks, {len({t['level'] for t in tasks})} level(s), "
            f"{len(invariants)} check(s), {n} process(es)"))
    if unmade:
        say(L.t(f"  열지 못해 뺀 레벨: {'; '.join(unmade)}", f"  levels left out (could not be opened): {'; '.join(unmade)}"))
    if unread:
        own = _own(game.name, unread)
        say(L.t(f"  읽지 못해 뺀 레벨: {_few(sorted(unread, key=lambda x: x not in own), max(5, len(own)), '; ')}", f"  levels left out (could not be read): {_few(sorted(unread, key=lambda x: x not in own), max(5, len(own)), '; ')}"))
    if left:
        say(L.t(f"  주지 않는 명령: {'; '.join(left)}", f"  commands not given: {'; '.join(left)}"))
    t0 = time.time()
    results = play_all(game.name, texts, invariants, cmds, tasks, ticks, n, say, stop, [c for c in cmds if not held(game, c)],
                       until, (built, build))
    flagged = sum(bool(r["flags"]) for r in results)
    played = len(results)
    by_rule: dict[str, int] = {}
    best: dict[str, tuple[dict, dict]] = {}     # rule -> the play where it shows soonest
    said: dict[str, str] = {}       # rule -> what the first play it shows in says of it
    for r in results:
        for f in r["flags"]:
            by_rule[f["rule"]] = by_rule.get(f["rule"], 0) + 1
            said.setdefault(f["rule"], f"{f['rule']} ({r['level']}): {f['detail']}")
            if (f.get("report") or r.get("report")) and (f["rule"] not in best or 0 <= f["tick"] < best[f["rule"]][1]["tick"]):
                best[f["rule"]] = (r, f)
    store = Candidates(home)
    sigs = {a["name"]: says(a.get("assertion")) for a in invariants if "name" in a}
    known = store.known(game.name, build, sigs)
    new, again = [], []
    for rule, (r, f) in sorted(best.items()):
        if rule in known:
            c = known[rule]
            again.append({"rule": rule, "id": c["id"], "status": c["status"], "level": c["level"]["name"], "tick": c["candidate"]["tick"],
                          "episodes_hit": by_rule[rule], "detail": c["candidate"]["detail"][:200]})
        elif keep:
            c = _candidate(store, game, build, f, by_rule[rule], played, f.get("report") or r["report"], sigs.get(rule))
            new.append({"id": c["id"], "rule": rule, "kind": f["kind"], "level": r["level"], "tick": c["candidate"]["tick"],
                        "episodes_hit": by_rule[rule], "detail": f["detail"]})
    errs = sorted({e for r in results for e in r.get("errors", []) if e != TOO_LARGE})
    large = sum(TOO_LARGE in r.get("errors", []) for r in results)
    if large:
        errs.insert(0, f"{large} of {played} plays were {TOO_LARGE}")
    lost = [said[rule] for rule in sorted(set(by_rule) - set(best))]
    blind = _blind(results)
    commands, never = _over_all(cmds, results)
    there = {r["level"] for r in results}
    unplayed = [n for n in texts if n not in there]
    out = {"game": game.name, "build": build, "episodes": played, "stopped": played < len(tasks), "ticks": ticks, "levels": len(there),
           "invariants": len(invariants), "seconds": round(time.time() - t0, 1), "flagged": flagged, "by_rule": by_rule,
           "new": new, "known": again, "not_replayable": lost, "commands": commands, "never_taken": never,
           "left_out_commands": left, "unread_levels": unread + unmade, "unusable_invariants": bad, "invariant_errors": errs[:20],
           "blind_rules": blind, **({"unplayed_levels": unplayed} if unplayed else {}),
           **({"time_up": {"seconds": seconds, "asked_for": len(tasks)}} if until and time.time() > until and played < len(tasks) else {}),
           **({"rules_changed": True} if changed(game, build) else {})}
    say(L.t(f"  {out['seconds']}초, 걸린 판 {flagged}, 새 후보 {len(new)}개", f"  {out['seconds']}s, flagged rounds {flagged}, new candidates {len(new)}") + (L.t(f", 이미 아는 것 {len(again)}개", f", already known {len(again)}") if again else ""))
    for c in new:
        say(L.t(f"  {c['id']}  {c['rule']}  ({c['level']}, 틱 {c['tick']}, {c['episodes_hit']}판)", f"  {c['id']}  {c['rule']}  ({c['level']}, tick {c['tick']}, {c['episodes_hit']} round(s))"))
    for x in lost:
        say(L.t(f"  녹화가 없어 후보로 남기지 못한 것: {x}", f"  not kept as a candidate for lack of a recording: {x}"))
    for e in bad + errs[:5]:
        say(L.t(f"  판정식 문제: {e}", f"  problem with a check: {e}"))
    for b in blind:
        say(L.t(f"  판정식 {b['rule']}: 어느 판에서도 {', '.join(b['no_value'])}에 값이 없었습니다. 이름이 맞는지 보세요", f"  check {b['rule']}: {', '.join(b['no_value'])} had no value in any round. Is the name right?"))
    if judge is not False and keep and results:     # (with no time left it says that nothing was read)
        from . import judge as J
        out["judged"] = J.judge_hunt(home, game, results, texts, ticks, build, seed, say=say, wanted=bool(judge), stop=over)
    missed = unsaid(out, why=True)
    if missed:  # (last: whoever reads only the end must not take these plays for a clean game)
        say("  " + ". ".join(missed))
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="dive.hunt", description=__doc__.split("\n")[0])
    ap.add_argument("game")
    ap.add_argument("--home", default=os.environ.get("DIVE_HOME", "."))
    ap.add_argument("--episodes", type=int, default=EPISODES)
    ap.add_argument("--ticks", type=int, default=TICKS)
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--workers", type=int)
    ap.add_argument("--level", action="append")
    ap.add_argument("--seconds", type=float, help="end after this long with what was found by then")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--promote")
    ap.add_argument("--dismiss")
    ap.add_argument("--json", action="store_true", help="print the result as one JSON line")
    ap.add_argument("--judge", action="store_true", help="have Haiku read some unflagged plays against the spec (needs: python -m dive.ai on)")
    ap.add_argument("--no-judge", action="store_true")
    a = ap.parse_args(argv)
    if min(a.episodes, a.ticks, a.workers or 1) < 1:
        ap.error(L.t("--episodes, --ticks, --workers는 1 이상이어야 합니다", "--episodes, --ticks and --workers are 1 or more"))
    # (what is said is Korean, and a level is named in any language: a console that cannot write it does not end the hunt)
    sys.stdout.reconfigure(errors="backslashreplace")
    home = Path(a.home).resolve()
    store = Candidates(home)
    try:
        if a.list:
            for c in store.all():
                if c.get("game") == a.game:
                    print(f"{c['id']}  {c['status']:<9}  {c['user_comment']}  [{c['level']['name']}]")
            return 0
        if a.promote:
            print(f"{a.promote} -> {store.promote(a.promote)}")
            return 0
        if a.dismiss:
            store.dismiss(a.dismiss)
            print(f"{a.dismiss} dismissed")
            return 0
        try:
            game = S.load_game(a.game)
        except S.LoadError as e:
            print(e, file=sys.stderr)
            return 2
        out = hunt(game, home, a.episodes, a.ticks, a.seed, a.workers, a.level,
                   say=(lambda s: print(s, file=sys.stderr)) if a.json else print,
                   judge=False if a.no_judge else (True if a.judge else None), seconds=a.seconds)
        if a.json:
            print(json.dumps(out))      # (plain ASCII: what a console cannot write would not be JSON any more)
        return 0
    except (HuntError, RM.BuildError, RM.RemoteError) as e:
        print(L.t(f"자동 버그 찾기를 하지 못했습니다: {e}", f"The bug hunt could not run: {e}"), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
