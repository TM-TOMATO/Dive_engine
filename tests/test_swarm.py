"""Swarm (M3 step 3): a game of another kind (no tile grid: circles at their centres, waves, score)
works through the gateway, and the window draws it from games/swarm/look.json alone."""

from __future__ import annotations

import json
import os
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
LEVEL = ROOT / "games" / "swarm" / "levels" / "arena_1.json"

pytestmark = pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                                reason="needs the Rust toolchain")

GATEWAY = r"""
import json
from dive.gateway import server as D
out = {"levels": D.list_levels()["levels"]}
w = D.create_world("arena_1")["world_id"]
out["bad"] = D.dispatch_action(w, "aim", {"ax": 2, "ay": 0}).get("error")
assert D.dispatch_action(w, "aim", {"ax": 1, "ay": 0})["ok"]
s = D.step_simulation(w, 900, until={"event": "enemy_killed"})
out["stop"], out["counts"] = s["stop_reason"], s["event_counts"]
out["drones"] = D.query_entities(w, kind="drone")["total"]
rid = D.dump_bug_report(w, "swarm")["report_id"]
r = D.replay_bug_report(rid)
out["reproduced"], out["hashes"] = r["reproduced"], r["hashes_checked"]
print(json.dumps(out))
"""


def test_swarm_through_the_gateway(tmp_path):
    env = dict(os.environ, DIVE_GAME="swarm", DIVE_HOME=str(tmp_path), PYTHONPATH=str(ROOT))
    env.pop("DIVE_BACKEND", None)
    r = subprocess.run([sys.executable, "-c", GATEWAY], cwd=ROOT, env=env, capture_output=True, text=True, timeout=900)
    assert r.returncode == 0, r.stderr[-3000:]
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert out["levels"] == ["arena_1"], "levels are found in the game's own folder"
    assert out["bad"] == "BAD_COMMAND"
    assert out["stop"] == "condition_met" and out["counts"]["wave_started"] == 1 and out["counts"]["shot"] > 0, out
    assert out["reproduced"] and out["hashes"] > 0, out


def _pixels(p: Path) -> tuple[int, int, bytes]:
    """RGBA pixels of an 8-bit RGBA PNG (what the window saves), no Pillow."""
    data = p.read_bytes()
    pos, idat, w, h = 8, b"", 0, 0
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        if kind == b"IHDR":
            w, h = struct.unpack(">II", body[:8])
        elif kind == b"IDAT":
            idat += body
        pos += 12 + n
    raw, stride, out, prev = zlib.decompress(idat), w * 4, bytearray(), bytearray(w * 4)
    for y in range(h):
        f, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - 4] if i >= 4 else 0
            b, c = prev[i], prev[i - 4] if i >= 4 else 0
            pr = (a, b, (a + b) // 2)[f - 1] if f in (1, 2, 3) else 0
            if f == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
            line[i] = (line[i] + pr) & 255
        out += line
        prev = line
    return w, h, bytes(out)


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_window_draws_swarm_from_look_json_and_its_draw_hook(tmp_path, monkeypatch):
    """No tile grid and no client code for it: the player is a circle at its centre, the HP bar is a
    HUD widget, both in look.json's colours."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    sys.path.insert(0, str(ROOT))
    from dive import load_game, play
    ins = tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")
    out = tmp_path / "swarm.png"
    cmd = play.command(load_game("swarm"), LEVEL, tmp_path) + ["--inputs", str(ins), "--ticks", "30",
                                                                "--screenshot", str(out), "--no-tools"]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=900)
    assert r.returncode == 0, r.stderr[-2000:]
    w, h, px = _pixels(out)
    look = json.loads((ROOT / "games" / "swarm" / "look.json").read_text(encoding="utf-8"))

    def at(x: int, y: int) -> tuple[int, int, int]:
        i = (y * w + x) * 4
        return px[i], px[i + 1], px[i + 2]

    def hexrgb(s: str) -> tuple[int, int, int]:
        return int(s[1:3], 16), int(s[3:5], 16), int(s[5:7], 16)

    def near(a, b) -> bool:
        return all(abs(x - y) <= 6 for x, y in zip(a, b))

    # the player starts at the arena's centre = the window's centre (arena fits: 64000 * 0.01 * 1.5 = 960)
    assert near(at(w // 2 + 4, h // 2 + 4), hexrgb(look["kinds"]["player"]["color"])), at(w // 2 + 4, h // 2 + 4)
    # away from the player the arena is dim: the background times the light picture's own colour
    # (the game's draw code multiplies a picture it drew into over the arena)
    dim = tuple(round(b * k / 255) for b, k in zip(hexrgb(look["background"]), hexrgb("#9096b0")))
    assert near(at(5, 5), dim), (at(5, 5), dim)
    # the game's own drawing (Game::draw): a floor grid line every 4000 units = 60 px, under everything
    # (a 1 px line on a pixel boundary is spread over two pixels, so it shows as a lighter pair)
    bg = dim
    assert near(at(90, 100), bg), "between the grid lines"
    assert all(at(x, 100)[2] >= bg[2] + 4 for x in (59, 60)), [at(x, 100) for x in (58, 59, 60, 61)]
    assert "drone" not in look["kinds"], "drones are drawn by the game's code, not look.json"
    # the HP bar (full at the start) after the "HP" label, top left
    row = [at(x, 22) for x in range(30, 200)]
    assert any(near(c, hexrgb(look["hud"][0]["bar"]["color"])) for c in row), row[::10]


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_pointing_in_the_window_names_the_entity_or_the_place(tmp_path, monkeypatch):
    """The tools' pointer (Alt+click; here --point): the entity under it, else the place, in entity
    units; the game window marks it."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    sys.path.insert(0, str(ROOT))
    from dive import load_game, play
    ins = tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")

    def point(x: int, y: int, name: str):
        out = tmp_path / f"{name}.png"
        cmd = play.command(load_game("swarm"), LEVEL, tmp_path) + [
            "--inputs", str(ins), "--ticks", "30", "--screenshot", str(out), "--point", f"{x},{y}"]
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=900)
        assert r.returncode == 0, r.stderr[-2000:]
        line = next(ln for ln in r.stderr.splitlines() if ln.startswith("pointed "))
        return json.loads(line[len("pointed "):]), _pixels(out)

    # the player stands at the window's centre; 960 px across 64000 units
    got, (w, h, px) = point(482, 268, "player")
    assert got["kind"] == "player" and got["tick"] == 30 and got["screen"] == [482, 268], got
    assert abs(got["x"] - 482 / 960 * 64000) < 1 and abs(got["y"] - 268 / 960 * 64000) < 1, got
    amber = [(x, y) for y in range(h // 2 - 40, h // 2 + 40) for x in range(w // 2 - 40, w // 2 + 40)
             if all(abs(a - b) <= 8 for a, b in zip(px[(y * w + x) * 4:(y * w + x) * 4 + 3], (251, 191, 36)))]
    assert len(amber) > 20, "the mark round the pointed entity"
    got, _ = point(90, 100, "floor")
    assert "entity" not in got and "tile" not in got and abs(got["x"] - 6000) < 1, got


def test_the_developer_tools_commands_are_swarms_own_and_marked(monkeypatch):
    """What the tools' buttons send (look.json tools.tabs) are commands of the rules, marked "dev":
    recorded and replayed like any other, told apart for the AI, left out of random play."""
    from dive import load_game, remote
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("swarm")
    remote.process(g)
    lines = g.command_help().split(";\n")
    assert [("the maker's own" in ln) for ln in lines] == [False, False, False, True, True, True, True], lines

    def world():
        return remote.new_world(g, g.parse_scene(LEVEL.read_text(encoding="utf-8"), "arena_1"), 0)

    def kinds(w):
        s = w.snapshot()
        return sorted(e["kind"] for e in s["entities"] if e["kind"] in ("drone", "brute")), s

    w = world()
    w.run(5, {2: [{"type": "dev_spawn", "kind": "brute", "n": 6}]})
    got, s = kinds(w)
    assert got == ["brute"] * 6 and s["wave"] == 0, "they came in before the first wave did"
    w.run(1, {5: [{"type": "dev_wave"}]})
    got, s = kinds(w)
    assert got == [] and (s["wave"], s["drones_left"], s["brutes_left"]) == (1, 4, 0), "they are gone and wave 1 began, without its wait"
    w.run(1, {6: [{"type": "dev_wave"}]})
    assert w.snapshot()["wave"] == 2
    for bad in ({"type": "dev_spawn", "kind": "boss", "n": 1}, {"type": "dev_spawn", "kind": "drone", "n": 0},
                {"type": "dev_spawn", "kind": "drone", "n": 51}, {"type": "dev_spawn", "kind": "drone"}):
        with pytest.raises(Exception, match="dev_spawn"):
            w.validate_command(bad)
    # the same commands at the same ticks give the same play
    again = world()
    again.run(7, {2: [{"type": "dev_spawn", "kind": "brute", "n": 6}], 5: [{"type": "dev_wave"}], 6: [{"type": "dev_wave"}]})
    assert again.state_hash() == w.state_hash()
    # a play without them is what it always was: they added no state
    plain, other = world(), world()
    plain.run(60, {})
    other.run(60, {10: [{"type": "dev_heal"}]})
    assert plain.state_hash() == other.state_hash(), "healing a player at full hp changes nothing"
