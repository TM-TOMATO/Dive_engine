"""The review queue (M4-3): what each request from the play window changed, to keep or to undo.

The window's prompt sends a request to an agent (dive/play.py Router). The launcher takes a copy of
the game's files when the request starts and compares when it ends. A request that changed files
becomes a change, <home>/changes/<game>/cNNN/:

  change.json   {"id", "at", "by", "request", "report", "result", "status": pending|accepted|reverted,
                 "files": [{"path", "kind": added|removed|modified, "added", "removed", "text"}], "diff": [...],
                 "copies": {"before/<path>": [size, sha256]}: what each copy has to be to be put back,
                 "caution": {"flag", "reasons"} once a second reader looked (dive/caution.py; AI calls on)}
  before/ after/  the changed files as they were and as the request left them (gone once it is accepted;
                  after a revert after/ stays, so that what was undone can be looked at again)

The window lists the pending ones (developer window, "AI가 바꾼 것"). Accept keeps the files as they are.
Revert puts every file back as it was before the request; the open window shows it by the same hot
reload as any edit. A file that was changed again after the request is not overwritten: the revert
is refused and names the file (undo the later change first, or decide by hand). Only the values the
user set in the window since (tune.json) stay without being in the way.

What is watched: games/<game>/ and the crate of its rules (native/games/<game>/, or the folder that
rust_game(crate=...) names) in the repository, and regression/ and the game's level folders (its
config "level_dirs", else levels/ and rooms/) in the play home. Folders that lie outside of the two
are not watched. Everything that changed there while the request ran belongs to the change, also an
edit the user made by hand in that time (what the window itself writes for the user, tune.json and a
level painted in the tools, does not: play.Router.tuned, by_hand). What changes between a stop and the
chat's next word is a change of its own, which says that it may hold the user's edits. A file too large
to keep a copy of, or held by another program at one of the two looks, is no part of a change: nothing
could bring it back.
"""

from __future__ import annotations

import contextlib
import difflib
import hashlib
import json
import os
import shutil
import time
from pathlib import Path

from . import lang as L
from . import remote
from .feedback import _write
from .recorder import write_whole

SKIP_DIRS = {"target", "__pycache__", ".git"}
MAX_FILE = 16 * 1024 * 1024  # larger files are not watched
MAX_DIFF = 400  # lines kept for the window
LEVEL_DIRS = ("levels", "rooms")  # of a game that names none


def _put(p: Path, data: bytes | None) -> None:
    """Make the file hold this, on the disk before it counts. None: no such file."""
    if data is None:
        return p.unlink(missing_ok=True)
    p.parent.mkdir(parents=True, exist_ok=True)
    with p.open("wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())


def _sum(data: bytes) -> list:
    return [len(data), hashlib.sha256(data).hexdigest()]


def _text(b: bytes | None) -> list[str] | None:
    """Lines of a text file; None for a picture, a sound or anything else that is not text."""
    if b is None:
        return []
    if b"\0" in b[:8000]:
        return None
    try:
        return b.decode("utf-8").splitlines()
    except UnicodeDecodeError:
        return None


class ReviewError(Exception):
    pass


class Look(dict):
    """The watched files at one moment: {name: what is in it}; None is a file that is there but was not read
    (too large, or held by another program). `at`: the size and the time of each."""

    def __init__(self):
        super().__init__()
        self.at: dict[str, tuple[int, int]] = {}


def _inside(base: Path, folder: str) -> str | None:
    """`folder` as a plain path from `base` ("a/b"); None when it is `base` itself or outside of it."""
    try:
        rel = Path(os.path.relpath(base / folder, base))
    except ValueError:  # (another drive)
        return None
    return rel.as_posix() if rel.parts and rel.parts[0] != ".." else None


class Changes:
    def __init__(self, home: Path | str, game: str, repo: Path | str | None = None, config: dict | None = None):
        """`config`: the game's, which says where its rules and its levels are."""
        self.home, self.game = Path(home).resolve(), game
        self.repo = Path(repo).resolve() if repo else remote.ROOT
        self.dir = self.home / "changes" / game
        config = config or {}
        usual = f"native/games/{game}"
        self.roots = self._named([f"games/{game}", (config.get("rust") or {}).get("dir") or usual],
                                 ["regression", *config.get("level_dirs", LEVEL_DIRS)])
        # (a change made before the game named folders of its own can still be undone)
        self.known = self.roots + self._named([usual], LEVEL_DIRS)

    def _named(self, repo, home) -> list[tuple[str, Path]]:
        """(the name a file is listed under, where it is), for folders of the repository and of the home."""
        return [(label + d, base / d) for base, label, dirs in ((self.repo, "", repo), (self.home, "home/", home))
                for d in (_inside(base, x) for x in dirs) if d]

    # ---- watching
    def _where(self, name: str) -> Path:
        for label, base in self.known:
            if name.startswith(label + "/"):
                return base / name[len(label) + 1:]
        raise ReviewError(f"not a watched file: {name}")

    def begin(self, last: Look | None = None) -> Look:
        """The watched files as they are now. What an earlier look has of the same size and time is not read again."""
        out = Look()
        for label, base in self.roots:
            if not base.is_dir():
                continue
            for d, dirs, files in os.walk(base):
                dirs[:] = sorted(x for x in dirs if x not in SKIP_DIRS)
                for f in sorted(files):
                    p = Path(d) / f
                    self._see(out, f"{label}/{p.relative_to(base).as_posix()}", p, last)
        return out

    def names(self, path: Path | str) -> list[str]:
        """What a file is listed under (nothing: it is not watched)."""
        p = Path(path).resolve()
        return [f"{label}/{p.relative_to(at).as_posix()}" for label, base in self.roots if p.is_relative_to(at := base.resolve())]

    def renew(self, look: Look, names) -> None:
        """Bring these files of a look up to date: what changed in them since is not what the look is for."""
        for n in names:
            self._see(look, n, self._where(n))

    @staticmethod
    def _see(look: Look, name: str, p: Path, last: Look | None = None) -> None:
        look.pop(name, None)
        look.at.pop(name, None)
        try:
            s = p.stat()
            look.at[name] = at = (s.st_size, s.st_mtime_ns)
            if last is not None and last.get(name) is not None and last.at.get(name) == at:
                look[name] = last[name]
            else:
                look[name] = p.read_bytes() if s.st_size <= MAX_FILE else None
        except FileNotFoundError:
            look.at.pop(name, None)
        except OSError:
            look[name] = None

    def _anothers(self, name: str, *sides: bytes | None) -> bool:
        """Is it a regression test of another game? Those of all games of a home lie in one folder."""
        if not name.startswith("home/regression/"):
            return False
        try:
            return all(json.loads(x)["report"].get("game", "tilerun") != self.game for x in sides if x is not None)
        except (ValueError, LookupError, TypeError, AttributeError):
            return False

    def end(self, before: Look, request: str, report: str = "", by: str = "", result: str = "") -> dict | None:
        """Compare with `before`. Files changed: a pending change is written and returned."""
        after = self.begin()
        names, lost = [], []
        for n in sorted(before.keys() | after.keys()):
            if None in (before.get(n, b""), after.get(n, b"")):
                lost += [n] if before.at.get(n) != after.at.get(n) else []
            elif before.get(n) != after.get(n) and not self._anothers(n, before.get(n), after.get(n)):
                names.append(n)
        if not names:
            return None
        cid = self._next_id()
        d = self.dir / cid
        files, copies = [], {}
        diff = [L.t(f"--- {n} ({MAX_FILE >> 20}MB가 넘거나 다른 프로그램이 쓰고 있어 보관하지 못함: 되돌려도 그대로)", f"--- {n} (over {MAX_FILE >> 20}MB or in use by another program, so not kept: an undo leaves it as it is)") for n in lost]
        for n in names:
            a, b = before.get(n), after.get(n)
            for side, data in (("before", a), ("after", b)):
                if data is not None:
                    _put(d / side / n, data)
                    copies[f"{side}/{n}"] = _sum(data)
            kind = "added" if a is None else "removed" if b is None else "modified"
            old, new = _text(a), _text(b)
            f = {"path": n, "kind": kind, "added": 0, "removed": 0, "text": old is not None and new is not None}
            if f["text"]:
                lines = list(difflib.unified_diff(old, new, n, n, lineterm="", n=2))
                f["added"] = sum(1 for x in lines if x.startswith("+") and not x.startswith("+++"))
                f["removed"] = sum(1 for x in lines if x.startswith("-") and not x.startswith("---"))
                diff += [f"--- {n}"] + [x[:300] for x in lines[2:]]
            else:
                diff.append(L.t(f"--- {n} ({'그림·소리 등 글이 아닌 파일' if kind == 'modified' else kind})", f"--- {n} ({'a file that is not text (picture, sound, ...)' if kind == 'modified' else kind})"))
            files.append(f)
        if len(diff) > MAX_DIFF:    # the window shows the start; the whole is kept for a second reader (dive/caution.py)
            (d / "diff.txt").write_text("\n".join(diff), encoding="utf-8")
            diff = diff[:MAX_DIFF] + [L.t(f"... ({len(diff) - MAX_DIFF}줄 더 있음)", f"... ({len(diff) - MAX_DIFF} more lines)")]
        c = {"id": cid, "at": time.strftime("%Y-%m-%d %H:%M"), "by": by, "request": request[:500], "report": report,
             "result": result[:800], "status": "pending", "files": files, "diff": diff, "copies": copies}
        _write(d / "change.json", c)
        return c

    def _next_id(self) -> str:
        n = [int(p.name[1:]) for p in self.dir.glob("c*") if p.name[1:].isdigit()]
        return f"c{max(n, default=0) + 1:03d}"

    # ---- the queue
    def get(self, cid: str) -> dict:
        try:
            return json.loads((self.dir / cid / "change.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            raise ReviewError(L.t(f"변경 {cid}가 없습니다", f"there is no change {cid}")) from None

    def list(self, status: str | None = None) -> list[dict]:
        out = []
        for p in sorted(self.dir.glob("c*/change.json")):
            try:
                c = json.loads(p.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if status is None or c.get("status") == status:
                out.append(c)
        return out

    def pending(self) -> list[dict]:
        return self.list("pending")

    def _decide(self, c: dict, status: str) -> dict:
        c["status"], c["decided"] = status, time.strftime("%Y-%m-%d %H:%M")
        _write(self.dir / c["id"] / "change.json", c)
        for side in ("before", "after") if status == "accepted" else ("before",):
            shutil.rmtree(self.dir / c["id"] / side, ignore_errors=True)
        return c

    def diff_text(self, cid: str) -> str:
        """The whole diff of a change (what the window shows is cut at MAX_DIFF lines)."""
        try:
            return (self.dir / cid / "diff.txt").read_text(encoding="utf-8")
        except OSError:
            try:
                return "\n".join(self.get(cid).get("diff") or [])
            except ReviewError:
                return ""

    def caution(self, cid: str, out: dict) -> bool:
        """Keep what a second reader said of a pending change (dive/caution.py): {"flag", "reasons",
        "part": it read the start of a long change only}."""
        try:
            c = self.get(cid)
        except ReviewError:
            return False
        if c["status"] != "pending":
            return False
        c["caution"] = {"flag": bool(out.get("flag")), "reasons": [str(x) for x in out.get("reasons") or []],
                        "part": bool(out.get("part"))}
        _write(self.dir / cid / "change.json", c)
        return True

    def accept(self, cid: str) -> dict:
        c = self.get(cid)
        if c["status"] != "pending":
            raise ReviewError(L.t(f"{cid}는 이미 정했습니다 ({c['status']})", f"{cid} is already decided ({c['status']})"))
        return self._decide(c, "accepted")

    def revert(self, cid: str) -> dict:
        """Every file of the change back as it was before the request, or nothing at all."""
        c = self.get(cid)
        if c["status"] != "pending":
            raise ReviewError(L.t(f"{cid}는 이미 정했습니다 ({c['status']})", f"{cid} is already decided ({c['status']})"))
        tune, todo, changed = f"games/{self.game}/tune.json", [], []
        for f in c["files"]:
            n, p = f["path"], self._where(f["path"])
            was = None if f["kind"] == "added" else self._copy(c, "before", n)
            left = None if f["kind"] == "removed" else self._copy(c, "after", n)
            try:
                cur = p.read_bytes() if p.is_file() else None
            except OSError as e:
                raise self._held(n, e) from None
            if cur != left:
                changed.append(n)
            todo.append((n, p, was, cur))
        later = [x["id"] for x in self.pending() if x["id"] > cid and {f["path"] for f in x["files"]} & set(changed)]
        if not later:
            # what is back already is not in the way, nor are values that the user has set since: they stay
            if tune in changed:
                c["by_hand"] = [tune]
            todo = [(n, p, was, cur) for n, p, was, cur in todo if cur != was and not (n == tune and tune in changed)]
            changed = [n for n, *_ in todo if n in changed]
        if changed:
            raise ReviewError(L.t(f"{', '.join(changed)}이(가) 그 뒤에 또 바뀌어서 되돌리지 않았습니다", f"{', '.join(changed)} changed again after that, so nothing was undone")
                              + (L.t(f" (나중 변경 {', '.join(later)}부터 되돌리세요)", f" (undo the later change {', '.join(later)} first)") if later else ""))
        for i, (n, p, was, _) in enumerate(todo):
            try:
                _put(p, was)
            except OSError as e:
                for _, q, _, cur in todo[:i + 1]:
                    with contextlib.suppress(OSError):
                        _put(q, cur)
                raise self._held(n, e) from None
        self._reopen(c)
        return self._decide(c, "reverted")

    @staticmethod
    def _held(name: str, e: OSError) -> ReviewError:
        why = L.t("다른 프로그램이 쓰고 있습니다. 그 프로그램을 닫고 다시 눌러 주세요", "Another program is using it. Close that program and click again") if isinstance(e, PermissionError) else e.strerror
        return ReviewError(L.t(f"아무것도 되돌리지 않았습니다. {name}: {why}", f"Nothing was undone. {name}: {why}"))

    def _copy(self, c: dict, side: str, name: str) -> bytes:
        """A kept copy, if it still is what was kept: a power cut can leave a file of zeros."""
        try:
            data = (self.dir / c["id"] / side / name).read_bytes()
        except OSError:
            data = None
        kept = c.get("copies", {}).get(f"{side}/{name}")    # (none in a change of an earlier version)
        if data is None or kept and kept != _sum(data):
            raise ReviewError(L.t(f"아무것도 되돌리지 않았습니다. {name}: 보관해 둔 사본이 손상되었습니다. 예전 것을 git에서 찾거나 AI에게 고쳐 달라고 하세요",
                                  f"Nothing was undone. {name}: the kept copy is damaged. Find the old one in git, or ask the AI to repair it"))
        return data

    def _reopen(self, c: dict) -> None:
        """The request's bug report is open again (an agent may have set it resolved)."""
        p = self.home / "bug_reports" / f"{c.get('report')}.json"
        try:
            rep = json.loads(p.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return
        if rep.get("status", "open") != "open":
            rep["status"] = "open"
            rep.setdefault("notes", []).append({"status": "open", "note": L.t(f"수정을 사용자가 되돌림 ({c['id']})", f"the maker undid the fix ({c['id']})")})
            write_whole(p, json.dumps(rep))

    def for_window(self) -> dict:
        """What the window shows: the pending changes, oldest first."""
        return {"t": "changes", "items": [{k: c.get(k) for k in ("id", "at", "by", "request", "report", "files", "diff", "caution")}
                                          for c in self.pending()]}
