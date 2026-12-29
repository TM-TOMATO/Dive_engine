"""The engine carries whatever game it is given: the probe games of devtools/any_game.py, which are
unlike the ones in games/ on purpose, go through every check a maker's work depends on. (The games
of games/ have tests of their own; run the tool itself to put them through this as well.)"""

import json
import os
import shutil
import subprocess
import sys
from collections import deque
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "devtools"))
import any_game  # noqa: E402

pytestmark = [
    pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(), reason="needs cargo"),
    pytest.mark.skipif(os.environ.get("DIVE_BACKEND") == "python", reason="the probe games have Rust rules only"),
]


@pytest.fixture(scope="module")
def results():
    return any_game.run(any_game.probe_games(), say=lambda s: None)


@pytest.mark.parametrize("game", any_game.probe_games())
def test_the_engine_works_for(game, results):
    failed = [f"{r['check']}: {r['said']}" for r in results[game] if r["state"] == "FAIL"]
    assert not failed, "\n".join(failed)
    ran = {r["check"] for r in results[game] if r["state"] == "ok"}
    assert ran >= set(any_game.CHECKS) - {"window_draws", "exports"}, f"not checked: {set(any_game.CHECKS) - ran}"


def test_judgements_meet_players_of_every_kind(results):
    """What `judged` had before it (it names it): a boat that is not the first one, and a unit on a cell."""
    said = {g: next(r["said"] for r in rows if r["check"] == "judged") for g, rows in results.items()}
    assert said["drift"] == "a player, walls" and "walls" in said["fresh"] and "a player" in said["squad"] and "cells" in said["squad"], said


def test_one_run_at_a_time_and_none_that_is_over_stops_the_next(tmp_path, monkeypatch):
    monkeypatch.setattr(any_game, "STAGE", tmp_path)
    here = "import sys, time; from pathlib import Path; sys.path.insert(0, 'devtools'); import any_game; any_game.STAGE = Path(sys.argv[1])\n"
    other = subprocess.Popen([sys.executable, "-c", here + "with any_game._alone():\n    print('there', flush=True)\n    time.sleep(60)", str(tmp_path)],
                             cwd=any_game.ROOT, stdout=subprocess.PIPE, text=True)
    try:
        assert other.stdout.readline().strip() == "there"
        with pytest.raises(SystemExit, match="already running"):
            any_game.run([])
    finally:
        other.kill()
        other.communicate()
    assert any_game.run([]) == any_game.run([]) == {}


@pytest.fixture
def delve(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    from dive import recorder
    from dive.gateway import server as D
    delve = any_game.Checks("delve", False, False)
    for k, v in {"HOME": delve.home, "REPORTS": delve.home / "bug_reports", "REGRESSION": delve.home / "regression", "GAME": "delve",
                 "_pre_change": lambda *a: {"pass": False}}.items():
        monkeypatch.setattr(D, k, v)
    for k, v in {"game": delve.game, "build": recorder.build_id(delve.game), "worlds": {}, "snapshots": {}}.items():
        monkeypatch.setitem(D._state, k, v)
    monkeypatch.setitem(D._NAMES, "delve", {"player", "world", "$e"} | delve.game.field_names())
    return delve


def test_a_command_only_for_the_evening_fails_our_games_and_is_a_note_of_another(delve, monkeypatch):
    from dive import hunt
    from dive.gateway import server as D
    take, look_for = D.dispatch_action, hunt.hunt
    monkeypatch.setattr(D, "dispatch_action", lambda w, name, *a, **k: {"ok": False, "hint": "only in the evening"} if name == "attack"
                        else take(w, name, *a, **k))
    monkeypatch.setattr(hunt, "hunt", lambda *a, **k: {**look_for(*a, **k), "never_taken": [{"command": "attack", "why": "only in the evening"}]})
    for check in (delve.commands_reach, delve.hunts):
        with pytest.raises(AssertionError, match=r"attack \(only in the evening\)"):
            check()
    delve.ours = False
    n = len(delve.game.commands)
    assert delve.commands_reach().startswith(f"{n - 1} of {n} commands") and "plays" in delve.hunts()
    assert [s for s in delve.notes if "never taken" in s] == [f"never taken {when}: attack (only in the evening)" for when in (
        "when each was tried for ten seconds", "in the hunt's short plays")], delve.notes
    # (rules that die on it, be it on one value of many, have not said "not now": no other check gives a maker's command)
    said = [f"{hunt.PANIC}: called `Option::unwrap()`"]
    monkeypatch.setattr(D, "dispatch_action", lambda w, name, *a, **k: {"ok": False, "hint": said.pop() if said else "only in the evening"} if name == "attack"
                        else take(w, name, *a, **k))
    with pytest.raises(AssertionError, match=r"attack \(the rules stopped with an error"):
        delve.commands_reach()


def test_a_game_that_begins_with_a_count_down_or_goes_in_turns_is_waited_for(delve, monkeypatch):
    """(it is one of the engine's own here: what is not taken would fail)"""
    from dive.gateway import server as D
    take = D.dispatch_action
    monkeypatch.setattr(D, "dispatch_action", lambda w, *a, **k: {"ok": False, "hint": "three, two, one"} if D._session(w).tick < 200 else take(w, *a, **k))
    n = len(delve.game.commands)
    assert delve.commands_reach() == f"{n} of {n} commands, 1 players"
    assert delve.long_after().endswith(f"then {any_game.LONG} ticks")
    # (and the one player's turn comes once the other one has had theirs)
    monkeypatch.setattr(D, "dispatch_action", lambda w, *a, entity_id=None, **k: {"ok": False, "hint": "it is the other's turn"}
                        if entity_id is not None and D._session(w).tick // 120 % 2 else take(w, *a, entity_id=entity_id, **k))
    assert delve.commands_reach() == f"{n} of {n} commands, 1 players"
    monkeypatch.setattr(D, "dispatch_action", lambda w, *a, entity_id=None, **k: {"ok": False, "hint": "it is the other's turn"}
                        if entity_id is not None else take(w, *a, **k))
    with pytest.raises(AssertionError, match=r"player \d+ \(it is the other's turn\)"):
        delve.commands_reach()


def test_the_last_line_tells_of_a_command_that_no_play_could_give(monkeypatch, capsys):
    """(a misspelt one in somebody's game is no failure, and stood only among the notes)"""
    for said, ends in ((["  note never taken in the hunt's short plays: jumpp (unknown command)"], "every check passed; commands that no play could give: see the notes"),
                       (["  note the hunt leaves out: x"], "every check passed")):
        monkeypatch.setattr(any_game, "run", lambda names, window, export, say: [say(s) for s in said] and {"reef": [{"check": "hunts", "state": "ok"}]})
        monkeypatch.setattr(sys, "argv", ["any_game.py", "delve"])
        assert any_game.main() == 0
        assert capsys.readouterr().out.strip().splitlines()[-1] == f"1 games, {ends}"


def test_what_the_developer_window_says_of_its_tab_is_no_error_and_a_tab_it_could_not_read_is(delve, monkeypatch):
    """With tools.open in look.json a panel of the tools is open in the window's picture, and the window writes what
    stood in that tab for a script to read: one line, "tools: {...}", which has a key "error"."""
    part = {"id": "Duel/text", "label": None, "places": [], "rect": [22.0, 332.0, 320.5, 18.0], "says": ["Not in the state right now: error"],
            "value": "no error so far"}

    def window(error=None, unseen=(), more=()) -> str:
        tab = {"area": [22.0, 178.0, 348.0, 376.0], "error": error, "hidden": ["Duel/? (2)"] if unseen else [], "parts": [] if error else [part, *more],
               "tab": "Duel", "unseen": list(unseen)}
        return "tools: " + json.dumps({"drawn": [tab], "shown": "Duel", "tabs": [["Duel", error], ["Events", None]]})
    quiet = ["shown: running tick 120/120 talk 0", "error: XDG_RUNTIME_DIR is invalid or not set in the environment."]
    assert any_game.told_wrong("\n".join([*quiet, window()])) == []
    # (what the window wrote on Linux of the tab of somebody else's game, shortened: the check failed that game for it)
    real = ('tools: {"drawn":[{"area":[22.0,178.0,348.0,376.0],"error":null,"hidden":[],"parts":[{"id":"Duel/watch","label":null,"places":[],'
            '"rect":[22.0,178.0,348.0,150.0],"says":[],"value":null},{"id":"Duel/$light","label":"Light","places":[],"rect":[22.0,444.0,184.0,25.0],'
            '"says":[],"value":20}],"tab":"Duel","unseen":[]}],"shown":"Duel","tabs":[["Duel",null],["Events",null]]}')
    assert any_game.told_wrong(real) == []
    assert any_game.told_wrong(window(error="parts: a list")) == ["look.json: tools.tabs: the tab 'Duel' could not be read: parts: a list"]
    assert any_game.told_wrong(window(unseen=["text: no item \"txt\""])) == [
        "look.json: tools.tabs: a hidden part of the tab 'Duel' could not be read: text: no item \"txt\""]
    # a part that is shown and could not be read stands there as its reason, without a label and with the name "?":
    # right under the tab or in groups, the first of them or the twelfth, in the words of either language
    wrong = [{**part, "id": f"Duel/{name}", "value": why} for name, why in (
        ("?", "This part could not be read: no part \"slidr\""), ("? (2)", "This part could not be read: label"),
        ("More/?", "이 부품을 읽지 못했습니다: label"), ("More/Less/? (12)", "This part could not be read: min"))]
    # (a control called "?", a text in a group called "?", a name that only ends in the sign; and tables of kinds that end like
    # that: a table has no label either and says how many it holds, in words, and it has "rows")
    asks = [{**part, "id": "Duel/?", "label": "?", "value": "error?"}, {**part, "id": "Duel/?/text"}, {**part, "id": "Duel/text?"},
            {**part, "id": "Duel/table a/?", "value": "0 a/?", "rows": []}, {**part, "id": "Duel/table a/? (2)", "value": "a/? 0개", "rows": []}]
    assert any_game.told_wrong(window(more=asks)) == []
    assert any_game.told_wrong(window(more=[*asks, *wrong])) == [f"look.json: tools.tabs: in the tab 'Duel': {p['value']}" for p in wrong]
    assert len(wrong) == 4
    # (what is not the window's line, and what else it writes of something wrong, is told as it is)
    for line in (window()[:40], "tools: [1]", "tools: {}", 'tools: {"tabs": [], "drawn": [{"tab": "Duel"}]}',
                 'tools: {"tabs": [], "drawn": [{"tab": "Duel", "unseen": [], "parts": [{"id": "Duel/?"}]}]}', "look.json: menus.title: 1 to 12 items",
                 "Error: no adapter"):
        assert any_game.told_wrong("\n".join([*quiet, line])) == [line], line
    # and the check of the window reads its words with it
    run, said = subprocess.run, [window()]

    def opened(*a, **k):
        cmd = a[0] if a else k["args"]
        if "--screenshot" not in cmd:
            return run(*a, **k)
        png = Path(cmd[cmd.index("--screenshot") + 1])
        for p in (png, png.with_name("shot_tools.png")):
            p.write_bytes(bytes(2000))
        return subprocess.CompletedProcess(cmd, 0, "", "\n".join([*quiet, said[0]]))
    from dive import play
    monkeypatch.setattr(subprocess, "run", opened)
    monkeypatch.setattr(play, "command", lambda *a, **k: ["a window"])
    monkeypatch.setenv("ANY_ROOT", str(ROOT))      # (where the game's levels are: the tool sets it for every game it checks)
    delve.window = True
    assert delve.window_draws().endswith("shot.png")
    said[0] = window(error="parts: a list")
    with pytest.raises(AssertionError, match="the tab 'Duel' could not be read: parts: a list"):
        delve.window_draws()


def test_random_play_is_held_against_the_rules_of_the_game(delve, monkeypatch):
    from dive import hunt
    assert delve.same_again().startswith("3 plays")
    rule = {"name": "nobody_swings", "why": "", "assertion": {"kind": "never", "pred": {"event": "swing"}}}
    monkeypatch.setattr(hunt, "load_invariants", lambda game, home: ([rule], [], []))
    with pytest.raises(AssertionError, match="nobody_swings"):
        delve.same_again()


def test_an_event_that_a_replay_loses_or_tells_later_is_noticed(delve, monkeypatch):
    from dive import recorder
    delve.report_round()
    assert delve.same_events() == f"{len(delve.happened)} events of 2 types"
    replay = recorder.replay

    def later(*a, **k):
        res = replay(*a, **k)
        n = next(n for n, f in enumerate(res.frames) if f["events"])
        res.frames[n + 1]["events"], res.frames[n]["events"] = res.frames[n]["events"], []
        return res

    def without(*a, **k):
        res = replay(*a, **k)
        next(f for f in reversed(res.frames) if f["events"])["events"] = []
        return res
    for wrong in (later, without):
        monkeypatch.setattr(recorder, "replay", wrong)
        with pytest.raises(AssertionError, match="its replay tells None"):
            delve.same_events()


def test_a_game_of_very_much_at_once_is_checked_all_the_same(delve, monkeypatch):
    """Too many things to look at every tick (they are left out, as the tools leave them out), and more
    events than a play keeps (those that it no longer has are not missed)."""
    from dive import recorder, remote
    remote.process(delve.game)      # (it says which kinds these are: in this game none)
    monkeypatch.setattr(delve.game, "many", ("slime",))
    monkeypatch.setattr(recorder, "MOST_ENTITIES", 900)
    begin = recorder.Session.__init__

    def short(self, *a, **k):
        begin(self, *a, **k)
        self.event_log = deque(self.event_log, maxlen=5)
    monkeypatch.setattr(recorder.Session, "__init__", short)
    delve.report_round()
    with pytest.raises(recorder.TooLarge):
        recorder.replay(delve.tools()._load_report(delve.rid), game=delve.game)
    assert 0 < len(delve.happened) <= 5 and delve.same_events().startswith(f"{len(delve.happened)} events")
    assert any("are compared with nothing" in n for n in delve.notes)
    assert delve.report_tools() == "ok" and "a player" in delve.judged()


def test_a_wrong_answer_about_walls_is_noticed(delve, monkeypatch):
    from dive import remote
    level, text = next(iter(delve.levels().items()))
    scene = delve.game.parse_scene(text, level)
    frames = [remote.frame_of_snapshot(remote.new_world(delve.game, scene, 0).snapshot(), [], 0)]
    assert delve._walls(frames, scene) == "walls"
    assert delve._walls([*frames, {**frames[0], "ents": {}}], scene) == "walls", "the last one who was there"
    assert delve._walls([{**frames[0], "ents": {}}], scene) == "nobody there to be in a wall"
    for always in (True, False):    # (in a play nobody is in a wall: "no" whatever is asked looks right)
        monkeypatch.setitem(delve.game.predicates, "overlaps_solid", lambda ev, ref, i, env: always)
        with pytest.raises(AssertionError, match="is said to be in"):
            delve._walls(frames, scene)
