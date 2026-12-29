"""Dive Engine kernel + Tilerun game module."""

import sys
import types

import pytest

from dive import Enum, Game, World, load_game, recorder, remote, rust_game
from dive import world as dive_world
from dive.lint import check_source
from dive.modules import physics_tile2d, tilemap2d


def level_files():
    """The levels every checkout has."""
    return sorted((remote.ROOT / "levels").glob("*.txt"))


def test_dive_session_report_roundtrip():
    g = load_game("tilerun")
    sc = g.parse_scene(level_files()[0].read_text(encoding="utf-8"), "tilerun_1")
    s = recorder.Session(g, sc, 4)
    s.dispatch({"type": "move", "dir": 1})
    s.step(700)
    rep = s.make_report("dive recording", "r001")
    assert rep["game"] == "tilerun" and rep["focus_entities"] == [1]
    res = recorder.replay(rep)
    assert res.same_build and res.divergence_tick is None and res.end_tick == 700
    w2 = World.from_snapshot(g, sc, s.world.snapshot())
    assert w2.state_hash() == s.world.state_hash()


def test_command_errors_are_readable():
    g = load_game("tilerun")
    w = World(g, g.parse_scene(level_files()[0].read_text(encoding="utf-8")))
    for cmd, msg in [({"type": "move", "dir": 2}, "move.dir must be -1, 0 or 1"),
                     ({"type": "jump", "pressed": 1}, "jump.pressed must be true or false"),
                     ({"type": "fly"}, "unknown command type 'fly'; expected 'move' or 'jump'$"),
                     ({"type": "dev_heal"}, "unknown command type 'dev_heal'; expected 'move' or 'jump'$"),   # (only the Rust rules have it)
                     ({"type": "move", "dir": 1, "entity": 5}, "entity 5 is not controllable")]:
        # (the class as it is now: a gateway test before this one may have read the kernel again, and what
        #  World raises is then the new class of that name, not the one this file imported)
        with pytest.raises(dive_world.CommandError, match=msg):
            w.validate_command(cmd)


def test_schema_rejects_conflicts_and_unknowns():
    g = Game("t", modules=[tilemap2d, physics_tile2d])
    g.component("a", hp=1)
    g.component("b", hp=2)
    with pytest.raises(ValueError, match="field 'hp' in both"):
        g.prefab("x", components={"a": {}, "b": {}})
    with pytest.raises(ValueError, match="unknown component"):
        g.prefab("y", components={"nope": {}})
    with pytest.raises(ValueError, match="unknown stage"):
        g.system("render")
    with pytest.raises(ValueError, match="reserved"):
        g.global_state(tick=0)
    assert Enum(-1, 0, 1).describe() == "-1, 0 or 1"


def test_a_judgement_reads_a_list_and_follows_a_player_who_is_made_again():
    """A board is a list; and the player who is gone for a while comes back as another entity."""
    from dive import assertions as A
    g = Game("g")
    g.component("at", x=0)
    g.prefab("boat", components={"at": {}}, tags=["controllable"])
    g.prefab("mine", components={"at": {}})

    def boat(i, x):
        return {i: {"id": i, "kind": "boat", "alive": True, "x": x}}
    mine = {1: {"id": 1, "kind": "mine", "alive": True, "x": 99}}
    ents = [{**mine, **boat(2, 5)}, {**mine, **boat(2, 6)}, mine, mine, {**mine, **boat(7, 40)}, {**mine, **boat(7, 41), **boat(8, 0)}]
    frames = [{"tick": t, "ents": e, "input": {}, "events": [], "world": {"tick": t, "board": [0, t, [3, 4]]}} for t, e in enumerate(ents)]

    def says(kind, a, op, b):
        r = A.evaluate({"kind": kind, "pred": {"cmp": [{"path": a}, op, b]}}, frames, None, len(frames), g)
        return r["pass"], r.get("first_fail_tick")
    assert says("always", "world.board.1", "<", 4) == (False, 4)
    assert says("always", "world.board.2.1", "==", 4) == (True, None)
    assert not says("eventually", "world.board.9", "==", 0)[0] and not says("eventually", "world.board.x", "==", 0)[0]
    assert says("never", "player.x", ">", 40) == (False, 5), "the boat that came back is the player (and not the one after it)"
    assert says("never", "player.x", "==", 99)[0] and says("never", "player.x", "==", 0)[0], "nobody else is"


def test_lint_catches_nondeterminism():
    errors, warnings = check_source("import time\nfor e in {1, 2}:\n    pass\nx = 1 / 2\ny = 0.5\n")
    assert len(errors) == 2 and len(warnings) == 2
    assert check_source("from . import consts\nx = 3 // 2\n") == ([], [])


def test_rust_rules_need_no_module_to_read_a_level():
    """A game without a map (cards, a story) has nothing a tool module could show: its levels are
    read by its rules, when it is played, when a report is made of it and when that is replayed."""
    text = (remote.ROOT / "games" / "swarm" / "levels" / "arena_1.json").read_text(encoding="utf-8")
    g = rust_game("swarm", modules=[])
    s = recorder.Session(g, g.parse_scene(text, "arena_1"), 3)
    s.step(130)
    res = recorder.replay(s.make_report("no module", "r001"), game=g)
    assert res.same_build and res.divergence_tick is None and res.hashes_checked >= 2 and res.end_tick == 130
    with pytest.raises(RuntimeError, match="no scene parser"):    # (rules in Python still have to bring one)
        Game("python_rules").parse_scene("{}")


@pytest.mark.parametrize("ext", ["json", ".", ".level.json", "", None])
def test_levels_end_in_one_ending(monkeypatch, tmp_path, ext):
    mod = types.ModuleType("games.odd")
    mod.__file__, mod.game = str(tmp_path / "__init__.py"), Game("odd", config={"level_ext": ext})
    monkeypatch.setitem(sys.modules, "games.odd", mod)
    with pytest.raises(ValueError, match="'odd': \"level_ext\" is .*one ending with its dot"):
        load_game("odd")


def test_a_script_beside_rust_rules_is_not_taken_for_rules(tmp_path, monkeypatch):
    """games/<g>/make_levels.py of a game whose rules are Rust's may read files and draw lots;
    beside rules in Python the same file is refused as before."""
    monkeypatch.setattr(remote, "process", lambda game: None)
    (tmp_path / "make_levels.py").write_text("import random\nimport sys\n", encoding="utf-8")
    both = Game("both", config={"rust": {"package": "both", "dir": "native/games/both"}})   # (Python rules with a Rust copy)
    for g in (rust_game("scripted", modules=[]), Game("ruled"), both):
        mod = types.ModuleType(f"games.{g.name}")
        mod.__file__, mod.game = str(tmp_path / "__init__.py"), g
        monkeypatch.setitem(sys.modules, f"games.{g.name}", mod)
    assert load_game("scripted").source_dir == tmp_path
    # nor is it another build when that script changes: reports made before still replay as the same
    monkeypatch.setattr(remote, "source_hash", lambda *a: "same")
    build = recorder.build_id(load_game("scripted"))
    (tmp_path / "make_levels.py").write_text("import random\nimport sys\n# more\n", encoding="utf-8")
    assert recorder.build_id(load_game("scripted")) == build
    for name in ("ruled", "both"):
        with pytest.raises(ValueError, match="make_levels.py:1: import 'random' is not allowed"):
            load_game(name)
