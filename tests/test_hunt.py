"""The automatic hunt (M6-1, dive/hunt.py): random plays on the Rust rules, checked; what is found
waits as a candidate."""

import hashlib
import json
import os
import random
import shutil
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

import pytest

from dive import ai, hunt, load_game, play, recorder, remote, schema
from dive import assertions as A

ROOT = Path(__file__).resolve().parents[1]
# never true of a platformer: the player does jump (vy < 0 is upward)
NEVER_UP = {"name": "never_goes_up", "why": "made up for this test",
            "assertion": {"kind": "never", "pred": {"cmp": [{"path": "player.vy"}, "<", 0]}}}


FIRST = {"tilerun": "tilerun_1", "delve": "delve_1", "swarm": "arena_1", "hop3d": "hop_1"}


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    (tmp_path / "levels").mkdir()
    shutil.copy(ROOT / "levels/tilerun_1.txt", tmp_path / "levels/tilerun_1.txt")
    return tmp_path


@pytest.fixture
def in_here(monkeypatch):
    """The plays of a hunt in this process, not in workers: what a test puts in place of a thing holds for them."""
    def play_all(game, texts, invariants, cmds, tasks, ticks, workers, say=None, stop=None, loose=(), until=None, rules=None):
        hunt._init(game, texts, invariants, cmds, ticks, loose)
        return [hunt._one(t) for t in tasks]
    monkeypatch.setattr(hunt, "play_all", play_all)


def test_random_play_gives_the_commands_the_game_declares(monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    for name in ("tilerun", "delve", "swarm", "hop3d"):
        g = load_game(name)
        remote.process(g)
        cmds, left = hunt.player_commands(g)
        # (dev_* are the developer tools' commands: a player has none of them)
        dev = [n for n, c in g.commands.items() if c.dev]
        assert dev == {"swarm": ["dev_spawn", "dev_spawn_at", "dev_wave", "dev_heal"], "hop3d": []}.get(name, ["dev_heal", "dev_place", "dev_move", "dev_remove"])
        assert set(cmds) == set(g.commands) - {"tune"} - set(dev), (name, left)
        assert left == ["tune (value: any int)"] * (name == "swarm") + [f"{d} (developer tools only)" for d in dev]
        a = hunt.random_script(cmds, random.Random(3), 600)
        assert a == hunt.random_script(cmds, random.Random(3), 600) != hunt.random_script(cmds, random.Random(4), 600)
        assert len(a) > 5 and all(0 <= t < 600 for t, _ in a) and a == sorted(a, key=lambda x: x[0])
        w = remote.new_world(g, g.parse_scene(hunt.level_files(g, ROOT, [FIRST[name]])[FIRST[name]], "l"), 0)
        for _, c in a:
            w.validate_command(c)
        assert all(hunt.held(g, c) for c in cmds) and len(hunt.commanded(w)) == 1, "one player, and it holds what it is told"
    assert hunt.player_commands(load_game("swarm"), skip=["aim"])[0].keys() == {"move"}


def test_a_seed_goes_on_giving_the_plays_it_gave():
    """One player and commands that are held: the scripts are those from before there were others."""
    cmds = {"move": {"dir": [-1, 0, 1]}, "aim": {"dx": [-1, 0, 1], "dy": [-1, 0, 1]}, "jump": {"pressed": [True, False]}, "restart": {}}
    plays = [hunt.random_script(cmds, random.Random(s), 600) for s in range(30)]
    assert hashlib.sha1(json.dumps(plays).encode()).hexdigest()[:12] == "527fc1111023"
    assert plays == [hunt.random_script(cmds, random.Random(s), 600, [4]) for s in range(30)], "whose they are goes without saying"
    # and a play that is asked for part by part gives them too, whoever the one player is by then
    for s in range(30):
        give = hunt.script_for(cmds, s, 600)
        assert give(0, 0, 300, [1]) + give(1, 300, 600, [] if s % 2 else [4]) == plays[s]


def test_each_of_several_is_given_commands_of_its_own():
    """Two at one screen, a squad: naming nobody, only the first by id ever did anything."""
    cmds = {"move": {"dir": [-1, 0, 1]}, "jump": {"pressed": [True, False]}, "wave": {}}
    plays = [[c for _, c in hunt.random_script(cmds, random.Random(s), 900, [2, 3])] for s in range(200)]
    n = Counter(c.get("entity") for p in plays for c in p)
    assert set(n) == {2, 3, None} and 0.8 < n[2] / n[3] < 1.25
    assert 0.13 < n[None] / sum(n.values()) < 0.2, "now and then nobody is named, as by a tool that forgets it"
    alone = sum(len(hunt.random_script(cmds, random.Random(s), 900)) for s in range(200))
    assert 0.7 < sum(n.values()) / alone < 1.4, "together about as many as one alone"
    for p in plays:
        for who in (2, 3):      # what is held is held by one of them
            down = [c["pressed"] for c in p if c["type"] == "jump" and c.get("entity") == who]
            assert down == [i % 2 == 0 for i in range(len(down))], "a button is let go for whom it was pressed"
            dirs = [c["dir"] for c in p if c["type"] == "move" and c.get("entity") == who]
            assert all(a != b for a, b in zip(dirs, dirs[1:]))


def test_a_command_that_has_to_say_whose_it_is_can_be_given():
    to = schema.Enum("north", "south")
    g = SimpleNamespace(commands={"order": schema.Command("order", {"entity": int, "to": to}, None), "wait": schema.Command("wait", {"entity": int}, None)})
    cmds, left = hunt.player_commands(g)
    assert set(cmds) == {"order", "wait"} and left == []
    for whose in ([4, 7], [4]):
        given = [c for s in range(20) for _, c in hunt.random_script(cmds, random.Random(s), 900, whose)]
        assert {(c["type"], c["entity"]) for c in given} == {(t, i) for t in cmds for i in whose}
        assert all(c["to"] in to.values for c in given if c["type"] == "order")
    assert hunt.random_script(cmds, random.Random(1), 900, []) == [], "while nobody is there"
    # nobody in any play: it was never tried, and that is said as of a command that was refused every time
    count, never = hunt._over_all(cmds, [{"commands": {}, "came": False}, {"commands": {}, "came": False}])
    assert never == [{"command": n, "why": hunt.NOBODY} for n in ("order", "wait")] and count["order"] == {"taken": 0, "refused": 0}
    assert "at the start of every 300 ticks" in hunt.NOBODY, "(somebody may have come and gone in between)"
    assert hunt._over_all(cmds, [{"commands": {}, "came": False}, {"commands": {}, "came": True}])[1] == [], "somebody came, it was not given by chance"
    assert hunt._over_all(cmds, [])[1] == [], "no play came to its end: nothing is known"
    order = {"order": {"taken": 0, "refused": 2, "why": "not your turn"}}
    assert hunt._over_all(cmds, [{"commands": order, "came": True}])[1] == [{"command": "order", "why": "not your turn"}]


def test_what_is_not_held_may_be_given_twice_in_a_row():
    """A step to the right and another one; before, the same step never came twice."""
    def command(**fields):
        return schema.Command("", fields, None)
    g = SimpleNamespace(globals={"input": {"dx": 0, "jump": False}, "log": []},
                        commands={"walk": command(dx=schema.Enum(-1, 1), entity=int), "jump": command(pressed=bool), "step": command(dir=schema.Enum(0, 1, 2)), "reload": command()})
    assert [c for c in g.commands if hunt.held(g, c)] == ["walk", "jump"]
    g.globals["input"] = []     # (a list of moves is the game's own business)
    assert not any(hunt.held(g, c) for c in g.commands)
    cmds = {"step": {"dir": [0, 1, 2]}, "row": {"on": [True, False]}}

    def again(loose) -> float:
        twice = [a == b for s in range(200) for name in cmds
                 for given in [[c for _, c in hunt.random_script(cmds, random.Random(s), 900, (), loose) if c["type"] == name]]
                 for a, b in zip(given, given[1:])]
        return sum(twice) / len(twice)
    assert again(()) == 0 and 0.28 < again(list(cmds)) < 0.39


def test_one_and_zero_are_numbers_and_no_button():
    """(1 == True in Python: the command got true and false, and was refused every time.)"""
    for values in ([1, 0], [True, False]):
        given = [c["v"] for _, c in hunt.random_script({"flag": {"v": values}}, random.Random(3), 900)]
        assert len(given) > 5 and {(type(v), v) for v in given} == {(type(v), v) for v in values}


class _Comes:
    """A world where who takes commands changes: `there`, by the tick from which on."""
    there = {0: [], 300: [5], 600: [5, 9], 900: [9], 1200: list(range(20, 40))}
    entities, events = {}, []

    def __init__(self):
        self.tick = 0

    def snapshot(self):
        return {"tick": self.tick, "entities": []}

    def query(self, tag=None, alive=None):
        assert tag == "controllable" and alive is True
        return [{"id": i} for i in self.there[max(t for t in self.there if t <= self.tick)]]

    def run(self, ticks, inputs=None, **_):
        self.tick += ticks
        return {"hashes": [], "events": [], "skipped": []}

    def state_hash(self):
        return "h"


def test_who_takes_commands_is_looked_at_again_in_every_part(home, monkeypatch):
    """Units that are deployed, a player who comes back as another entity: who was there when the
    level began says nothing of them."""
    monkeypatch.setattr(remote, "new_world", lambda *a: _Comes())
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")

    def play(cmds) -> list[list]:       # the commands of each part
        r = hunt.episode(g, "tilerun_1", text, 0, hunt.script_for(cmds, 8, 1500), 1500)
        assert r["came"] and r["flags"] == [] and r["played"] == sorted(r["played"], key=lambda x: x[0])
        return [[[t, c] for t, c in r["played"] if a <= t < a + 300] for a in range(0, 1500, 300)]
    cmds = {"move": {"dir": [-1, 0, 1]}, "jump": {"pressed": [True, False]}}
    parts, alone = play(cmds), hunt.random_script(cmds, random.Random(8), 1500)
    for n in (0, 1, 3):         # one or nobody: a piece of the play as it always was
        assert parts[n] == [x for x in alone if n * 300 <= x[0] < n * 300 + 300] and parts[n]
    assert {c.get("entity") for _, c in parts[2]} == {5, 9, None}, "two: each has commands of its own"
    assert {c.get("entity") for _, c in parts[4]} <= {None, *range(20, 28)}, "very many: the first by id"
    assert parts == play(cmds), "the same play again"
    # a command that says whose it is: not left out, given to who is there, also when it is only one
    parts = play({"order": {"entity": None, "to": ["north", "south"]}, "end_turn": {}})
    assert [{c["entity"] for _, c in x if c["type"] == "order"} for x in parts[:4]] == [set(), {5}, {5, 9}, {9}]
    monkeypatch.setattr(_Comes, "there", {0: []})
    assert not hunt.episode(g, "tilerun_1", text, 0, hunt.script_for(cmds, 8, 600), 600)["came"]


def test_a_hunt_names_who_takes_commands_and_counts_what_is_refused(home, monkeypatch, in_here):
    monkeypatch.setattr(hunt, "commanded", lambda *a: [1, 99])      # (as if there were two; the rules refuse the second)
    g, said = load_game("tilerun"), []
    remote.process(g)
    monkeypatch.setitem(g.commands, "fly", schema.Command("fly", {}, None))     # declared, and never taken
    r = hunt.hunt(g, home, episodes=8, ticks=600, workers=2, say=said.append, keep=False, judge=False)
    assert r["flagged"] == 0 and set(r["commands"]) == {"move", "jump", "fly"}
    assert all(r["commands"][c]["taken"] > 5 and r["commands"][c]["refused"] > 5 for c in ("move", "jump")), r["commands"]
    assert r["commands"]["fly"]["taken"] == 0 < r["commands"]["fly"]["refused"]
    (never,) = r["never_taken"]
    assert never["command"] == "fly" and ("unknown command type" in never["why"] or "entity 99" in never["why"]), never
    assert "한 번도 받지 않은 명령" in said[-1] and "fly" in said[-1] and never["why"] in said[-1]
    # a game that takes what it is given says nothing of the kind
    monkeypatch.undo()
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    said.clear()
    r = hunt.hunt("tilerun", home, episodes=4, ticks=300, workers=2, say=said.append, keep=False, judge=False)
    assert r["never_taken"] == [] and not any("받지 않은" in x for x in said)
    assert all(n["taken"] > 0 == n["refused"] for n in r["commands"].values())


def test_every_play_has_a_world_seed_of_its_own():
    """There were sixteen: sixteen shuffles of a deck, however many plays."""
    seeds = [t["seed"] for t in hunt.tasks_for(["a", "b"], 400, 0)]
    assert seeds[:2] == [0, 0] and len(set(seeds)) > 390 and all(0 <= s < 2**31 for s in seeds)
    assert hunt.tasks_for(["a", "b"], 400, 0) == hunt.tasks_for(["a", "b"], 400, 0) != hunt.tasks_for(["a", "b"], 400, 1)


def test_with_fewer_plays_than_levels_the_seed_says_which(home, in_here):
    """The later ones were never played, whatever the seed, and nobody was told."""
    levels = [f"l{i}" for i in range(40)]
    some, others = ([t["level"] for t in hunt.tasks_for(levels, 20, seed)] for seed in (0, 1))
    assert len(set(some)) == 20 == len(set(others)) and set(some) != set(others)
    assert [t["level"] for t in hunt.tasks_for(["b", "a", "c"], 7, 5)] == list("bacbacb"), "with enough of them they go on in their order"
    for name in ("two", "three"):
        shutil.copy(home / "levels/tilerun_1.txt", home / f"levels/{name}.txt")
    said = []
    r = hunt.hunt("tilerun", home, episodes=1, ticks=60, say=said.append, keep=False, judge=False)
    left = r["unplayed_levels"]
    assert r["levels"] == 1 and len(left) == 2 and set(left) < {"tilerun_1", "two", "three"} and "레벨 1개" in said[0]
    assert said[-1].strip() == f"한 번도 해 보지 않은 레벨 2개: {', '.join(left)}"
    assert "unplayed_levels" not in hunt.hunt("tilerun", home, episodes=3, ticks=60, say=said.append, keep=False, judge=False)


def test_a_name_that_is_written_wrongly_is_told(home, monkeypatch, tmp_path):
    with pytest.raises(hunt.HuntError, match="no level named chian"):
        hunt.hunt("tilerun", home, levels=["tilerun_1", "chian"], say=lambda s: None)
    monkeypatch.setattr(remote, "ROOT", tmp_path / "engine")
    p = tmp_path / "engine/games/cards/invariants.json"
    p.parent.mkdir(parents=True)
    g = SimpleNamespace(name="cards", commands={"step": 0, "deal": 0})
    for names, skipped, told in ((["step"], ["step"], []), ([], [], []), ("step", [], ["must be a list of command names"]),
                                 (["stepp", "deal"], ["stepp", "deal"], ["there is no command 'stepp', there are step, deal"])):
        p.write_text(json.dumps({"skip_commands": names}), encoding="utf-8")
        _, skip, bad = hunt.load_invariants(g, home)
        assert skip == skipped and [b.split("skip_commands: ")[1] for b in bad] == told


def test_every_level_has_plays_that_are_saved_and_loaded():
    """With two levels it was always the first, with eight only two of them."""
    for n in range(1, 13):
        levels = [f"l{i}" for i in range(n)]
        deep = Counter(t["level"] for t in hunt.tasks_for(levels, 1000, 0) if t["deep"])
        assert set(deep) == set(levels) and 240 <= sum(deep.values()) <= 260, (n, deep)


def test_a_level_that_does_not_open_leaves_the_others_to_be_played(home):
    text = (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    head, _, rows = text.partition("\n")
    (home / "levels/broken.txt").write_text(json.dumps({**json.loads(head), "props": [{"at": [0, 0], "hp": 9}]}) + "\n" + rows, encoding="utf-8")
    said = []
    r = hunt.hunt("tilerun", home, episodes=4, ticks=60, workers=1, say=said.append, keep=False, judge=False)
    assert r["episodes"] == 4 and r["levels"] == 1 and r["flagged"] == 0
    (left,) = r["unread_levels"]
    assert left.startswith("broken: ") and "nothing is placed there" in left and any(left in x for x in said)
    assert "열지 못한 레벨: broken" in said[-1], "all of Tilerun's levels are in the home"
    with pytest.raises(hunt.HuntError, match="nothing is placed there"):
        hunt.hunt("tilerun", home, episodes=4, levels=["broken"], say=said.append)


def test_a_level_file_that_is_no_utf8_is_named_and_the_others_are_played(home):
    (home / "levels/옛날.txt").write_bytes((home / "levels/tilerun_1.txt").read_bytes().replace(b"tilerun_1", "동굴".encode("cp949")))
    said = []
    r = hunt.hunt("tilerun", home, episodes=2, ticks=60, workers=1, say=said.append, keep=False, judge=False)
    (left,) = r["unread_levels"]
    assert r["episodes"] == 2 and r["levels"] == 1 and left.startswith("옛날.txt: ") and "utf-8" in left and any(left in x for x in said)
    with pytest.raises(hunt.HuntError, match="옛날.txt: "):
        hunt.hunt("tilerun", home, episodes=2, levels=["옛날"], say=said.append)
    with pytest.raises(UnicodeDecodeError):     # (whoever does not ask what is wrong with a file is not left without it silently)
        hunt.level_files(load_game("tilerun"), home)


def test_what_is_not_played_is_said(home, tmp_path, monkeypatch):
    """The commands left out and the levels that were not opened: named with why, and the last line
    says in few words what these plays do not show."""
    said = []
    r = hunt.hunt("swarm", home, episodes=2, ticks=60, workers=1, say=said.append, keep=False, judge=False)
    assert r["left_out_commands"] and any(all(x in line for x in r["left_out_commands"]) for line in said)
    assert said[-1].strip() == "해 보지 못한 명령: tune", "not those that are left out on purpose"
    # the last line, for a result with everything in it
    own = tmp_path / "engine/games/cards/levels"
    own.mkdir(parents=True)
    for name in ("room_1.deck", "room_2.deck", "room_3.deck"):
        (own / name).write_text("", encoding="utf-8")
    monkeypatch.setattr(remote, "ROOT", tmp_path / "engine")
    r = {"game": "cards", "not_replayable": ["crash:12ab34cd (room_1): the rules fail when the level is opened with seed 5: x): y"],
         "episodes": 60, "build": "b7", "time_up": {"seconds": 90.0, "asked_for": 300}, "rules_changed": True, "unplayed_levels": ["attic", "cellar"],
         "known": [{"id": "h001", "status": "candidate"}, {"id": "h004", "status": "dismissed"}, {"id": "h005", "status": "promoted"}],
         "unread_levels": ["theirs: not one of this game's", "room_3.deck: 'utf-8' codec can't decode byte 0xb9", "room_2: level needs exactly one P",
                           "cards_9: level needs exactly one P"],
         "unusable_invariants": ["invariants.json 'a': needs a name"], "blind_rules": [{"rule": "c", "no_value": ["player.hpp"]}],
         "invariant_errors": [f"3 of 60 plays were {hunt.TOO_LARGE}", "b: KeyError: 'x'", "b: TypeError: y", "c: KeyError: 'x'"],
         "left_out_commands": ["press (cell: any int)", "undo (skip_commands)", "win (developer tools only)", "name (text: any str)"],
         "never_taken": [{"command": "deal", "why": "not your turn"}],
         "judged": {"asked": 3, "unreadable": 1, "failed": "한도에 닿음", "not_shown": ["too much changes", "x"]}}
    want = ["녹화가 없어 후보로 남기지 못한 문제 1개: crash:12ab34cd (room_1)", "이미 아는 문제 2개가 다시 걸림: h001, h005",
            "시간(90초)이 다 되어 300판 가운데 60판만 해 봄", "도는 동안 규칙이 바뀜: 이 결과는 바뀌기 전 빌드 b7의 것",
            "열지 못한 레벨: room_3, room_2, cards_9", "한 번도 해 보지 않은 레벨 2개: attic, cellar",
            "너무 커서 판정식을 보지 못한 판이 있음", "판정식 문제 3개", "해 보지 못한 명령: press, name", "게임이 한 번도 받지 않은 명령: deal",
            "AI가 2판만 읽음: 한도에 닿음", "AI의 답을 알아볼 수 없던 판 1개", "AI에게 보여 주지 못한 판 2개"]
    assert hunt.unsaid(r) == want
    assert hunt.unsaid(r, why=True) == [*want[:9], want[9] + " (not your turn)", *want[10:12], want[12] + " (too much changes)"]
    assert hunt.unsaid({"judged": {"asked": 1, "unreadable": 1, "failed": "x", "not_shown": []}}) == ["AI가 읽지 못함: x", "AI의 답을 알아볼 수 없던 판 1개"]
    theirs = {"unread_levels": ["theirs: not one of this game's"]}
    assert hunt.unsaid({"game": "cards", **theirs}) == [], "a home has the levels of other games in it"
    assert hunt.unsaid({"game": "chess", **theirs}) == ["열지 못한 레벨: theirs"], "a game without a folder for them has its own there"
    # and the window, which keeps that line alone
    sent = []
    h = play.Hunts(SimpleNamespace(name="cards"), tmp_path, sent.append)
    for more, first in ((r, "60판, 새 후보 0개"), ({**r, "not_replayable": []}, "60판, 새로 찾은 것 없음")):
        monkeypatch.setattr(hunt, "hunt", lambda *a, more=more, **k: {"stopped": False, "new": [], **more})
        h.do("start")
        h.thread.join(30)
        assert sent[-3]["state"] == "done" and sent[-3]["text"] == ". ".join([first, *want[first.endswith("없음"):]])


def test_a_hunt_of_no_rounds_or_no_ticks_is_refused_in_a_sentence(home, capsys):
    """(No rounds, or a negative number of workers, ended in a traceback, no ticks in a hunt that had found nothing.)"""
    for words in (["--episodes", "0"], ["--episodes", "-3"], ["--ticks", "0"], ["--ticks", "-5"], ["--workers", "-1"]):
        with pytest.raises(SystemExit) as no:
            hunt.main(["tilerun", "--home", str(home), *words])
        said = capsys.readouterr().err
        assert no.value.code == 2 and "error: --episodes" in said.splitlines()[-1], (words, said)


@pytest.mark.parametrize("console", ["cp1252", "cp949"])
def test_the_command_line_speaks_on_any_console(home, console):
    """A pipe has the system's code page: one of them cannot write Korean, the other not "Forêt"."""
    shutil.copy(home / "levels/tilerun_1.txt", home / "levels/Forêt 1.txt")
    (home / "regression").mkdir()       # (a rule that every play breaks: there is a candidate to be listed)
    (home / "regression/up.json").write_text(json.dumps({"name": "up", "assertion": NEVER_UP["assertion"]}), encoding="utf-8")

    def run(*more) -> str:
        r = subprocess.run([sys.executable, "-m", "dive.hunt", "tilerun", "--home", str(home), "--episodes", "4", "--ticks", "200", "--workers", "1",
                            "--level", "Forêt 1", "--no-judge", *more], capture_output=True, cwd=ROOT, timeout=120,
                           env={**os.environ, "PYTHONIOENCODING": console, "PYTHONUTF8": "0", "PYTHONPATH": str(ROOT)})
        assert r.returncode == 0, r.stderr.decode(console, "replace")
        return r.stdout.decode(console)
    assert "h001" in run() and "regression:up" in run("--list")
    (home / "candidates/h001.json").unlink()
    found = json.loads(run("--json").splitlines()[-1])
    assert found["new"][0]["level"] == "Forêt 1" and found["new"][0]["rule"] == "regression:up"


def test_a_regression_test_of_another_game_is_not_this_games_rule(home):
    (home / "regression").mkdir()
    for name, more in (("mine", {"report": {"game": "tilerun"}}), ("old", {"report": {}}), ("bare", {}), ("theirs", {"report": {"game": "swarm"}})):
        (home / f"regression/{name}.json").write_text(json.dumps({"name": name, "assertion": NEVER_UP["assertion"], **more}), encoding="utf-8")

    def rules(name):
        return [a["name"] for a in hunt.load_invariants(load_game(name), home)[0] if a["name"].startswith("regression:")]
    assert rules("tilerun") == ["regression:bare", "regression:mine", "regression:old"]
    assert rules("swarm") == ["regression:bare", "regression:theirs"], "a test that does not say whose it is counts everywhere"


def test_a_rule_that_reads_what_no_play_has_is_named(home):
    plays = [{"no_value": {"typo": ["player.hpp"], "late": ["world.boss"], "fine": []},
              "had_value": {"typo": ["player.x"], "late": [], "fine": ["player.x"]}},
             {"no_value": {"typo": [], "late": [], "fine": []},     # (the rule never came to read the name in this one)
              "had_value": {"typo": ["player.x"], "late": ["world.boss"], "fine": ["player.x"]}}, {}]   # (a play that crashed)
    assert hunt._blind(plays) == hunt._blind(plays[::-1]) == [{"rule": "typo", "no_value": ["player.hpp"]}]
    # in a hunt: it is said, and it is no finding. Of a regression test too, when the rules changed since it was
    # kept; but that an event did not happen is what a rule may be there for
    said, never = [], {"kind": "never", "pred": {"cmp": [{"path": "player.hpp"}, "<", 0]}}
    typo, quiet = ({"name": n, "why": "made up", "assertion": a} for n, a in (("typo", never), ("quiet", {"kind": "never", "pred": {"event": "exploded"}})))
    (home / "regression").mkdir()
    (home / "regression/old.json").write_text(json.dumps({"name": "old", "assertion": never}), encoding="utf-8")
    r = hunt.hunt(load_game("tilerun"), home, episodes=2, ticks=120, workers=1, say=said.append, keep=False, extra=[typo, quiet])
    assert sorted(b["rule"] for b in r["blind_rules"]) == ["regression:old", "typo"] and not r["by_rule"]
    assert all(b["no_value"] == ["player.hpp"] for b in r["blind_rules"])
    assert any("typo" in s and "player.hpp" in s for s in said), said


def test_a_misspelt_name_is_found_when_only_some_plays_come_to_read_it(home, in_here):
    there = {"cmp": [{"path": "player.x"}, ">", 20_000]}
    far = {"name": "far", "why": "made up", "assertion": {"kind": "never", "pred": {"and": [there, {"cmp": [{"path": "player.hpp"}, "<", 0]}]}}}
    some = {"name": "some", "why": "made up", "assertion": {"kind": "never", "pred": there}}
    r = hunt.hunt("tilerun", home, episodes=8, ticks=300, say=lambda s: None, keep=False, judge=False, extra=[far, some])
    assert list(r["by_rule"]) == ["some"] and 0 < r["by_rule"]["some"] < 8, "some of the plays came so far, and not all"
    assert r["blind_rules"] == [{"rule": "far", "no_value": ["player.hpp"]}]


def test_a_hunt_keeps_what_it_finds_as_candidates_a_person_decides(home):
    g = load_game("tilerun")
    said = []
    r = hunt.hunt(g, home, episodes=8, ticks=300, workers=2, say=said.append, extra=[NEVER_UP])
    assert r["episodes"] == 8 and r["flagged"] >= 1 and list(r["by_rule"]) == ["never_goes_up"], r
    assert r["invariants"] > 30 and not r["unusable_invariants"] and not r["invariant_errors"], "tilerun's own all hold"
    assert [c["id"] for c in r["new"]] == ["h001"] and r["new"][0]["kind"] == "invariant"
    assert any("새 후보 1개" in s for s in said)
    store = hunt.Candidates(home)
    c = store.get("h001")
    assert c["status"] == "candidate" and c["candidate"]["rule"] == "never_goes_up" and c["game"] == "tilerun"
    assert c["candidate"]["episodes_hit"] == r["by_rule"]["never_goes_up"] and "never_goes_up" in c["user_comment"]
    # it is a report: it replays on this build, ends a little after the finding, and shows it
    tick = c["candidate"]["tick"]
    assert c["trigger_tick"] <= tick + hunt.CONTEXT and all(i["tick"] < c["trigger_tick"] for i in c["input_history"])
    res = recorder.replay(c, game=g)
    assert res.divergence_tick is None and res.same_build and res.end_tick == c["trigger_tick"]
    seen = A.evaluate(NEVER_UP["assertion"], res.frames, res.world.scene, c["trigger_tick"], g)
    assert not seen["pass"] and seen["first_fail_tick"] == tick

    # what waits is not raised twice; nor what a person said is no bug (a long story of it is told once)
    c["candidate"]["detail"] = "made up for this test " * 20
    store.save(c)
    again = hunt.hunt(g, home, episodes=8, ticks=300, workers=2, say=said.append, extra=[NEVER_UP])
    known = {"rule": "never_goes_up", "id": "h001", "status": "candidate", "level": "tilerun_1", "tick": tick,
             "episodes_hit": r["by_rule"]["never_goes_up"], "detail": c["candidate"]["detail"][:200]}
    assert again["new"] == [] and again["known"] == [known] and "이미 아는 문제 1개가 다시 걸림: h001" in said[-1]
    store.dismiss("h001")
    again = hunt.hunt(g, home, episodes=8, ticks=300, workers=2, say=said.append, extra=[NEVER_UP])
    assert again["new"] == [] and again["known"] == [{**known, "status": "dismissed"}] and "h001" not in said[-1]
    # promoted: a bug report like any other
    rid = store.promote("h001")
    rep = json.loads((home / "bug_reports" / f"{rid}.json").read_text(encoding="utf-8"))
    assert rid == "r001" and rep["status"] == "open" and rep["id"] == "r001" and rep["found_by"]["rule"] == "never_goes_up"
    assert recorder.replay(rep, game=g).divergence_tick is None
    assert store.promote("h001") == "r001", "not twice"
    with pytest.raises(hunt.HuntError):
        store.get("../r001")


def test_games_as_they_are_raise_nothing(home):
    """Tilerun with its invariants, and games that have none: no play is flagged."""
    for name in ("tilerun", "swarm", "delve", "hop3d"):
        r = hunt.hunt(name, home if name == "tilerun" else ROOT, episodes=8, ticks=400, workers=2, say=lambda s: None, keep=False,
                      levels=[FIRST[name]])
        assert r["flagged"] == 0 and r["new"] == [] and not r["invariant_errors"] and not r["blind_rules"], (name, r)
    assert not (ROOT / "candidates").exists() or not list((ROOT / "candidates").glob("h*.json"))


class _Breaks:
    """A world whose rules fail (or stop answering) once it has run `at` ticks."""
    at, how = 37, "runtime error (panic): index out of bounds at src/lib.rs:10"
    entities, events = {}, []

    def __init__(self):
        self.tick = 0

    def snapshot(self):
        return {"tick": 0, "entities": [{"id": 1, "kind": "player"}]}

    def run(self, ticks, inputs=None, **_):
        t, self.tick = self.tick, self.tick + ticks
        if self.tick > self.at:
            self.tick = t
            raise remote.RemoteError(self.how)
        return {"hashes": [[n, "h"] for n in range(t + 1, self.tick + 1) if n % 60 == 0], "frames": []}


def test_rules_that_fail_or_stop_answering_are_found_with_the_last_good_tick(home, monkeypatch):
    g = load_game("tilerun")
    text = (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    monkeypatch.setattr(remote, "new_world", lambda *a: _Breaks())
    r = hunt.episode(g, "tilerun_1", text, 0, [[3, {"type": "move", "dir": 1}], [50, {"type": "move", "dir": 0}]], 200)
    (f,) = r["flags"]
    assert (f["kind"], f["tick"]) == ("crash", 37) and "index out of bounds" in f["detail"]
    assert f["rule"] == hunt._crash(_Breaks.how), "each way of failing is a rule of its own"
    assert r["report"]["trigger_tick"] == 37 and [i["tick"] for i in r["report"]["input_history"]] == [3]
    # the commands of the tick that fails are in the report: one tick further and it fails (M6 review)
    r = hunt.episode(g, "tilerun_1", text, 0, [[3, {"type": "move", "dir": 1}], [37, {"type": "jump", "pressed": True}], [38, {"type": "move", "dir": 0}]], 200)
    assert [i["tick"] for i in r["report"]["input_history"]] == [3, 37]
    c = hunt._candidate(hunt.Candidates(home), g, "b1", r["flags"][0], 1, 1, r["report"])
    assert [i["tick"] for i in c["input_history"]] == [3, 37] and c["trigger_tick"] == 37
    assert c["failed_ticks"] == 1 and "index out of bounds" in c["failed"] and "extra_ticks 1" in c["failed"], "as a report from a play says it"
    monkeypatch.setattr(_Breaks, "how", "the rules did not answer within 10 s (a loop that does not end)")
    r = hunt.episode(g, "tilerun_1", text, 0, [], 200)
    assert [(f["rule"], f["tick"]) for f in r["flags"]] == [("stuck", 37)]
    assert hunt._candidate(hunt.Candidates(home), g, "b1", r["flags"][0], 1, 1, r["report"])["failed_ticks"] == 1
    broken = {"rule": "never_goes_up", "kind": "invariant", "detail": "", "tick": 37}
    assert not {"failed", "failed_ticks"} & set(hunt._candidate(hunt.Candidates(home), g, "b1", broken, 1, 1, r["report"])), "there the rules went on"
    r = hunt.episode(g, "tilerun_1", text, 0, [], 200, find_stuck=False)    # the search costs minutes: once
    assert [(f["rule"], f["tick"]) for f in r["flags"]] == [("stuck", -1)] and r["report"] is None
    # late in a long play, which is run in parts: the tick is found all the same, and the hashes up to it
    monkeypatch.setattr(_Breaks, "at", 731)
    r = hunt.episode(g, "tilerun_1", text, 0, [[700, {"type": "move", "dir": 1}]], 900)
    assert [f["tick"] for f in r["flags"]] == [731] and [t for t, _ in r["report"]["state_hashes"]] == list(range(60, 731, 60))


def test_a_crash_is_named_by_what_is_written_where_it_happens(home, monkeypatch, tmp_path):
    """Two places with the same message are two crashes; one that an edit above it moved is the same."""
    monkeypatch.setattr(remote, "ROOT", tmp_path)
    lib = tmp_path / "native/games/cards/src/lib.rs"
    lib.parent.mkdir(parents=True)

    def name(source: str, line: int, n: int = 7) -> str:
        lib.write_text(source, encoding="utf-8")
        hunt._source.cache_clear()
        return hunt._crash(f"runtime error (panic): the len is {n} but the index is {n} at {Path('games/cards/src/lib.rs')}:{line}")
    rules = "fn deal() {\n    let c = deck[i];\n}\nfn play() {\n    let c = hand[i];\n}\n"
    assert name(rules, 2) == name(rules, 2, n=9) != name(rules, 5)
    assert name("// new\n\n" + rules.replace("    ", "        "), 4) == name(rules, 2)
    assert name(rules + rules, 8) != name(rules + rules, 2) == name(rules, 2), "the same line at two places, too"
    # a line that cannot be read: the place as it is told
    assert name(rules, 98) != name(rules, 99) and name(rules, 98) == name(rules, 98, n=9)
    assert hunt._crash("x at /home/a/lib.rs:5") != hunt._crash("x at /home/a/lib.rs:6")
    # no place: only a process that went without a word is told apart by what was asked of it in that tick, or by
    # the level (the last command before it, whichever that was, made one crash as many as the game has commands)
    assert hunt._crash("the level is empty", "deal") == hunt._crash("the level is empty", "play") == f"crash:{hunt._sig('the level is empty')}"
    monkeypatch.setattr(remote, "ROOT", ROOT)
    monkeypatch.setattr(remote, "new_world", lambda *a: _Breaks())
    monkeypatch.setattr(_Breaks, "how", hunt.GONE)
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    script = [[3, {"type": "move", "dir": 1}], [37, {"type": "jump", "pressed": True}], [38, {"type": "move", "dir": 0}]]
    got = [hunt.episode(g, "tilerun_1", text, 0, s, 200) for s in (script, script[:1], [])]
    names = [r["flags"][0]["rule"] for r in got]
    assert names == [hunt._crash(hunt.GONE, by) for by in ("jump", "tilerun_1", "tilerun_1")] and names[0] != names[1]


def test_a_hunt_ends_when_its_time_is_over_and_keeps_what_it_found(home, monkeypatch):
    remote.process(load_game("tilerun"))        # (built before the clock runs)
    said, t0 = [], time.time()
    r = hunt.hunt("tilerun", home, episodes=20_000, ticks=300, workers=1, say=said.append, extra=[NEVER_UP], judge=False, seconds=6)
    assert time.time() - t0 < 30 and 0 < r["episodes"] < 20_000 and r["stopped"] and r["time_up"] == {"seconds": 6, "asked_for": 20_000}
    assert [c["rule"] for c in r["new"]] == ["never_goes_up"] and hunt.Candidates(home).get("h001")
    assert f"시간(6초)이 다 되어 20000판 가운데 {r['episodes']}판만 해 봄" in said[-1]
    # in the middle of a play: a crash is told though no time is left to find its tick ...
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")

    def play(world, *late, rules=()) -> dict:
        times = iter(late)
        monkeypatch.setattr(remote, "new_world", lambda *a: world())
        monkeypatch.setattr(hunt, "_late", lambda: next(times))
        return hunt.episode(g, "tilerun_1", text, 0, [], 60, rules)
    r = play(_Breaks, False, True)
    assert [(f["rule"], f["tick"]) for f in r["flags"]] == [(hunt._crash(_Breaks.how), -1)] and r["report"] is None
    # ... and so is a rule that is broken, though not all were looked at; a play in which nothing was is none
    broken, holds = ({"name": n, "why": "", "assertion": {"kind": "always", "pred": {"cmp": [{"path": "world.tick"}, "<", most]}}} for n, most in (("a", 0), ("b", 99)))
    assert [f["rule"] for f in play(_Plays, False, False, True, rules=[broken, holds])["flags"]] == ["a"]
    with pytest.raises(hunt._TimeUp):
        play(_Plays, False, False, True, rules=[holds, broken])


def test_a_hunt_with_no_time_left_for_the_reading_says_so(home, monkeypatch, in_here):
    """Every play was played, so nothing seemed to be missing: that no model had read one was said nowhere."""
    monkeypatch.setattr(ai, "RUN", lambda *a: pytest.fail("nothing is to be asked any more"))
    ai.set_enabled(home, True)
    (home / "docs").mkdir()
    (home / "docs/spec.md").write_text("# Rules", encoding="utf-8")
    said = []
    for how, why in (({"seconds": 1e-6}, "시간이 다 되었습니다"), ({"stop": lambda: True}, "멈춤을 눌렀습니다")):
        r = hunt.hunt("tilerun", home, episodes=2, ticks=60, say=said.append, **how)
        assert r["episodes"] == 2 and not r["stopped"] and "time_up" not in r
        assert r["judged"]["failed"] == why and said[-1].strip() == f"AI가 읽지 못함: {why}"
    monkeypatch.setattr(hunt, "play_all", lambda *a, **k: [])       # (over before the first play was: there was none to be read)
    r = hunt.hunt("tilerun", home, episodes=2, ticks=60, say=said.append, seconds=1e-6)
    assert r["time_up"] and "judged" not in r


def test_a_hunt_plays_the_rules_it_began_with(home, monkeypatch):
    """The AI edits them meanwhile: the plays after it ran the new ones under the old build's name, one in
    the middle was a false crash, and an edit that did not compile ended the hunt with nothing."""
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    rules = remote.process(g).built, recorder.build_id(g)
    with monkeypatch.context() as m:
        m.setattr(remote, "source_hash", remote.source_hash)    # (a worker has these to itself: here they are put back)
        m.setattr(recorder, "build_id", recorder.build_id)
        hunt._source.cache_clear()
        hunt._init("tilerun", {"tilerun_1": text}, [NEVER_UP], hunt.player_commands(g)[0], 300, rules=rules)
        (task,) = hunt.tasks_for(["tilerun_1"], 1, 0)
        first = hunt._one(task)

        def fails(*a, **k):
            raise remote.BuildError("it does not compile")
        m.setattr(remote, "file_digest", lambda f: b"edited")
        m.setattr(remote, "build", fails)
        assert hunt._one(task) == first and [f["rule"] for f in first["flags"]] == ["never_goes_up"] and first["report"]["build_id"] == rules[1]
        m.setattr(Path, "read_text", lambda *a, **k: "edited")
        assert "edited" not in hunt._source(ROOT / "native/games/tilerun/src/lib.rs"), "a crash is named by the line as it was"
    # its workers are told which these are, and it is said of which build the result is: also when the edit came
    # while the hunt was still building them (the edited build was named, and in it nothing of this happens)
    said, ids, process = [], ["b1"], remote.process

    def edited_meanwhile(*a):
        p = process(*a)
        ids[:] = ["b2"]
        return p
    monkeypatch.setattr(remote, "process", edited_meanwhile)
    monkeypatch.setattr(recorder, "build_id", lambda *a: ids[0])
    program, an_hour_ago = Path(process(g).proc.args[0]), time.time() - 3600
    os.utime(program, (an_hour_ago, an_hour_ago))
    r = hunt.hunt(g, home, episodes=1, ticks=300, say=said.append, extra=[NEVER_UP], judge=False)
    assert r["build"] == hunt.Candidates(home).get("h001")["build_id"] == "b1"
    assert r["rules_changed"] is True and "바뀌기 전 빌드 b1의 것" in said[-1]
    assert program.stat().st_mtime > an_hour_ago + 60, "it is not the oldest one, which goes when others are built"
    assert "rules_changed" not in hunt.hunt(g, home, episodes=1, ticks=60, say=said.append, keep=False, judge=False)

    def being_written(*a):
        raise PermissionError("it is being written")
    monkeypatch.setattr(recorder, "build_id", being_written)
    assert hunt.changed(g, "b2")


def test_a_command_refused_in_a_play_is_the_players_miss(home, monkeypatch):
    g = load_game("tilerun")
    text = (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    r = hunt.episode(g, "tilerun_1", text, 0, [[3, {"type": "move", "dir": 1}], [9, {"type": "fly"}], [20, {"type": "move", "dir": 0}]], 60)
    assert r["flags"] == [] and r["ticks"] == 60 and [t for t, _ in r["played"]] == [3, 20]
    # however often: in a card or tactics game most of what a random player tries cannot be done
    good = [[t, {"type": "move", "dir": t % 3 - 1}] for t in range(0, 60, 7)]
    script = sorted([*good, *([t, {"type": "fly"}] for t in range(60))], key=lambda x: x[0])
    r = hunt.episode(g, "tilerun_1", text, 0, script, 60, deep=True)
    assert r["flags"] == [] and r["errors"] == [] and r["played"] == good, "the others of the same tick were given"
    want = remote.new_world(g, g.parse_scene(text, "tilerun_1"), 0)
    want.run(60, {t: [c] for t, c in good})
    assert r["hash"] == want.state_hash()


class _Plays:
    """A world played by this test: the player has 2 hp and is gone from tick 25 on; the same command
    given twice in one tick is refused the second time (`places`: the rules say which one that was)."""
    places = True
    entities, events = {}, []

    def __init__(self):
        self.tick = 0

    def snapshot(self, t=None):
        t = self.tick if t is None else t
        return {"tick": t, "entities": [{"id": 1, "kind": "player", "hp": 2, "alive": True}] if t < 25 else []}

    def run(self, ticks, inputs=None, **_):
        t0, self.tick = self.tick, self.tick + ticks
        skipped = [[t, c, "once a tick", n][:4 if self.places else 3] for t, cs in inputs.items() for n, c in enumerate(cs) if c in cs[:n]]
        return {"hashes": [], "events": [], "skipped": skipped,
                "frames": [{"snapshot": self.snapshot(t), "events": []} for t in range(t0, self.tick)]}

    def state_hash(self):
        return "h"


def test_only_the_command_that_was_refused_is_left_out(home, monkeypatch):
    monkeypatch.setattr(remote, "new_world", lambda *a: _Plays())
    g, text, press = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), {"type": "press", "cell": 3}
    script = [[5, press], [5, press], [9, press]]
    r = hunt.episode(g, "tilerun_1", text, 0, script, 60)
    assert r["played"] == [[5, press], [9, press]] and r["commands"] == {"press": {"taken": 2, "refused": 1, "why": "once a tick"}}
    monkeypatch.setattr(_Plays, "places", False)    # rules that do not say which: neither, as before
    assert hunt.episode(g, "tilerun_1", text, 0, script, 60)["played"] == [[9, press]]


def test_rules_that_die_while_they_check_a_command_have_crashed(home, monkeypatch):
    """The command is refused then and the play goes on. It is no refusal: a card that is not in the hand
    was looked up."""
    assert f'"{hunt.PANIC}"' in (ROOT / "native/dive_core/src/world.rs").read_text(encoding="utf-8"), "the words the rules' side has for it"
    died = hunt.PANIC + ": index out of bounds: the len is 5 but the index is 9 at games/cards/src/lib.rs:127"

    class Dies(_Plays):
        def run(self, ticks, inputs=None, **_):
            t0, r = self.tick, super().run(ticks, inputs)
            r["skipped"] = sorted(r["skipped"] + [[t, c, died, n] for t, cs in inputs.items() for n, c in enumerate(cs) if c["cell"] > 4], key=lambda e: e[0])
            return {**r, "hashes": [[t, "h"] for t in range(t0 + 1, self.tick + 1) if t % 10 == 0]}
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")

    def press(cell) -> dict:
        return {"type": "press", "cell": cell}
    script = [[5, press(1)], [5, press(1)], [20, press(9)], [20, press(2)], [31, press(8)], [50, press(3)]]
    with monkeypatch.context() as m:
        m.setattr(remote, "new_world", lambda *a: Dies())
        r = hunt.episode(g, "tilerun_1", text, 0, script, 60)
        assert hunt.episode(g, "tilerun_1", text, 0, script[:2], 60)["flags"] == [], "refused, as commands are"
    (f,) = r["flags"]
    assert (f["rule"], f["kind"], f["tick"]) == (hunt._crash(died), "crash", 20) and died in f["detail"] and '"cell": 9' in f["detail"]
    assert r["ticks"] == 60 and r["played"] == [[5, press(1)], [20, press(2)], [50, press(3)]] and r["commands"]["press"]["refused"] == 3

    def commands(rep) -> list:
        return [[i["tick"], i["cmd"]] for i in rep["input_history"]]
    assert commands(r["report"]) == r["played"], "what else is found in this play has a report without it"

    class Ends(Dies):       # (and a play that the rules end later: two ways of failing, each with its report)
        def run(self, ticks, inputs=None, **_):
            if self.tick + ticks > 45:
                raise remote.RemoteError("runtime error (panic): attempt to divide by zero at games/cards/src/lib.rs:9")
            return super().run(ticks, inputs)
    with monkeypatch.context() as m:
        m.setattr(remote, "new_world", lambda *a: Ends())
        both = hunt.episode(g, "tilerun_1", text, 0, script, 60)
    assert [(x["kind"], x["tick"]) for x in both["flags"]] == [("crash", 45), ("crash", 20)] and both["flags"][1]["rule"] == f["rule"]
    assert commands(both["report"]) == [[5, press(1)], [20, press(2)]] and commands(both["flags"][1]["report"]) == commands(f["report"])

    class Twice(Dies):      # (two commands that die at two places: each is a crash)
        def run(self, ticks, inputs=None, **_):
            r = super().run(ticks, inputs)
            return {**r, "skipped": [[t, c, why.replace(":127", ":300") if c["cell"] == 8 else why, n] for t, c, why, n in r["skipped"]]}
    with monkeypatch.context() as m:
        m.setattr(remote, "new_world", lambda *a: Twice())
        two = hunt.episode(g, "tilerun_1", text, 0, script, 60)["flags"]
    assert [x["tick"] for x in two] == [20, 31] and two[0]["rule"] == f["rule"] != two[1]["rule"]
    assert commands(two[1]["report"]) == [[5, press(1)], [20, press(2)], [31, press(8)]]
    # its candidate ends with the command that did it, not a second later without it
    monkeypatch.setattr(hunt, "play_all", lambda *a, **k: [{**r, "id": 0, "level": "tilerun_1", "seed": 0, "commands": {}}])
    (new,) = hunt.hunt(g, home, episodes=1, say=lambda s: None, judge=False)["new"]
    c = hunt.Candidates(home).get(new["id"])
    assert c["trigger_tick"] == new["tick"] == 20 and commands(c) == [[5, press(1)], [20, press(9)], [20, press(2)]]
    assert [t for t, _ in c["state_hashes"]] == [10, 20]


def test_a_play_is_asked_for_in_parts_and_without_the_crowd(home, monkeypatch, in_here):
    """The state of every tick of a whole play in one answer: gigabytes in a game of thousands of things."""
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    remote.process(g)
    monkeypatch.setattr(g, "many", ("coin",), raising=False)
    asked, run = [], remote.RemoteWorld.run

    def spy(self, ticks, inputs=None, **how):
        asked.append((ticks, how["frames"], how["frames_without"]))
        return run(self, ticks, inputs, **how)
    monkeypatch.setattr(remote.RemoteWorld, "run", spy)
    script = hunt.random_script(hunt.player_commands(g)[0], random.Random(3), 900)
    alive = {"name": "alive", "why": "", "assertion": {"kind": "never", "pred": {"cmp": [{"path": "player.hp"}, "<", 0]}}}
    coins = {"name": "coins", "why": "", "assertion": {"kind": "always", "pred": {"all": "coin", "pred": {"cmp": [{"path": "$e.y"}, ">=", 0]}}}}

    def play(*rules, **more) -> dict:
        asked.clear()
        return hunt.episode(g, "tilerun_1", text, 0, script, 900, rules, **more)
    bare = play()
    assert asked == [(300, False, ())] * 3
    r = play(alive)
    assert sum(n for n, *_ in asked) == 900 and max(n for n, *_ in asked) <= 300 and {x[1:] for x in asked} == {(True, ("coin",))}
    assert (r["hash"], r["played"], r["stats"]) == (bare["hash"], bare["played"], bare["stats"]) and r["flags"] == r["errors"] == []
    r = play(alive, coins)
    assert {x[1:] for x in asked} == {(True, ())} and r["no_value"] == {"alive": [], "coins": []}, "a rule names them"
    # many things: fewer ticks in one answer
    monkeypatch.setattr(recorder, "PART_ENTITIES", 300)
    assert play(alive, coins)["hash"] == bare["hash"] and max(n for n, *_ in asked) < 20
    # too much to keep: the rules are not asked, and that is no finding; the play and its other checks go on
    monkeypatch.setattr(recorder, "MOST_ENTITIES", 100)
    r = play(alive, NEVER_UP, deep=True)
    assert r["errors"] == [hunt.TOO_LARGE] and r["flags"] == [] and r["no_value"] == {} and (r["hash"], r["played"]) == (bare["hash"], bare["played"])
    play(alive, NEVER_UP)
    states = [with_them for _, with_them, _ in asked]
    assert states[0] and states[-3:] == [False] * 3 and states == sorted(states, reverse=True), "nor are the states asked for any longer"
    said = []
    r = hunt.hunt(g, home, episodes=2, ticks=300, say=said.append, keep=False, judge=False)
    assert r["flagged"] == 0 and r["invariant_errors"] == [f"2 of 2 plays were {hunt.TOO_LARGE}"]
    assert "판정식을 보지 못한 판이 있음" in said[-1] and "판정식 문제" not in said[-1]


def test_a_second_run_that_fails_is_a_finding_and_the_hunt_goes_on(home, monkeypatch, in_here):
    """A NaN is saved as nothing, and nothing is not taken back: it ended the hunt, and no play was named."""
    def not_taken(game, scene, snap):
        raise remote.RemoteError('field "x" is null: the rules put NaN or infinity in the state')
    monkeypatch.setattr(remote, "restore_world", not_taken)
    r = hunt.hunt("tilerun", home, episodes=6, ticks=300, say=lambda s: None, judge=False)
    assert r["episodes"] == 6 and r["by_rule"] == {"save_and_load_differs": 2}
    (new,) = r["new"]
    assert new["tick"] == 150 and "NaN or infinity" in new["detail"] and hunt.Candidates(home).get(new["id"])["seed"] == 0
    # and so is a play that cannot be played again
    g, text, made, new_world = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), [], remote.new_world

    def once(*a):
        made.append(a)
        return _Breaks() if len(made) == 2 else new_world(*a)
    monkeypatch.setattr(remote, "new_world", once)
    r = hunt.episode(g, "tilerun_1", text, 0, [], 120, deep=True)
    (f,) = r["flags"]
    assert (f["rule"], f["kind"], f["tick"]) == ("replay_differs", "replay", 120) and "index out of bounds" in f["detail"] and r["report"]


def test_a_play_that_ends_otherwise_the_second_time_is_a_finding(home, monkeypatch):
    """Rules that ask a clock, or that keep something which is not in their state."""
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")

    def world(end):
        w = _Comes()
        w.state_hash = lambda: end
        return w

    def found(first, again, loaded) -> list:
        made = iter([first, again])
        monkeypatch.setattr(remote, "new_world", lambda *a: world(next(made, "the one that is saved")))
        monkeypatch.setattr(remote, "restore_world", lambda *a: world(loaded))
        return [(f["rule"], f["tick"]) for f in hunt.episode(g, "tilerun_1", text, 0, [], 120, deep=True)["flags"]]
    assert found("a", "a", "a") == []
    assert found("a", "b", "a") == [("replay_differs", 120)] and found("a", "a", "b") == [("save_and_load_differs", 60)]


class _Forgets:
    """A world that keeps something outside its state. One that was `loaded` does not know it, and goes
    another way from tick 700 on. `refuses`: takes none of the commands it is given."""
    entities, events = {}, []

    def __init__(self, tick=0, loaded=False, refuses=False):
        self.tick, self.gold, self.loaded, self.refuses = tick, 0, loaded, refuses

    def snapshot(self):
        return {"tick": self.tick, "gold": self.gold, "lives": 3, "entities": [{"id": 3, "kind": "nest", "x": 5, "spawn_in": -self.gold}]}

    def state_hash(self):
        return json.dumps(self.snapshot())

    def run(self, ticks, inputs=None, **_):
        hashes = []
        for _ in range(ticks):
            self.gold += self.tick >= 700 and not self.loaded
            self.tick += 1
            if self.tick % 60 == 0:
                hashes.append([self.tick, self.state_hash()])
        return {"hashes": hashes, "events": [], "skipped": [[t, c, "not now", 0] for t in inputs for c in inputs[t]] if self.refuses else []}


def test_where_two_plays_part_is_told_and_all_of_the_play_is_kept(home, monkeypatch):
    """A state that was lost half way may show long after: the candidate ended a second after the loading."""
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    script = [[t, {"type": "move", "dir": 1}] for t in (3, 500, 800)]

    def play(again: dict, loaded: dict) -> tuple[dict, dict]:
        made = iter([{}, again])
        monkeypatch.setattr(remote, "new_world", lambda *a: _Forgets(**next(made, {})))
        monkeypatch.setattr(remote, "restore_world", lambda game, scene, snap: _Forgets(snap["tick"], **loaded))
        r = hunt.episode(g, "tilerun_1", text, 0, script, 900, deep=True)
        return r["flags"], r["report"]
    assert play({}, {}) == ([], None)
    (f,), rep = play({}, {"loaded": True})
    assert (f["rule"], f["tick"]) == ("save_and_load_differs", 450) and f["detail"].endswith("not saved: first at tick 701, in gold, #3 nest.spawn_in")
    c = hunt._candidate(hunt.Candidates(home), g, "b1", f, 1, 1, rep)
    assert c["trigger_tick"] == 900 and [i["tick"] for i in c["input_history"]] == [3, 500, 800] and c["candidate"]["tick"] == 450
    # a command that is refused only the second time, or only after the loading, is a difference like any other
    (f,), _ = play({"refuses": True}, {})
    assert (f["rule"], f["tick"]) == ("replay_differs", 900) and f["detail"].endswith("played again: the command of tick 3 is refused now (not now)")
    (f,), _ = play({}, {"refuses": True})
    assert (f["rule"], f["tick"]) == ("save_and_load_differs", 450) and f["detail"].endswith("not saved: the command of tick 500 is refused now (not now)")
    # what is there in only one of them has a name, too
    assert hunt._differing({"entities": [{"id": 2, "kind": "gem", "x": 1}]}, {"boss": None, "entities": [{"id": 2, "kind": "gem", "x": 1.0}, {"id": 4, "kind": "coin"}]}) \
        == ["boss", "#2 gem.x", "#4 coin (only in one of them)"]
    # very much of it is counted
    a, b = (SimpleNamespace(hashes=[], refused=[], to=lambda *a: None, w=SimpleNamespace(tick=4, state_hash=lambda s=s: str(s), snapshot=lambda s=s: {"entities": [], **s}))
            for s in ({}, {f"f{n}": n for n in range(10)}))
    assert hunt._apart(a, b, {}, 9, a, b) == ": first at tick 4, in f0, f1, f2, f3, f4, f5, f6, f7 and 2 more"


def test_whenever_the_time_is_over_what_is_known_by_then_is_told(home, monkeypatch):
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")

    def told(world) -> list:
        """What a play says when the time is over at the first look at the clock, at the second, and so on."""
        monkeypatch.setattr(remote, "new_world", lambda *a: world())
        out = []
        for n in (*range(14), 999):
            looks = iter([False] * n)
            monkeypatch.setattr(hunt, "_late", lambda looks=looks: next(looks, True))
            try:
                r = hunt.episode(g, "tilerun_1", text, 0, [], 900, deep=True)
                out.append([(f["rule"], f["tick"], f["detail"].split(": ")[-1], r["report"] is not None) for f in r["flags"]])
            except hunt._TimeUp:
                out.append(None)
        return [x for x, before in zip(out, [0, *out]) if x != before]
    crash, late = hunt._crash(_Breaks.how), " (the time was over before it could be recorded)"
    why = _Breaks.how.split(": ")[-1]
    assert told(_Breaks) == [None, [(crash, -1, why + late, False)], [(crash, 37, why + late, False)], [(crash, 37, why, True)]]
    monkeypatch.setattr(remote, "restore_world", lambda game, scene, snap: _Forgets(snap["tick"], loaded=True))
    parts = "a state saved here and loaded again goes on differently from the play that was not saved"
    assert told(_Forgets) == [None, [], [("save_and_load_differs", 450, parts, True)],
                              [("save_and_load_differs", 450, "first at tick 701, in gold, #3 nest.spawn_in", True)]]

    class Sooner(_Breaks):      # (with all the time there is: rules that come to tick 37 once, and not again)
        came = []

        def run(self, ticks, inputs=None, **_):
            r = super().run(ticks, inputs)
            self.came.append(self.tick)
            if len(self.came) > 1:
                raise remote.RemoteError(self.how)
            return r
    monkeypatch.setattr(remote, "new_world", lambda *a: Sooner())
    r = hunt.episode(g, "tilerun_1", text, 0, [], 900)
    assert [(f["rule"], f["tick"]) for f in r["flags"]] == [(crash, 37)] and r["report"] is None
    assert r["flags"][0]["detail"].endswith(f"{why} (played again they failed sooner: there is no recording of it)")


def test_what_happened_while_the_level_was_set_up_goes_into_the_report(home, monkeypatch):
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    monkeypatch.setattr(remote, "new_world", lambda *a: _Breaks())
    assert "setup_events" not in hunt.episode(g, "tilerun_1", text, 0, [], 60)["report"]
    dealt = [{"type": "dealt", "tick": 0, "cards": [3, 1]}]
    monkeypatch.setattr(_Breaks, "events", dealt)
    assert hunt.episode(g, "tilerun_1", text, 0, [], 60)["report"]["setup_events"] == dealt


def test_a_rule_broken_by_nobody_being_there_says_so(home, monkeypatch):
    """A comparison with nothing is false: "always player.hp >= 0" fails when the player is gone."""
    monkeypatch.setattr(remote, "new_world", lambda *a: _Plays())
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")

    def found(kind, *cmp, why="made up for this test") -> list:
        a = {"name": "r", "why": why, "assertion": {"kind": kind, "pred": {"cmp": list(cmp)}}}
        r = hunt.episode(g, "tilerun_1", text, 0, [], 60, [a])
        assert r["errors"] == []
        return [(f["tick"], f["detail"]) for f in r["flags"]]
    hp = {"path": "player.hp"}
    assert found("always", hp, ">=", 0) == [(25, "made up for this test; player.hp had no value at this tick (no player)")]
    assert found("never", hp, "<", 0) == [], "the form the guide gives does not trip over it"
    assert found("always", hp, ">=", 3) == [(0, "made up for this test")], "broken by a value: nothing to add"
    assert found("always", {"path": "e:7.hp"}, ">", 0, why="") == [(0, "e:7.hp had no value at this tick (no entity 7)")]
    assert found("always", {"path": "player.mana"}, ">", 0, why="") == [(0, "player.mana had no value at this tick")]
    assert found("always", {"prev": "player.hp"}, ">", 0, why="") == [(0, "player.hp had no value 1 tick before (the play begins here)")]
    assert found("always", {"delta": "player.hp", "window": 0}, "==", 0, why="") == [(25, "player.hp had no value at this tick (no player)")]
    guide = (ROOT / "docs/dev/hunting.md").read_text(encoding="utf-8").split("```json", 1)[1].split("```", 1)[0]
    (example,) = json.loads(guide)["invariants"]
    assert hunt.episode(g, "tilerun_1", text, 0, [], 60, [example])["flags"] == [], "and the guide's own example"


def test_a_world_that_opens_with_one_seed_and_not_with_another_is_a_finding(home, monkeypatch):
    """(The hunt opens every level once, with seed 0; a play that then cannot start must not end it.)"""
    def fails(*a):
        raise remote.RemoteError("runtime error (panic): index out of bounds at src/lib.rs:10")
    monkeypatch.setattr(remote, "new_world", fails)
    r = hunt.episode(load_game("tilerun"), "tilerun_1", (home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), 7, [], 60)
    (f,) = r["flags"]
    assert f["kind"] == "crash" and "seed 7" in f["detail"] and "index out of bounds" in f["detail"]
    assert r["report"] is None and r["commands"] == {} and r["ticks"] == 0


def test_the_launcher_runs_the_hunt_for_the_window(home, monkeypatch):
    g = load_game("tilerun")
    sent = []
    h = play.Hunts(g, home, sent.append)
    monkeypatch.setattr(play.Hunts, "EPISODES", 6)
    h.do("start")
    h.thread.join(120)
    assert sent[0]["t"] == "hunt" and sent[0]["state"] == "running"
    assert sent[-2]["state"] == "done" and "6판" in sent[-2]["text"] and "새로 찾은 것 없음" in sent[-2]["text"]
    assert sent[-1] == {"t": "reports"}
    # a candidate's two buttons
    hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=lambda s: None, extra=[NEVER_UP])
    sent.clear()
    h.decide("h001", "promote")
    assert "h001 → 리포트 r001" in sent[0]["text"] and sent[1] == {"t": "reports"}
    h.decide("h009", "dismiss")
    assert "no candidate" in sent[2]["text"]


def test_the_gateway_hunts_and_promotes(home, monkeypatch):
    """hunt_bugs runs the same hunt for the AI; a candidate it looks into becomes a report."""
    import dive.gateway.server as D
    monkeypatch.setattr(D, "HOME", home)
    monkeypatch.setattr(D, "GAME", "tilerun")
    r = D.hunt_bugs(episodes=6)
    assert r["ok"] and r["episodes"] == 6 and r["new"] == [] and r["invariants"] > 30, r
    assert D.promote_candidate("h001")["error"] == "NO_SUCH_CANDIDATE"
    hunt.hunt("tilerun", home, episodes=6, ticks=300, workers=2, say=lambda s: None, extra=[NEVER_UP])
    assert D.promote_candidate("h001") == {"ok": True, "report_id": "r001"}


def test_the_window_lists_candidates_and_asks_the_launcher(home):
    if os.name != "nt" and not os.environ.get("DISPLAY"):
        pytest.skip("no display")
    g = load_game("tilerun")
    level = home / "levels/tilerun_1.txt"
    base = play.command(g, level, home, 0) + ["--ticks", "5", "--mute"]
    ins = home / "in.json"
    ins.write_text("[]", encoding="utf-8")

    def shot(name, lines):
        ctl = home / f"{name}.jsonl"
        ctl.write_text("".join(json.dumps(x, ensure_ascii=False) + "\n" for x in lines), encoding="utf-8")
        out = home / f"{name}.png"
        r = subprocess.run(base + ["--inputs", str(ins), "--screenshot", str(out), "--control", str(ctl)],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180)
        assert r.returncode == 0, r.stderr
        return out.with_name(f"{name}_tools.png").read_bytes(), [json.loads(x) for x in r.stdout.splitlines() if x.startswith("{")]

    done = {"t": "hunt", "state": "done", "text": "6판, 새 후보 1개"}
    none, asked = shot("none", [done])
    assert asked == []
    hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=lambda s: None, extra=[NEVER_UP])
    one, asked = shot("one", [done])
    assert one != none and asked == [], "the report list opens with the candidate in it"
    _, asked = shot("do", [done, {"t": "do_candidate", "id": "h001", "do": "dismiss"}, {"t": "do_hunt", "do": "start"}])
    assert asked == [{"t": "candidate", "id": "h001", "do": "dismiss"}, {"t": "hunt", "do": "start"}]
    hunt.Candidates(home).dismiss("h001")
    _, asked = shot("gone", [done, {"t": "do_candidate", "id": "h001", "do": "promote"}])
    assert asked == [], "a decided candidate is not listed: nothing to ask"
    shutil.copy(home / "one_tools.png", home / "keep.png")


def test_a_hunt_asks_again_of_a_decided_rule_that_has_another_number(home, monkeypatch):
    build = ["b1"]
    monkeypatch.setattr(recorder, "build_id", lambda *a: build[0])

    def new(n: int) -> list[str]:
        rule = {"name": "never_goes_up", "why": "made up", "assertion": {"kind": "never", "pred": {"cmp": [{"path": "player.vy"}, "<", n]}}}
        return [c["id"] for c in hunt.hunt(load_game("tilerun"), home, episodes=1, ticks=300, say=lambda s: None, extra=[rule], judge=False)["new"] if c["rule"] == "never_goes_up"]
    first = new(0)
    hunt.Candidates(home).dismiss(first[0])
    build[0] = "b2"
    assert (len(first), new(0), len(new(5))) == (1, [], 1)


def test_what_was_decided_is_not_raised_again_where_it_still_says_something(home):
    """(M6 review) One dismissed crash hid every later crash; a dismissed invariant stayed dismissed
    after it was rewritten."""
    store = hunt.Candidates(home)
    base = {"game": "tilerun", "level": {"name": "l", "text": ""}}

    def keep(rule, kind, build, status, sig=None):
        cid = store.reserve()
        store.save(dict(base, id=cid, status=status, candidate={"rule": rule, "kind": kind, "build": build, **({"sig": sig} if sig else {})}))
        return cid
    a, b = keep("crash:aaaa", "crash", "b1", "dismissed"), keep("inv", "invariant", "b1", "dismissed", sig="says1")
    assert a != b, "an id is taken when it is given"
    keep("stuck", "stuck", "b1", "candidate")
    keep("ai:l#3.0", "judged", "b1", "dismissed")
    keep("old", "invariant", "b1", "promoted")
    assert set(store.known("tilerun", "b1")) == {"crash:aaaa", "inv", "stuck", "ai:l#3.0", "old"}, "in its own build: all of it"
    # another build: the crash and the promoted one may come again; what waits and what a person called no bug do not
    assert set(store.known("tilerun", "b2", {"inv": "says1"})) == {"inv", "stuck", "ai:l#3.0"}
    assert set(store.known("tilerun", "b2", {"inv": "says2"})) == {"stuck", "ai:l#3.0"}, "the invariant was rewritten: it is asked again"
    # rewritten is also what has another number in it; what an older build kept of a rule did not tell those apart
    speed = lambda n: {"kind": "never", "pred": {"cmp": [{"path": "player.vx"}, ">", n]}}
    keep("fast", "invariant", "b1", "dismissed", sig=hunt.says(speed(500)))
    keep("older", "invariant", "b1", "dismissed", sig=hunt._sig(json.dumps(speed(500), sort_keys=True)))
    asked = lambda n: {"fast", "older"} - store.known("tilerun", "b2", {"fast": hunt.says(speed(n)), "older": hunt.says(speed(n))}).keys()
    assert (asked(500), asked(900)) == (set(), {"fast"})
    assert hunt.says(speed(500)) != hunt.says(speed(900))
    assert store.known("delve", "b1") == {}
    # of several that a rule has, the one that waits is named: it can still be looked into
    waits = keep("crash:aaaa", "crash", "b1", "candidate")
    keep("crash:aaaa", "crash", "b1", "dismissed")
    assert store.known("tilerun", "b1")["crash:aaaa"]["id"] == waits != a and store.known("tilerun", "b1")["inv"]["id"] == b
    # a promoted report takes an id nobody else can get, and is whole when it appears
    (home / "bug_reports").mkdir(exist_ok=True)
    (home / "bug_reports/r001.json").write_text("{}", encoding="utf-8")
    assert store.promote(b) == "r002" and json.loads((home / "bug_reports/r002.json").read_text(encoding="utf-8"))["id"] == "r002"
    assert not list((home / "bug_reports").glob("*.tmp"))
