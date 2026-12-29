"""Blackbox recording, bug reports and replay (game-agnostic).

* Session wraps a World: queues commands, stamps them with the tick that will process them,
  keeps the full input log, a ring of keyframes (a longer one in a game of few commands) and
  periodic state hashes.
* make_report() dumps the oldest kept keyframe + inputs since + hashes.
* replay() restores a report's keyframe with the *current* code, re-applies the inputs and
  reports the first tick whose state hash differs from the recording.
"""

from __future__ import annotations

import ast
import hashlib
import importlib
import json
import os
import sys
import threading
import time
from collections import deque
from dataclasses import dataclass, field
from pathlib import Path

from . import remote
from .schema import Game, load_game
from .world import World

HASH_INTERVAL = 60
KEYFRAME_INTERVAL = 300
KEYFRAMES_KEPT = 7
# older keyframes stay while the ones after them hold fewer commands than this (who thinks for a minute
# between two moves reports the last moves, not the last half minute), for ten minutes at most, while a
# replay, which gives a state for every tick, stays below about this much JSON, and while what moves in it
# comes to no more than three quarters of MOST_ENTITIES (a recording that no tool can look at helps nobody)
COMMANDS_KEPT = 30
TICKS_KEPT = 36_000
REPLAY_SIZE = 80_000_000
# where there would be fewer commands than this else, below this much: a slow game with much in its state
# reports its last moves all the same. Its replay takes some seconds, and a tool replays several times
FEW_COMMANDS = 5
REPLAY_MOST = 150_000_000
FOCUS = 4               # how many of the entities the player controls a report names as what it is about
REPORT_SCHEMA = 1
# a replay asks for its states in parts of at most this many ticks and of about this much JSON (the hunt:
# of about this many entities)...
PART_TICKS = 600
PART_SIZE = 20_000_000
PART_ENTITIES = 100_000
# ...and keeps at most this many (an entity that changes counts anew each tick). So many new values in the
# lists and objects of a state take about as much room as one entity, and count as one
MOST_ENTITIES = 2_000_000
ENTITY_VALUES = 100
KERNEL_FILES = ("rng.py", "schema.py", "world.py", "recorder.py")

_IMPORTS: dict[str, tuple[int, int, list[Path]]] = {}


def _imports(f: Path, pkg: Path) -> list[Path]:
    """The files of the package `pkg` that this file of it imports, read again only when it changed."""
    st = f.stat()
    hit = _IMPORTS.get(str(f))
    if hit is not None and hit[:2] == (st.st_mtime_ns, st.st_size):
        return hit[2]
    try:
        tree = ast.parse(f.read_bytes())
    except (SyntaxError, ValueError):   # (being written: the game does not load either)
        tree = ast.Module([], [])
    mine, named = ["games", pkg.name], []       # (named: places in the package, without what a file ends in)
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom):
            of = node.module.split(".") if node.module else []
            if node.level:
                base = f.parent.joinpath(*[".."] * (node.level - 1), *of)
            elif of[:2] == mine:
                base = pkg.joinpath(*of[2:])
            else:
                continue
            named += [base, *(base / a.name for a in node.names)]
        elif isinstance(node, ast.Import):
            named += [pkg.joinpath(*a.name.split(".")[2:]) for a in node.names if a.name.split(".")[:2] == mine]
    files = [q for p in named for q in (p.with_name(p.name + ".py"), p / "__init__.py")]
    found = [q for q in dict.fromkeys(Path(os.path.normpath(q)) for q in files) if q.is_relative_to(pkg) and q.is_file()]
    _IMPORTS[str(f)] = (st.st_mtime_ns, st.st_size, found)
    return found


def _declared_in(pkg: Path) -> list[Path]:
    """A game's __init__.py and the files of its package that it is made of. A script of the maker's
    that nothing imports (one that writes levels) is no part of the game."""
    files, todo = [], [pkg / "__init__.py"]
    while todo:
        f = todo.pop()
        if f.is_file() and f not in files:
            files.append(f)
            todo += _imports(f, pkg)
    return sorted(files)


def build_id(game: Game, tree: Path = remote.ROOT) -> str:
    """Hash of the kernel, the game's modules and the game's own sources (`tree`: in another copy of
    the code)."""
    h = hashlib.sha256()
    root = Path(__file__).parent
    pkg = getattr(game, "source_dir", None) or Path(importlib.import_module(f"games.{game.name}").__file__).parent
    if tree != remote.ROOT:
        pkg = tree / Path(pkg).resolve().relative_to(remote.ROOT)
    files = [root / n for n in KERNEL_FILES] + [Path(m.__file__) for m in game.modules]
    if tree != remote.ROOT:
        files = [tree / f.resolve().relative_to(remote.ROOT) for f in files]
    # (beside rules in Rust alone, a Python file may be a tool of the maker's: schema.load_game)
    for f in files + (_declared_in(pkg) if (game.config.get("rust") or {}).get("only") else sorted(pkg.glob("*.py"))):
        h.update(f.name.encode())
        h.update(remote.file_digest(f))
    if remote.backend(game) == "rust":  # the simulation is the Rust build: its sources count too
        h.update(b"rust:" + remote.source_hash(game, tree).encode())
    return h.hexdigest()[:12]


def frame_of(world: World, tick: int) -> dict:
    """Lightweight per-tick record used by the assertion evaluator."""
    held, rest = remote.held_input(world.snapshot())
    return {
        "tick": tick,
        "ents": {i: dict(e) for i, e in world.entities.items()},
        "input": held,
        "events": list(world.events),
        # non-entity snapshot state (DSL paths "world.<key>"); entities are in "ents"
        "world": rest,
    }


def players(world, most: int | None = None) -> list[int]:
    """Who the player is: the living entities that take the player's commands (when none lives, the
    ones that are still there), by id."""
    ids = world.controllable()
    return ([i for i in ids if world.entities[i].get("alive", True)] or ids)[:most]


def by_player(game: Game, cmd: dict) -> bool:
    """Is this recorded command one of the player's? (Not the pause, and not what the window sends by
    itself, like a clock.)"""
    return cmd.get("type") != "pause" and cmd.get("type") not in getattr(game, "outside", ())


def by_maker(game: Game, cmd: dict) -> bool:
    """Is this recorded command one of the maker's own (Game::DEV_COMMANDS)?"""
    c = game.commands.get(cmd.get("type"))
    return c is not None and c.dev


def ticks_to_failure(report: dict) -> int:
    """How many ticks after the moment of a report must be played to come to where the rules failed (0: it tells
    of no failure). One of before the number was kept has it in its text; one without a text shows it by its
    last command: a command of that moment or later is in a report only when the rules failed on it."""
    if "failed_ticks" in report:
        return report["failed_ticks"]
    told = report.get("failed", "").rpartition("extra_ticks ")[2].split(" ")[0]
    if told.isdecimal():
        return int(told)
    given = report.get("input_history")
    last = given[-1]["tick"] if given else -1
    return max(0, last + 1 - report["trigger_tick"])


class Session:
    def __init__(self, game: Game, scene, seed: int = 0, *, keyframe_interval: int = KEYFRAME_INTERVAL,
                 keyframes_kept: int | None = None, world: World | None = None):
        """`keyframes_kept`: exactly so many (else KEYFRAMES_KEPT, and more in a game of few commands)."""
        self.game = game
        self.scene = scene
        self.world = world or remote.new_world(game, scene, seed)
        self.keyframe_interval = keyframe_interval
        self.keyframes_kept = keyframes_kept
        self.pending: list[tuple[str, dict]] = []
        self.input_log: list[dict] = []
        # (the first state is the first keyframe: a report can be made before the first tick)
        self.keyframes: deque[dict] = deque([self.world.snapshot()])
        self.hashes: dict[int, str] = {}
        self.moved: dict[int, float] = {}           # how much changed in one tick of each keyframe's interval, by that tick (`_moved`)
        self.event_log: deque[dict] = deque(maxlen=20000)
        self.events_from = self.world.tick          # `event_log` has every event from this tick on
        self.left_out: list[dict] = []              # commands the last `step` left out: [{"tick", "cmd", "why"}]
        # what the making of the level emitted. The state of tick 0 does not hold it: it goes along wherever
        # a world is made of that state (remote.restore_world)
        self.setup_events = [] if self.world.tick else [dict(e) for e in self.world.events]
        self.failed: str | None = None              # the rules failed in the ticks after this moment: how
        self.failed_ticks = 0                       # ... and in how many ticks
        self.maker_from: int | None = None          # the tick of the first command of the maker's own

    @property
    def tick(self) -> int:
        return self.world.tick

    def dispatch(self, cmd: dict, src: str = "ai") -> int:
        """Validate and queue a command. Returns the tick that will apply it."""
        try:
            self.world.validate_command(cmd)
        except remote.Crashed as e:     # (the next tick, which checks it too, will fail again)
            self._fail(self.tick, [*self.pending, (src, dict(cmd))], 1, e, f"while they checked the command {json.dumps(cmd.get('type'))}")
            raise
        self.pending.append((src, dict(cmd)))
        return self.world.tick

    def step(self, ticks: int = 1, until=None, on_frame=None, on_events=None) -> tuple[int, str]:
        """Run up to `ticks` ticks. `until(events) -> bool` stops early. Returns (ticks_run, stop_reason).
        A Rust world runs the whole batch in one request when `until` carries its `spec`
        ({"event", "where"}) and no per-frame callback is needed."""
        self.left_out = []
        if isinstance(self.world, remote.RemoteWorld) and on_frame is None \
                and (until is None or getattr(until, "spec", None) is not None):
            return self._step_remote(ticks, until, on_events)
        for n in range(ticks):
            w = self.world
            if w.tick % self.keyframe_interval == 0:
                self._keep([w.snapshot()])
            before = w.snapshot() if (w.tick + 7) % self.keyframe_interval == 0 else None     # (as serve.rs)
            given, self.pending = self.pending, []
            t = w.tick
            try:
                events = w.step([c for _, c in given])
            except Exception as e:
                self._fail(t, given, 1, e)
                raise
            self._log(t, given, w.left_out)
            if before:
                self.moved[w.tick] = _moved(before, w.snapshot(), crowd(self.game))
            self._log_events(events)
            if on_events:
                on_events(events)
            if w.tick % HASH_INTERVAL == 0:
                self.hashes[w.tick] = w.state_hash()
            if on_frame:
                on_frame(frame_of(w, t))
            if until and until(events):
                return n + 1, "condition_met"
        return ticks, "ticks_done"

    def _step_remote(self, ticks: int, until, on_events) -> tuple[int, str]:
        w = self.world
        given, self.pending = self.pending, []
        t = w.tick
        try:
            r = w.run(ticks, {t: [c for _, c in given]} if given else None, hash_every=HASH_INTERVAL,
                      keyframe_every=self.keyframe_interval, until=getattr(until, "spec", None))
        except remote.Crashed as e:
            self._fail(t, given, ticks, e)
            raise
        self._log(t, given, w.left_out)
        self.moved.update(r.get("moved", ()))
        self._keep(r["keyframes"])
        self.hashes.update({t: h for t, h in r["hashes"]})
        self._log_events(r["events"])
        if on_events:
            on_events(r["events"])
        return r["ticks_run"], r["stop_reason"]

    def _log(self, tick: int, given: list[tuple[str, dict]], left_out: list[tuple[int, str]]) -> None:
        """What a tick was given goes into the recording once it ran, without the commands that the
        ones before them in that tick made impossible (world.step)."""
        why = dict(left_out)
        self.input_log += [{"tick": tick, "src": src, "cmd": c} for n, (src, c) in enumerate(given) if n not in why]
        if self.maker_from is None and any(by_maker(self.game, c) for n, (_, c) in enumerate(given) if n not in why):
            self.maker_from = tick
        self.left_out += [{"tick": tick, "cmd": given[n][1], "why": e} for n, e in left_out]

    def _fail(self, tick: int, given: list[tuple[str, dict]], ticks: int, e: Exception, when: str = "") -> None:
        """The rules failed, and the world is gone (in Python: half done). What these ticks were given goes
        into a report of this moment all the same: it is what they failed on. (Once: every try after it fails
        too.) `when`: when it was not in one of the ticks."""
        if self.failed is None:
            self._log(tick, given, [])
            at = getattr(e, "tick", None)
            if at is not None:
                ticks = min(ticks, at - tick + 1)
            self.failed = (f"right after this moment, {when or f'within {ticks} tick(s)'}, the rules failed: {e} "
                           f"({'' if at is None else f'in tick {at}: '}replay with extra_ticks {ticks} to see it)")
            self.failed_ticks = ticks

    def _log_events(self, events: list[dict]) -> None:
        most = getattr(self.event_log, "maxlen", None)      # (a list keeps them all)
        over = len(self.event_log) + len(events) - most if most else 0
        if over > 0:    # (the last one that goes may leave others of its tick behind)
            self.events_from = (self.event_log[over - 1] if over <= len(self.event_log) else events[over - len(self.event_log) - 1])["tick"] + 1
        self.event_log.extend(events)

    def _keep(self, keyframes: list[dict]) -> None:
        for k in keyframes:
            if self.keyframes and self.keyframes[-1]["tick"] == k["tick"]:
                self.keyframes.pop()    # (the state a play starts from is kept already)
            self.keyframes.append(k)
            # (after each one: a long step keeps what many short ones keep)
            while len(self.keyframes) > (self.keyframes_kept or KEYFRAMES_KEPT) and not self._oldest_needed():
                self.keyframes.popleft()

    def _oldest_needed(self) -> bool:
        """Would the recording hold too few commands without its oldest keyframe? (native/dive_play
        session.rs has the same rule for the window.)"""
        first, following, last = self.keyframes[0]["tick"], self.keyframes[1]["tick"], self.keyframes[-1]
        if self.keyframes_kept or last["tick"] - first > TICKS_KEPT:
            return False
        n = 0
        for r in reversed(self.input_log):
            if r["tick"] < following:
                break
            n += by_player(self.game, r["cmd"])
            if n >= COMMANDS_KEPT:
                return False
        # (in bytes as they are sent, like the window: a letter that is not Latin is no six)
        size = len(json.dumps(last, separators=(",", ":"), ensure_ascii=False).encode("utf-8", "surrogatepass"))
        moved = sum(m for t, m in self.moved.items() if first <= t < last["tick"]) * self.keyframe_interval
        return (last["tick"] - first) * size <= (REPLAY_MOST if n < FEW_COMMANDS else REPLAY_SIZE) and moved * 4 <= MOST_ENTITIES * 3

    def make_report(self, comment: str, report_id: str, focus: list[int] | None = None) -> dict:
        kf = self.keyframes[0]
        k, end = kf["tick"], self.world.tick
        # (the last hash is of the very moment, so that a short recording has one to compare too. A world in
        # Python that failed is half a tick further)
        whole = not self.failed or isinstance(self.world, remote.RemoteWorld)
        hashes = [[t, h] for t, h in sorted(self.hashes.items()) if k < t < end] + ([[end, self.world.state_hash()]] if whole else [])
        return {
            "schema_version": REPORT_SCHEMA,
            "id": report_id,
            "game": self.game.name,
            "build_id": build_id(self.game),
            "platform": platform_name(),
            "user_comment": comment,
            "level": {"name": self.scene.name, "text": self.scene.text},
            "seed": self.world.seed,
            "keyframe_tick": k,
            "keyframe_state": kf,
            "input_history": [r for r in self.input_log if r["tick"] >= k],
            "state_hashes": hashes,
            "trigger_tick": end,
            "focus_entities": focus or players(self.world, FOCUS),
            "status": "open",
            "notes": [],
            **({"setup_events": self.setup_events} if self.setup_events and k == 0 else {}),
            # (a command of the maker's own came before what is kept here, and what it did is in the first state)
            **({"maker_before": True} if self.maker_from is not None and self.maker_from < k else {}),
            **({"failed": self.failed, "failed_ticks": self.failed_ticks} if self.failed else {}),
        }


def write_whole(path: Path, text: str, newline: str | None = None) -> None:
    """Write a file in one piece: aside, onto the disk, then under its name. (A PC that loses its power leaves
    a file full of zeros, renamed or not, when it was not on the disk yet.)"""
    aside = path.with_name(f"{path.name}.{os.getpid()}-{threading.get_ident()}.tmp")
    try:
        with open(aside, "w", encoding="utf-8", newline=newline) as f:
            f.write(text)
            f.flush()
            os.fsync(f.fileno())
        for wait in (*[0.05] * 20, 0):
            try:
                return os.replace(aside, path)
            except PermissionError:     # (Windows: somebody reads it at this very moment)
                if not wait:
                    raise
                time.sleep(wait)
    except (OSError, ValueError):       # (a full disk, a text that cannot be written)
        aside.unlink(missing_ok=True)
        raise


def platform_name() -> str:
    """Where this runs, as the Rust side names it (dive_core::platform): "windows-x86_64"."""
    import platform
    os_name = {"win32": "windows", "darwin": "macos"}.get(sys.platform, sys.platform)
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return f"{os_name}-{arch}"


@dataclass
class ReplayResult:
    world: World
    frames: list[dict] = field(default_factory=list)
    divergence_tick: int | None = None
    hashes_checked: int = 0
    same_build: bool = True
    end_tick: int = 0
    refused: list[dict] = field(default_factory=list)   # recorded commands today's rules do not take: [{"tick", "cmd", "why"}]


class TooLarge(remote.RemoteError):
    """A replay whose states do not fit into memory."""


_NESTED = frozenset((list, dict))


def _shared(now: list | dict, was) -> tuple[list | dict, int]:
    """A list or an object with everything in it that is as it was in `was` (the one in its place a tick
    before) as the very same object, and how many of its values are new."""
    if now == was:
        return was, 0
    inside = now.values() if isinstance(now, dict) else now
    if _NESTED.isdisjoint(map(type, inside)):   # (a board of many thousand numbers: looked at every tick)
        return now, len(now)
    # (a copy: in a world in Python it is the very one the rules go on with)
    out, new, old = now.copy(), len(now), was if type(was) is type(now) else type(now)()
    for k, v in now.items() if isinstance(now, dict) else enumerate(now):
        if isinstance(v, (list, dict)):
            out[k], more = _shared(v, old.get(k) if isinstance(old, dict) else old[k] if k < len(old) else None)
            new += more
    return out, new


class _Frames(list):
    """A replay's frames. What did not change since the frame before is the very same object: a long
    recording of a game in which little moves stays small."""

    kept = 0    # how many entity states there are (ENTITY_VALUES)...
    lists = 0   # ...and how many of them are lists and objects of the state

    def add(self, frame: dict) -> None:
        ents, changed, values = frame["ents"], len(frame["ents"]), 0
        old = self[-1] if self else {"ents": {}, "world": {}, "input": {}}
        was = old["ents"]
        for i, e in ents.items():
            if i in was and was[i] == e:
                ents[i] = was[i]
                changed -= 1
            elif not _NESTED.isdisjoint(map(type, e.values())):     # (a crowd that moves has none)
                ents[i], new = _shared(e, was.get(i))
                values += new - len(e)
        if not changed and len(was) == len(ents):
            frame["ents"] = was
        for key in ("world", "input"):
            now, before = frame[key], old[key]
            for k, v in now.items():
                if isinstance(v, (dict, list)):
                    now[k], new = _shared(v, before.get(k))
                    values += new
        self.lists += values / ENTITY_VALUES
        self.kept += changed + values / ENTITY_VALUES
        self.append(frame)


def _moved(was: dict, now: dict, without: tuple[str, ...]) -> float:
    """How much of a state is new beside the one a tick before, as a replay's frames count it. (Of a world in
    Rust the rules' process says it: a run's "moved", serve.rs.)"""
    two = _Frames()
    for snap in (was, now):
        before = two.kept
        two.add(remote.frame_of_snapshot({**snap, "entities": [e for e in snap["entities"] if e["kind"] not in without]}, [], snap["tick"]))
    return two.kept - before


def crowd(game: Game, but: set[str] | frozenset[str] = frozenset()) -> tuple[str, ...]:
    """The kinds a replay may leave out of its frames when nobody asks for them: the ones there are
    very many of (Game::MANY), without those in `but` and what the player is or stands on."""
    if remote.backend(game) == "rust":
        remote.process(game)    # (it says which they are)
    kept = {*but, *game.kinds_with("controllable"), *game.kinds_with("carrier")}
    return tuple(k for k in getattr(game, "many", ()) if k not in kept)


def replay(report: dict, *, game: Game | None = None, extra_ticks: int = 0, stop_at: int | None = None,
           record_frames: bool = True, window: tuple[int, int] | None = None, without: tuple[str, ...] = ()) -> ReplayResult:
    """Re-run a report from its keyframe with the current code.

    Ticks processed: keyframe_tick .. trigger_tick-1 (+ extra_ticks with inputs held). A report of the
    first moment has none: its one frame is its keyframe. `window`: only the frames of these ticks
    (first, last) are kept; `without`: kinds of entities left out of the frames (see `crowd`).
    A recorded command the current rules refuse is left out and the play goes on (`refused`): the
    fix of "this move should not be possible" is a rule that refuses it. On the very build of the
    report that cannot be: there it counts as going another way.
    Reports without a "game" field come from the Tilerun v1 core and replay on games/tilerun.
    """
    game = game or load_game(report.get("game", "tilerun"))
    scene = game.parse_scene(report["level"]["text"], report["level"]["name"])
    world = remote.restore_world(game, scene, report["keyframe_state"], report.get("setup_events"))
    by_tick: dict[int, list[dict]] = {}
    for r in report["input_history"]:
        by_tick.setdefault(r["tick"], []).append(r["cmd"])
    expected = {t: h for t, h in report["state_hashes"]}
    trigger = report["trigger_tick"]
    end = trigger + extra_ticks
    if stop_at is not None:
        end = min(end, stop_at)
    res = ReplayResult(world=world, same_build=report.get("build_id") == build_id(game))
    first, last = window or (world.tick, end)
    frames = _Frames()

    def keep(frame: dict) -> None:
        frames.add(frame)
        if frames.kept > MOST_ENTITIES:
            lists = frames.lists * 2 > frames.kept
            much = f"{MOST_ENTITIES * ENTITY_VALUES:,} values in the lists and objects of the state" if lists else f"{MOST_ENTITIES:,} entity states"
            raise TooLarge(f"too much changes for a look at every tick: the {len(frames)} ticks from {frames[0]['tick']} on come to more than {much}. "
                           "Look at a part of them (replay_bug_report: from_tick, to_tick)"
                           + ("" if lists else ", or name the kinds there are very many of in the game's MANY (docs/dev/draw_hook.md): "
                              "they are then left out unless they are asked for by name"))

    def compare(tick: int, state_hash: str) -> None:
        if tick in expected:
            res.hashes_checked += 1
            if res.divergence_tick is None and state_hash != expected[tick]:
                res.divergence_tick = tick

    if record_frames and world.tick == end:
        keep(remote.frame_of_snapshot(world.snapshot(), [], world.tick))
    if world.tick == trigger:
        compare(trigger, world.state_hash())
    part = 1        # (how much a tick takes is told by the part before)
    while world.tick < end and isinstance(world, remote.RemoteWorld):
        t = world.tick
        wanted = record_frames and first <= t <= last
        # (a part ends where the frames begin or end to be asked for, and at the reported moment)
        to = min(n for n in (end, t + (part if wanted else 6000), trigger, first, last + 1) if n > t)
        try:
            r = world.run(to - t, {n: by_tick[n] for n in range(t, to) if n in by_tick}, hash_every=HASH_INTERVAL, frames=wanted, skip_refused=True,
                          frames_without=without)
        except remote.Crashed as e:
            if e.tick is None:
                raise
            before = f": extra_ticks {e.tick - trigger} shows the state before it" if e.tick >= trigger else ""
            raise remote.Crashed(f"{e} (in tick {e.tick}{before})", e.tick) from None
        if wanted:
            part = max(1, min(PART_TICKS, PART_SIZE * (to - t) // world.proc.answered))
        res.refused += [{"tick": n, "cmd": c, "why": why} for n, c, why, *_ in r.get("skipped", [])]
        for n, f in enumerate(r.get("frames") or []):
            keep(remote.frame_of_snapshot(f["snapshot"], f["events"], t + n))
        for n, h in r["hashes"]:
            if n != trigger:
                compare(n, h)
        if to == trigger:
            compare(trigger, world.state_hash())
    while world.tick < end:
        t, given = world.tick, []
        for c in by_tick.get(t, []):
            why = game.validate_command(c, world.controllable())
            if why:
                res.refused.append({"tick": t, "cmd": c, "why": why})
            else:
                given.append(c)
        world.step(given)
        res.refused += [{"tick": t, "cmd": given[n], "why": why} for n, why in world.left_out]
        if record_frames and first <= t <= last:
            f = frame_of(world, t)
            keep(dict(f, ents={i: e for i, e in f["ents"].items() if e["kind"] not in without}))
        if world.tick in expected:
            compare(world.tick, world.state_hash())
    # (a command of the last tick, the one that was never finished, is no part of the way there: the rules may have died on it)
    if res.refused and res.refused[0]["tick"] < trigger and res.same_build:
        res.divergence_tick = min(res.refused[0]["tick"], res.divergence_tick or res.refused[0]["tick"])
    res.frames = frames
    res.end_tick = world.tick
    return res
