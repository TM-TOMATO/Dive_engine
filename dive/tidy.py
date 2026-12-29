"""Tidying an F12 report (M6-4): from the reporter's words and the recording, WHEN the problem
shows (a window of at most two seconds), which entities it is about, and the problem said
precisely. One question to Haiku per report, through the engine's one door for AI calls
(dive/ai.py: off until the user turns it on, once per report, a limit per day).

The reporter's own words stay as they are; the result is added to the report as "tidy":
    {"start", "end", "entities", "summary", "visible", "at"}
The play window shows it under the report and opens the timeline at "start"; the gateway's
get_bug_report gives it to the agent, which then need not search the whole recording.

What the model is given: the game's specification (<home>/docs/*.md, when there is one), the level,
the reporter's words, and the recording replayed on the rules as they are now, in short. Nothing
else of the project. What there is no room for is said where it is cut.

    python -m dive.tidy <game> <report id> [--home DIR] [--show]      (--show: the question only)
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
from pathlib import Path

from . import ai
from . import hunt as H
from . import recorder as R
from . import remote as RM
from . import schema as S
from .modules import tilemap2d

WINDOW = 120            # the widest window an answer may give (2 s)
ROWS = 80               # state samples in the question
NEAR = 2400             # ticks before the end that get them; what lies before (little was done in it) has one after each command
EVENTS = 220
COMMANDS = 150          # lines of commands
OTHERS = 12         # other entities that move, given in every row; more than this are only counted
STEERED = 32        # entities the player steers are given in every row, however many others move; past this they are others
LIST = 240          # characters of a list or an object of the state
PLACES = 8          # places of one that changed, named in one row
TEXT = 80           # characters of a text of the state
SPEC_CHARS = 40_000
LEVEL_CHARS = 6_000     # of a level in JSON
RULES = ("spec", "rule", "명세", "규칙")     # in the name of a document: it holds the rules
SYSTEM = "You help a game developer read a player's bug report. Answer with the JSON asked for and nothing else."

PROMPT = """A player of the game "{game}" pressed F12 and wrote a bug report. Read their words and the
recording, then find WHEN the reported problem shows in the recording.

=== ABOUT THE GAME ===
{about}
{spec}
=== LEVEL ===
{level}

=== PLAYER'S REPORT ===
"{comment}"

=== RECORDING ===
{trace}

Answer with the tick window (at most {window} ticks wide) where the reported problem is visible, the
ids of the entities involved, and a precise rewrite of the problem in the language of the player's
report: what happens, when, to which entity, and what should happen instead{by_spec}. If the problem is
not visible in the recording, give your best window and say so.
Return ONLY JSON: {{"start": <tick>, "end": <tick>, "entities": [<id>, ...], "summary": "<text>", "visible": true|false}}
"""


class TidyError(Exception):
    pass


def _spec(home: Path) -> tuple[str, str]:
    """The game's written rules (<home>/docs/*.md) as one text, and what of them there was no room for."""
    docs = sorted((home / "docs").glob("*.md")) if (home / "docs").is_dir() else []
    files = [(p.name, p.read_text(encoding="utf-8", errors="replace")) for p in docs]
    if len("\n\n".join(t for _, t in files)) > SPEC_CHARS:     # the rules themselves first: what is cut is something else
        files.sort(key=lambda f: not any(w in f[0].lower() for w in RULES))
    left, at = [], 0
    for name, t in files:
        gone = min(len(t), at + len(t) - SPEC_CHARS)
        if gone > 0:
            left.append(f"{name} ({'all' if gone == len(t) else 'the last'} {gone} characters)")
        at += len(t) + 2
    return "\n\n".join(t for _, t in files)[:SPEC_CHARS], ", ".join(left)


def spec_left_out(home: Path) -> str:
    """What of the specification spec_text leaves out, by file; "" when it is all there."""
    return _spec(home)[1]


def spec_text(home: Path) -> str:
    text, left = _spec(home)
    return text + (f"\n\n[The specification goes on. Left out here: {left}.]" if left else "")


def _json_level(game, text: str) -> str | None:
    """A level that is JSON, whatever its file is called, without its name; None: it is rows. (A map
    with a header is no JSON as a whole, and one of digits is a number.)"""
    try:
        d = json.loads(text)
    except ValueError:
        d = None
    if not isinstance(d, (dict, list)):
        return text if game.config.get("level_ext") == ".json" else None
    if isinstance(d, dict):
        d.pop("name", None)
    return json.dumps(d, ensure_ascii=False)


def level_left_out(game, text: str) -> int:
    """How many characters of this level level_text leaves out (only one in JSON is ever cut)."""
    return max(0, len(_json_level(game, text) or "") - LEVEL_CHARS)


def level_text(game, report: dict) -> str:
    """The level without its name (a name can give the answer away), tile rows numbered."""
    text = report["level"]["text"]
    whole = _json_level(game, text)
    if whole is not None:
        left = level_left_out(game, text)
        return whole[:LEVEL_CHARS] + (f"\n[The level goes on: its last {left} characters are left out here.]" if left else "")
    head, lines = tilemap2d.split(game, text)
    try:
        meta = json.loads(head) if head else {}
        meta.pop("name", None)
        head = json.dumps(meta, ensure_ascii=False) if meta else ""
    except ValueError:
        pass
    rows = "\n".join(f"{y:3d} {r}" for y, r in enumerate(lines))
    legend = game.config.get("legend")
    tiles = legend or game.config.get("tile") or game.config.get("tiles")   # (a text level may be a story, too)
    return (f"{head}\n" if head else "") + "(row numbers on the left" + ("; x = column, y = row" if tiles else "") \
        + (f"; {legend}" if legend else "") + ")\n" + rows


def _line(v, was=None):
    """A text of the state as one line, cut when long (a passage of a story). Of one that `was`
    another the piece with the first difference: a line added to a log, a cell of a board."""
    if not isinstance(v, str) or (len(v) <= TEXT and not re.search(r"[\r\n]", v)):
        return v
    i = next((k for k, (p, q) in enumerate(zip(was, v)) if p != q), min(len(was), len(v))) if isinstance(was, str) else 0
    i = max(0, i - 10) if i > TEXT // 2 else 0
    one = " ".join(v[i:].split())
    one = (f"…{i}: " if i else "") + (one if len(one) <= TEXT else f"{one[:TEXT]}…")
    return f"{one} ({len(v)} characters)" if len(v) > TEXT else one


def _num(v, tile: int | None, pos: bool):
    if isinstance(v, (dict, list)):
        return _short(v)
    if pos and tile and isinstance(v, (int, float)) and not isinstance(v, bool):
        return round(v / tile, 2)
    return round(v, 3) if isinstance(v, float) else _line(v)


def _short(v, most: int = LIST) -> str:
    """A list or an object as JSON, cut when long (a board, a hand of cards)."""
    s = json.dumps(v, ensure_ascii=False, separators=(",", ":"))
    return s if len(s) <= most else f"{s[:most]}… ({len(v)} in all)"


def _data(d: dict) -> str:
    """What an event or a command says, as JSON: a long text or list in it is cut, and so is the whole."""
    def one(v) -> str:
        s = json.dumps(_line(v) if isinstance(v, str) and len(v) > TEXT else v, ensure_ascii=False)
        return _short(v) if isinstance(v, (dict, list)) and len(s) > LIST else s
    s = "{" + ", ".join(f"{json.dumps(k, ensure_ascii=False)}: {one(v)}" for k, v in d.items()) + "}"
    return s if len(s) <= 2 * LIST else f"{s[:2 * LIST]}… ({len(d)} fields)"


def _places(at: str, a, b) -> list[str]:
    """What is different in `b`, by its place: "lit[71] false->true"."""
    if a == b:
        return []
    if isinstance(a, dict) and isinstance(b, dict):
        out = []
        for k in sorted({*a, *b}):
            if k in a and k in b:
                out += _places(f"{at}.{k}", a[k], b[k])
            else:
                out.append(f"{at}.{k} new: {_short(b[k], TEXT)}" if k in b else f"{at}.{k} gone")
        return out
    if not (isinstance(a, list) and isinstance(b, list)):
        return [f"{at} {_short(_line(a, b))}->{_short(_line(b, a))}"]
    if len(a) == len(b):
        return [x for i, (p, q) in enumerate(zip(a, b)) for x in _places(f"{at}[{i}]", p, q)]
    # another length: between the same beginning and the same end something came or went
    n = min(len(a), len(b))
    i = next((k for k in range(n) if a[k] != b[k]), n)
    j = next((k for k in range(n - i) if a[-1 - k] != b[-1 - k]), n - i)
    if i + j < n:
        return [f"{at} has {len(b)} now (was {len(a)}): {_short(b)}"]
    what, those = ("added", b[i:len(b) - j]) if len(b) > n else ("taken away", a[i:len(a) - j])
    return [f"{at} {what} {'at the end' if i == n else f'at {i}'}: {_short(those, TEXT)} ({len(b)} now)"]


def _since(k: str, a, b) -> str:
    """A list or an object of the state that is not as in the row before: what changed, by place.
    (Where that is much and the whole is short, the whole says more in less.)"""
    ps, whole = _places(k, a, b), _short(b)
    if len(ps) <= PLACES:
        return ", ".join(ps)
    return f"{k} {whole}" if len(whole) <= LIST else ", ".join(ps[:PLACES]) + f" and {len(ps) - PLACES} more"


def _anew(was: dict, now: dict) -> list[str]:
    """The lists and objects for one row that are not as they `was`: whole where nothing was said yet."""
    return [_since(k, was[k], v) if k in was else f"{k} {_short(v)}" for k, v in sorted(now.items()) if k not in was or was[k] != v]


def _world(was: dict, now: dict, big: set[str]) -> list[str]:
    """What is no entity's, for one row: all of it where nothing `was` said yet, after that only what
    is not as the row before had it. `big`: the names of the lists and objects."""
    flat = [f"{k}={_line(v, was.get(k))}" for k, v in sorted(now.items()) if k not in big and (k not in was or was[k] != v)] \
        + [f"{k} gone" for k in sorted(was) if k not in now]
    return (["world " + " ".join(flat)] if flat else []) + _anew(was, {k: v for k, v in now.items() if k in big})


def _ent(i: int, e: dict, fields: list[str], more: list[str], tile: int | None) -> str:
    """One entity in a row: the fields that change, then what `more` of it is not as in the row before."""
    now = " ".join(f"{k}={_num(e[k], tile, k in ('x', 'y'))}" for k in fields if k in e)
    return f"#{i} {e.get('kind', '')} " + ", ".join([now] * bool(now) + more)


def _fields(frames: list[dict], full: list[int]) -> tuple[dict[int, list], dict[int, dict], dict[int, dict]]:
    """Of every entity the fields that change at all in the recording (its rows have them), the ones
    that never do (said once), and the ones a row has only when they are not as in the row before,
    like the state's own lists: a list, an object, the kind, and whether it is alive (of the entities
    in `full` a field like any other). The last two with the value they had first."""
    first: dict[int, dict] = {i: {} for i in full}
    last: dict[int, dict] = {}
    times: dict = {}        # how often an entity was looked at, and how often each field was there
    other, apart = set(), set()
    for f in frames:
        for i, e in f["ents"].items():
            if last.get(i) is e:        # (nothing changed: the frame has the very object of the one before)
                continue
            last[i] = e
            was = first.setdefault(i, {})
            times[i] = times.get(i, 0) + 1
            for k, v in e.items():
                if k == "id" or H.copied(k, e):
                    continue
                times[i, k] = times.get((i, k), 0) + 1
                if was.setdefault(k, v) != v:
                    other.add((i, k))
                if isinstance(v, (dict, list)) or k == "kind" or (k == "alive" and i not in full):
                    apart.add((i, k))
    moving, still, turns = {}, {}, {}
    for i, was in first.items():
        new = {k for k in was if (i, k) in other or times[i, k] < times[i]}
        moving[i] = [k for k in was if k in new and (i, k) not in apart]
        still[i] = {k: v for k, v in was.items() if k not in new and k != "kind" and (k != "alive" or i in full)}
        turns[i] = {k: v for k, v in was.items() if k in new and (i, k) in apart}
    return moving, still, turns


def _pressed(v) -> bool:
    """Does this part of an input hold anything? (0, false, "" and null are nothing pressed.)"""
    return any(_pressed(x) for x in (v.values() if isinstance(v, dict) else v)) if isinstance(v, (dict, list)) else bool(v)


def _goes_on(a: dict, b: dict) -> bool:
    """`b` is `a` once more with other numbers: a pointer's place, sent again and again."""
    def number(v) -> bool:
        return isinstance(v, (int, float)) and not isinstance(v, bool)
    return a.keys() == b.keys() and all(a[k] == b[k] or (k != "entity" and number(a[k]) and number(b[k])) for k in a)


def _commands(given: list[dict]) -> tuple[list[str], int]:
    """The commands in at most COMMANDS lines, and how many earlier ones are left out. When there are
    more, what goes on and on is folded into first, last and count: the oldest first and no more than
    has to be, so the commands before the end stand there as they were given."""
    runs: list[list[dict]] = []
    for r in given:
        if runs and _goes_on(runs[-1][-1]["cmd"], r["cmd"]):
            runs[-1].append(r)
        else:
            runs.append([r])
    lines: list[tuple[str, int]] = []       # each with how many commands it stands for
    much = len(given) - COMMANDS
    for run in runs:
        said = [f"t{r['tick']} {_data(r['cmd'])}" for r in run]
        n = min(len(run), max(3, much + 1)) if much > 0 else 0
        if n > 2:
            lines.append((f"{said[0]} ... {said[n - 1]} ({n} in a row, those between left out)", n))
            much -= n - 1
            said = said[n:]
        lines += [(x, 1) for x in said]
    return [x for x, _ in lines[-COMMANDS:]], sum(n for _, n in lines[:-COMMANDS])


def trace(game, report: dict, frames: list[dict], without: tuple[str, ...] = ()) -> str:
    """The recording in short: what was pressed, what happened, and the state every so often.
    `without`: the kinds that are not in the frames (Game::MANY)."""
    if not frames:
        return "(empty recording)"
    tile = game.config.get("tile")
    start, end = frames[0]["tick"], frames[-1]["tick"]
    kinds = game.kinds_with("controllable")
    there: dict[int, list] = {}     # every entity: its kind, the first and the last tick it was there
    steered: set[int] = set()       # the ones the player steers: a player, two, a squad, one life after another
    for f in frames:
        for i, e in f["ents"].items():
            if i in there:
                there[i][2] = f["tick"]
            else:
                there[i] = [e.get("kind", "?"), f["tick"], f["tick"]]
            if e.get("kind") in kinds:
                steered.add(i)
    focus = [i for i in report.get("focus_entities") or [] if isinstance(i, int)]
    pointed = report.get("pointed") or {}
    pointed = pointed.get("entity", pointed.get("id"))
    if isinstance(pointed, int) and pointed not in focus:
        focus.append(pointed)
    focus = focus or sorted(steered)[:6]    # (nobody was there at that moment)
    full = focus + [i for i in sorted(steered) if i not in focus][:STEERED]
    moving, still, turns = _fields(frames, full)
    # the other entities: one with a field that changes is in every row while it lives, one that
    # changes only in a list, its kind or in being alive in the rows where it does, and one that never
    # changes (a pickup lying there, a marker) is only counted, once, above the rows
    movers = [j for j in sorted(there) if j not in full and moving[j]]
    turners = [j for j in sorted(there) if j not in full and turns[j] and not moving[j]]
    crowd = len(movers) > OTHERS
    quiet: dict[str, int] = {}
    later: dict[str, list[int]] = {}    # the same of those that came during the recording, with when
    move = {there[j][0] for j in movers}
    for j, (kind, came, last) in sorted(there.items()):
        if j in full or moving[j] or turns[j]:
            continue
        if came == start:
            quiet[kind] = quiet.get(kind, 0) + 1
        elif last > came or (came == end and kind not in move):     # (a bullet of one tick did not stay)
            later.setdefault(kind, []).append(came)

    ins, before = _commands(report["input_history"])
    # what was held before the first of them (the first frame has the commands of its own tick in it)
    kept = report.get("keyframe_state") or {}
    held = RM.held_input(kept)[0] if "input" in kept else frames[0]["input"]
    held = {k: v for k, v in held.items() if _pressed(v)}
    evs = []
    for f in frames:
        for e in f["events"]:
            extra = {k: v for k, v in e.items() if k not in ("tick", "type")}
            evs.append(f"t{f['tick']} {e['type']} {_data(extra) if extra else ''}".rstrip())
    cut = len(evs) - EVENTS
    near = max(0, len(frames) - NEAR)
    every = max(1, (len(frames) - near) // ROWS)
    shown = {*range(near, len(frames), every), len(frames) - 1}
    if near:
        moves = sorted({r["tick"] - start for r in report["input_history"] if R.by_player(game, r["cmd"])})
        shown |= {0, *[n for n in moves if 0 < n < near][-ROWS:]}
    # a game's own lists and objects (a board, a hand of cards): said once when they never change
    lists = {k for f in frames for k, v in f["world"].items() if isinstance(v, (dict, list))}
    big = {k for k in lists if any(k not in f["world"] or f["world"][k] != frames[0]["world"].get(k) for f in frames)}
    said: dict[str, object] = {}        # the state that is no entity's, as the row before had it
    had: dict[int, dict] = {}           # the same of what `turns` has of each entity
    listed = big or any(k not in ("kind", "alive") for d in turns.values() for k in d)

    def turned(i: int, e: dict) -> list[str]:
        was = had.get(i, {k: v for k, v in turns[i].items() if k in ("kind", "alive")})
        now = had[i] = {k: e[k] for k in turns[i] if k in e}
        return [f"{k} gone" for k in sorted(was) if k not in now] + _anew(was, now)

    rows = []
    for n, f in enumerate(frames):
        if n not in shown:
            continue
        parts = [f"t{f['tick']}"]
        for i in full:
            e = f["ents"].get(i)
            if e is not None:
                more = turned(i, e)
                if i in focus or moving[i] or more:
                    parts.append(_ent(i, e, moving[i], more, tile))
            elif i in focus and (i not in there or there[i][1] < f["tick"]):
                parts.append(f"#{i} gone")
        count: dict[str, int] = {}
        once = []       # the others that are in this row only because of what changed
        for j in sorted(f["ents"].keys() & {*movers, *turners}):
            e = f["ents"][j]
            moves = moving[j] and e.get("alive", True) is not False
            if crowd and moving[j]:
                if moves:
                    count[e.get("kind", "?")] = count.get(e.get("kind", "?"), 0) + 1
                continue
            more = turned(j, e)
            if moves:
                parts.append(_ent(j, e, moving[j], more, tile))
            elif more:
                once.append(_ent(j, e, [], more, tile))
        if count:
            parts.append("moving: " + ", ".join(f"{k}×{c}" for k, c in sorted(count.items())))
        parts += once[:OTHERS] + ([f"{len(once) - OTHERS} more like these"] if len(once) > OTHERS else [])
        now = {k: v for k, v in f["world"].items() if k not in ("tick", "seed", "next_id") and (k in big or k not in lists)}
        parts += _world(said, now, big)
        said = now
        rows.append(" | ".join(parts))

    def keeps(fields: dict) -> str:
        return " ".join(f"{k}={_num(v, tile, k in ('x', 'y'))}" for k, v in sorted(fields.items()))

    def who(i: int) -> str:
        kind, came, last = there.get(i, ("not in this recording", start, end))
        return f"#{i} ({kind}" + (")" if (came, last) == (start, end) else f", there t{came}..t{last})")

    found = report.get("candidate") or report.get("found_by") or {}     # (who made it: the hunt, with nobody at the keys)
    ends = "the recording ends at" if found or report.get("source") == "hunt" else "the player pressed F12 at"
    then = {"crash": ", for the rules failed in the next tick", "stuck": ", for the rules did not answer in the next tick"}.get(found.get("kind"), "")
    units = "x and y are in tiles from the top-left (1.0 = one tile); other numbers are raw: " if tile else ""
    given = [r["cmd"] for r in report["input_history"]]
    raw = f" In COMMANDS and EVENTS x and y stand as the game gives them, {tile} of its units to a tile." \
        if tile and any("x" in d or "y" in d for d in [*given, *(e for f in frames for e in f["events"])]) else ""
    out = [f"Ticks {start}..{end}; {ends} t{report['trigger_tick']}{then}. 60 ticks = 1 s.",
           f"Units: {units}{game.config.get('units', 'world units')}.{raw}"]
    several = len(steered) > 1
    if several:
        more = len(steered - set(full))
        out.append("Entities " + ", ".join(who(i) for i in sorted(full) if i in steered) + " are the ones the player steers"
                   + (f"; so are {more} more, given like any other entity" if more else "") + ".")
    for i in full:
        # the report is about what the user pointed at, or about the player when there is just one
        about = i == pointed if pointed in focus else i in focus and not (several and i in steered)
        role = "is what the report is about" if about else "is the one the player steers" if i in steered and not several else ""
        if role and (still[i] or i == pointed):
            out.append(f"Entity {who(i)} {role}" + (f"; it keeps {keeps(still[i])}." if still[i] else "."))
        elif still[i]:
            out.append(f"#{i} ({there[i][0]}) keeps {keeps(still[i])}.")
    if quiet:
        out.append("Never changing while they are there (see the level, and the events for when one is taken): "
                   + ", ".join(f"{k}×{c}" for k, c in sorted(quiet.items())) + ".")
    if later:
        def when(ts: list[int]) -> str:
            ts = sorted(set(ts))
            return ", ".join(f"t{t}" for t in ts) if len(ts) <= 6 else f"t{ts[0]}..t{ts[-1]}"
        out.append("Came during the recording, and never change while they are there: "
                   + ", ".join(f"{k}×{len(ts)} ({when(ts)})" for k, ts in sorted(later.items())) + ".")
    if without:
        out.append(f"Not given here, because there may be very many of them: {', '.join(without)}.")
    if crowd:
        out.append(f"More than {OTHERS} other entities move: the rows only count them.")
    else:
        out += [f"#{j} ({there[j][0]}) keeps {keeps(still[j])}." for j in movers if still[j]]
    if len(turners) > OTHERS:
        out.append(f"{len(turners)} others change only in a list, in their kind or in being alive: a row names {OTHERS} that did and counts the rest.")
    else:
        out += [f"{who(j)} keeps {keeps(still[j])}." for j in turners if still[j]]
    if lists - big:
        out.append(f"The world keeps {keeps({k: frames[0]['world'][k] for k in lists - big})}.")
    names = {c.get("type") for c in given} & game.commands.keys()
    lasting = sorted(n for n in names if H.held(game, n))
    # (said of all commands where it is so of all that were given)
    how = ", each held until changed" if len(lasting) == len(names) else f"; held until changed: {', '.join(lasting)}" if lasting else ""
    out += ["", "COMMANDS (as given" + (how if frames[0]["input"] else "") + "):"
            + (f" (the first {before} left out)" if before else ""),
            *([f"held when the recording begins: {_data(held)}"] if held else []), *(ins or ["(none given)" if held else "(none)"]), "",
            "EVENTS:" + (f" (the first {cut} left out)" if cut > 0 else ""), *(evs[-EVENTS:] or ["(none)"]), "",
            f"STATE EVERY {every} TICK(S)" + (f" FROM t{start + near} ON, BEFORE THAT AFTER EACH COMMAND" if near else "") + ":"
            + (f" ({'world and lists' if listed else 'world'}: only what changed since the row before)" if said or listed else ""), *rows]
    return "\n".join(out)


def question(game, home: Path, report: dict, comment: str | None = None) -> str:
    """What the model is asked about this report (replayed on the rules as they are now)."""
    without = R.crowd(game)
    res = R.replay(report, game=game, without=without)
    spec = spec_text(home)
    return PROMPT.format(
        game=game.name, about=game.config.get("about", ""),
        spec=f"\n=== SPECIFICATION ===\n{spec}\n" if spec else "",
        by_spec=" (by the specification)" if spec else "",
        level=level_text(game, report), comment=(comment if comment is not None else report.get("user_comment", "")).replace('"', "'"),
        # (rules that failed did so after the last tick there is: the report says how)
        trace=trace(game, report, res.frames, without) + (f"\n{report['failed']}" if report.get("failed") else ""), window=WINDOW)


def read_answer(text: str, report: dict) -> dict:
    """The model's answer as a window inside the recording; TidyError when it cannot be read."""
    m = re.search(r"\{.*\}", text, re.S)
    try:
        d = json.loads(m.group(0)) if m else None
    except ValueError:
        d = None
    if not isinstance(d, dict):
        raise TidyError("the answer was not the JSON asked for")
    try:
        start, end = int(d["start"]), int(d["end"])
    except (KeyError, TypeError, ValueError):
        raise TidyError("the answer gave no tick window") from None
    lo, hi = report["keyframe_tick"], report["trigger_tick"]
    start, end = sorted((start, end))
    start, end = max(lo, min(start, hi)), max(lo, min(end, hi))
    if end - start > WINDOW:        # asked for at most this: keep the end the model pointed at
        start = end - WINDOW
    ents = [e for e in d.get("entities") or [] if isinstance(e, int) and not isinstance(e, bool)] \
        if isinstance(d.get("entities"), list) else []
    return {"start": start, "end": end, "entities": ents[:8], "summary": str(d.get("summary") or "").strip()[:1500],
            "visible": d.get("visible") is not False}


def tidy(home: Path, game, report_id: str) -> dict:
    """Ask once and keep the answer in the report. ai.AiOff / ai.AiLimit when it may not be asked,
    TidyError when the report is not there or the answer cannot be used (the one question allowed
    for this report is spent all the same)."""
    if isinstance(game, str):
        game = S.load_game(game)
    path = home / "bug_reports" / f"{report_id}.json"
    if not re.fullmatch(r"[A-Za-z0-9_-]+", report_id or "") or not path.is_file():
        raise TidyError(f"no report {report_id!r}")
    report = json.loads(path.read_text(encoding="utf-8"))
    if report.get("tidy"):
        return report["tidy"]
    ai.check(home, "report_cleanup", report_id)     # before the replay: nothing is done when it may not be asked
    try:
        q = question(game, home, report)
    except Exception as e:  # noqa: BLE001 - whatever stops the replay, the report stays as it was
        raise TidyError(f"the report could not be replayed: {e}") from e
    r = ai.ask(home, "report_cleanup", q, system=SYSTEM, ref=report_id)
    out = read_answer(r["text"], report)
    out["at"] = time.strftime("%Y-%m-%d %H:%M:%S")
    report = json.loads(path.read_text(encoding="utf-8"))   # (someone may have written to it meanwhile)
    report["tidy"] = out
    R.write_whole(path, json.dumps(report))
    return out


def report_ids(home: Path) -> set[str]:
    d = home / "bug_reports"
    return {p.stem for p in d.glob("*.json")} if d.is_dir() else set()


def waiting(home: Path, game: str, old: set[str] | frozenset = frozenset()) -> list[str]:
    """Open reports of this game a person filed that were not tidied yet and are not in `old` (the
    ids that were there before; a file's time would not do: an old report written to again looks new),
    oldest first. Reports made by the hunt are left alone: their words are the hunt's own."""
    out = []
    d = home / "bug_reports"
    for p in sorted(d.glob("*.json"), key=lambda p: p.stat().st_mtime) if d.is_dir() else []:
        try:
            if p.stem in old:
                continue
            r = json.loads(p.read_text(encoding="utf-8"))
            if r.get("game", "tilerun") == game and not r.get("tidy") and r.get("source") != "hunt" \
                    and r.get("status", "open") == "open" and str(r.get("user_comment", "")).strip():
                out.append(str(r["id"]))
        except (OSError, ValueError, KeyError):
            continue
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="dive.tidy", description=__doc__.split("\n")[0])
    ap.add_argument("game")
    ap.add_argument("report")
    ap.add_argument("--home", default=os.environ.get("DIVE_HOME", "."))
    ap.add_argument("--show", action="store_true", help="print the question and ask nothing")
    a = ap.parse_args(argv)
    home = Path(a.home).resolve()
    try:
        game = S.load_game(a.game)
        if a.show:
            print(question(game, home, json.loads((home / "bug_reports" / f"{a.report}.json").read_text(encoding="utf-8"))))
        else:
            print(json.dumps(tidy(home, game, a.report), ensure_ascii=False, indent=1))
    except (S.LoadError, TidyError, ai.AiOff, ai.AiLimit, RuntimeError, OSError) as e:
        print(e, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
