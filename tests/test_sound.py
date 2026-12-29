"""M3-3 sound: look.json sounds and music render with the built-in synthesizer (no sound files).

The window only plays them; here they are written as WAV (`--sound NAME=out.wav`) and checked.
"""
import shutil
import struct
import subprocess
from pathlib import Path

import pytest

from dive import play

ROOT = Path(__file__).resolve().parent.parent

pytestmark = pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                                reason="needs the Rust toolchain")


def _wav(p: Path):
    b = p.read_bytes()
    assert b[:4] == b"RIFF" and b[8:16] == b"WAVEfmt "
    rate = struct.unpack_from("<I", b, 24)[0]
    n = struct.unpack_from("<I", b, 40)[0] // 2
    return rate, struct.unpack_from(f"<{n}h", b, 44)


def _render(name, out, game="delve"):
    from dive import load_game
    cmd = play.command(load_game(game), ROOT / "games" / game / "levels" / "delve_1.txt", out.parent) + [
        "--sound", f"{name}={out}"]
    return subprocess.run(cmd, capture_output=True, text=True, timeout=900)


@pytest.fixture
def rust(monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")


def test_delve_sounds_render_as_short_audible_wavs(rust, tmp_path):
    for name, secs in [("gem", 0.2), ("clear", 1.07), ("hurt", 0.22)]:
        out = tmp_path / f"{name}.wav"
        r = _render(name, out)
        assert r.returncode == 0, r.stderr[-2000:]
        rate, s = _wav(out)
        assert rate == 48000
        assert abs(len(s) / rate - secs) < 0.02, (name, len(s) / rate)
        assert max(abs(v) for v in s) > 3000, f"{name} is audible"
        assert abs(s[0]) < 500 and abs(s[-1]) < 2000, f"{name} starts and ends quiet (no click)"


def test_delve_music_loops_cleanly(rust, tmp_path):
    out = tmp_path / "music.wav"
    r = _render("music", out)
    assert r.returncode == 0, r.stderr[-2000:]
    rate, s = _wav(out)
    assert abs(len(s) / rate - 10.0) < 0.01, "32 steps at 96 bpm, 2 per beat"
    assert max(abs(v) for v in s) < 32767, "no clipping"
    # quiet at both ends, so the loop has no click
    assert abs(s[0]) < 500 and abs(s[-1]) < 500


def test_an_unknown_sound_is_named(rust, tmp_path):
    r = _render("nope", tmp_path / "x.wav")
    assert r.returncode != 0 and '"nope"' in r.stderr and "gem" in r.stderr


def test_a_recorded_sound_file_plays_at_its_gain(rust, tmp_path):
    """look.json "file": a WAV in the game folder instead of a synthesized sound (any sample rate)."""
    import json
    import math
    from dive import load_game
    game = tmp_path / "game"
    (game / "sfx").mkdir(parents=True)
    tone = [int(12000 * math.sin(i * 0.1)) for i in range(11025)]  # half a second at 22050 Hz
    data = struct.pack(f"<{len(tone)}h", *tone)
    (game / "sfx" / "voice.wav").write_bytes(
        b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, 22050, 44100, 2, 16)
        + b"data" + struct.pack("<I", len(data)) + data)
    look = {"sounds": {"voice": {"file": "sfx/voice.wav", "gain": 0.5}, "gone": {"file": "sfx/none.ogg"}},
            "music": {"file": "sfx/voice.wav", "loop": False}}
    (game / "look.json").write_text(json.dumps(look), encoding="utf-8")
    cmd = play.command(load_game("delve"), ROOT / "games" / "delve" / "levels" / "delve_1.txt", tmp_path)
    cmd[cmd.index("--look") + 1] = str(game / "look.json")

    def render(name):
        out = tmp_path / f"{name}.wav"
        return subprocess.run(cmd + ["--sound", f"{name}={out}"], capture_output=True, text=True, encoding="utf-8",
                              errors="replace", timeout=900), out

    r, out = render("voice")
    assert r.returncode == 0, r.stderr[-2000:]
    rate, s = _wav(out)
    assert rate == 48000 and abs(len(s) / rate - 0.5) < 0.01, "resampled to the output rate, same length"
    assert 5500 < max(abs(v) for v in s) < 6500, "half as loud as the file"
    r, out = render("music")
    assert r.returncode == 0 and 11000 < max(abs(v) for v in _wav(out)[1]) < 12500
    r, _ = render("gone")
    assert r.returncode != 0 and "none.ogg" in r.stderr
    # outside the game folder, or not a sound file: refused when look.json is read
    for bad in ("../secret.wav", "sfx/voice.txt"):
        (game / "look.json").write_text(json.dumps({"sounds": {"x": {"file": bad}}}), encoding="utf-8")
        r, _ = render("x")
        assert r.returncode != 0 and bad in r.stderr, r.stderr[-500:]
