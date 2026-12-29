"""What a report must hold whatever the game: the command its rules failed on, what the making of the
level told, the last few moves of a slow game however heavy its state, and no more than the tools can
look at. And what the build id counts."""

import json
import os
import subprocess
import sys
from types import SimpleNamespace

import pytest

from dive import Game, assertions as A, recorder as R, remote as RM, world as W
from test_every_kind import gate, sit, table  # noqa: F401 - gate is a fixture

ALL = {"from": "keyframe", "to": "end"}


def drawing(tmp_path) -> Game:
    """A deck of four and a command that draws, whether there is a card or not."""
    g = table(tmp_path)

    @g.command("draw")
    def draw(w, c):
        w.g["hand"].pop()
    return g


DRAW = {"type": "draw", "entity": 1}


def test_a_report_holds_the_command_the_rules_failed_on(tmp_path):
    g = drawing(tmp_path)
    s = sit(g)
    for _ in range(4):
        s.dispatch(DRAW)
        s.step(20)
    s.dispatch(DRAW)
    with pytest.raises(IndexError):
        s.step(30)
    rep = json.loads(json.dumps(s.make_report("it broke", "r1")))
    assert rep["trigger_tick"] == 80 and [i["tick"] for i in rep["input_history"]] == [0, 20, 40, 60, 80]
    assert rep["failed"].startswith("right after this moment, within 1 tick(s), the rules failed: pop from empty list")
    # (the world is half a tick further: what is compared is what was whole)
    assert [t for t, _ in rep["state_hashes"]] == [60]
    res = R.replay(rep, game=g)
    assert res.divergence_tick is None and res.hashes_checked == 1 and res.world.g["hand"] == []
    with pytest.raises(IndexError):
        R.replay(rep, game=g, extra_ticks=1)


def test_a_rust_games_report_holds_it_too(monkeypatch):
    from test_remote import GAMES
    g, level = GAMES["tilerun"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    s = R.Session(g, g.parse_scene(level, "lvl"), 0)
    move = {"type": "move", "dir": 1}
    s.dispatch(move)
    s.step(70)
    s.dispatch({"type": "move", "dir": -1})
    asked = s.world._req

    def broken(req):
        if req["op"] == "run":
            raise RM.Crashed("runtime error (panic): index out of bounds")
        return asked(req)

    monkeypatch.setattr(s.world, "_req", broken)
    for _ in range(3):      # (tried again and again: told once)
        with pytest.raises(RM.Crashed):
            s.step(25)
    monkeypatch.setattr(s.world, "_req", asked)
    rep = json.loads(json.dumps(s.make_report("it broke", "r1")))
    assert [(i["tick"], i["cmd"]["dir"]) for i in rep["input_history"]] == [(0, 1), (70, -1)]
    assert "within 25 tick(s), the rules failed: runtime error (panic)" in rep["failed"] and "extra_ticks 25" in rep["failed"]
    assert [t for t, _ in rep["state_hashes"]] == [60, 70]
    res = R.replay(rep, game=g, extra_ticks=25)
    assert res.divergence_tick is None and res.hashes_checked == 2 and res.end_tick == 95
    # other errors leave the world as it is: the play goes on, and the report says nothing
    s = R.Session(g, g.parse_scene(level, "lvl"), 0)
    s.pending.append(("ai", {"type": "fly"}))
    with pytest.raises(RM.RemoteError) as e:
        s.step(3)
    assert not isinstance(e.value, RM.Crashed)
    s.step(3)
    assert s.tick == 3 and "failed" not in s.make_report("", "r2")


def test_a_failure_names_its_tick(monkeypatch):
    """In the report and in its replay, and where to look at the state before it."""
    from test_remote import GAMES
    g, level = GAMES["tilerun"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    s = R.Session(g, g.parse_scene(level, "lvl"), 0)
    s.step(70)
    s.dispatch({"type": "move", "dir": 1})
    run, why, at = RM.RemoteWorld.run, "boom", 82

    def fails(w, ticks, *a, **k):
        if w.tick + ticks > at:
            raise RM.Crashed(why, at)
        return run(w, ticks, *a, **k)

    monkeypatch.setattr(RM.RemoteWorld, "run", fails)
    for why in ("boom", "there is no world"):       # (and what is tried after it says nothing new)
        with pytest.raises(RM.Crashed):
            s.step(600)
        assert s.failed == "right after this moment, within 13 tick(s), the rules failed: boom (in tick 82: replay with extra_ticks 13 to see it)"
    rep, why = json.loads(json.dumps(s.make_report("it broke", "r1"))), "boom"
    assert R.replay(rep, game=g, extra_ticks=12).end_tick == 82
    with pytest.raises(RM.Crashed, match=r"^boom \(in tick 82: extra_ticks 12 shows the state before it\)$"):
        R.replay(rep, game=g, extra_ticks=600)
    at = 40     # (rules that fail before the reported moment)
    with pytest.raises(RM.Crashed, match=r"^boom \(in tick 40\)$"):
        R.replay(rep, game=g)


def test_an_answer_says_whether_the_world_is_gone():
    """The rules process says so when an error in a tick left the state half done, and which tick it was."""
    says = ('import json, sys\nfor line in sys.stdin:\n    r = json.loads(line)\n    op = r["op"]\n    if r.get("cmd") == {"type": "end"}: break\n'
            '    print(json.dumps({"ok": False, "error": "boom", **({"world_dropped": True, "tick": 7} if op == "run" else {})}), flush=True)')
    p = RM.GameProcess(SimpleNamespace(name="brittle", config={}))
    p.proc = subprocess.Popen([sys.executable, "-c", says], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", bufsize=1)
    with pytest.raises(RM.Crashed, match="boom") as e:
        p.request({"op": "run"})
    assert e.value.tick == 7
    with pytest.raises(RM.RemoteError, match="boom") as e:
        p.request({"op": "draw"})
    assert not isinstance(e.value, RM.Crashed)
    # the check of a command is a refusal, but not when the rules ended in it (a process that is gone tells no tick)
    w = RM.RemoteWorld.__new__(RM.RemoteWorld)
    w.proc, w.generation, w.wid = p, p.generation, "w"
    with pytest.raises(W.CommandError, match="boom"):
        w.validate_command({"type": "no"})
    with pytest.raises(RM.Crashed, match="exited") as e:
        w.validate_command({"type": "end"})
    assert e.value.tick is None
    p.close()


def test_a_command_whose_check_ended_the_rules_is_in_the_report(gate, monkeypatch):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 20)
    assert gate.dispatch_action(w, "play", {"card": "x"})["error"] == "BAD_COMMAND"
    gate.dispatch_action(w, "play", {"card": 3})

    def answers(e: Exception):
        def check(cmd):
            raise e
        monkeypatch.setattr(gate._session(w).world, "validate_command", check)

    answers(RM.Crashed("game process exited"))
    out = gate.dispatch_action(w, "play", {"card": 5})
    why = 'right after this moment, while they checked the command "play", the rules failed: game process exited (replay with extra_ticks 1 to see it)'
    assert out["error"] == "RULES_FAILED" and out["hint"].startswith(why) and "dump_bug_report('w" in out["hint"]
    answers(W.CommandError("no such world"))    # (as every later one is refused: the word is still what happened)
    assert gate.dispatch_action(w, "play", {"card": 8}) == out
    rid = gate.dump_bug_report(w, "it broke")["report_id"]
    rep = gate._load_report(rid)
    assert (rep["trigger_tick"], [i["cmd"]["card"] for i in rep["input_history"]], rep["failed"]) == (20, [3, 5], why)
    # who reads the recording in short reads it too
    assert gate.summarize_recording(rid)["recording"].endswith(f"\n{why}")
    assert "rules failed" not in gate.summarize_recording(gate.dump_bug_report(gate.create_world("table")["world_id"], "")["report_id"])["recording"]


def test_what_the_making_of_the_level_told_is_in_its_report(tmp_path):
    """`setup` deals the cards: the first tick of a play tells it, and so does the first of a replay."""
    g = table(tmp_path)
    s = sit(g)
    s.step(90)
    assert [(e["type"], e["tick"]) for e in s.event_log] == [("dealt", 0)]
    rep = json.loads(json.dumps(s.make_report("", "r1")))
    res = R.replay(rep, game=g)
    assert [e["type"] for f in res.frames for e in f["events"]] == ["dealt"] and res.divergence_tick is None
    dealt = {"event": "dealt"}
    for kind, holds in (("eventually", True), ("never", False)):
        assert A.evaluate({"kind": kind, "range": ALL, "pred": dealt}, res.frames, None, 90, g)["pass"] is holds
    # not in a report that begins later, nor in one that was made of a later state
    s.keyframes.popleft()
    s.keyframes.append(s.world.snapshot())
    assert "setup_events" not in s.make_report("", "r2")
    later = R.Session(g, s.scene, world=RM.restore_world(g, s.scene, s.world.snapshot(), rep["setup_events"]))
    assert later.setup_events == [] and later.world.events == []
    # (reports of before it was kept)
    old = {k: v for k, v in rep.items() if k != "setup_events"}
    assert [e for f in R.replay(old, game=g).frames for e in f["events"]] == []


def test_a_rust_games_level_tells_it_too(monkeypatch):
    """(No game here emits while its level is made: the answers are given one.)"""
    from test_remote import GAMES
    g, level = GAMES["tilerun"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    sc = g.parse_scene(level, "lvl")
    p = RM.process(g)
    told = {"tick": 0, "type": "launched", "entity": 1}
    answer = p.request
    monkeypatch.setattr(p, "request", lambda req: {**answer(req), **({"events": [told]} if req["op"] == "create" else {})})
    s = R.Session(g, sc, 0)
    monkeypatch.undo()
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    assert s.setup_events == [told]
    rep = json.loads(json.dumps(s.make_report("the first moment", "r1")))
    first = R.replay(rep, game=g, extra_ticks=3).frames[0]["events"]    # (and that the player landed in the first tick)
    assert first[0] == told and [e["type"] for e in first].count("launched") == 1


def test_the_tools_go_on_after_the_rules_failed(tmp_path, monkeypatch):
    from dive.gateway import server as D
    g = drawing(tmp_path)
    monkeypatch.setattr(D, "REPORTS", tmp_path / "bug_reports")
    s = sit(g)
    for k, v in {"game": g, "build": R.build_id(g), "worlds": {"w1": s}, "n": 1, "snapshots": {}}.items():
        monkeypatch.setitem(D._state, k, v)
    # the level's own telling goes along with a state kept before the first tick
    kept = D.save_snapshot("w1")["snapshot_id"]
    first = D.load_snapshot(kept)["world_id"]
    for w in ("w1", first):
        assert D.step_simulation(w, 1)["event_counts"] == {"dealt": 1}
    after = D.load_snapshot(D.save_snapshot("w1")["snapshot_id"])["world_id"]
    assert D.step_simulation(after, 1)["event_counts"] == {}
    for _ in range(4):
        D.dispatch_action("w1", "draw")
        D.step_simulation("w1", 20)
    D.dispatch_action("w1", "draw")
    says = D.step_simulation("w1", 10)
    assert says["error"] == "RULES_FAILED" and "pop from empty list" in says["hint"] and "dump_bug_report('w1'" in says["hint"]
    rid = D.dump_bug_report("w1", "it broke")["report_id"]
    r = D.get_bug_report(rid)
    assert [i["tick"] for i in r["inputs"]] == [1, 21, 41, 61, 81] and "extra_ticks 1" in r["failed"]
    assert D.replay_bug_report(rid)["reproduced"] and "failed" not in D.get_bug_report(D.dump_bug_report(first, "")["report_id"])
    # what goes wrong and is not the rules' is not said to be
    monkeypatch.setattr(D, "_until_fn", lambda until: 1 / 0)
    with pytest.raises(ZeroDivisionError):
        D.step_simulation(first, 5)


def test_a_world_from_a_snapshot_knows_what_the_maker_did(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    before = gate.save_snapshot(w)["snapshot_id"]
    gate._session(w).maker_from = 10    # (as a command of the maker's own sets it: a game in Python has none)
    gate.step_simulation(w, 10)

    def said(snapshot: str) -> tuple[str, bool | None]:
        w = gate.load_snapshot(snapshot)["world_id"]
        gate.step_simulation(w, 10)
        return gate.save_snapshot(w)["snapshot_id"], gate._load_report(gate.dump_bug_report(w, "")["report_id"]).get("maker_before")
    after, told = said(gate.save_snapshot(w)["snapshot_id"])
    assert (said(before)[1], told, said(after)[1]) == (None, True, True)


def test_a_damaged_report_hides_no_other(gate):
    """A PC that lost its power leaves empty files, cut ones, and files full of zeros. (And who writes one by
    hand forgets a part, or gives it another shape.)"""
    rid = gate.dump_bug_report(gate.create_world("table")["world_id"], "x")["report_id"]
    assert "damaged" not in gate.list_bug_reports()
    damaged = {"r007": "", "r008": "\0" * 400, "r009": '{"id": "r009", "status": "op', "r010": "[]", "r011": '{"id": "r011"}',
               "r012": '{"id": "r012", "status": "open", "user_comment": "", "level": null}'}
    for name, text in damaged.items():
        (gate.REPORTS / f"{name}.json").write_text(text, encoding="utf-8")
    (gate.REPORTS / "r013.json").mkdir()        # (what cannot be read at all)
    out = gate.list_bug_reports()
    assert [r["id"] for r in out["reports"]] == [rid] and out["damaged"] == [f"{n}.json" for n in (*damaged, "r013")]
    assert gate.get_bug_report("r008")["error"] == "REPORT_NOT_FOUND"


def test_a_report_is_on_the_disk_before_it_has_its_name(gate, monkeypatch):
    done, fsync, replace = [], os.fsync, os.replace

    def named(aside, name):
        done.append("named")
        if len(done) < 4:
            raise PermissionError("somebody reads it at this very moment")
        replace(aside, name)
    monkeypatch.setattr(os, "fsync", lambda f: done.append("written") or fsync(f))
    monkeypatch.setattr(os, "replace", named)
    for comment in ("a", "b"):
        gate._save_report({"id": "r001", "user_comment": comment})
        assert gate._load_report("r001")["user_comment"] == comment
    assert done == ["written", "named", "named", "named", "written", "named"]
    assert [p.name for p in gate.REPORTS.iterdir()] == ["r001.json"]


def test_a_long_value_of_a_command_is_shown_by_its_beginning(gate):
    """A drawing or a text that the player made, sent with one command."""
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    rep = gate._load_report(gate.dump_bug_report(w, "x")["report_id"])
    long = {"type": "play", "card": 3, "says": "가" * 15_000, "path": [[n, n] for n in range(5000)]}
    gate._save_report({**rep, "input_history": [{"tick": 4, "src": "ai", "cmd": long}, {"tick": 5, "src": "ai", "cmd": {"type": "play", "card": 5}}]})
    out = gate.get_bug_report(rep["id"])
    cut = out["inputs"][0]["cmd"]
    assert len(json.dumps(out, ensure_ascii=False)) < 6000 and (cut["card"], out["inputs"][1]["cmd"]["card"]) == (3, 5)
    assert cut["says"].startswith('"가가') and cut["says"].endswith("... (15000 in all)")
    assert cut["path"].startswith("[[0,0],[1,1],") and cut["path"].endswith("... (5000 in all)")
    assert "from_tick and to_tick are its one tick" in out["inputs_cut"]
    out = gate.get_bug_report(rep["id"], from_tick=4, to_tick=4)
    assert out["inputs"][0]["cmd"] == long and "inputs_cut" not in out
    assert "inputs_cut" not in gate.get_bug_report(rep["id"], from_tick=5)


def rolling(tmp_path, ticks: int, *, chips=0, cells=0, steps=0, letters=0, moves=True, many=(), tags=()) -> tuple[Game, dict]:
    """The report of a play of two commands: so many chips that move, a board of so many cells one of which
    changes every tick, somebody who was at so many places and is at another every tick, and a story of so
    many letters. `tags`: of the chips."""
    g = table(tmp_path)
    g.many, g.prefabs["chip"].tags = many, frozenset(tags)
    g.global_state(board=[[0] * cells], story="x" * letters)

    @g.system("timers")
    def turn(w):
        if cells:
            w.g["board"][0][0] = w.tick
        if steps:
            w.entities[1]["path"] = [w.tick] * steps
    s = sit(g)
    for cmd in ({"type": "chips", "n": chips}, {"type": "shake", "on": moves}):
        s.dispatch({**cmd, "entity": 1})
    s.step(ticks)
    return g, json.loads(json.dumps(s.make_report("", "r1")))


def test_a_recording_ends_where_the_tools_can_still_look_at_what_moves_in_it(tmp_path, monkeypatch):
    def begins(ticks=12_000, **what) -> int:
        return rolling(tmp_path, ticks, **what)[1]["keyframe_tick"]
    # (native/dive_play session.rs: the same numbers from the window)
    assert begins(chips=200, moves=False) == begins(chips=200, many=("chip",)) == 0
    assert begins(chips=200) == begins(chips=200, many=("chip",), tags=("carrier",)) == 4200
    assert begins(chips=200, cells=2000) == 5100
    assert begins(ticks=3000, chips=900) == 900, "the last seven keyframes stay, whatever moves"
    # a heavy state: a few moves are kept however long ago they were, up to what a replay of some seconds gives
    assert begins(ticks=6000, letters=20_000) == 0 and begins(letters=20_000) == 4500
    # and with a hundredth of the room it is looked at from its beginning to its end
    monkeypatch.setattr(R, "MOST_ENTITIES", 20_000)
    g, rep = rolling(tmp_path, 12_000, chips=4)
    assert rep["keyframe_tick"] == 8100 and len(R.replay(rep, game=g).frames) == 3900


def test_a_long_step_keeps_what_many_short_ones_keep(tmp_path):
    """A world in Rust hands out the keyframes of a whole step at once, and the last of them tells nothing of
    the ones before it. (Here a board that was heavy until it was swept.)"""
    kept = []
    for at_once in (40, 1):
        s = sit(table(tmp_path))
        states = [{**s.world.snapshot(), "tick": 300 * n, "board": "x" * (20_000 if n < 37 else 0)} for n in range(40)]
        for n in range(0, 40, at_once):
            s._keep(states[n:n + at_once])
        kept.append(s.keyframes[0]["tick"])
    assert kept == [3600, 3600]


def test_what_moves_in_a_tick_is_counted_as_the_rules_process_counts_it():
    """(native/dive_core serve.rs: the same two states and the same number.)"""
    was, now = ({"tick": n, "cells": [[n] * 250, [0] * 250], "bag": {"a": [n] * 40, "b": 1},
                 "entities": [{"id": 1, "kind": "a", "path": [[n] * 100, [0] * 100]}, {"id": 2, "kind": "a"}, {"id": 3 + n, "kind": "a"},
                              {"id": 9, "kind": "b", "x": n}]} for n in (0, 1))
    # two entities, and 252, 42 and 102 values
    assert int(R._moved(was, now, ("b",))) == 5 and R._moved(now, now, ()) == 0


def test_what_did_not_change_in_a_list_is_kept_once():
    """Of a board of rows or of objects, and of a list in an entity: a frame shares with the one before it what
    is as it was, and only the rest counts."""
    def tick(n: int) -> dict:
        return {"tick": n, "ents": {1: {"id": 1, "path": [[n], [7, 7]]}, 2: {"id": 2, "bag": [3]}}, "input": {"held": [n, 0]}, "events": [],
                "world": {"rows": [[n, 0], [5, 5]], "cells": [{"gem": n}, {"gem": 3, "in": {"ice": 1}}], "gone": [[1]] * (2 - n)}}
    frames, given = R._Frames(), [tick(n) for n in range(3)]
    own = given[1]["ents"][1]["path"][1]
    for f in given:
        frames.add({**f, "ents": {i: dict(e) for i, e in f["ents"].items()}, "input": dict(f["input"]), "world": dict(f["world"])})
    assert frames == [tick(n) for n in range(3)]
    assert given[1]["ents"][1]["path"][1] is own, "in a world in Python the rules go on with this list"
    a, b = frames[:2]
    for path in (("ents", 2), ("ents", 1, "path", 1), ("world", "rows", 1), ("world", "cells", 1), ("world", "gone", 0)):
        x, y = a, b
        for k in path:
            x, y = x[k], y[k]
        assert x is y, path
    # (a tick: the first entity, and 2 + 1 of its path, 2 held, 2 + 2 of the rows, 2 + 1 of the cells and one more or less of the last)
    first = R._Frames()
    first.add(tick(0))
    assert round((frames.kept - first.kept) * R.ENTITY_VALUES) == 2 * R.ENTITY_VALUES + 2 * 12 + 1
    assert round(first.lists * R.ENTITY_VALUES) == 24, "all of the first frame's are new"


def test_what_is_too_much_says_where_to_look(tmp_path, monkeypatch):
    monkeypatch.setattr(R, "MOST_ENTITIES", 1000)
    lists = "100,000 values in the lists and objects of the state"
    for what, much, many in (({"chips": 20}, "1,000 entity states", True), ({"cells": 1000}, lists, False), ({"steps": 1000}, lists, False)):
        g, rep = rolling(tmp_path, 200, **what)
        with pytest.raises(R.TooLarge, match=r"replay_bug_report: from_tick, to_tick") as e:
            R.replay(rep, game=g)
        assert much in str(e.value) and ("MANY" in str(e.value)) is many
        assert len(R.replay(rep, game=g, window=(150, 159)).frames) == 10


def test_a_replay_asks_for_as_much_at_once_as_makes_a_good_answer(monkeypatch):
    """By what a tick took in the part before, be it a crowd or a board of ten thousand cells."""
    from test_remote import GAMES
    g, level = GAMES["tilerun"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    s = R.Session(g, g.parse_scene(level, "lvl"), 0)
    s.step(900)
    rep, p, parts = s.make_report("", "r1"), RM.process(g), []
    answer = p.request

    def asked(req):
        r = answer(req)
        if req["op"] == "run":
            parts.append((req["ticks"], p.answered))
        return r
    monkeypatch.setattr(p, "request", asked)
    assert len(R.replay(rep, game=g).frames) == 900 and [n for n, _ in parts] == [1, 600, 299]
    parts.clear()
    monkeypatch.setattr(R, "PART_SIZE", 20_000)
    assert len(R.replay(rep, game=g).frames) == 900
    assert parts[0][0] == 1 and all(size < 40_000 for _, size in parts) and all(size > 10_000 for _, size in parts[2:-1]), parts


def test_text_that_is_not_latin_weighs_what_it_weighs(tmp_path, monkeypatch):
    """The window measures the state in the bytes it is sent as (session.rs): a Korean letter is three."""
    for letters, kept in (("가" * 2000, 0), ("x" * 6000, 0), ("x" * 12000, 2)):
        g = table(tmp_path)
        s = sit(g)
        s.world.g["purse"]["story"] = letters
        monkeypatch.setattr(R, "REPLAY_SIZE", 3600 * 6500)
        for n in range(12):
            s.dispatch({"type": "play", "card": 100 + n, "entity": 1})
            s.step(300)
        assert bool(s.keyframes[0]["tick"]) == bool(kept), letters[:1]


def test_the_build_id_counts_what_the_game_is_made_of(tmp_path, monkeypatch):
    """A game with rules in Rust and its declarations in two files; beside them a script of the maker's."""
    monkeypatch.setattr(RM, "source_hash", lambda *a: "the rules")
    pkg = tmp_path / "games" / "tale"
    (pkg / "texts").mkdir(parents=True)
    files = {"__init__.py": "from .words import ABOUT\nfrom . import signs\nimport json\n", "words.py": "from games.tale.texts import intro\nABOUT = 1\n",
             "signs.py": "", "texts/__init__.py": "", "texts/intro.py": "from ..words import ABOUT\n", "make_levels.py": "import random\n",
             "json.py": "# never read: `import json` is Python's own"}
    for name, text in files.items():
        (pkg / name).write_text(text, encoding="utf-8")
    game = SimpleNamespace(name="tale", source_dir=pkg, modules=[], config={"rust": {"only": True, "package": "tale", "dir": "native/games/tale"}})
    before = R.build_id(game)
    assert R.build_id(game) == before
    for name in files:
        (pkg / name).write_text(files[name] + "# changed\n", encoding="utf-8")
        now = R.build_id(game)
        assert (now != before) == (name not in ("make_levels.py", "json.py")), name
        before = now
    # half written: the file itself still counts
    (pkg / "__init__.py").write_text("from .words import (\n", encoding="utf-8")
    assert R.build_id(game) != before
