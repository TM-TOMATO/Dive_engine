"""Sprites (M3-2): text pixel art -> PNG (dive.pixels), the launcher converting it and reloading the
window's look when art changes, and Delve drawn with its sprites."""

from __future__ import annotations

import ctypes
import io
import json
import os
import shutil
import subprocess
import sys
import types
import zlib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests"))
from dive import pixels, play  # noqa: E402
from test_swarm import _pixels  # noqa: E402

ART = """// two frames
palette
k #102030
r #ff000080
frame
.k
kr
frame
rr
.k
"""


def test_text_art_becomes_a_sheet_of_frames(tmp_path):
    w, h, rgba = pixels.parse(ART)
    assert (w, h) == (4, 2), "frames side by side"
    px = [tuple(rgba[i:i + 4]) for i in range(0, len(rgba), 4)]
    assert px[0] == (0, 0, 0, 0) and px[1] == (16, 32, 48, 255) and px[2] == (255, 0, 0, 128)
    assert px[4:] == [(16, 32, 48, 255), (255, 0, 0, 128), (0, 0, 0, 0), (16, 32, 48, 255)]
    src = tmp_path / "a.pixels"
    src.write_text(ART, encoding="utf-8-sig")       # (as some editors on Windows save it)
    out = pixels.convert(src)
    pw, ph, back = _pixels(out)
    assert (pw, ph, back) == (4, 2, rgba), "the PNG holds the same pixels"
    m = out.stat().st_mtime_ns
    pixels.convert(src)
    assert out.stat().st_mtime_ns == m, "unchanged art does not rewrite the image"


def test_a_picture_that_another_zlib_packed_stays_as_it_is(tmp_path, monkeypatch):
    src = tmp_path / "a.pixels"
    src.write_text(ART, encoding="utf-8")
    ours, pack = pixels.convert(src).read_bytes(), zlib.compress
    monkeypatch.setattr(zlib, "compress", lambda raw, level: pack(raw, 0))
    theirs = pixels.png(*pixels.parse(ART))
    monkeypatch.undo()
    out = src.with_suffix(".png")
    assert theirs != ours
    out.write_bytes(theirs)
    assert pixels.convert(src).read_bytes() == theirs, "the same picture"
    for other in (ART.replace("#102030", "#102031"), ART.replace("kr", "rk", 1), ART + "\nframe\nk.\n.k\n"):
        assert other != ART
        src.write_text(other, encoding="utf-8")
        assert _pixels(pixels.convert(src))[2] == pixels.parse(other)[2], "another picture is written"
        out.write_bytes(theirs)
    src.write_text(ART, encoding="utf-8")
    for broken in (b"", ours[:50], ours[:41] + b"x" * 40, ours[:-20], ours[:33] + b"\0\0\0\1sRGB\0\0\0\0\0" + ours[33:]):
        out.write_bytes(broken)
        assert pixels.convert(src).read_bytes() == ours, "what is no picture of ours is written anew"


@pytest.mark.parametrize("text, words", [
    ("palette\nk #12345\nframe\nk", ["#12345"]),
    ("frame\nkk", ["'k'", "palette"]),
    ("palette\nk #000000\nframe\nkk\nk", ["frame 0", "2 wide"]),
    ("palette\nk #000000\nframe\nkk\nframe\nk", ["frame 1"]),
    ("palette\nk #000000\nframe\n k \nkkk", ["[2, 3] wide", "'.' for clear pixels"]),
    ("k #000000", ["palette' or 'frame"]),
    ("palette\n", ["no frame"]),
])
def test_mistakes_name_the_place(text, words):
    with pytest.raises(pixels.PixelsError) as e:
        pixels.parse(text, "x.pixels")
    assert all(w in str(e.value) for w in words), str(e.value)


def test_a_picture_in_another_encoding_is_named_and_the_others_are_made(tmp_path):
    (tmp_path / "a.pixels").write_bytes("// 용사\n".encode("cp949") + ART.encode())
    (tmp_path / "b.pixels").write_text(ART, encoding="utf-16")
    (tmp_path / "c.pixels").write_text("// 용사\n" + ART, encoding="utf-8")
    said = pixels.convert_all(tmp_path)
    assert [s.split(":")[0] for s in said] == ["a.pixels", "b.pixels"] and all("UTF-8" in s for s in said), said
    assert (tmp_path / "c.png").is_file() and not (tmp_path / "a.png").exists()


class _Proc:
    def __init__(self):
        self.stdin = io.StringIO()

    def poll(self):
        return None


def test_watcher_converts_art_and_reloads_the_look(tmp_path, monkeypatch):
    look = tmp_path / "game" / "look.json"
    (tmp_path / "game" / "sprites").mkdir(parents=True)
    look.write_text("{}", encoding="utf-8")
    level = tmp_path / "level.txt"
    level.write_text("x", encoding="utf-8")
    monkeypatch.setattr(play, "look_file", lambda g: look)
    monkeypatch.setattr(play.remote, "source_hash", lambda g: "same")
    proc = _Proc()
    w = play.Watcher(types.SimpleNamespace(name="game"), level, proc)
    art = tmp_path / "game" / "sprites" / "hero.pixels"
    art.write_text(ART, encoding="utf-8")
    w.check()
    assert (art.with_suffix(".png")).is_file(), "the art was converted"
    assert '"look"' in proc.stdin.getvalue(), "and the window told to reload its look"
    proc.stdin.truncate(0)
    proc.stdin.seek(0)
    art.write_text(ART.replace("frame\nrr", "frame\nr"), encoding="utf-8")  # a broken frame
    os.utime(art, ns=(art.stat().st_mtime_ns + 10**9, art.stat().st_mtime_ns + 10**9))
    w.check()
    sent = [json.loads(line) for line in proc.stdin.getvalue().splitlines()]
    assert any(m["t"] == "notice" and "그림 오류" in m["text"] and "frame 1" in m["text"] for m in sent), sent


@pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                    reason="needs the Rust toolchain")
@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_delve_draws_its_sprites(tmp_path, monkeypatch):
    """The wall tiles show their bricks (two colours of the sprite), not one flat colour."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    from dive import load_game
    assert not pixels.convert_all(ROOT / "games" / "delve")
    ins = tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")
    out = tmp_path / "delve.png"
    cmd = play.command(load_game("delve"), ROOT / "games" / "delve" / "levels" / "delve_1.txt", tmp_path) + [
        "--inputs", str(ins), "--ticks", "5", "--screenshot", str(out), "--no-tools"]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=900)
    assert r.returncode == 0, r.stderr[-2000:]
    w, h, px = _pixels(out)
    # the level is 20 x 12 tiles of 32 screen pixels, centred: its top-left wall tile at (160, 78)
    colours = {tuple(px[((78 + y) * w + 160 + x) * 4:][:3]) for y in range(32) for x in range(32)}
    assert (0x4e, 0x54, 0x68) in colours and (0x62, 0x6a, 0x82) in colours, sorted(colours)[:8]


def _screen() -> tuple[int, int, float]:
    """The main screen's own width and height in pixels, and how many of these the system takes for one of a window's."""
    if sys.platform == "win32":
        user, gdi = ctypes.windll.user32, ctypes.windll.gdi32
        dc = user.GetDC(None)
        # (DESKTOPHORZRES, DESKTOPVERTRES; HORZRES and LOGPIXELSX: a program that knows nothing of scales is told a smaller screen)
        w, h, told, dpi = (gdi.GetDeviceCaps(dc, n) for n in (118, 117, 8, 88))
        user.ReleaseDC(None, dc)
        return w, h, w / told * dpi / 96
    x = ctypes.CDLL("libX11.so.6")
    x.XOpenDisplay.restype, x.XGetDefault.restype = ctypes.c_void_p, ctypes.c_char_p
    d = ctypes.c_void_p(x.XOpenDisplay(None))
    w, h, dpi = x.XDisplayWidth(d, 0), x.XDisplayHeight(d, 0), x.XGetDefault(d, b"Xft", b"dpi")
    x.XCloseDisplay(d)
    return w, h, float(dpi or 96) / 96


@pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                    reason="needs the Rust toolchain")
@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_a_bigger_window_scales_the_game_keeping_its_shape(tmp_path, monkeypatch):
    """screen 960x540 in a 1440x900 window: 1.5 times, black bars above and below (45 px each)."""
    wide, tall, scale = _screen()
    if wide < 1440 or tall < 940 or scale != 1:     # (40: the bar with the title)
        pytest.skip(f"no room for a 1440x900 window on this screen ({wide}x{tall}, scale {scale:g})")
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    from dive import load_game
    ins = tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")
    out = tmp_path / "big.png"
    cmd = play.command(load_game("delve"), ROOT / "games" / "delve" / "levels" / "delve_1.txt", tmp_path) + [
        "--inputs", str(ins), "--ticks", "5", "--screenshot", str(out), "--no-tools", "--window", "1440x900"]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=900)
    assert r.returncode == 0, r.stderr[-2000:]
    w, h, px = _pixels(out)
    assert (w, h) == (1440, 900)

    def at(x, y):
        return tuple(px[(y * w + x) * 4:][:3])
    assert at(720, 20) == (0, 0, 0) and at(720, 880) == (0, 0, 0), "bars"
    assert at(720, 50) != (0, 0, 0), "the game starts below the bar"
    # the top-left wall tile: (160, 78) * 1.5 + the 45 px bar, 48 px wide
    colours = {at(240 + x, 162 + y) for y in range(48) for x in range(48)}
    assert (0x4e, 0x54, 0x68) in colours and (0x62, 0x6a, 0x82) in colours, sorted(colours)[:8]
