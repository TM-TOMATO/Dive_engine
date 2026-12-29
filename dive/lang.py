"""The language of the engine's own words: English, or Korean where the system or DIVE_LANG says so.

The same rule as the window's (native/dive_play/src/lang.rs): `DIVE_LANG=ko` or `DIVE_LANG=en` decides,
and without it the system's language does (Korean on a Korean system, English everywhere else).
A game's own words are the game's and are not touched.
"""

from __future__ import annotations

import os
import sys

_korean: bool | None = None


def _named(name: str | None) -> bool | None:
    n = (name or "").strip().lower()
    if n in ("", "c", "posix"):
        return None
    return n.startswith("ko")


def _system() -> bool:
    if sys.platform == "win32":
        try:
            import ctypes
            return ctypes.windll.kernel32.GetUserDefaultUILanguage() & 0x3FF == 0x12
        except Exception:  # noqa: BLE001  (no such call: English)
            return False
    for key in ("LC_ALL", "LC_MESSAGES", "LANG"):
        k = _named(os.environ.get(key))
        if k is not None:
            return k
    return False


def korean() -> bool:
    global _korean
    if _korean is None:
        k = _named(os.environ.get("DIVE_LANG"))
        _korean = _system() if k is None else k
    return _korean


def code() -> str:
    return "ko" if korean() else "en"


def t(ko: str, en: str) -> str:
    """One of two wordings of the same thing."""
    return ko if korean() else en


def spoken(value):
    """What a look.json holds, with every text a game wrote in two languages ({"ko": ..., "en": ...}, these
    two keys and no other) as the one being spoken: the same as the window reads it (look.rs)."""
    if isinstance(value, dict):
        if len(value) == 2 and isinstance(value.get("ko"), str) and isinstance(value.get("en"), str):
            return value["ko"] if korean() else value["en"]
        return {k: spoken(v) for k, v in value.items()}
    if isinstance(value, list):
        return [spoken(v) for v in value]
    return value


def reset() -> None:
    """Read the environment again (tests)."""
    global _korean
    _korean = None
