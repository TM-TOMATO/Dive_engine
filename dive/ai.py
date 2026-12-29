"""The engine's own small AI calls (M6-3): one door, off by default, counted and limited.

Some helpers of the engine ask a model a short question by themselves: tidying an F12 report,
judging plays of a hunt. They go through `ask` here and nowhere else, so that

  * nothing is asked unless the user turned it on (<home>/ai.json "enabled"; default off),
  * every call is written down (<home>/ai_usage.jsonl) and can be shown,
  * there is a limit per day and per kind of work, whatever the caller does.

The calls go to Claude through the `claude` command the user is logged in to (their subscription;
API keys in the environment are removed), with no tools and an empty folder: the model sees the
prompt only. The agent the play window runs for a prompt (dive/agent.py) is the user's own request
and is not limited here; its use is written down too, so the display shows all the engine spent.

    python -m dive.ai status|on|off [--home DIR]
    python -m dive.ai limit per_day 100 [--home DIR]

Everything the engine does works with this off: these calls only add to it.
"""

from __future__ import annotations

import argparse
import atexit
import contextlib
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path

from . import lang as L
from .feedback import _add, lines
from .recorder import write_whole

# What one kind of work may ask: "per_ref" of one thing (a report, a hunt), by its id.
DEFAULTS = {"enabled": False, "model": "haiku",
            "limits": {"per_day": 60, "report_cleanup_per_ref": 1, "hunt_judge_per_ref": 20, "review_aid_per_ref": 1}}
SYSTEM = "You help with a game made in Dive Engine. Answer only what is asked, in the form asked for."
KEYS_OUT = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX")
_gate = threading.Lock()     # one asker of this process at a time through "may I?" (see ask)


NO_CLAUDE = "the `claude` command is not installed (or not on PATH)"


class AiOff(Exception):
    """The user has not turned the engine's AI calls on (or `claude` is not installed)."""


class AiLimit(Exception):
    """A limit was reached; the message says which."""


def settings(home: Path) -> dict:
    out = json.loads(json.dumps(DEFAULTS))
    try:
        got = json.loads((home / "ai.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return out
    if isinstance(got, dict):
        out["enabled"] = got.get("enabled") is True
        if isinstance(got.get("model"), str):
            out["model"] = got["model"]
        for k, v in (got.get("limits") or {}).items() if isinstance(got.get("limits"), dict) else ():
            if isinstance(v, int) and not isinstance(v, bool) and v >= 0:
                out["limits"][k] = v
    return out


def save_settings(home: Path, s: dict) -> None:
    home.mkdir(parents=True, exist_ok=True)
    write_whole(home / "ai.json", json.dumps(s, ensure_ascii=False, indent=1))


def set_enabled(home: Path, on: bool) -> dict:
    s = settings(home)
    s["enabled"] = bool(on)
    save_settings(home, s)
    return s


def set_limit(home: Path, name: str, value: int) -> dict:
    s = settings(home)
    if name not in s["limits"]:
        raise ValueError(f"no limit named {name!r}: {', '.join(s['limits'])}")
    if value < 0:
        raise ValueError("a limit is 0 or more")
    s["limits"][name] = int(value)
    save_settings(home, s)
    return s


def today() -> str:
    return time.strftime("%Y-%m-%d")


def _log(home: Path) -> list[dict]:
    """The calls written down, one row each. A call of `ask` is written twice under one "id", when
    it starts and when it ends: the later row stands for it. A start with no end is a call that was
    cut off (the window closed); it counts, since the question was sent."""
    rows: list[dict] = []
    at: dict[str, int] = {}
    for ln in lines(home / "ai_usage.jsonl"):
        try:
            r = json.loads(ln)
        except ValueError:
            continue
        if not isinstance(r, dict):
            continue
        cid = r.get("id")
        if cid and cid in at:
            rows[at[cid]] = r
        else:
            if cid:
                at[cid] = len(rows)
            rows.append(r)
    return [r for r in rows if not r.get("void")]


def record(home: Path, purpose: str, model: str, ref: str | None = None, tokens_in: int | None = None,
           tokens_out: int | None = None, seconds: float = 0.0, ok: bool | None = True, call: str | None = None,
           void: bool = False) -> None:
    """One call, written down. `tokens_in` is everything sent, what the cache held included.
    `call`: the id of a call of `ask` (its start row has ok None); `void`: it was not made after all."""
    row = {"at": time.strftime("%Y-%m-%d %H:%M:%S"), "day": today(), "purpose": purpose, "model": model, "ref": ref,
           "tokens_in": tokens_in, "tokens_out": tokens_out, "seconds": round(seconds, 1), "ok": ok}
    if call:
        row["id"] = call
    if void:
        row["void"] = True
    _add(home / "ai_usage.jsonl", row)


def tokens_of(usage: dict | None) -> tuple[int | None, int | None]:
    """(in, out) of a Claude usage block: input with what was written to and read from the cache."""
    if not usage:
        return None, None
    return (sum(int(usage.get(k) or 0) for k in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens")),
            int(usage.get("output_tokens") or 0))


def status(home: Path) -> dict:
    """What is set and what today's calls came to. "calls" are the engine's own (limited);
    "agent" is the play window's agent run for the user's prompts (not limited)."""
    s = settings(home)
    day = [r for r in _log(home) if r.get("day") == today()]
    own = [r for r in day if r.get("purpose") != "agent"]
    by: dict[str, int] = {}
    for r in own:
        by[r["purpose"]] = by.get(r["purpose"], 0) + 1

    def tok(rows: list[dict]) -> int:
        return sum(int(r.get("tokens_in") or 0) + int(r.get("tokens_out") or 0) for r in rows)
    return {"enabled": s["enabled"], "model": s["model"], "claude": bool(shutil.which("claude")), "limits": s["limits"],
            "today": {"calls": len(own), "limit": s["limits"]["per_day"], "tokens": tok(own), "by_purpose": by,
                      "agent_runs": len(day) - len(own), "agent_tokens": tok([r for r in day if r.get("purpose") == "agent"])}}


def check(home: Path, purpose: str, ref: str | None = None) -> dict:
    """The settings, if a call for this purpose may be made now; AiOff or AiLimit says why not."""
    s = settings(home)
    if not s["enabled"]:
        raise AiOff(L.t('AI 도움이 꺼져 있습니다 (개발자 창 "버그" 탭의 맨 아래에서 켭니다. 터미널에서는 python -m dive.ai on)',
                        'AI help is off (turn it on at the foot of the developer window\'s "Bugs" tab, or: python -m dive.ai on)'))
    if RUN is _claude and not shutil.which("claude"):   # said here, before the caller does any work for the question
        raise AiOff(NO_CLAUDE)
    log = [r for r in _log(home) if r.get("purpose") != "agent"]
    used = sum(r.get("day") == today() for r in log)
    if used >= s["limits"]["per_day"]:
        raise AiLimit(f"today's limit of {s['limits']['per_day']} AI calls is used up (python -m dive.ai limit per_day N changes it)")
    per = s["limits"].get(f"{purpose}_per_ref")
    # (a call that failed, the PC offline for one, does not use up the thing's own count; it counts for the day)
    if per is not None and ref is not None and sum(r.get("purpose") == purpose and r.get("ref") == ref
                                                   and r.get("ok") is not False for r in log) >= per:
        raise AiLimit(f"{purpose} was already asked {per} time(s) for {ref}")
    return s


def _end_tree(p: subprocess.Popen) -> None:
    """End the process and all it started."""
    try:
        if os.name == "nt":
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], capture_output=True, timeout=20)
        else:
            os.killpg(p.pid, signal.SIGKILL)
    except (OSError, subprocess.SubprocessError):
        pass
    try:
        p.kill()
    except OSError:
        pass
    try:
        p.wait(10)
    except subprocess.TimeoutExpired:
        pass


_running: set[subprocess.Popen] = set()


@atexit.register
def _end_running() -> None:
    """What this process still waits for ends with it: nobody would read its answer or keep its time."""
    for p in list(_running):
        _end_tree(p)


def _run(cmd: list[str], prompt: str, cwd: str, env: dict, timeout: float) -> tuple[int, str, str]:
    """The command with the prompt on its stdin: (exit code, stdout, stderr); subprocess.TimeoutExpired
    after `timeout` seconds. Its output goes to files, not pipes, and at the timeout the whole process
    tree is ended: `claude` is a .cmd on Windows (cmd.exe, then node), and subprocess.run ends cmd.exe
    alone and then waits for the pipes node still holds, so a call that hangs would never come back.
    (A hunt the gateway starts is such a tree, too: hunt_bugs runs it here.)"""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as io:
        fin, fout, ferr = (Path(io) / n for n in ("in", "out", "err"))
        fin.write_bytes(prompt.encode("utf-8"))
        with open(fin, "rb") as i, open(fout, "wb") as o, open(ferr, "wb") as e:
            p = subprocess.Popen(cmd, stdin=i, stdout=o, stderr=e, cwd=cwd, env=env, start_new_session=os.name != "nt")
            _running.add(p)
            try:
                p.wait(timeout)
            except subprocess.TimeoutExpired:
                _end_tree(p)
                raise
            finally:
                _running.discard(p)
        return (p.returncode, fout.read_text(encoding="utf-8", errors="replace"),
                ferr.read_text(encoding="utf-8", errors="replace"))


def _claude(model: str, prompt: str, system: str, timeout: int = 300) -> dict:
    claude = shutil.which("claude")
    if not claude:
        raise AiOff(NO_CLAUDE)
    env = {k: v for k, v in os.environ.items() if k not in KEYS_OUT}
    env["CLAUDE_CODE_DISABLE_CLAUDE_MDS"] = "1"     # the user's own CLAUDE.md is not part of the question
    # No tools, no skills, and a system prompt of our own in place of Claude Code's: the model can only
    # answer, and a call sends about 1 thousand tokens beside the question instead of 36 thousand
    # (measured 2026-12-22). One line: claude.cmd on Windows cuts an argument at a line break, so
    # anything longer belongs in the prompt, which goes on stdin.
    cmd = [claude, "-p", "--model", model, "--output-format", "json", "--strict-mcp-config", "--tools", "",
           "--disable-slash-commands", "--setting-sources", "project", "--permission-mode", "dontAsk",
           "--no-session-persistence", "--system-prompt", " ".join((system or SYSTEM).split())]
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as td:     # an empty folder: the model sees the prompt only
        code, out, err = _run(cmd, prompt, td, env, timeout)
    if code != 0:
        raise RuntimeError((err or out).strip()[-800:] or f"claude ended with {code}")
    d = json.loads(out)
    if d.get("is_error"):
        raise RuntimeError(str(d.get("result"))[:800])
    return {"text": d.get("result", ""), "usage": d.get("usage")}


RUN = _claude       # (tests put their own here)


@contextlib.contextmanager
def _door(home: Path):
    """One process at a time (the launcher and the gateway are two) through "may I?" and "I am
    asking": a lock file, held for that moment only. If it cannot be had in a few seconds the asker
    goes on without it rather than never ask."""
    lock = home / "ai_usage.lock"
    fd = None
    t0 = time.time()
    try:
        home.mkdir(parents=True, exist_ok=True)
        while fd is None and time.time() - t0 < 5:
            try:
                fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            except (FileExistsError, PermissionError):
                try:
                    if time.time() - lock.stat().st_mtime > 10:     # left by a process that died
                        lock.unlink()
                        continue
                except OSError:
                    pass
                time.sleep(0.02)
    except OSError:
        pass
    try:
        yield
    finally:
        if fd is not None:
            os.close(fd)
            with contextlib.suppress(OSError):
                lock.unlink()


def ask(home: Path, purpose: str, prompt: str, *, system: str = "", ref: str | None = None) -> dict:
    """Ask the model once. {"text", "tokens_in", "tokens_out", "seconds"}; AiOff when the user has
    not turned this on, AiLimit when a limit is reached, RuntimeError when the call itself fails
    (written down all the same: a failed call was still made).

    The call is written down before it is made and again when it ends, and asking whether it may
    be made and writing that it is being made are one step: two askers at the same moment (two
    threads, or the launcher and the gateway) cannot both pass a limit, and a call cut off by the
    window closing is still counted."""
    with _gate, _door(home):
        s = check(home, purpose, ref)
        call = uuid.uuid4().hex[:12]
        record(home, purpose, s["model"], ref, ok=None, call=call)
    t0 = time.time()
    try:
        r = RUN(s["model"], prompt, system)
    except AiOff:
        record(home, purpose, s["model"], ref, call=call, void=True)    # nothing was asked
        raise
    except Exception as e:
        record(home, purpose, s["model"], ref, seconds=time.time() - t0, ok=False, call=call)
        raise RuntimeError(f"the AI call failed: {e}") from e
    tin, tout = tokens_of(r.get("usage"))
    sec = time.time() - t0
    record(home, purpose, s["model"], ref, tin, tout, sec, call=call)
    return {"text": r["text"], "tokens_in": tin, "tokens_out": tout, "seconds": round(sec, 1)}


def for_window(home: Path) -> dict:
    """The line the play window shows ({"t": "ai", ...})."""
    st = status(home)
    return {"t": "ai", "enabled": st["enabled"], "claude": st["claude"], "model": st["model"], **st["today"]}


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="dive.ai", description=__doc__.split("\n")[0])
    ap.add_argument("do", choices=("status", "on", "off", "limit"))
    ap.add_argument("name", nargs="?")
    ap.add_argument("value", nargs="?", type=int)
    ap.add_argument("--home", default=os.environ.get("DIVE_HOME", "."))
    a = ap.parse_args(argv)
    home = Path(a.home).resolve()
    try:
        if a.do in ("on", "off"):
            set_enabled(home, a.do == "on")
        elif a.do == "limit":
            if a.name is None or a.value is None:
                ap.error("limit NAME VALUE")
            set_limit(home, a.name, a.value)
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    print(json.dumps(status(home), ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
