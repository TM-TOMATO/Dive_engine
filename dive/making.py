"""What keeps a game its maker's own (docs/dev/own_look.md).

An AI asked to make something picks the most usual answer at each decision, and the game ends up
looking like every other. So the deciding stays with the user, and is made cheap:
  * direction: games/<game>/direction.md, written with the user. The AI keeps to it, and when there
    is none it asks or offers choices instead of settling the look alone.
  * choices: the AI offers two to four different versions (look.json, levels: data only); the play
    window shows them side by side and the user picks one. `Choices` is the file protocol between
    the gateway tool (offer, wait), the launcher (pictures, applying the pick) and the window.
  * style: look.json "style" (palette, line widths, text sizes); the window finds what strays and
    the launcher keeps the list here for the AI (check_style).
"""
from __future__ import annotations

import json
import shutil
import time
from pathlib import Path

from . import remote
from .recorder import write_whole

MAX_FILE = 400_000
BRIEF_CHARS = 6000      # of a direction in an agent's instructions
# what a choice may give: data of the game, never code (each would need its own build)
KINDS = (".json", ".txt", ".md", ".pixels")


def game_dir(game: str) -> Path:
    return remote.ROOT / "games" / game


def read_direction(game: str) -> tuple[str, bool]:
    """(the game's direction.md, is it all there). People write it by hand, and not every editor of Windows
    saves as UTF-8: then what can be read of it is taken, and nobody who needs the file fails."""
    for errors in ("strict", "replace"):
        try:
            return (game_dir(game) / "direction.md").read_text(encoding="utf-8-sig", errors=errors).strip(), errors == "strict"
        except UnicodeDecodeError:
            continue
        except OSError:
            break
    return "", True


def direction(game: str) -> str:
    return read_direction(game)[0]


def tuned(game: str) -> dict:
    """What the user set by hand in the developer tools ({key of look.json tools.tune: value}), as the window keeps it."""
    try:
        mine = json.loads((game_dir(game) / "tune.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return {}
    return mine if isinstance(mine, dict) else {}


def _direction_told(game: str, text: str) -> str:
    if len(text) <= BRIEF_CHARS:
        return text
    ends = (text.rfind(c, BRIEF_CHARS // 2, BRIEF_CHARS) for c in "\n ")     # (at a line, else at a word)
    told = text[:next((e for e in ends if e > 0), BRIEF_CHARS)]
    return (f"{told}\n(... {len(text) - len(told)} more characters follow in games/{game}/direction.md: read the file "
            "before you decide on anything of the game's look, words, sound or feel)")


def brief(game: str, choices: bool = True) -> str:
    """The part of an agent's instructions about the game's direction."""
    d = direction(game)
    offer = ("offer_choices with three clearly different versions (the user picks one in the window)"
             if choices else "describe three clearly different versions in a few words each and ask which")
    if d:
        return (f"The game's direction, decided with the user (games/{game}/direction.md; reference pictures, if any, "
                f"in games/{game}/direction/). Whatever you add or change (look, levels, words, sound, feel) must fit it. "
                "Do not change that file unless the user asks.\n"
                f"<direction>\n{_direction_told(game, d)}\n</direction>\n"
                f"Where it leaves a choice of look or layout open and the user did not say, {offer}.\n")
    return (f"This game has no direction yet (games/{game}/direction.md is missing). When a request means inventing "
            "how the game looks, sounds, reads or is laid out (not a bug fix, not a precise instruction), do not "
            f"settle it alone with the most usual answer: {offer}, or ask the user two or three short questions and "
            "stop there. Once the user has chosen or answered, write direction.md (short: the game in one sentence, "
            "its mood, its colours, what it must not look like, the references the user gave) and keep to it.\n")


def strays_file(home: Path, game: str) -> Path:
    return home / "play_feedback" / game / "style.json"


def strays(home: Path, game: str) -> list[dict]:
    try:
        return json.loads(strays_file(home, game).read_text(encoding="utf-8"))["strays"]
    except (OSError, ValueError, KeyError):
        return []


def keep_strays(home: Path, game: str, found: list) -> None:
    p = strays_file(home, game)
    p.parent.mkdir(parents=True, exist_ok=True)
    write_whole(p, json.dumps({"at": time.strftime("%Y-%m-%d %H:%M:%S"), "strays": found}, ensure_ascii=False))


def strays_text(found: list[dict]) -> str:
    if not found:
        return ""
    lines = [f"- {s.get('what')} {s.get('value')} ({s.get('where')})" for s in found[:40]]
    return ("Off the game's style (look.json \"style\") as the window last saw it; bring these back to the style "
            "when you touch them, and add nothing new that is off it:\n" + "\n".join(lines) + "\n")


class ChoiceError(ValueError):
    pass


class Choices:
    """<home>/play_feedback/<game>/choices/<id>/: offer.json, answer.json, and per choice a folder
    with a copy of the game folder as it would be (for its picture). `config`: the game's, for what
    its levels end in."""

    def __init__(self, home: Path, game: str, config: dict | None = None):
        self.game, self.dir = game, home / "play_feedback" / game / "choices"
        self.level_ext = (config or {}).get("level_ext", ".txt")

    def _own(self, rel: str) -> str:
        """A path of a choice from the game's folder on. The instructions and the documents name the same
        files from the repository's root (games/<game>/look.json)."""
        path, own = rel.replace("\\", "/"), f"games/{self.game}/"
        while path.startswith("./"):
            path = path[2:]
        if path.startswith("games/") and not path.startswith(own):
            raise ChoiceError(f"{rel!r} is not in the folder of this game: a choice gives data files inside {own} only")
        return path.removeprefix(own)

    def _check(self, rel: str, text) -> None:
        p = Path(rel)
        # (on Windows "/a.json" and "D:a.json" are not absolute, yet leave the folder they are joined to)
        rooted = not isinstance(rel, str) or rel[:1] in ("/", "\\") or ":" in rel or p.is_absolute() or bool(p.anchor)
        level = p.parts[:1] == ("levels",) and p.name.lower().endswith(self.level_ext.lower())
        if rooted or ".." in p.parts or not p.parts or not (level or p.suffix.lower() in KINDS):
            own = "" if self.level_ext in KINDS else f", levels/*{self.level_ext}"
            raise ChoiceError(f"{rel!r}: a choice gives data files inside games/{self.game}/ only "
                              f"({', '.join(KINDS)}{own}; for example look.json or levels/name.json), paths relative to that folder")
        if not isinstance(text, str) or len(text.encode("utf-8")) > MAX_FILE:
            raise ChoiceError(f"{rel!r}: the content must be the file's whole text, at most {MAX_FILE} bytes")
        if p.suffix.lower() == ".json":
            try:
                json.loads(text)
            except ValueError as e:
                raise ChoiceError(f"{rel!r} is not JSON: {e}") from None

    def offer(self, title: str, items: list[dict]) -> str:
        if not isinstance(items, list) or not 2 <= len(items) <= 4:
            raise ChoiceError("give two to four choices (three is usual)")
        clean = []
        for it in items:
            files = it.get("files") if isinstance(it, dict) else None
            if not isinstance(files, dict) or not files or not str(it.get("label", "")).strip():
                raise ChoiceError('each choice is {"label": short name, "note": one line on what is different, '
                                  '"files": {path inside the game folder: whole new text}}')
            files = {self._own(rel) if isinstance(rel, str) else rel: text for rel, text in files.items()}
            for rel, text in files.items():
                self._check(rel, text)
            clean.append({"label": str(it["label"])[:40], "note": str(it.get("note", ""))[:200], "files": files})
        if len({json.dumps(c["files"], sort_keys=True) for c in clean}) < len(clean):
            raise ChoiceError("two choices are the same: make them clearly different")
        self.dir.mkdir(parents=True, exist_ok=True)
        # (after the highest there is: a deleted folder must not give an old id again)
        taken = [int(p.name[1:]) for p in self.dir.iterdir() if p.is_dir() and p.name[:1] == "c" and p.name[1:].isdigit()]
        cid = f"c{max(taken, default=0) + 1:03d}"
        (self.dir / cid).mkdir()
        write_whole(self.dir / cid / "offer.json", json.dumps({"id": cid, "title": str(title)[:80], "items": clean}, ensure_ascii=False))
        return cid

    def _read(self, cid: str, name: str) -> dict | None:
        try:
            return json.loads((self.dir / cid / name).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None

    def get(self, cid: str) -> dict | None:
        return self._read(cid, "offer.json") if cid.isalnum() else None

    def answer_of(self, cid: str) -> dict | None:
        return self._read(cid, "answer.json") if cid.isalnum() else None

    def newest(self) -> str:
        """The id of the last offer there was ("" for none)."""
        return max((p.parent.name for p in self.dir.glob("*/offer.json")), default="")

    def waiting(self) -> dict | None:
        """The newest offer without an answer."""
        cid = self.newest()
        return None if not cid or (self.dir / cid / "answer.json").is_file() else self._read(cid, "offer.json")

    def answer(self, cid: str, n: int | None, why: str = "") -> dict:
        offer = self.get(cid) or {"items": []}
        ok = isinstance(n, int) and 0 <= n < len(offer["items"])
        a = {"chosen": n + 1 if ok else None, "label": offer["items"][n]["label"] if ok else None}
        if why:
            a["why"] = why
        write_whole(self.dir / cid / "answer.json", json.dumps(a, ensure_ascii=False))
        return a

    def folder(self, cid: str, n: int) -> Path:
        """The game folder as choice `n` would leave it (a copy; the pictures are taken from it)."""
        dst = self.dir / cid / str(n + 1)
        if dst.exists():
            shutil.rmtree(dst)
        shutil.copytree(game_dir(self.game), dst)
        self.write(cid, n, dst)
        return dst

    def write(self, cid: str, n: int, into: Path, instead=lambda p: None) -> list[Path]:
        out, base = [], into.resolve()
        for rel, text in self.get(cid)["items"][n]["files"].items():
            p = (into / rel).resolve()
            if not p.is_relative_to(base):  # (checked when offered; the file on disk may be another's)
                raise OSError(f"{rel!r} is outside the game folder")
            p = instead(p) or p
            p.parent.mkdir(parents=True, exist_ok=True)
            write_whole(p, text, newline="\n")
            out.append(p)
        return out

    def tidy(self, cid: str | None = None) -> None:
        """The copies of the game folder made for the pictures are not kept (of `cid`, or of every
        answered offer)."""
        if not self.dir.is_dir():
            return
        for d in [self.dir / cid] if cid else [p for p in self.dir.iterdir() if (p / "answer.json").is_file()]:
            for sub in d.iterdir() if d.is_dir() else []:
                if sub.is_dir():
                    shutil.rmtree(sub, ignore_errors=True)

    def apply(self, cid: str, n: int, instead=lambda p: None) -> list[Path]:
        """The pick goes into the game itself. `instead(path)`: another file that the game reads in the
        place of this one of its folder, if there is one."""
        return self.write(cid, n, game_dir(self.game), instead)

    def wait(self, cid: str, timeout_s: float, alive=lambda: True, poll_s: float = 0.4) -> dict:
        end = time.monotonic() + timeout_s
        while time.monotonic() < end:
            a = self.answer_of(cid)
            if a is not None:
                return a
            if not alive():
                return {"window_open": False}
            time.sleep(poll_s)
        return {"pending": True, "choice_id": cid}
