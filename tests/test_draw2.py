"""Drawing, part 2 (M4-4): drawing into a picture, a multiply blend and shaders, checked by the
pixels the real window draws. The drawing is given by a control message in place of the game's."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_swarm import LEVEL, ROOT, _pixels  # noqa: E402

pytestmark = pytest.mark.skipif(
    (shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir())
    or (os.name != "nt" and not os.environ.get("DISPLAY")), reason="needs the Rust toolchain and a display")

FILL = {"op": "rect", "l": "screen", "x": 0, "y": 0, "w": 960, "h": 540, "c": "#c86432"}


def shot(tmp_path: Path, ops: list[dict]) -> tuple:
    sys.path.insert(0, str(ROOT))
    from dive import load_game, play
    ctl, ins, out = tmp_path / "ctl.jsonl", tmp_path / "in.json", tmp_path / "out.png"
    ctl.write_text(json.dumps({"t": "do_canvas", "ops": ops}), encoding="utf-8")
    ins.write_text("[]", encoding="utf-8")
    cmd = play.command(load_game("swarm"), LEVEL, tmp_path) + ["--inputs", str(ins), "--ticks", "30", "--screenshot", str(out),
                                                                "--no-tools", "--control", str(ctl)]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=900, encoding="utf-8", errors="replace",
                       env=dict(os.environ, DIVE_BACKEND="rust"))
    assert r.returncode == 0, r.stderr[-2000:]
    w, h, px = _pixels(out)
    assert (w, h) == (960, 540)

    def at(x: int, y: int) -> tuple[int, int, int]:
        i = (y * w + x) * 4
        return px[i], px[i + 1], px[i + 2]
    return at, r.stderr


def near(a, b, by: int = 3) -> bool:
    return all(abs(x - y) <= by for x, y in zip(a, b))


def test_a_picture_drawn_into_a_multiply_blend_and_a_shader(tmp_path):
    at, err = shot(tmp_path, [
        {"op": "shader", "name": "grade", "code": "fn effect(p: Px) -> vec4<f32> { return vec4<f32>(u.v.x, p.at.x, u.size.y / 1080.0, 1.0); }"},
        {"op": "shader", "name": "broken", "code": "fn effect(p: Px) -> vec4<f32> { return nothing(p.uv); }"},
        {"op": "shader", "name": "round", "code": "fn effect(p: Px) -> vec4<f32> { var c = vec4<f32>(0.0); for (var i = 0; i < 4; i++) { c += pixel(p.uv); } return c; }"},
        {"op": "target", "name": "t", "w": 64, "h": 64, "clear": "#0000ff", "smooth": False},
        {"op": "circle", "l": "over", "into": "t", "x": 32, "y": 32, "r": 20, "c": "#ff0000"},
        # (inside a picture too: half grey times the red)
        {"op": "rect", "l": "over", "into": "t", "b": "multiply", "x": 32, "y": 0, "w": 32, "h": 64, "c": "#808080"},
        FILL,
        {"op": "sprite", "l": "screen", "x": 100, "y": 100, "image": "@t", "size": [128, 128]},
        {"op": "rect", "l": "screen", "b": "multiply", "x": 300, "y": 20, "w": 100, "h": 100, "c": "#808080"},
        {"op": "rect", "l": "screen", "b": "multiply", "x": 420, "y": 20, "w": 100, "h": 100, "c": "#00ff0080"},
        {"op": "rect", "l": "screen", "s": "grade", "sv": [0.25, 0, 0, 0], "x": 540, "y": 20, "w": 200, "h": 200, "c": "#ffffff"},
        {"op": "rect", "l": "screen", "s": "broken", "x": 760, "y": 20, "w": 50, "h": 50, "c": "#00ff00"},
        {"op": "text", "l": "screen", "x": 480, "y": 400, "text": "after", "size": 30, "c": "#ffffff"},
    ])
    assert near(at(900, 500), (200, 100, 50)), "what egui draws is as before"
    assert near(at(90, 100), (255, 0, 0)) and near(at(45, 45), (0, 0, 255)), "the picture: a red circle on blue"
    assert near(at(110, 100), (128, 0, 0)) and near(at(155, 45), (0, 0, 128)), "its right half, multiplied by grey"
    assert near(at(350, 70), (100, 50, 25)), at(350, 70)
    assert near(at(470, 70), (100, 100, 25)), "half transparent green: half way to (0, 100, 0)"
    assert near(at(640, 120), (64, 170, 128)), ("the shader: its number, where on the screen, the screen's size", at(640, 120))
    assert near(at(785, 45), (0, 255, 0)), "a broken shader: drawn without it"
    assert "broken" in err and "nothing" in err, "and named, with what is wrong"
    assert "round" in err and "cannot have a loop" in err, "a loop is refused: an endless one would stop the graphics card"
    assert any(at(x, 400) == (255, 255, 255) for x in range(440, 520)), "egui draws on after the window's own parts"


def test_the_whole_screen_through_a_shader(tmp_path):
    at, _ = shot(tmp_path, [
        {"op": "shader", "name": "mirror", "code": "fn effect(p: Px) -> vec4<f32> { return pixel(vec2<f32>(1.0 - p.uv.x, p.uv.y)); }"},
        {"op": "shader", "name": "blue", "code": "fn effect(p: Px) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 1.0, 1.0); }"},
        FILL,
        {"op": "rect", "l": "screen", "x": 0, "y": 0, "w": 480, "h": 540, "c": "#ff0000"},
        # (a part with an effect, inside the picture the screen is drawn into)
        {"op": "rect", "l": "screen", "s": "blue", "x": 0, "y": 0, "w": 100, "h": 100, "c": "#ffffff"},
        {"op": "screen_shader", "name": "mirror", "v": [0, 0, 0, 0]},
    ])
    assert near(at(700, 300), (255, 0, 0)) and near(at(200, 300), (200, 100, 50)), "left and right change places"
    assert near(at(910, 50), (0, 0, 255)), at(910, 50)
