"""M2 C2: the Rust world backend (dive/remote.py) behaves exactly like the Python World, and the
gateway rebuilds the Rust game when its sources change. Skipped without cargo."""

import gc
import json
import os
import shutil
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

from dive import load_game, play, recorder, remote
from dive.rng import Pcg32

ROOT = Path(__file__).resolve().parent.parent
CARGO = shutil.which("cargo") or shutil.which("cargo", path=str(Path.home() / ".cargo" / "bin"))
EXE = ".exe" if sys.platform == "win32" else ""
pytestmark = pytest.mark.skipif(CARGO is None, reason="cargo not installed")

GAMES = {
    "delve": (load_game("delve"), (ROOT / "games/delve/levels/delve_1.txt").read_text(encoding="utf-8")),
    # (a moving platform, walkers and one-way tiles: riding and carriers cross the protocol)
    "tilerun": (load_game("tilerun"), (ROOT / "tests/data/levels/ride.txt").read_text(encoding="utf-8")),
    # real-number positions: the hashes must match Python's float formatting byte for byte
    "hop3d": (load_game("hop3d"), (ROOT / "games/hop3d/levels/hop_1.json").read_text(encoding="utf-8")),
}


def _random_cmds(game: str, r: Pcg32) -> list[dict]:
    if game == "delve":
        out = [{"type": "move", "dx": r.below(3) - 1, "dy": r.below(3) - 1}] if r.below(10) == 0 else []
        return out + ([{"type": "attack", "pressed": r.below(2) == 0}] if r.below(8) == 0 else [])
    if game == "hop3d":
        out = [{"type": "move", "dx": r.below(3) - 1, "dz": r.below(3) - 1}] if r.below(12) == 0 else []
        return out + ([{"type": "jump", "pressed": r.below(2) == 0}] if r.below(6) == 0 else [])
    out = [{"type": "move", "dir": r.below(3) - 1}] if r.below(12) == 0 else []
    return out + ([{"type": "jump", "pressed": r.below(2) == 0}] if r.below(6) == 0 else [])


def _play(seed: int, ticks: int, batch: int = 1, game: str = "delve") -> recorder.Session:
    g, level = GAMES[game]
    ses = recorder.Session(g, g.parse_scene(level, "lvl"), seed)
    r = Pcg32(seed + 100)
    for t in range(0, ticks, batch):
        for c in _random_cmds(game, r):
            ses.dispatch(c)
        ses.step(batch)
    return ses


@pytest.mark.parametrize("game,batch", [("delve", 1), ("delve", 7), ("tilerun", 1), ("tilerun", 7), ("hop3d", 1), ("hop3d", 7)])
def test_rust_session_equals_python(monkeypatch, game, batch):
    monkeypatch.setenv("DIVE_BACKEND", "python")
    py = _play(3, 1300, batch, game)
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    rs = _play(3, 1300, batch, game)
    assert isinstance(rs.world, remote.RemoteWorld)
    assert rs.world.snapshot() == py.world.snapshot()
    assert rs.world.state_hash() == py.world.state_hash()
    assert list(rs.event_log) == list(py.event_log)
    assert list(rs.keyframes) == list(py.keyframes) and rs.hashes == py.hashes
    # (by this a recording knows how long it may get)
    assert rs.moved == {t: int(n) for t, n in py.moved.items()} and [*rs.moved] == [294, 594, 894, 1194] and all(rs.moved.values())


@pytest.mark.parametrize("game", ["delve", "tilerun", "hop3d"])
def test_rust_replay_frames_equal_python(monkeypatch, game):
    g = GAMES[game][0]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    rep = json.loads(json.dumps(_play(9, 1000, game=game).make_report("t", "r1")))
    rs = recorder.replay(rep, game=g, extra_ticks=40)
    assert rs.same_build and rs.hashes_checked > 0 and rs.divergence_tick is None
    monkeypatch.setenv("DIVE_BACKEND", "python")
    py = recorder.replay(rep, game=g, extra_ticks=40)
    assert rs.frames == py.frames and rs.end_tick == py.end_tick
    assert py.divergence_tick is None  # same states: the Rust recording replays on Python too


@pytest.mark.parametrize("game,bad,good", [
    ("delve", ({"type": "jump"}, {"type": "move", "dx": 2, "dy": 0}, {"type": "move", "dx": True, "dy": 0},
               {"type": "attack", "pressed": 1}, {"type": "move", "dx": 1, "dy": 0, "entity": 2}),
     {"type": "move", "dx": -1, "dy": 1, "entity": 1}),
    ("tilerun", ({"type": "attack"}, {"type": "move", "dir": 2}, {"type": "move", "dir": False},
                 {"type": "jump", "pressed": 0}, {"type": "move", "dir": 1, "entity": 2}),
     {"type": "jump", "pressed": True, "entity": 1}),
    ("hop3d", ({"type": "attack"}, {"type": "move", "dx": 2, "dz": 0}, {"type": "move", "dx": 1},
               {"type": "jump", "pressed": 0}, {"type": "move", "dx": 1, "dz": 0, "entity": 2}),
     {"type": "move", "dx": -1, "dz": 1, "entity": 1}),
])
def test_rust_rejects_bad_commands(monkeypatch, game, bad, good):
    """The commands Python's schema rejects (wrong type, value, field type, entity)."""
    g, level = GAMES[game]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    w = remote.new_world(g, g.parse_scene(level, "lvl"), 0)
    assert w.controllable() == [1]
    for c in bad:
        with pytest.raises(Exception):
            w.validate_command(c)
    w.validate_command(good)


HOT_RELOAD = r"""
import json, pathlib
from dive.gateway import server as D
src = pathlib.Path("native/games/delve/src/lib.rs")
out = {}
w = D.create_world("delve_1", seed=0)["world_id"]
D.dispatch_action(w, "move", {"dx": 1, "dy": 0})
out["v0"] = D.step_simulation(w, 2)["player"]["vel"]
src.write_text(src.read_text(encoding="utf-8").replace("pub const SPEED: i64 = 320;", "pub const SPEED: i64 = 640;"), encoding="utf-8")
w = D.create_world("delve_1", seed=0)
out["notice"] = w.get("notice", "")
D.dispatch_action(w["world_id"], "move", {"dx": 1, "dy": 0})
out["v1"] = D.step_simulation(w["world_id"], 2)["player"]["vel"]
src.write_text(src.read_text(encoding="utf-8").replace("pub const SPEED: i64 = 640;", "pub const SPEED: i64 = 640"), encoding="utf-8")
out["broken"] = D.core_status().get("notice", "")
out["create"] = D.create_world("delve_1", seed=0).get("error")
print(json.dumps(out))
"""


def test_gateway_rebuilds_rust_on_edit(tmp_path):
    code = tmp_path / "code"
    for d in ("dive", "games", "native"):
        shutil.copytree(ROOT / d, code / d, ignore=shutil.ignore_patterns("__pycache__", "target"))
    shutil.copytree(ROOT / "games/delve/levels", code / "levels")
    env = dict(os.environ, DIVE_BACKEND="rust", DIVE_GAME="delve", DIVE_HOME=str(code), PYTHONPATH=str(code),
               DIVE_INSTRUCTIONS="b", DIVE_CARGO_TARGET=str(ROOT / "native" / "target" / "test"))
    r = subprocess.run([sys.executable, "-c", HOT_RELOAD], cwd=code, env=env, capture_output=True, text=True,
                       encoding="utf-8", timeout=900)
    assert r.returncode == 0, r.stderr[-3000:]
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert out["v0"][0] == 1.2 and out["v1"][0] == 2.5  # 320 and 640 sub/tick in px (rounded)
    assert "reloaded" in out["notice"]
    assert "does not build" in out["broken"] and "lib.rs" in out["broken"]
    assert out["create"] == "BUILD_FAILED"


def test_rust_reads_levels_like_python(monkeypatch):
    """With the Rust backend the gateway shows and asserts on the map as the Rust code reads it;
    for the shipped code that is the same map Python reads."""
    for game, files in (("tilerun", [f for d in ("levels", "tests/data/levels") for f in sorted((ROOT / d).glob("*.txt"))]),
                        ("delve", sorted((ROOT / "games/delve/levels").glob("*.txt"))),
                        ("hop3d", sorted((ROOT / "games/hop3d/levels").glob("*.json")))):
        g = GAMES[game][0]
        for f in files:
            text = f.read_text(encoding="utf-8")
            monkeypatch.setenv("DIVE_BACKEND", "python")
            py = g.parse_scene(text, f.stem)
            monkeypatch.setenv("DIVE_BACKEND", "rust")
            assert g.parse_scene(text, f.stem) == py, f
    with pytest.raises(ValueError):
        GAMES["tilerun"][0].parse_scene("#Q#\n#P#\n", "bad")
    for bad in ('{"entities": [{"kind": "dragon"}]}', '{"entities": [{"kind": "player", "speed": 2}]}',
                '{"entities": []}', "not json"):
        with pytest.raises(ValueError):
            GAMES["hop3d"][0].parse_scene(bad, "bad")


DECL_DUMP = r"""
import json, sys
from dive import load_game, remote
g = load_game(sys.argv[1])
w = remote.new_world(g, g.parse_scene(open(sys.argv[2], encoding="utf-8").read(), "lvl"), 0)
for _ in range(90):
    w.step([])
print(json.dumps({
    "help": g.command_help(dev=False), "config": {k: v for k, v in g.config.items() if k != "rust"},
    "prefabs": [[k, sorted(p.tags), p.glyph, p.map_char, p.fields] for k, p in g.prefabs.items()],
    "globals": g.globals, "field_names": sorted(g.field_names()),
    "briefs": [g.brief(e) for e in w.query()],
}, sort_keys=True))
"""


@pytest.mark.parametrize("game", ["delve", "tilerun", "hop3d"])
def test_rust_declarations_equal_python_reference(game):
    """The declarations the tools show now come from the Rust build (Game::describe). For the
    shipped games they must say exactly what the frozen Python reference declares (but for the
    maker's own commands: the reference has none)."""
    level = {"delve": ROOT / "games/delve/levels/delve_1.txt", "tilerun": ROOT / "tests/data/levels/ride.txt",
             "hop3d": ROOT / "games/hop3d/levels/hop_1.json"}[game]
    out = {}
    for be in ("python", "rust"):
        env = dict(os.environ, DIVE_BACKEND=be, PYTHONPATH=str(ROOT))
        r = subprocess.run([sys.executable, "-c", DECL_DUMP, game, str(level)], capture_output=True, text=True, env=env)
        assert r.returncode == 0, r.stderr[-2000:]
        out[be] = json.loads(r.stdout)
    assert out["rust"] == out["python"]


def test_an_evaluation_run_has_none_of_the_makers_commands(tmp_path):
    """Listed and taken where games are made (marked as what they are); neither where an AI is
    measured, whose tools are to say what they always said."""
    code = ("import json, dive.gateway.server as s\n"
            "w = s.create_world('tilerun_1')['world_id']\n"
            "coin = {'type': 'dev_place', 'kind': 'coin', 'tx': 3, 'ty': 2}\n"
            "print(json.dumps([s.dispatch_action(w, 'dev_heal'), s.dispatch_action(w, 'dev_nothing'), s.dispatch_action(w, 'jump', {'pressed': True}),\n"
            "                  s.dispatch_action(w, 'jump', coin), s.dispatch_action(w, 'dev_heal', {'type': 'jump', 'pressed': True}), s.dispatch_action(w, 'jump', {'type': [1]}),\n"
            "                  s._about_game()['commands'], next(t.description for t in __import__('anyio').run(s.mcp.list_tools) if t.name == 'dispatch_action')]))")
    env = {k: v for k, v in os.environ.items() if k not in ("DIVE_INSTRUCTIONS", "TILERUN_INSTRUCTIONS", "DIVE_FEEDBACK", "DIVE_MAKING")}
    (tmp_path / "levels").mkdir()
    shutil.copy(ROOT / "levels/tilerun_1.txt", tmp_path / "levels")
    out = []
    for more in ({}, {"DIVE_INSTRUCTIONS": "e"}):
        r = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, cwd=ROOT, encoding="utf-8", timeout=600,
                           env={**env, "DIVE_GAME": "tilerun", "DIVE_BACKEND": "rust", "DIVE_HOME": str(tmp_path), "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", **more})
        assert r.returncode == 0, r.stderr[-1500:]
        out.append(json.loads(r.stdout.strip().splitlines()[-1]))
    (heal, nothing, jump, place, named, odd, about, told), (no_heal, no_nothing, jump_too, no_place, named_too, odd_too, about_less, told_less) = out
    # (what is sent counts: `params` may name another type than `action_type`)
    assert all(r["ok"] for r in (heal, jump, jump_too, place, named, named_too))
    assert all(r["error"] == "BAD_COMMAND" for r in (nothing, no_nothing, no_heal, no_place, odd, odd_too))
    # ... and they are refused in the words for a name the rules do not have
    for r, name in ((no_heal, "dev_heal"), (no_nothing, "dev_nothing"), (no_place, "dev_place")):
        assert r["hint"].startswith(f"unknown command type \"{name}\"; expected 'move' or 'jump'"), r
    for all_, less in ((about, about_less), (told, told_less)):
        assert all(f"action_type '{c}'" in all_ and c not in less for c in ("dev_heal", "dev_place", "dev_move", "dev_remove"))
        assert all_.count("[the maker's own: not in an exported game]") == 4 and "action_type 'jump'" in all_ and "action_type 'jump'" in less


def test_a_command_refused_in_the_middle_of_a_run_says_how_far_the_world_got(monkeypatch):
    """The ticks before a refused command ran: the world here is where they left it (it used to
    stay at the old tick while the rules process had moved on)."""
    g, level = GAMES["tilerun"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    w = remote.new_world(g, g.parse_scene(level, "lvl"), 0)
    good = {"type": "move", "dir": 1}
    with pytest.raises(remote.RemoteError) as e:
        w.run(10, {2: [good], 6: [{"type": "fly"}], 7: [good]})
    assert "tick 6" in str(e.value) and "the 6 ticks before it ran" in str(e.value) and "at tick 6" in str(e.value)
    assert w.tick == 6
    same = remote.new_world(g, g.parse_scene(level, "lvl"), 0)
    same.run(6, {2: [good]})
    assert w.state_hash() == same.state_hash()
    w.run(4)        # and it goes on from there
    assert w.tick == 10
    with pytest.raises(remote.RemoteError) as e:
        w.step([{"type": "fly"}])       # refused on the first tick: nothing ran, said as before
    assert "ticks before" not in str(e.value) and w.tick == 10


def test_a_report_with_a_command_the_rules_refuse_by_now_is_played_without_it(monkeypatch):
    """The fix of "this move should not be possible" is a rule that refuses it: the report that asked
    for the fix has that very move in it, and must still replay (it used to end in an error)."""
    g, _ = GAMES["delve"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    ses = _play(3, 200)
    rep = json.loads(json.dumps(ses.make_report("x", "r001")))
    assert recorder.replay(rep, game=g).refused == []
    had = {"tick": 50, "src": "human", "cmd": {"type": "fly"}}
    old = {**rep, "input_history": sorted([had, *rep["input_history"]], key=lambda r: r["tick"])}
    res = recorder.replay({**old, "build_id": "before the fix"}, game=g)
    assert [(r["tick"], r["cmd"]) for r in res.refused] == [(50, had["cmd"])] and "fly" in res.refused[0]["why"]
    assert res.divergence_tick is None and res.world.state_hash() == ses.world.state_hash(), "all the rest was played"
    res = recorder.replay(old, game=g)
    assert res.same_build and res.divergence_tick == 50, "on the build that recorded it this cannot be"


def test_the_fields_of_a_command_are_of_every_kind_a_game_may_need():
    """(Game::describe) A stick's tilt and a cell of the board as well as a direction."""
    from dive import Game, hunt
    from dive.schema import _check
    g = Game("g")
    fields = [["tilt", {"float": [-1, 1]}], ["cell", {"int": [0, 24]}], ["dir", {"enum": [-1, 1]}], ["on", "bool"]]
    remote.apply_declarations(g, {"commands": [{"type": "act", "fields": fields},
                                               {"type": "far", "fields": [["at", {"int": [0, 1_000_000]}]]},
                                               {"type": "open", "fields": [["price", "float"], ["n", "int"], ["text", "str"]]}]})
    act, price = g.commands["act"].fields, g.commands["open"].fields["price"]
    assert '"tilt": -1.0..1.0, "cell": 0..24, "dir": -1|1, "on": true|false' in g.command_help()
    assert '"price": number, "n": int, "text": string' in g.command_help()
    assert [_check("x", act["tilt"], v) is None for v in (0.35, 1, -1.0, 1.01, True, "a", None)] == [True] * 3 + [False] * 4
    assert [_check("x", act["cell"], v) is None for v in (0, 24, 25, -1, 2.0, True)] == [True] * 2 + [False] * 4
    assert [_check("x", price, v) is None for v in (1.25, 3, float("nan"), float("inf"), "1")] == [True] * 2 + [False] * 3
    # the hunt plays what says which values there are, both ends among them
    cmds, left = hunt.player_commands(g)
    assert cmds["act"]["cell"] == list(range(25)) and {-1.0, 0.0, 1.0} <= set(cmds["act"]["tilt"])
    far = cmds["far"]["at"]
    assert (far[0], far[-1], len(far)) == (0, 1_000_000, 64) and left == ["open (price: any float)"]
    # and what is none of them is said in words, not a KeyError
    for bad in ("vec2", {"int": [3]}, {"float": [2, 1]}, {"enum": []}, None):
        with pytest.raises(remote.RemoteError, match="'aim' with a field 'at' of an unknown kind"):
            remote.apply_declarations(g, {"commands": [{"type": "aim", "fields": [["at", bad]]}]})


def test_the_games_own_pause_is_part_of_the_play(monkeypatch):
    """{"type": "pause", "on": bool}, a command every game has: ticks go on and are recorded, and
    as a game leaves it nothing else moves (Game::paused in the rules says otherwise)."""
    g, level = GAMES["tilerun"]
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    move, jump = {"type": "move", "dir": 1}, {"type": "jump", "pressed": True}
    w = remote.new_world(g, g.parse_scene(level, "lvl"), 0)
    w.run(20, {2: [move]})
    before = w.snapshot()
    assert "paused" not in before
    w.run(100, {20: [{"type": "pause", "on": True}], 50: [jump]})
    now = w.snapshot()
    assert (now["tick"], now["paused"]) == (120, True)
    assert {**now, "tick": 20} == {**before, "paused": True}, "only the tick moved, and the jump was dropped"
    w.run(30, {120: [{"type": "pause", "on": False}]})
    assert "paused" not in w.snapshot() and w.tick == 150
    # the play goes on as if the 100 ticks had not been
    other = remote.new_world(g, g.parse_scene(level, "lvl"), 0)
    other.run(50, {2: [move]})
    assert {**w.snapshot(), "tick": 50} == other.snapshot()
    # the same commands at the same ticks give the same play: a report replays its pauses
    again = remote.new_world(g, g.parse_scene(level, "lvl"), 0)
    again.run(150, {2: [move], 20: [{"type": "pause", "on": True}], 50: [jump], 120: [{"type": "pause", "on": False}]})
    assert again.state_hash() == w.state_hash()
    with pytest.raises(Exception, match='"on" must be true or false'):
        w.validate_command({"type": "pause"})


def test_missing_rust_toolchain_tells_the_ai_how_to_install(monkeypatch, tmp_path):
    """No cargo: no silent fallback to the frozen Python rules. The build error says what to do."""
    monkeypatch.setenv("DIVE_CARGO_TARGET", str(tmp_path))  # no cached binary to reuse
    monkeypatch.setattr(remote.shutil, "which", lambda *a, **k: None)
    with pytest.raises(remote.BuildError, match="Rust toolchain not found.*rustup.*Desktop development with C[+]{2}.*a large download"):
        remote.build(GAMES["tilerun"][0])


def test_every_way_to_name_a_file_counts_for_the_build_id(tmp_path):
    """A raw string, a path from the crate's folder, a module's own path (and what that one includes and is
    made of), a crate that the workspace names for all of them, for one system or for the build alone."""
    files = {
        "native/Cargo.toml": '[workspace.dependencies]\ndice = { path = "dice" }\npipes = { path = "pipes" }\npack.path = "pack"\nserde = "1"\n',
        "native/dive_core/Cargo.toml": "", "native/dive_core/src/lib.rs": "", "native/dice/Cargo.toml": "", "native/dice/src/lib.rs": "",
        "native/pipes/src/lib.rs": "", "native/pack/src/lib.rs": "",
        "native/games/tale/Cargo.toml": '[dependencies]\ndice = { workspace = true }\nserde.workspace = true\n[target."cfg(windows)".dependencies]\n'
                                        'pipes.workspace = true\n[build-dependencies]\npack.workspace = true\n',
        "native/games/tale/src/lib.rs": 'const A: &str = include_str!(r"../../../../texts/raw.txt");\n'
                                        'const B: &str = include_str!(r#"../../../../texts/marked.txt"#);\n'
                                        'const C: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../texts/of_crate.txt"));\n'
                                        '#[path = "../../../../shared/words.rs"]\nmod words;\n',
        "texts/raw.txt": "", "texts/marked.txt": "", "texts/of_crate.txt": "", "texts/nobodys.txt": "",
        "shared/words.rs": 'pub const D: &str = include_str!("more.txt");\npub mod signs;\nmod runes;\n', "shared/more.txt": "",
        "shared/signs.rs": "mod old;\n", "shared/signs/old.rs": "", "shared/runes/mod.rs": "mod old;\n", "shared/runes/old.rs": "", "shared/nobodys.rs": ""}
    for name, text in files.items():
        (tmp_path / name).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / name).write_text(text, encoding="utf-8")
    game = SimpleNamespace(name="tale", config={"rust": {"dir": "native/games/tale", "package": "tale"}})
    before = remote.source_hash(game, tmp_path)
    for name, text in files.items():
        (tmp_path / name).write_text(text + "\n", encoding="utf-8")
        now = remote.source_hash(game, tmp_path)
        assert (now != before) == ("nobodys" not in name), name
        before = now
    # (while a manifest is being written the rest counts all the same)
    for half in ("[dependencies]\ndice = { work", 'dependencies = "soon"\n'):
        (tmp_path / "native/games/tale/Cargo.toml").write_text(half, encoding="utf-8")
        assert "texts/raw.txt" in {f.relative_to(tmp_path).as_posix() for f in remote.rust_sources(game, tmp_path)}


def test_another_game_in_the_workspace_is_no_part_of_a_games_build_id(tmp_path):
    """After `dive new` every report of the games that were there counted as from another build, and as not reproduced."""
    game = SimpleNamespace(name="tale", config={"rust": {"dir": "native/games/tale", "package": "tale"}})
    for f in ("native/dive_core/Cargo.toml", "native/games/tale/Cargo.toml"):
        (tmp_path / f).parent.mkdir(parents=True)
        (tmp_path / f).write_text("", encoding="utf-8")
    alone = '[workspace]\nmembers = ["dive_core", "games/tale"]\n[workspace.dependencies]\nsha2 = "0.10"\n[profile.release]\nlto = true\n'

    def build_id(manifest: str) -> str:
        (tmp_path / "native/Cargo.toml").write_text(manifest, encoding="utf-8")
        return remote.source_hash(game, tmp_path)

    was = build_id(alone)
    for old, new, same in (('"games/tale"]', '"games/tale", "games/other"]', True),
                           ('["dive_core", ', '[\n    "dive_core",\n    "games/other",\n    ', True),
                           ('"0.10"', '"0.11"', False), ("lto = true", "lto = false", False)):
        assert old in alone and (build_id(alone.replace(old, new)) == was) is same, new


def test_a_world_that_goes_while_a_request_is_under_way_holds_nobody_up(monkeypatch):
    """The garbage collector comes when it likes, here right in the middle of a request: what it takes away is
    dropped with the next one."""
    says = ('import json, sys\nops = []\nfor line in sys.stdin:\n    r = json.loads(line)\n    ops.append([r["op"], r.get("wid")])\n'
            '    print(json.dumps({"ok": True, "ops": ops}), flush=True)')
    p = remote.GameProcess(SimpleNamespace(name="any", config={}))
    p.proc = subprocess.Popen([sys.executable, "-c", says], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", bufsize=1)
    w = remote.RemoteWorld.__new__(remote.RemoteWorld)
    w.proc, w.generation, w.wid = p, p.generation, "w1"
    w.ring = w      # (as the frames of a caught error hold a world: only the collector takes it away)
    del w
    timer, answers = threading.Timer, []
    monkeypatch.setattr(threading, "Timer", lambda *a: (gc.collect(), timer(*a))[1])
    asks = threading.Thread(target=lambda: answers.extend(p.request({"op": "scene"})["ops"] for _ in range(2)), daemon=True)
    asks.start()
    asks.join(20)
    assert not asks.is_alive(), "it waits for itself"
    assert sorted(answers[1], key=str) == [["drop", "w1"], ["scene", None], ["scene", None]]
    p.close()


def test_two_that_build_the_same_rules_at_once_share_the_first_ones(monkeypatch, tmp_path):
    """After an edit the play window and the gateway build the same sources at the same time. Windows does
    not let the second put its copy over the first one's, which is running by then: it uses that one."""
    game, h = GAMES["delve"][0], "feedfacecafe"
    built = tmp_path / "built"
    built.write_bytes(b"mine")
    monkeypatch.setenv("DIVE_CARGO_TARGET", str(tmp_path))
    place = tmp_path / remote.PROFILE / f"delve-{h}{'.exe' if sys.platform == 'win32' else ''}"
    place.parent.mkdir()

    def build(*a):      # (the other one is faster)
        place.write_bytes(b"theirs")
        return built

    def held(src, dst):
        raise PermissionError(13, "in use", str(dst))

    monkeypatch.setattr(remote, "build", build)
    monkeypatch.setattr(remote.os, "replace", held)
    assert remote.GameProcess(game)._binary(h, rebuild=False).read_bytes() == b"theirs"
    assert [f.name for f in place.parent.iterdir()] == [place.name], "and leaves nothing behind"
    place.unlink()
    monkeypatch.setattr(remote, "build", lambda *a: built)
    with pytest.raises(PermissionError):    # (nobody else's there: the reason is another one)
        remote.GameProcess(game)._binary(h, rebuild=False)


# as cargo does: `build` makes a program only when it keeps none in deps/, else it is "fresh", whatever is in it
STAND_IN = r"""
import os, shutil, sys
from pathlib import Path
out, exe = Path(os.environ["CARGO_TARGET_DIR"], sys.argv[sys.argv.index("--profile") + 1]), os.environ["EXE"]
(out / "deps").mkdir(parents=True, exist_ok=True)
with open(out.parent / "asked", "a") as f:
    f.write(sys.argv[0] + " ")
if sys.argv[0] == "clean":
    (out / "deps" / exe).unlink(missing_ok=True)
else:
    if not (out / "deps" / exe).exists():
        shutil.copy(out.parent / "good", out / "deps" / exe)
    shutil.copy(out / "deps" / exe, out / exe)
"""


@pytest.fixture(scope="module")
def rules() -> tuple[str, bytes]:
    """The program of delve's rules, with the hash of the sources it is for."""
    h = remote.source_hash(GAMES["delve"][0])
    return h, remote.GameProcess(GAMES["delve"][0])._binary(h, rebuild=False).read_bytes()


@pytest.fixture
def cargo(rules, monkeypatch, tmp_path):
    """Python stands in for cargo: it runs the file of native/ that the command names. cargo(name, exe, good, profile):
    a new target folder, where building `exe` gives `good`."""
    native = tmp_path / "native"
    native.mkdir()
    for command in ("build", "clean"):
        (native / command).write_text(STAND_IN, encoding="utf-8")
    monkeypatch.setattr(remote.shutil, "which", lambda *a, **k: sys.executable)
    monkeypatch.setattr(remote, "source_hash", lambda *a: rules[0])
    monkeypatch.setattr(remote, "_native", lambda root: native)

    def at(name: str, exe: str, good: bytes, profile: str = remote.PROFILE):
        target = tmp_path / name
        (target / profile / "deps").mkdir(parents=True)
        (target / "good").write_bytes(good)
        (target / "good").chmod(0o755)
        monkeypatch.setenv("DIVE_CARGO_TARGET", str(target))
        monkeypatch.setenv("EXE", exe + EXE)
        return target / profile, lambda: (target / "asked").read_text().split()
    return at


ENDS_AT_ONCE = Path(shutil.which("where" if EXE else "sh"))      # (started with "serve")


def of_another_machine(program: bytes) -> bytes:
    """A whole one that this PC does not start."""
    at = struct.unpack_from("<I", program, 60)[0] + 4 if EXE else 18
    return program[:at] + b"\xf0\x01" + program[at + 2:]


@pytest.mark.parametrize("spoiled", ["zeros", "cut short", "cut in half", "of another machine", "ends at once"])
def test_a_program_that_was_not_on_the_disk_yet_when_the_power_went_is_built_again(cargo, rules, spoiled):
    """The copy for these sources, or what cargo keeps of it as well. No window of the game opened any more, and no
    gateway, until somebody deleted the right file."""
    h, good = rules
    bad = {"zeros": bytes(len(good)), "cut short": good[:100], "cut in half": good[:len(good) // 2],
           "of another machine": of_another_machine(good), "ends at once": ENDS_AT_ONCE.read_bytes()}[spoiled]
    for cargos_too in (False, True):
        out, asked = cargo(f"too {cargos_too}", "delve", good)
        for f in (out / f"delve-{h}{EXE}", *[out / "deps" / f"delve{EXE}"] * cargos_too):
            f.write_bytes(bad)
            f.chmod(0o755)
        p = remote.GameProcess(GAMES["delve"][0])
        p.ensure()
        assert "move" in [c["type"] for c in p.decl["commands"]]
        p.close()
        # (one that is not whole is seen before it is used, any other when it is started)
        started = spoiled in ("of another machine", "ends at once")
        assert asked() == (["clean", "build"] if started else ["build", "clean", "build"] if cargos_too else ["build"])


def test_a_program_that_is_not_whole_is_known_by_its_own_head(rules, tmp_path):
    def program(data: bytes) -> bool:
        (tmp_path / "it").write_bytes(data)
        return remote.is_program(tmp_path / "it")

    # (one of this PC, and one of Linux by hand: a head that tells of three parts of 64 bytes behind it)
    for good in (rules[1], b"\x7fELF\x02\x01" + bytes(34) + struct.pack("<Q10xHH", 64, 64, 3) + bytes(2 + 3 * 64)):
        assert program(good) and not any(program(good[:n]) for n in (0, 1, 50, 64, len(good) // 2, len(good) - 1))
    assert not program(b"MZ" + bytes(5000)) and not program(b"#!/bin/sh\n") and not remote.is_program(tmp_path / "none")


def test_a_program_that_windows_cannot_run_is_an_error_and_not_a_box_that_waits_for_ok():
    """(CI stood before "Unsupported 16-Bit Application" for as long as it may, with a program cut short.) What is
    started here has it from here."""
    child = "import ctypes; print(ctypes.windll.kernel32.GetErrorMode())"
    here = (f"import ctypes, subprocess, sys; ctypes.windll.kernel32.SetErrorMode(0); import dive.remote; "
            f"subprocess.run([sys.executable, '-c', {child!r}])")
    if EXE:
        r = subprocess.run([sys.executable, "-c", here], cwd=ROOT, capture_output=True, text=True)
        assert r.stdout.split() == ["1"], r.stderr


def test_a_bad_program_is_replaced_once_it_is_let_go_of(cargo, rules, monkeypatch):
    """(Windows holds a program for a moment after its end. The bad one stayed, and was all that was ever started.)"""
    h, good = rules
    out, asked = cargo("held", "delve", good)
    bad, tries, real = out / f"delve-{h}{EXE}", [], os.replace
    bad.write_bytes(ENDS_AT_ONCE.read_bytes())
    bad.chmod(0o755)

    def replace(src, dst):
        if Path(dst) == bad:
            tries.append(1)
            if len(tries) <= held:
                raise PermissionError(13, "in use")
        return real(src, dst)
    monkeypatch.setattr(remote.os, "replace", replace)
    p, held = remote.GameProcess(GAMES["delve"][0]), 10 ** 9
    with monkeypatch.context() as m:
        m.setattr(remote, "HELD_S", 0.2)
        with pytest.raises(remote.Crashed, match="^game process exited$"):
            p.ensure()
    assert len(tries) > 2 and not list(out.glob("*.tmp"))
    held = len(tries) + 3
    p.ensure()
    assert p.decl["commands"] and len(tries) == held + 1 and asked() == ["clean", "build"] * 2
    p.close()


def test_the_windows_program_and_an_exported_one_are_looked_at_too(cargo, rules):
    for build, exe, profile in ((play.window_binary, "dive-window", remote.PROFILE),
                                (lambda: remote._cargo_build("delve", [], "delve-play", ROOT, "h", profile="export"), "delve-play", "export")):
        out, asked = cargo(exe, exe, rules[1], profile)
        for n, bad in enumerate((bytes(5000), rules[1][:5000]), 1):
            (out / "deps" / (exe + EXE)).write_bytes(bad)
            assert build().read_bytes() == rules[1] and asked() == ["build", "clean", "build"] * n


def test_rules_that_never_run_are_built_anew_one_time_only(cargo, rules):
    """(Every call of a tool comes by here.)"""
    for name, good, says in (("a", of_another_machine(rules[1]), f"does not start: .*delve-{rules[0]}"), ("b", ENDS_AT_ONCE.read_bytes(), "^game process exited$")):
        _, asked = cargo(name, "delve", good)
        p = remote.GameProcess(GAMES["delve"][0])
        for _ in range(3):
            with pytest.raises((remote.BuildError, remote.Crashed), match=says):
                p.ensure()
        assert asked() == ["build", "clean", "build"]


@pytest.mark.parametrize("shown, ctrl_c", [("0", False), ("1", False), ("1", True)])
def test_a_build_past_its_time_or_at_ctrl_c_is_ended_with_all_that_it_started(cargo, tmp_path, monkeypatch, shown, ctrl_c):
    """With cargo alone ended, rustc went on and held the pipe: the call came back when that was done, and with a traceback.
    (shown: its progress goes to a terminal, as `dive play` and `dive export` have it. A Ctrl-C there does not reach it by
    itself on Linux: it runs in a session of its own.)"""
    monkeypatch.setenv("DIVE_BUILD_SHOW", shown)
    cargo("target", "any", b"")
    alive = tmp_path / "native" / "alive"
    rustc = "import time\nfor _ in range(600):\n    open('alive', 'a').write('.')\n    time.sleep(0.1)"
    (tmp_path / "native" / "build").write_text(f"import os, subprocess, sys, time\np = subprocess.Popen([sys.executable, '-c', {rustc!r}])\n"
                                               "while not os.path.exists('alive'):\n    time.sleep(0.05)\n"
                                               "print('Compiling', file=sys.stderr, flush=True)\np.wait()", encoding="utf-8")

    def write(line):
        raise KeyboardInterrupt
    if ctrl_c:
        monkeypatch.setattr(remote.sys, "stderr", SimpleNamespace(write=write))
    t = time.monotonic()
    with pytest.raises(KeyboardInterrupt if ctrl_c else remote.BuildError, match=None if ctrl_c else "did not finish in .* minutes and was stopped"):
        remote._cargo_build("any", [], "any", ROOT, None, timeout=60 if ctrl_c else 5)
    assert time.monotonic() - t < 40
    size = alive.stat().st_size
    time.sleep(1)
    assert alive.stat().st_size == size > 0


def test_what_cargo_does_not_say_is_said(cargo, tmp_path):
    cargo("target", "any", b"")
    (tmp_path / "native" / "build").write_text("import sys\nprint('error: linker `link.exe` not found', file=sys.stderr)\nsys.exit(101)", encoding="utf-8")
    with pytest.raises(remote.BuildError, match="^Rust build failed:\nerror: linker `link.exe` not found\nWhat is missing is .*C[+]{2}"):
        remote._cargo_build("any", [], "any", ROOT, None)


def test_a_deleted_game_and_a_program_of_zeros_with_cargo_itself(monkeypatch, tmp_path):
    """A game's folder that is gone stops the build of every other game: the line to take out is named. And cargo
    calls a program "fresh" that has nothing but zeros in it."""
    monkeypatch.setenv("DIVE_CARGO_TARGET", str(tmp_path / "target"))
    native = tmp_path / "native"
    (native / "games/one/src").mkdir(parents=True)
    (native / "games/one/src/main.rs").write_text('fn main() { println!("one") }', encoding="utf-8")
    (native / "games/one/Cargo.toml").write_text('[package]\nname = "one"\nversion = "0.1.0"\nedition = "2021"\n', encoding="utf-8")
    workspace = '[workspace]\nresolver = "2"\nmembers = [%s]\n[profile.agent]\ninherits = "dev"\n'
    (native / "Cargo.toml").write_text(workspace % '"games/one", "games/two"', encoding="utf-8")
    with pytest.raises(remote.BuildError, match='^Rust build failed:\n(.*\n)+.*take "games/two" out of its `members`'):
        remote._cargo_build("one", [], "one", tmp_path, None)
    (native / "Cargo.toml").write_text(workspace % '"games/one"', encoding="utf-8")
    exe = remote._cargo_build("one", [], "one", tmp_path, None)
    with open(exe, "r+b") as f:     # (in deps/ it is the same file by another name)
        f.write(bytes(exe.stat().st_size))
    exe = remote._cargo_build("one", [], "one", tmp_path, None)
    assert subprocess.run([str(exe)], capture_output=True, text=True).stdout.strip() == "one"


def test_relative_cargo_target_is_one_directory(monkeypatch, tmp_path):
    """cargo runs in native/ and reads binaries from the Python side: a relative DIVE_CARGO_TARGET
    must name the same directory for both (it once named two, and a stale binary was served)."""
    from dive import remote
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("DIVE_CARGO_TARGET", "rel/target")
    t = remote._target(ROOT)
    assert t.is_absolute() and t == (tmp_path / "rel" / "target").resolve()


def test_a_process_that_goes_without_a_word_has_ended_when_that_is_said():
    """It takes a moment to end. A world made in it meanwhile fails at once, and the search for the last good
    tick of a crash took that for the crash."""
    p = remote.GameProcess(SimpleNamespace(name="any", config={}))
    says = "import os, sys, time; sys.stdin.readline(); os.close(1); time.sleep(0.7); os._exit(3)"
    p.proc = subprocess.Popen([sys.executable, "-c", says], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", bufsize=1)
    with pytest.raises(remote.Crashed, match="^game process exited$"):
        p.request({"op": "describe"})
    assert p.proc.poll() == 3
    p.close()


def test_rules_that_do_not_answer_are_stopped_and_said_so(monkeypatch):
    """A loop that does not end in the rules (or a level that makes them do far too much) must not
    hold the gateway for good: past the time limit the process is stopped and the call says why."""
    monkeypatch.setenv("DIVE_RULES_TIMEOUT_S", "0.5")
    assert remote.time_limit({"op": "run", "ticks": 2000}) == pytest.approx(10.5), "many ticks get more time"
    assert remote.time_limit({"op": "draw"}) == pytest.approx(0.5)
    p = remote.GameProcess(SimpleNamespace(name="quiet", config={}))
    # reads nothing and says nothing, like rules that never come back
    p.proc = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True, encoding="utf-8", bufsize=1)
    t = time.monotonic()
    with pytest.raises(remote.RemoteError, match="did not answer within"):
        p.request({"op": "describe"})
    assert time.monotonic() - t < 8, "given up at the limit, not when the process ends"
    with pytest.raises(remote.RemoteError, match="not running"):
        p.request({"op": "describe"})
    p.close()
