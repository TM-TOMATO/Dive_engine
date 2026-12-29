"""Does the engine work whatever the game is? Run after every large change to the engine.

  uv run python devtools/any_game.py                    every game of games/ and the probe games
  uv run python devtools/any_game.py swarm lamps        only these
  uv run python devtools/any_game.py --window           also open each game's windows for a moment
  uv run python devtools/any_game.py --export           also export each game and play the result

The games here resemble each other (one player, who is entity 1), so an engine that takes that for
granted passes on all of them. The probe games are unlike them on purpose:
  fresh, fresh_plain  what devtools/new_game.py makes for a new user, untouched, and with --plain
  lamps  a turn-based puzzle: no entities, no player, no map; commands with open values; mouse, typing,
         a key that only sends a command, the board a list
  duel   two players of one kind at one keyboard, neither of them entity 1; real numbers, negative places;
         a panel of the developer tools open from the start (tools.open)
  squad  tactics: many units and none at first, cells for places (no x, no y), kinds that change,
         commands refused by the moment, numbers between two ends in a command, "input", "completed"
         and "over" meaning something else, Korean text, large numbers, level files of their own type
  drift  real numbers on a tile map and in a command, round bodies (no w, no h), a player who is gone
         for a while and comes back as another entity, hundreds of things the window is not sent, the
         hour outside, menus, a value set in the tools, a drawing that divides by nothing
They are built in runtime/any_game/, a copy of the engine, never in this repository's games/.
A new kind of game the engine must carry gets a probe in devtools/probes/<name>/ (lib.rs,
look.json, levels/, and invariants.json with what holds in every play of it).

Each check goes through what a maker or their AI uses: the gateway's tools, the recorder, the
window's own recording, look.json. Exit code 1 when any check fails.
A command that the rules never take in these short plays fails the engine's own games (OURS and the
probes). Of another game it is a note, with the rules' words: that game may go in phases ("only in the
evening"), or the command is misspelt. One that its rules stop on with an error fails any game.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import math
import os
import random
import re
import shutil
import subprocess
import sys
import time
import traceback
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve()
ROOT = HERE.parents[1]
PROBES = HERE.parent / "probes"
STAGE = ROOT / "runtime" / "any_game"
TICKS = 600
LONG = 2400         # ticks without a command: further back than a busy play is kept
SIDE_BY_SIDE = 4    # games at once
OURS = ("delve", "hop3d", "swarm", "tilerun")   # every command of theirs is possible in a short play


class NotThisGame(Exception):
    """The check does not apply to this game, and why."""


# ------------------------------------------------------------------ the probe games' repository
def stage() -> Path:
    """runtime/any_game/repo: the engine as it is now, with the probe games in it."""
    sys.path.insert(0, str(HERE.parent))
    import new_game
    repo = STAGE / "repo"
    shutil.rmtree(repo, ignore_errors=True)
    skip = shutil.ignore_patterns("__pycache__", "target")
    shutil.copytree(ROOT / "dive", repo / "dive", ignore=skip)
    for crate in ("dive_core", "dive_play"):
        shutil.copytree(ROOT / "native" / crate, repo / "native" / crate, ignore=skip)
    for f in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(ROOT / "native" / f, repo / "native")
    man = repo / "native" / "Cargo.toml"
    text = man.read_text(encoding="utf-8")
    a = text.index("members = [")
    man.write_text(text[:a] + 'members = ["dive_core", "dive_play"]' + text[text.index("]", a) + 1:], encoding="utf-8")
    (repo / "games").mkdir()
    shutil.copy2(ROOT / "games" / "__init__.py", repo / "games")
    new_game.create("fresh", repo)
    new_game.create("fresh_plain", repo, plain=True)
    for p in sorted(d for d in PROBES.iterdir() if d.is_dir()):
        ext = next((p / "levels").iterdir()).suffix
        new_game.create(p.name, repo, plain=ext == ".json")
        shutil.copy2(p / "lib.rs", repo / "native" / "games" / p.name / "src" / "lib.rs")
        pkg = repo / "games" / p.name
        shutil.rmtree(pkg / "levels")
        shutil.copytree(p / "levels", pkg / "levels")
        for f in ("look.json", "invariants.json"):
            shutil.copy2(p / f, pkg / f)
        if ext not in (".json", ".txt"):
            shim = pkg / "__init__.py"
            text = shim.read_text(encoding="utf-8")
            assert text.rstrip().endswith("])"), f"{shim}: made in another way now"
            shim.write_text(text.rstrip()[:-1] + f', level_ext="{ext}")\n', encoding="utf-8")
    return repo


@contextlib.contextmanager
def _alone():
    """One run at a time: the copy and the homes are one folder, which each run makes anew. (A lock of
    the system's: it goes with the process, however that ends.)"""
    from dive.export import OneAtATime
    STAGE.mkdir(parents=True, exist_ok=True)
    try:
        lock = OneAtATime(STAGE / "running.lock", wait=False).__enter__()
    except OSError:
        raise SystemExit("any_game is already running") from None
    try:
        yield
    finally:
        lock.__exit__()


def own_games() -> list[str]:
    return sorted(p.parent.name for p in (ROOT / "games").glob("*/__init__.py"))


def probe_games() -> list[str]:
    return ["fresh", "fresh_plain", *sorted(d.name for d in PROBES.iterdir() if d.is_dir())]


def told_wrong(stderr: str) -> list[str]:
    """What a window that a script started wrote of something wrong: a look.json it could not read, an error.

    Its line "tools: {...}" is neither, though the word is in it: there the developer window says what stood in
    the tab of its picture, for a script to read (a game with tools.open in look.json has such a tab open from
    the start). What that line tells is taken from it: a tab that could not be read, and in the tab of the picture
    a part that could not be read, be it shown or hidden by an "if" (what a folded group holds is not in the line)."""
    bad = []
    for line in stderr.splitlines():
        if line.startswith("tools: "):
            try:
                told = json.loads(line[len("tools: "):])
                tabs = [(name, why) for name, why in told["tabs"] if why]
                hidden = [(tab["tab"], why) for tab in told["drawn"] for why in tab["unseen"]]
                # (a part that could not be read stands in its place as the reason: it has no label, and its own name is "?".
                # A table has no label either, its name ends with its kind, and it says how many it holds: it alone has "rows")
                shown = [(tab["tab"], part["value"]) for tab in told["drawn"] for part in tab["parts"]
                         if part["label"] is None and "rows" not in part and re.search(r"/\?( \(\d+\))?$", part["id"])]
            except (ValueError, TypeError, KeyError):
                bad.append(line)    # (not as the window writes it: nobody knows what it tells)
                continue
            bad += [f"look.json: tools.tabs: the tab {name!r} could not be read: {why}" for name, why in tabs]
            bad += [f"look.json: tools.tabs: in the tab {name!r}: {why}" for name, why in shown]
            bad += [f"look.json: tools.tabs: a hidden part of the tab {name!r} could not be read: {why}" for name, why in hidden]
        # (a library of the system says "error: XDG_RUNTIME_DIR ..." on a Linux without a desktop session, and draws all the same)
        elif ("look.json:" in line or "error" in line.lower()) and "XDG_RUNTIME_DIR" not in line:
            bad.append(line)
    return bad


# ------------------------------------------------------------------ the checks, for one game
class Checks:
    def __init__(self, name: str, window: bool, export: bool):
        from dive import load_game
        self.name, self.window, self.with_export = name, window, export
        self.home = Path(os.environ["DIVE_HOME"])
        self.game = load_game(name)
        self.notes: list[str] = []
        self.ours = name in OURS or name in probe_games()

    # what a player could send, whatever the game: every value of a short list, a few of an open field
    def tries(self, c) -> list[dict]:
        out: list[dict] = [{}]
        for f, spec in c.fields.items():
            vals = list(spec.values) if hasattr(spec, "values") else spec.samples() if hasattr(spec, "samples") else \
                {bool: [True, False], int: [1, 0, 2, 50], float: [0.35, -1.0, 0.0], str: ["a", "가 나"]}[spec]
            out = [{**o, f: v} for o in out for v in vals][:200]
        return out

    def script(self, seed: int, ticks: int = TICKS):
        """Random play, asked for part by part like the hunt's (hunt.script_for): the hunt's commands, every
        player who is there having some of its own, and for those with open fields the values the game takes."""
        from dive import hunt
        cmds, _ = hunt.player_commands(self.game)
        known = hunt.script_for(cmds, seed, ticks, [c for c in cmds if not hunt.held(self.game, c)])
        rng, others = random.Random(seed), []
        for name, c in self.game.commands.items():
            if name in cmds or c.dev:
                continue
            for t in range(rng.randint(5, 40), ticks, 45):
                others.append([t, {"type": name, **rng.choice(self.tries(c))}])

        def part(n: int, start: int, end: int, whose: list[int]) -> list[list]:
            return sorted(known(n, start, end, whose) + [x for x in others if start <= x[0] < end], key=lambda x: x[0])
        return part

    def given(self, seed: int, ticks: int, at):
        """(tick, command) of such a play, for a world that goes on meanwhile: `at(tick)` takes it there
        and returns it."""
        from dive import hunt
        part = self.script(seed, ticks)
        for n, start in enumerate(range(0, ticks, hunt.PART)):
            for t, cmd in part(n, start, min(ticks, start + hunt.PART), hunt.commanded(at(start))):
                at(t)
                yield t, cmd

    def levels(self) -> dict[str, str]:
        from dive import hunt
        bad: list[str] = []
        got = hunt.level_files(self.game, self.home, bad=bad)
        assert got and not bad, "; ".join(bad) or "no level found"
        return got

    def tools(self):
        from dive.gateway import server as D
        return D

    def ok(self, r: dict, what: str) -> dict:
        assert r.get("ok"), f"{what}: {json.dumps(r, ensure_ascii=False)[:400]}"
        return r

    def never_taken(self, when: str, what: dict[str, str]) -> None:
        """{command: the rules' reason}: a mistake in the engine's own games, a note of any other. (Rules that stop
        with an error on it have not refused it: a crash, whosever game it is.) `when`: in which plays."""
        from dive.hunt import PANIC
        said = "; ".join(f"{n} ({why})" for n, why in what.items())
        assert not what or not (self.ours or PANIC in said), f"refused whatever the values and the moment: {said}"
        if what:
            self.notes.append(f"never taken {when}: {said}")

    # ---- one check each
    def declarations(self) -> str:
        assert not getattr(self.game, "decl_error", None), self.game.decl_error
        assert self.game.commands, "the game declares no command"
        self.game.command_help()
        return f"{len(self.game.commands)} commands, {len(self.game.prefabs)} kinds"

    def levels_open(self) -> str:
        D, n = self.tools(), 0
        for name in self.levels():
            w = self.ok(D.create_world(name), f"level {name}")["world_id"]
            self.ok(D.step_simulation(w, 60), f"level {name}, a second")
            n += 1
        return f"{n} levels"

    def commands_reach(self) -> str:
        """Each command the tools tell the AI about is taken as told, with no word of whose it is
        (some only once others were given: an order needs a unit)."""
        from dive.hunt import PANIC
        D = self.tools()
        w = D.create_world(next(iter(self.levels())))["world_id"]
        left, why = dict(self.game.commands), {}
        for n in range(20):     # (ten seconds: a count-down at the start, the others' turn)
            if n > 2 and not left:
                break
            for name, c in list(left.items()):
                for params in self.tries(c):
                    r = D.dispatch_action(w, name, params)
                    if r.get("ok"):
                        del left[name]
                        break
                    if PANIC not in why.get(name, ""):      # (a crash is told, whatever was said to the next value)
                        why[name] = r.get("hint") or json.dumps(r, ensure_ascii=False)
            self.ok(D.step_simulation(w, 30), "after the commands")
        self.never_taken("when each was tried for ten seconds", {n: why[n] for n in left})
        players, theirs = D._session(w).world.controllable(), [c for c in self.game.commands.values() if not c.dev]
        mute = {f"player {i}": i for i in players}      # and each player can be named (in a game of turns one after the other)
        for _ in range(20):
            for who, i in list(mute.items()):
                for r in (D.dispatch_action(w, c.type, p, entity_id=i) for c in theirs for p in self.tries(c)):
                    if r.get("ok"):
                        del mute[who]
                        break
                    why[who] = r.get("hint") or json.dumps(r, ensure_ascii=False)
            if not mute:
                break
            self.ok(D.step_simulation(w, 30), "after the players")
        self.never_taken("from a player", {who: why.get(who, "no command") for who in mute})
        return f"{len(self.game.commands) - len(left)} of {len(self.game.commands)} commands, {len(players)} players"

    def look_around(self) -> str:
        D = self.tools()
        w = D.create_world(next(iter(self.levels())))["world_id"]
        ents = self.ok(D.query_entities(w), "query_entities")
        for e in ents["entities"][:5]:
            self.ok(D.inspect_entity(w, e["id"]), "inspect_entity")
        # around the player, or (with none at this moment) around whatever there is
        players = D._session(w).world.controllable()
        o = D.observe_surroundings(w) if players else D.observe_surroundings(w, ents["entities"][0]["id"]) if ents["entities"] else {}
        assert o.get("ok") or not o or o["error"] == "NO_OBSERVER", f"observe_surroundings: {o}"
        gone = D.observe_surroundings(w, 987654)
        assert gone["error"] in ("NO_OBSERVER", "ENTITY_NOT_FOUND"), f"an entity that is not there: {gone}"
        # and the state that is no entity's, all of it
        own = set(self.game.globals)
        st = self.ok(D.inspect_world(w), "inspect_world")["state"]
        assert own <= set(st) and self.ok(D.inspect_world(w, sorted(own)), "inspect_world")["state"].keys() == own, (own, st)
        self.ok(D.get_event_log(w), "get_event_log")
        s = self.ok(D.save_snapshot(w), "save_snapshot")
        self.ok(D.load_snapshot(s["snapshot_id"]), "load_snapshot")
        return f"{ents['total']} entities" + ("" if o.get("ok") else ", no map view")

    def same_again(self) -> str:
        """Random play on every level: no crash, the game's own rules hold (here also under the commands with
        open fields, which a hunt leaves out), the same again when replayed, and when saved and loaded."""
        from dive import hunt
        plays, played, rules = 0, 0, hunt.load_invariants(self.game, self.home)[0]
        for name, text in list(self.levels().items())[:6]:
            for seed in (0, 1, 2):
                r = hunt.episode(self.game, name, text, seed, self.script(seed + 10 * plays), TICKS, rules, deep=True)
                assert not r["flags"], f"{name}, seed {seed}: {[(f['rule'], f['tick'], f['detail']) for f in r['flags']]}"
                assert not r["errors"], f"{name}, seed {seed}: {r['errors']}"
                plays, played = plays + 1, played + len(r["played"])
        assert played, "random play gave no command"
        return f"{plays} plays, {played} commands"

    def report_round(self) -> str:
        """F12 by the tools: file, replay, judge, keep as a regression test."""
        D = self.tools()
        w = D.create_world(next(iter(self.levels())), seed=3)["world_id"]

        def at(t: int):
            now = D._session(w).tick
            if t > now:
                self.ok(D.step_simulation(w, t - now), "step")
            return D._session(w).world
        sent = 0
        for _, cmd in self.given(8, 400, at):   # (at its end squad has a unit, and drift a boat that is not its first: `judged`)
            sent += bool(D.dispatch_action(w, cmd["type"], {k: v for k, v in cmd.items() if k != "type"}).get("ok"))
        self.ok(D.step_simulation(w, 100), "step")
        assert sent, "no command was taken"
        rid = self.ok(D.dump_bug_report(w, "any game"), "dump_bug_report")["report_id"]
        s = D._session(w)       # (where very much happens it keeps the last events only: all from this tick on)
        self.happened, self.happened_from = [dict(e) for e in s.event_log if e["tick"] >= s.events_from], s.events_from
        r = self.ok(D.replay_bug_report(rid, from_tick=0, every=20), "replay_bug_report")
        assert r["reproduced"] and r["hashes_checked"], f"not reproduced: {json.dumps(r)[:300]}"
        assert any(v is not None and v != {} for row in r["trace"] for k, v in row.items() if k != "t"), f"a trace of nothing: {r['trace'][:3]}"
        self.ok(D.get_bug_report(rid), "get_bug_report")
        rule = {"kind": "always", "range": {"from": "keyframe", "to": "end"}, "pred": {"cmp": [{"path": "world.tick"}, ">=", 0]}}
        assert self.ok(D.evaluate_assertion(rid, rule), "evaluate_assertion")["pass"], "a true rule does not hold"
        assert not self.ok(D.evaluate_assertion(rid, {**rule, "kind": "never"}), "evaluate_assertion")["pass"], "a false rule holds"
        self.ok(D.promote_to_regression(rid, rule, "any_game"), "promote_to_regression")
        s = self.ok(D.run_regression_suite(), "run_regression_suite")
        assert s["passed"] == ["any_game"], s
        self.rid, self.rule = rid, rule
        return f"{sent} commands, {r['hashes_checked']} hashes"

    def same_events(self) -> str:
        """What happened in the play is what its report tells when it is replayed, each in its tick. (The
        hashes are of the states: an event that is lost, or told a tick later, is in none of them.)"""
        from dive import recorder
        rid = getattr(self, "rid", None)
        assert rid, "no report to work on (report_round)"
        rep = self.tools()._load_report(rid)
        assert rep["keyframe_tick"] == 0, "the play is no longer in one report from its start on"
        res, want, told, early = recorder.replay(rep, game=self.game, without=recorder.crowd(self.game)), {}, {}, 0
        for e in self.happened:     # (those of the making of the level are told with the first tick)
            want.setdefault(e["tick"], []).append(e)
        for f in res.frames:
            if f["tick"] < self.happened_from:
                early += len(f["events"])
            elif f["events"]:
                told[f["tick"]] = [dict(e) for e in f["events"]]
        if early:
            self.notes.append(f"the {early} events before tick {self.happened_from} are compared with nothing: a play keeps only its last ones")
        for t in sorted(want.keys() | told.keys()):
            assert want.get(t) == told.get(t), f"tick {t}: the play had {want.get(t)}, its replay tells {told.get(t)}"
        kinds = {e["type"] for e in self.happened}
        if not kinds:
            self.notes.append("nothing happened in the play that was reported: no event to compare")
        return f"{sum(map(len, want.values()))} events of {len(kinds)} types"

    def report_tools(self) -> str:
        """What else is done with a report: each tool has an answer for this game, also when the
        rules have changed since and no longer take one of its commands."""
        from dive import recorder, tidy
        D = self.tools()
        rid = getattr(self, "rid", None)
        assert rid, "no report to work on (report_round)"
        v = self.ok(D.check_assertion_robustness(rid, self.rule), "check_assertion_robustness")
        assert all(r["pass"] for r in v["runs"]), v
        s = self.ok(D.summarize_recording(rid), "summarize_recording")
        assert s["follows_recording"] and s["level"].strip() and "COMMANDS" in s["recording"], s
        rep = D._load_report(rid)
        tidy.question(self.game, self.home, rep)        # (what a small model would be asked; nobody is asked)
        t = rep["input_history"][0]["tick"]
        old = {**rep, "build_id": "older", "input_history": [{"tick": t, "src": "human", "cmd": {"type": "no_longer"}}, *rep["input_history"]]}
        res = recorder.replay(old, game=self.game, without=recorder.crowd(self.game))
        assert [x["cmd"]["type"] for x in res.refused] == ["no_longer"] and res.divergence_tick is None and res.end_tick == rep["trigger_tick"], \
            f"a report from before a change: {res.refused}, tick {res.divergence_tick}, {res.end_tick}"
        w = D.create_world(next(iter(self.levels())), seed=3)["world_id"]
        self.ok(D.step_simulation(w, 200), "step")
        other = self.ok(D.dump_bug_report(w, "any game"), "dump_bug_report")["report_id"]
        got = self.ok(D.get_bug_report(rid), "get_bug_report")
        assert [x["id"] for x in got.get("similar", [])] == [other], "a report in the same words is not shown as alike"
        self.ok(D.set_report_status(rid, "reproduced", "seen"), "set_report_status")
        assert {r["id"]: r["status"] for r in D.list_bug_reports()["reports"]} == {rid: "reproduced", other: "open"}
        self.ok(D.core_status(), "core_status")
        return "ok"

    def judged(self) -> str:
        """The language of assertions reads this game's state: who the player is now, what is in a
        list, whether a body is in a wall. (Said wrongly it would be silent: a comparison with
        nothing is false.)"""
        from dive import recorder
        D = self.tools()
        rid = getattr(self, "rid", None)
        assert rid, "no report to work on (report_round)"
        res = recorder.replay(D._load_report(rid), game=self.game, without=recorder.crowd(self.game))
        last = res.frames[-1]

        def holds(pred: dict, what: str) -> None:
            r = self.ok(D.evaluate_assertion(rid, {"kind": "always", "range": {"from": "end", "to": "end"}, "pred": pred}), what)
            assert r["pass"] and not r.get("no_value"), f"{what}: {json.dumps(r, ensure_ascii=False)[:300]}"
        said = []
        if any(e["kind"] in self.game.kinds_with("controllable") and e["alive"] for e in last["ents"].values()):
            holds({"cmp": [{"path": "player.alive"}, "==", True]}, "the player who is there")
            said.append("a player")
        for k, v in last["world"].items():
            if isinstance(v, list):
                holds({"cmp": [{"fn": "len", "arg": {"path": f"world.{k}"}}, "==", len(v)]}, f"the length of {k}")
                if v and isinstance(v[0], (bool, int, float, str)):
                    holds({"cmp": [{"path": f"world.{k}.0"}, "==", v[0]]}, f"the first of {k}")
                    holds({"contains": [{"path": f"world.{k}"}, v[-1]]}, f"what is in {k}")
                said.append(k)
        if "overlaps_solid" in self.game.predicates and self.game.config.get("tiles"):
            r = D.evaluate_assertion(rid, {"kind": "never", "pred": {"overlaps_solid": "player"}})
            # (one who stands on a cell has no x and no y: said, not taken for a pass)
            assert r.get("ok") or (r["error"] == "BAD_ASSERTION" and "'x'" in r["hint"]), r
            said.append(self._walls(res.frames, res.world.scene) if r.get("ok") else "cells")
        return ", ".join(said) or "numbers only"

    def _walls(self, frames: list[dict], scene) -> str:
        """The last player of these frames is put into a wall, and must be said to be in one, and into the
        open. (In a play nobody is in a wall: an answer that is always no would pass.)"""
        from dive import assertions
        ctl, tile, tiles = self.game.kinds_with("controllable"), self.game.config["tile"], self.game.config["tiles"]
        frame, me = next(((f, e) for f in reversed(frames) for _, e in sorted(f["ents"].items())
                          if e["kind"] in ctl and e["alive"]), (None, None))
        if me is None:
            return "nobody there to be in a wall"
        assert "x" in me, f"a {me['kind']} has no x and no y, and yet it is said whether it is in a wall"
        w, h = me.get("w", 0), me.get("h", 0)

        def solid(x: int, y: int) -> bool:
            return tiles.get(scene.tile(x, y)) == "solid"

        def in_wall(x: int, y: int) -> bool:    # (its middle on the middle of that tile)
            n = type(me["x"])
            put = {**me, "x": n((x + 0.5) * tile - w / 2), "y": n((y + 0.5) * tile - h / 2)}
            there = {**frame, "ents": {**frame["ents"], me["id"]: put}}
            return assertions.evaluate({"kind": "always", "pred": {"overlaps_solid": "player"}}, [there], scene, frame["tick"], self.game)["pass"]
        far = max(0, math.ceil(max(w, h, 2 * me.get("r", 0)) / tile / 2 - 0.5))     # (tiles it reaches beyond that one)
        near, places = range(-far, far + 1), [(x, y) for y in range(scene.height) for x in range(scene.width)]
        wall = next((p for p in places if solid(*p)), None)
        free = next((p for p in places if not any(solid(p[0] + dx, p[1] + dy) for dy in near for dx in near)), None)
        assert not wall or in_wall(*wall), f"a {me['kind']} on the tile {wall}, a wall, is said to be in none"
        assert not free or not in_wall(*free), f"a {me['kind']} on the tile {free}, in the open, is said to be in a wall"
        return "walls" if wall and free else "no place to ask of walls"

    def long_after(self) -> str:
        """A report filed long after the last command (a turn thought over, a clock running down)
        still holds that command and what it did."""
        D = self.tools()
        w, given = D.create_world(next(iter(self.levels())), seed=4)["world_id"], None
        self.ok(D.step_simulation(w, 5), "step")
        for _ in range(20):     # (not in the first moment of every game: "three, two, one")
            for c in (c for c in self.game.commands.values() if not c.dev):
                given = given or next((c.type for p in self.tries(c) if D.dispatch_action(w, c.type, p).get("ok")), None)
            if given:
                break
            self.ok(D.step_simulation(w, 30), "step")
        assert given, "no command was taken"
        at = D._session(w).tick
        self.ok(D.step_simulation(w, LONG), "a long time")
        rid = self.ok(D.dump_bug_report(w, "nothing has come of it"), "dump_bug_report")["report_id"]
        assert given in [i["cmd"]["type"] for i in D._load_report(rid)["input_history"]], f"the report has lost {given}"
        r = self.ok(D.replay_bug_report(rid), "replay_bug_report")
        assert r["reproduced"] and r["window"][0] <= at, f"what the command did is not shown: {r['reproduced']}, {r['window']}"
        return f"{given}, then {LONG} ticks"

    def hunts(self) -> str:
        """The automatic hunt can play it, tries every command it gives, and checks the game's own rules."""
        from dive import hunt
        r = hunt.hunt(self.game, self.home, episodes=8, ticks=300, workers=2, say=lambda s: None, keep=False, judge=False)
        assert not r["by_rule"], r["by_rule"]
        assert not r["unusable_invariants"] and not r["invariant_errors"], (r["unusable_invariants"], r["invariant_errors"])
        assert not r["blind_rules"], f"rules that read nothing: {r['blind_rules']}"
        self.never_taken("in the hunt's short plays", {x["command"]: x["why"] for x in r["never_taken"]})
        if r["left_out_commands"]:
            self.notes.append("the hunt leaves out: " + "; ".join(r["left_out_commands"]))
        return f"{r['episodes']} plays, {r['invariants']} rules"

    def look_file(self) -> str:
        """look.json names commands, kinds and tiles the game has."""
        from dive import play
        p = play.look_file(self.game)
        if not p.is_file():
            raise NotThisGame("no look.json")
        look = json.loads(p.read_text(encoding="utf-8-sig"))
        g = self.game
        for item in look.get("input", {}).get("axes", []) + look.get("input", {}).get("buttons", []):
            c = g.commands.get(item["command"])
            assert c and item.get("field") in (None, *c.fields) and set(item.get("with", {})) <= {*c.fields, "entity"}, item
        assert set(look.get("kinds", {})) <= set(g.prefabs), set(look["kinds"]) - set(g.prefabs)
        assert set(look.get("tiles", {})) <= set(g.config.get("tiles", {})), "tiles"
        return "ok"

    def _inputs(self) -> tuple[Path, Path]:
        name = next(iter(self.levels()))
        level = next(p for d in (self.home / "levels", Path(os.environ["ANY_ROOT"]) / "games" / self.name / "levels")
                     for p in [d / (name + self.game.config.get("level_ext", ".txt"))] if p.is_file())
        from dive import remote
        scene = self.game.parse_scene(level.read_text(encoding="utf-8-sig"), name)
        w, good = remote.new_world(self.game, scene, 0), []

        def at(t: int):
            if t > w.tick:
                w.run(t - w.tick)
            return w
        for t, cmd in self.given(7, TICKS, at):     # (a command refused at that moment ends a scripted window)
            try:
                w.validate_command(cmd)
                good.append({"tick": t, "cmd": cmd})
                w.run(1, {t: [cmd]}) if t == w.tick else None
            except Exception:  # noqa: BLE001
                continue
        seen, out = set(), []
        for g in good:      # one command a tick, as they were tried
            if g["tick"] not in seen:
                seen.add(g["tick"])
                out.append(g)
        f = self.home / "inputs.json"
        f.write_text(json.dumps(out), encoding="utf-8")
        assert out, "no command to play the window with"
        return level, f

    def window_records(self) -> str:
        """What the window records of a play, the gateway replays with every hash equal."""
        from dive import play, recorder
        level, ins = self._inputs()
        out, look = self.home / "window.json", play.look_file(self.game)
        r = subprocess.run([str(play.window_binary()), "--serve", str(play.serve_binary(self.game)), "--headless", str(level),
                            "--inputs", str(ins), "--ticks", str(TICKS), "--report", str(out), "--build-id", recorder.build_id(self.game),
                            *(["--look", str(look)] if look.is_file() else [])],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
        assert r.returncode == 0, r.stderr[-600:]
        rep = json.loads(out.read_text(encoding="utf-8"))
        res = recorder.replay(rep, game=self.game, record_frames=False)
        assert res.divergence_tick is None and res.hashes_checked, f"differs at tick {res.divergence_tick}"
        return f"{len(rep['input_history'])} commands, {res.hashes_checked} hashes"

    def rules_swap(self) -> str:
        """New rules go into the open window in the middle of a play, and the play goes on from there."""
        from dive import play, recorder
        level, ins = self._inputs()
        exe, at = str(play.serve_binary(self.game)), 250

        def recorded(*more: str) -> dict:
            out = self.home / "swap.json"
            r = subprocess.run([str(play.window_binary()), "--serve", exe, "--headless", str(level), "--inputs", str(ins), "--ticks", str(TICKS),
                                "--report", str(out), "--build-id", recorder.build_id(self.game), *more],
                               capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
            assert r.returncode == 0, r.stderr[-600:]
            return json.loads(out.read_text(encoding="utf-8"))
        want = [h for h in recorded()["state_hashes"] if h[0] > at]
        for how in ([], ["--swap-replay"]):
            rep = recorded("--swap-at", str(at), "--swap-exe", exe, *how)
            assert rep["state_hashes"] == want and want, f"{how or 'state handed over'}: the play went another way after the swap"
            assert recorder.replay(rep, game=self.game, record_frames=False).divergence_tick is None, "its report does not replay"
        return f"{len(want)} hashes after it, both ways"

    def window_draws(self) -> str:
        """The game's window and the developer window open, draw and close by themselves."""
        if not self.window:
            raise NotThisGame("only with --window")
        from dive import play
        if not play.look_file(self.game).is_file():
            raise NotThisGame("no look.json")
        level, ins = self._inputs()
        png = self.home / "shot.png"
        r = subprocess.run(play.command(self.game, level, self.home) + ["--mute", "--inputs", str(ins), "--ticks", "120", "--screenshot", str(png)],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180)
        assert r.returncode == 0, r.stderr[-600:]
        assert png.stat().st_size > 1500 and (self.home / "shot_tools.png").is_file(), "nothing was drawn"
        bad = told_wrong(r.stderr)
        assert not bad, bad
        return f"{png}"

    def exports(self) -> str:
        if not self.with_export:
            raise NotThisGame("only with --export")
        root = Path(os.environ["ANY_ROOT"])
        if not (root / "native" / "games" / self.name / "src" / "play.rs").is_file():
            raise NotThisGame("no window of its own (src/play.rs)")
        level, ins = self._inputs()
        r = subprocess.run([sys.executable, "-X", "utf8", "-m", "dive.export", self.name, "--level", level.stem, "--out", str(self.home / "dist"),
                            "--play", str(ins)], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=1800)
        assert r.returncode == 0, (r.stderr or r.stdout)[-800:]
        return (r.stdout.strip().splitlines() or ["ok"])[0][:120]


CHECKS = ("declarations", "levels_open", "commands_reach", "look_around", "same_again", "report_round", "same_events",
          "report_tools", "judged", "long_after", "hunts", "look_file", "window_records", "rules_swap", "window_draws", "exports")


def one(name: str, window: bool, export: bool) -> None:
    """In a process of its own: every check of one game, one JSON line each."""
    c = Checks(name, window, export)
    for check in CHECKS:
        t0 = time.time()
        try:
            state, said = "ok", getattr(c, check)()
        except NotThisGame as e:
            state, said = "skip", str(e)
        except Exception as e:  # noqa: BLE001 - what went wrong is the result
            at = next((f"{Path(f.filename).name}:{f.lineno}" for f in reversed(traceback.extract_tb(e.__traceback__))), "")
            state, said = "FAIL", f"{type(e).__name__} ({at}): {e}"
        print(json.dumps({"check": check, "state": state, "said": said, "secs": round(time.time() - t0, 1)}, ensure_ascii=False), flush=True)
    print(json.dumps({"notes": c.notes}, ensure_ascii=False), flush=True)


def _game(name: str, root: Path, window: bool, export: bool) -> tuple[list[dict], list[str]]:
    home = STAGE / "home" / name
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir(parents=True)
    if not (root / "games" / name / "levels").is_dir() and (ROOT / "levels").is_dir():  # Tilerun's are the home's
        shutil.copytree(ROOT / "levels", home / "levels")
    env = {k: v for k, v in os.environ.items() if k not in ("TILERUN_HOME", "DIVE_BACKEND", "DIVE_INSTRUCTIONS", "DIVE_FEEDBACK")}
    env.update(DIVE_GAME=name, DIVE_HOME=str(home), PYTHONPATH=str(root), ANY_ROOT=str(root), PYTHONUTF8="1")
    env.setdefault("DIVE_CARGO_TARGET", str(ROOT / "runtime" / "test_cargo"))
    env.setdefault("DIVE_EXPORT_PROFILE", "agent")      # (the window's profile: most of it is built already)
    r = subprocess.run([sys.executable, str(HERE), "--one", name] + ["--window"] * window + ["--export"] * export,
                       capture_output=True, text=True, encoding="utf-8", errors="replace", env=env, cwd=home, timeout=5400)
    got = [json.loads(l) for l in r.stdout.splitlines() if l.startswith("{")]
    rows = [x for x in got if "check" in x]
    if r.returncode or len(rows) < len(CHECKS):
        rows.append({"check": "run", "state": "FAIL", "said": r.stderr.strip()[-900:] or f"exit {r.returncode}", "secs": 0})
    return rows, [n for x in got if "notes" in x for n in x["notes"]]


@_alone()
def run(names: list[str], window: bool = False, export: bool = False, say=print) -> dict[str, list[dict]]:
    """{game: [{"check", "state", "said"}]}. The games go side by side; windows open one after another."""
    probes, out = [n for n in names if n in probe_games()], {}
    repo = stage() if probes else None
    with ThreadPoolExecutor(1 if window else SIDE_BY_SIDE) as pool:
        going = {n: pool.submit(_game, n, repo if n in probes else ROOT, window, export) for n in names}
        for name in names:
            out[name], notes = going[name].result()
            say(f"{name}: " + ("ok" if all(x["state"] != "FAIL" for x in out[name]) else "FAIL"))
            for x in out[name]:
                say(f"  {x['state']:<4} {x['check']:<15} {x['said']}  [{x['secs']}s]")
            for n in dict.fromkeys(notes):     # (two checks may say the same)
                say(f"  note {n}")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("games", nargs="*", help="default: all")
    ap.add_argument("--window", action="store_true", help="open each game's windows for two seconds")
    ap.add_argument("--export", action="store_true", help="export each game too (minutes each)")
    ap.add_argument("--one", help=argparse.SUPPRESS)
    a = ap.parse_args()
    if a.one:
        one(a.one, a.window, a.export)
        return 0
    known = own_games() + probe_games()
    bad = [g for g in a.games if g not in known]
    if bad:
        ap.error(f"no game {', '.join(bad)}; games: {', '.join(known)}")
    told: list[str] = []
    res = run(a.games or known, a.window, a.export, say=lambda s: (told.append(s), print(s, flush=True)))
    failed = [f"{g}/{x['check']}" for g, rows in res.items() for x in rows if x["state"] == "FAIL"]
    print(f"\n{len(res)} games, " + (f"{len(failed)} checks failed: {', '.join(failed)}" if failed else "every check passed")
          + ("; commands that no play could give: see the notes" if any("note never taken" in s for s in told) else ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
