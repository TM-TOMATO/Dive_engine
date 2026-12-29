"""Play feedback inbox (M3-1e): the play window's prompt -> the user's OWN agent session.

People develop with their own agent (Claude Code, Codex, ...) in their own chat. So the prompt in
the play window does not pick an AI: it puts the request here, and the agent of the user's chat
takes it through the MCP gateway (wait_for_player_request / reply_to_player). The gateway's
instructions tell that agent to ask the user first whether it should stay and take the window's
feedback. If no chat is listening, the launcher can fall back to running an agent itself
(dive/agent.py).

Files, under <home>/play_feedback/<game>/ (the window and the gateway share DIVE_HOME):
  window.json            {"pid", "level", "since"}: a play window is open (removed when it closes);
                         with "opening": true it is still being built
  listener.json          {"seen", "client"}: heartbeat of an agent waiting for requests
  refused.json           {"error"}: why the open window does not take the game's look.json (null: it does)
  requests/<id>.json     {"id", "text", "report", "time", "state": pending|taken|cancelled|done}
  requests/<id>.claim    made by the one agent that takes the request
  replies/<id>.jsonl     {"kind": step|text|done|error, "text"} lines, shown in the window
  pictures/<id>/         one call for the picture of the game's window (Inbox.picture), gone when the call
                         ends: asked.json, sent.json once the window has the request, then its game.png
                         and said.json (what the picture shows)
"""

from __future__ import annotations

import contextlib
import json
import os
import re
import shutil
import threading
import time
import uuid
from pathlib import Path

from .recorder import write_whole

HEARTBEAT_S = 10.0  # a waiting agent refreshes listener.json at least this often
BUSY_S = 30 * 60.0  # an agent working on a taken request counts as attached this long
KEEP_S = 3 * 24 * 3600.0    # a request that ended this long ago is cleaned up (the work log keeps what was asked)
PICTURE_S = 25.0    # a call for the window's picture takes no longer (Codex ends a tool call after a minute)


def pid_alive(pid: int, since: float | None = None) -> bool:
    """Does this process live? since: when it was there. The number of a process that is gone is given
    again, after a power cut to any program: one that began later is not the one meant."""
    if pid <= 0:
        return False
    if os.name == "nt":  # os.kill(pid, 0) would terminate the process on Windows
        import ctypes
        k = ctypes.windll.kernel32
        h = k.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return False
        code, times = ctypes.c_ulong(), [ctypes.c_ulonglong() for _ in range(4)]
        ok = k.GetExitCodeProcess(h, ctypes.byref(code))
        timed = k.GetProcessTimes(h, *map(ctypes.byref, times))
        k.CloseHandle(h)
        if not ok or code.value != 259:  # STILL_ACTIVE
            return False
        began = times[0].value / 1e7 - 11644473600 if timed else 0.0  # (counted from the year 1601)
    else:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        except PermissionError:
            pass
        began = _began(pid)
    return since is None or began < since + 60  # (a minute: the clock may have been set right)


def _began(pid: int) -> float:
    """When a process of Linux began (0: not known)."""
    try:
        ticks = int(Path(f"/proc/{pid}/stat").read_text(encoding="utf-8").rsplit(")", 1)[1].split()[19])
        boot = next(int(x.split()[1]) for x in Path("/proc/stat").read_text(encoding="utf-8").splitlines() if x.startswith("btime "))
        return boot + ticks / os.sysconf("SC_CLK_TCK")
    except (OSError, ValueError, IndexError, StopIteration):
        return 0.0


_ONE = threading.Lock()     # (two threads that end one request would write the same file aside)


def _write(p: Path, data: dict) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    with _ONE:
        write_whole(p, json.dumps(data, ensure_ascii=False))


def _beat(p: Path, data: dict) -> None:
    """A sign of life, written over and over: not flushed, and left out when it cannot be written now
    (Windows: the other side reads the file at this very moment). The next one follows."""
    aside = p.with_name(f"{p.name}.{os.getpid()}.tmp")
    for _ in range(20):
        try:
            p.parent.mkdir(parents=True, exist_ok=True)
            aside.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
            return os.replace(aside, p)
        except OSError:
            time.sleep(0.01)


def _read(p: Path) -> dict | None:
    for _ in range(20):
        try:
            return json.loads(p.read_text(encoding="utf-8"))
        except PermissionError:     # (Windows: it is being replaced at this very moment)
            time.sleep(0.01)
        except (OSError, ValueError):
            break
    return None


def _add(p: Path, row: dict, over=None) -> None:
    """One more line, on the disk before it counts. A last line that a power cut left without its end is ended
    first: this one would be lost with it. (over: says of the last line whether this one takes its place)"""
    p.parent.mkdir(parents=True, exist_ok=True)
    line = json.dumps(row, ensure_ascii=False).encode("utf-8") + b"\n"
    with p.open("a+b") as f:
        _alone(f)
        f.seek(0)
        there = f.read()
        last = there.rstrip(b"\r\n").rfind(b"\n") + 1
        if over and over(there[last:]):
            f.truncate(last)
        elif there[-1:] not in (b"", b"\n"):
            line = b"\n" + line
        f.write(line)
        f.flush()
        os.fsync(f.fileno())


def _alone(f) -> None:
    """Nobody else adds to this file until it is closed. (The launcher and the gateway write into one log, and on
    Windows two programs that append at the same moment write over each other's line.) After some seconds the line
    goes in all the same, and at once on a disk that knows no locks."""
    for _ in range(500):
        try:
            if os.name == "nt":
                import msvcrt
                f.seek(1 << 30)     # (far behind the end: what is locked cannot be read by anybody else)
                return msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
            import fcntl
            return fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except (BlockingIOError, PermissionError):
            time.sleep(0.01)
        except OSError:
            return None


def lines(p: Path) -> list[str]:
    """The lines of a .jsonl file. A letter that a power cut damaged costs its line and no other, and only a line
    feed ends a line (str.splitlines also cuts at separators that stand inside a text)."""
    try:
        return p.read_text(encoding="utf-8", errors="replace").rstrip("\n").split("\n")
    except OSError:
        return []


def _age(p: Path) -> float:
    """How many seconds ago it was last changed (0: it is not there)."""
    try:
        return time.time() - p.stat().st_mtime
    except OSError:
        return 0.0


PICTURES = {".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".webp": "image/webp", ".gif": "image/gif"}


def open_games(home: Path) -> list[str]:
    """The games that have a play window open in this home, by name."""
    d = Path(home) / "play_feedback"
    return sorted(w.parent.name for w in d.glob("*/window.json") if Inbox(home, w.parent.name).window()) if d.is_dir() else []


def attached(home: Path, report: str) -> list[tuple[str, Path]]:
    """What the window saved with a report (bug_reports/rNNN_screen.png, rNNN_1.png, rNNN_2_name.txt
    ...): (what it is: "screen" | "picture" | "file", path), the screen first, then in the order
    the user attached them. A "file" is text."""
    out = []
    for p in (Path(home) / "bug_reports").glob(f"{report}_*") if report.isalnum() else []:
        if p.name == f"{report}_screen.png":
            out.append((0, "screen", p))
        elif m := re.match(r"_(\d+)[._]", p.name[len(report):]):
            out.append((int(m[1]), "picture" if p.suffix.lower() in PICTURES else "file", p))
    return [(what, p) for _, what, p in sorted(out)]


class Inbox:
    def __init__(self, home: Path, game: str):
        self.dir = Path(home) / "play_feedback" / game

    # ---- the window side (launcher)
    def opening(self, level: str) -> None:
        """A window is on its way: it is being built, for minutes at the first time."""
        _write(self.dir / "window.json", {"pid": os.getpid(), "level": level, "since": time.time(), "opening": True})

    def open_window(self, level: str) -> None:
        for p in (self.dir / "requests").glob("*.json") if (self.dir / "requests").exists() else []:
            r = _read(p)
            if r and r.get("state") in ("pending", "taken"):
                # it waited for a chat, or a chat worked on it, when an earlier window ended: it is not this window's
                r["state"] = "cancelled"
                _write(p, r)
                continue
            with contextlib.suppress(OSError):  # (every look at the requests reads them all)
                if p.stat().st_mtime < time.time() - KEEP_S:
                    for old in (self.dir / "replies" / f"{p.stem}.jsonl", p.with_suffix(".claim"), p):
                        old.unlink(missing_ok=True)
        self.refuse(None)
        shutil.rmtree(self.dir / "pictures", ignore_errors=True)    # (nor is a picture somebody wanted of that one)
        _write(self.dir / "window.json", {"pid": os.getpid(), "level": level, "since": time.time()})

    def close_window(self) -> None:
        w = _read(self.dir / "window.json")
        if w and w.get("pid") == os.getpid():
            with contextlib.suppress(OSError):  # (somebody reads it: it goes by the process, which ends now)
                (self.dir / "window.json").unlink(missing_ok=True)

    def refuse(self, error: str | None) -> None:
        """Why the window does not take the game's look.json as it is now (None: it does)."""
        p = self.dir / "refused.json"
        if error or p.exists():
            _write(p, {"error": error})

    def put(self, text: str, report: str) -> str:
        rid = f"q{time.strftime('%Y%m%d-%H%M%S')}-{int(time.time() * 1000) % 1000:03d}"
        _write(self.dir / "requests" / f"{rid}.json",
               {"id": rid, "text": text, "report": report, "time": time.time(), "state": "pending"})
        return rid

    def request(self, rid: str) -> dict | None:
        return _read(self.dir / "requests" / f"{rid}.json")

    def cancel(self, rid: str) -> None:
        r = self.request(rid)
        if r and r["state"] in ("pending", "taken"):
            r["state"] = "cancelled"
            _write(self.dir / "requests" / f"{rid}.json", r)

    def replies(self, rid: str, start: int = 0) -> list[dict]:
        out = []
        for line in lines(self.dir / "replies" / f"{rid}.jsonl")[start:]:
            try:
                out.append(json.loads(line))
            except ValueError:
                break  # a line being written: read it next time
        return out

    def pictures_asked(self) -> list[Path]:
        """The calls for a picture that the window has not been given yet, by their folders. (With two windows
        open on one game the last one opened answers: it is the one the tools know.)"""
        asked = [p.parent for p in (self.dir / "pictures").glob("*/asked.json")]
        return asked if asked and (_read(self.dir / "window.json") or {}).get("pid") == os.getpid() else []

    def picture_sent(self, call: Path) -> bool:
        """The window is given this one now. False: nobody waits for it any more."""
        try:
            os.replace(call / "asked.json", call / "sent.json")
            os.utime(call / "sent.json")    # (since when the window has it)
        except OSError:
            return False
        return True

    def picture_said(self, m: dict) -> None:
        """The window saved a picture and says what it shows."""
        rid = str(m.get("id", ""))
        call = self.dir / "pictures" / rid
        if re.fullmatch(r"[0-9a-f]+", rid) and call.is_dir():
            try:
                _write(call / "said.json", {k: v for k, v in m.items() if k not in ("t", "id")})
            except OSError:
                pass    # (the call ended at this moment)

    def listener(self) -> str | None:
        """The agent client attached to this window's feedback, if any: one waiting (fresh
        heartbeat) or one working on a request it took."""
        lst = _read(self.dir / "listener.json")
        if not lst:
            return None
        age = time.time() - lst.get("seen", 0)
        if age < HEARTBEAT_S:
            return lst.get("client") or "agent"
        for p in (self.dir / "requests").glob("*.json") if (self.dir / "requests").exists() else []:
            r = _read(p)
            if r and r["state"] == "taken" and time.time() - r.get("taken", 0) < BUSY_S:
                return lst.get("client") or "agent"
        return None

    # ---- is the agent's client alive, and does it wait for its user?
    def sign(self) -> None:
        """The agent's client did something just now (the gateway: any tool call)."""
        _beat(self.dir / "alive.json", {"seen": time.time()})

    def waited(self) -> float:
        """When an agent last waited for requests, or answered one."""
        return float((_read(self.dir / "listener.json") or {}).get("seen", 0))

    def life(self) -> float:
        """When the agent's client last showed itself: waiting, answering, or calling a tool."""
        return max(self.waited(), float((_read(self.dir / "alive.json") or {}).get("seen", 0)))

    def ask_attention(self, text: str = "", by: str = "") -> None:
        """The client asks its user to approve something in the chat (its own hook says so)."""
        _write(self.dir / "attention.json", {"time": time.time(), "text": " ".join(text.split())[:200], "by": by})

    def attention(self) -> dict | None:
        return _read(self.dir / "attention.json")

    # ---- the shared work log: what was asked and done, whichever agent did it
    def log(self, by: str, request: str, status: str, result: str = "", report: str = "", over=None) -> dict:
        """One finished piece of work (worklog.jsonl, newest last). The launcher logs every window
        request (chat agent or fallback); chat agents log other changes with the log_work tool.
        (over: as in _add)"""
        e = {"at": time.strftime("%Y-%m-%d %H:%M"), "by": by, "request": request[:500], "status": status,
             "result": result[:800], "report": report}
        _add(self.dir / "worklog.jsonl", e, over)
        return e

    def relog(self, by: str, result: str) -> None:
        """The newest line says this now, if it is this one's (else a new line). Those before it are not touched:
        they are other people's work."""
        def own(last: bytes) -> bool:
            try:
                e = json.loads(last)
                return e["by"] == by and e["status"] == "by_hand"
            except (ValueError, KeyError, TypeError):   # (there is none yet, or it is damaged)
                return False
        self.log(by, "", "by_hand", result, over=own)

    def recent(self, n: int = 5) -> list[dict]:
        """The last n things that were asked, oldest first, and what was done by hand among them. (That is counted
        apart, up to n as well: five values set in the tools would leave no room for what was asked before.)"""
        out, room = [], {"asked": n, "by_hand": n}
        for line in reversed(lines(self.dir / "worklog.jsonl")):
            if room["asked"] <= 0:
                break
            try:
                e = json.loads(line)
            except ValueError:
                continue
            kind = "by_hand" if e.get("status") == "by_hand" else "asked"
            if room[kind] > 0:
                room[kind] -= 1
                out.append(e)
        return out[::-1]

    # ---- the agent side (MCP gateway)
    def window(self) -> dict | None:
        """The play window that is open, if any."""
        w = self._window()
        return w if w and not w.get("opening") else None

    def coming(self) -> dict | None:
        """The play window that is still being built, if any."""
        w = self._window()
        return w if w and w.get("opening") else None

    def _window(self) -> dict | None:
        w = _read(self.dir / "window.json")
        return w if w and pid_alive(int(w.get("pid", 0)), w.get("since")) else None

    def refused(self) -> str | None:
        """What the open window says is wrong with the game's look.json: it goes on with the one it had."""
        return (_read(self.dir / "refused.json") or {}).get("error") if self.window() else None

    def beat(self, client: str) -> None:
        _beat(self.dir / "listener.json", {"seen": time.time(), "client": client})

    def peek(self) -> dict | None:
        """The oldest pending request, left as it is."""
        d = self.dir / "requests"
        if not d.exists():
            return None
        pending = [r for r in (_read(p) for p in d.glob("*.json")) if r and r["state"] == "pending"]
        return min(pending, key=lambda r: r["time"]) if pending else None

    def take(self) -> dict | None:
        """The oldest pending request, marked taken; None too when another agent was quicker."""
        r = self.peek()
        if r is None:
            return None
        p = self.dir / "requests" / f"{r['id']}.json"
        try:
            os.close(os.open(p.with_suffix(".claim"), os.O_CREAT | os.O_EXCL))
        except FileExistsError:
            return None
        r.update(state="taken", taken=time.time())
        _write(p, r)
        return r

    def wait(self, timeout_s: float, client: str, poll_s: float = 0.5) -> dict:
        end = time.time() + timeout_s
        while True:
            self.beat(client)
            if not self.window():
                return {"window_open": False}
            r = self.take()
            if r:
                return {"window_open": True, "request": r}
            if time.time() >= end:
                return {"window_open": True, "request": None}
            time.sleep(poll_s)

    def picture(self, poll_s: float = 0.1) -> dict:
        """The picture of the game's window as it is now: {"png", "shows": what the window says of it}. Or
        {"error"}: NO_WINDOW; NOT_DRAWN, when the window was asked and no picture came; BUILDING, when it was not
        even asked in this time (the launcher first tells it all that was changed), or another was opened meanwhile."""
        if not self.window():
            return {"error": "NO_WINDOW"}
        calls = self.dir / "pictures"
        for d in calls.glob("*"):   # what a call that was given up has left (a younger one is somebody's)
            if _age(d) > PICTURE_S + 5:
                shutil.rmtree(d, ignore_errors=True)
        call, end = calls / uuid.uuid4().hex, time.time() + PICTURE_S
        _write(call / "asked.json", {"time": time.time()})
        try:
            while self.window() and call.is_dir():
                said = _read(call / "said.json")
                if said is not None:
                    return {"png": (call / "game.png").read_bytes(), "shows": said}
                if time.time() >= end:
                    # (one that got it a moment ago, after a long build, has had no time to draw)
                    return {"error": "NOT_DRAWN" if _age(call / "sent.json") > PICTURE_S / 5 else "BUILDING"}
                time.sleep(poll_s)
            return {"error": "BUILDING" if self.window() else "NO_WINDOW"}
        finally:
            shutil.rmtree(call, ignore_errors=True)

    def reply(self, rid: str, kind: str, text: str) -> dict:
        r = self.request(rid) if re.fullmatch(r"[A-Za-z0-9_\-]+", rid) else None  # an id, not a path
        if r is None:
            raise KeyError(rid)
        _add(self.dir / "replies" / f"{rid}.jsonl", {"kind": kind, "text": text})
        cancelled = r["state"] == "cancelled"
        if kind in ("done", "error") and not cancelled:
            r["state"] = "done"
            _write(self.dir / "requests" / f"{rid}.json", r)
        self.beat((_read(self.dir / "listener.json") or {}).get("client") or "agent")
        return {"cancelled": cancelled}


def main(argv: list[str] | None = None) -> int:
    """`python -m dive.feedback approval`: for a chat client's own hook that runs when the client
    asks its user to approve something (Claude Code and Codex: PermissionRequest). Every open play
    window of this home then tells the user to look at the chat. The hook's JSON on stdin is read
    for what is asked; nothing is printed and the exit code is 0, so the client asks as usual."""
    import sys
    args = list(sys.argv[1:] if argv is None else argv)
    if args[:1] != ["approval"]:
        print("usage: python -m dive.feedback approval [--home DIR]", file=sys.stderr)
        return 2
    home = Path(args[args.index("--home") + 1] if "--home" in args[:-1] else os.environ.get("DIVE_HOME") or Path(__file__).resolve().parent.parent)
    asked = {}
    try:
        if not sys.stdin.isatty():
            asked = json.loads(sys.stdin.buffer.read().decode("utf-8", "replace") or "{}")
    except (OSError, ValueError):
        pass
    asked = asked if isinstance(asked, dict) else {}
    text = str(asked.get("message") or asked.get("tool_name") or "")
    for w in (home / "play_feedback").glob("*/window.json") if (home / "play_feedback").is_dir() else []:
        box = Inbox(home, w.parent.name)
        if box.window():
            box.ask_attention(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
