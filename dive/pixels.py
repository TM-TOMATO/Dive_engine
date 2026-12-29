"""Pixel art as text: games/<game>/**/*.pixels -> a PNG sprite sheet beside it (same name, .png).

Any agent can draw or fix a sprite by editing text, and the play window shows it at once: its
launcher (dive.play.Watcher) converts a changed .pixels file and the window reloads the image.

    // a comment
    palette
    k #1b1f2a          one character, then #rrggbb or #rrggbbaa (or "clear")
    b #5aaaff
    frame              each frame is a grid of palette characters; all frames the same size
    ..kk..
    .kbbk.
    frame
    ...

'.' is a clear pixel, unless the palette says otherwise: write it for every clear one. (A space inside
a row is clear too, but spaces at a row's end and rows of spaces do not count.) Frames go left to right
in the sheet, so look.json's sprite "frame" is the grid's [width, height] and frame n is the n-th grid
(from 0).

    uv run python -m dive.pixels games/delve        converts every .pixels file under the folder
"""

from __future__ import annotations

import struct
import sys
import zlib
from pathlib import Path


class PixelsError(ValueError):
    pass


def parse(text: str, name: str = "pixels") -> tuple[int, int, bytes]:
    """-> (sheet width, height, RGBA bytes)."""
    palette: dict[str, tuple[int, int, int, int]] = {".": (0, 0, 0, 0), " ": (0, 0, 0, 0)}
    frames: list[list[str]] = []
    mode = None
    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.rstrip()
        if not line.strip() or line.lstrip().startswith("//"):
            continue
        word = line.strip().lower()
        if word in ("palette", "frame"):
            mode = word
            if word == "frame":
                frames.append([])
            continue
        if mode == "palette":
            parts = line.split()
            if len(parts) != 2 or len(parts[0]) != 1:
                raise PixelsError(f"{name}:{n}: a palette line is one character and a colour: k #1b1f2a")
            palette[parts[0]] = _colour(parts[1], f"{name}:{n}")
        elif mode == "frame":
            frames[-1].append(line)
        else:
            raise PixelsError(f"{name}:{n}: write 'palette' or 'frame' first")
    frames = [f for f in frames if f]
    if not frames:
        raise PixelsError(f"{name}: no frame")
    h, w = len(frames[0]), max(len(r) for r in frames[0])
    for i, f in enumerate(frames):
        if len(f) != h or any(len(r) != w for r in f):
            sizes = sorted({len(r) for r in f})
            raise PixelsError(f"{name}: frame {i} is {sizes} wide and {len(f)} tall; every row of every frame "
                              f"must be {w} wide and every frame {h} tall (like frame 0). Write '.' for clear pixels: "
                              "spaces at a row's end do not count")
    out = bytearray()
    for y in range(h):
        for f in frames:
            for x, ch in enumerate(f[y]):
                if ch not in palette:
                    raise PixelsError(f"{name}: frame {frames.index(f)} row {y} column {x}: {ch!r} is not in the palette")
                out += bytes(palette[ch])
    return w * len(frames), h, bytes(out)


def _colour(s: str, where: str) -> tuple[int, int, int, int]:
    if s.lower() == "clear":
        return (0, 0, 0, 0)
    h = s[1:] if s.startswith("#") else ""
    try:
        if len(h) in (6, 8):
            v = bytes.fromhex(h)
            return (v[0], v[1], v[2], v[3] if len(v) == 4 else 255)
    except ValueError:
        pass
    raise PixelsError(f"{where}: colour {s!r} must be #rrggbb, #rrggbbaa or clear")


def png(w: int, h: int, rgba: bytes) -> bytes:
    raw = b"".join(b"\x00" + rgba[y * w * 4:(y + 1) * w * 4] for y in range(h))

    def chunk(t: bytes, d: bytes) -> bytes:
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def _same(old: bytes, new: bytes) -> bool:
    """Whether two files of png() show the same picture. The zlib of another system packs the same points into other bytes, and
    a picture in the repository is not to change from one computer to the next."""
    try:
        return old == new or (old[:33] == new[:33] and zlib.decompress(old[41:-16]) == zlib.decompress(new[41:-16]))
    except zlib.error:
        return False


def convert(path: Path) -> Path:
    """path.pixels -> path.png (written only when the picture differs, so watchers see real changes)."""
    try:
        text = path.read_text(encoding="utf-8-sig")
    except UnicodeDecodeError as e:
        raise PixelsError(f"{path.name}: not UTF-8 text (byte {e.start + 1}): save the file as UTF-8") from None
    w, h, rgba = parse(text, path.name)
    out = path.with_suffix(".png")
    data = png(w, h, rgba)
    if not out.exists() or not _same(out.read_bytes(), data):
        out.write_bytes(data)
    return out


def convert_all(folder: Path) -> list[str]:
    """Every .pixels file under folder; returns the errors (the rest are converted)."""
    errors = []
    for p in sorted(Path(folder).rglob("*.pixels")):
        try:
            convert(p)
        except (OSError, PixelsError) as e:
            errors.append(str(e))
    return errors


if __name__ == "__main__":
    errs = [e for d in (sys.argv[1:] or ["games"]) for e in convert_all(Path(d))]
    for e in errs:
        print(e, file=sys.stderr)
    sys.exit(1 if errs else 0)
