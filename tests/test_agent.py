"""The prompt box -> AI agent bridge (dive/agent.py) with a fake agent in place of claude."""

import json
import sys
import threading
import time
from pathlib import Path

import pytest

from dive import agent, feedback, load_game

FAKE = r'''
import json, sys, time
msg = json.loads(sys.stdin.read())["message"]["content"]
text = msg[0]["text"]
print(json.dumps({"type": "system", "subtype": "init"}), flush=True)
print(json.dumps({"type": "assistant", "message": {"content": [
    {"type": "tool_use", "name": "mcp__delve__replay_bug_report", "input": {"report_id": "r001"}},
    {"type": "tool_use", "name": "Edit", "input": {"file_path": "native/games/delve/src/lib.rs"}}]}}), flush=True)
if "slow" in text:
    time.sleep(60)
ok = "r001" in text and "<request>" in text
print(json.dumps({"type": "result", "is_error": not ok, "result": "슬라임 속도를 낮췄습니다", "duration_ms": 2100,
                  "usage": {"input_tokens": 40, "cache_read_input_tokens": 9000, "output_tokens": 300}}), flush=True)
'''


def run(tmp_path, monkeypatch, text, stop_after=None, code=FAKE):
    fake = tmp_path / "fake_claude.py"
    fake.write_text(code, encoding="utf-8")
    monkeypatch.setenv("DIVE_AGENT_CMD", json.dumps([sys.executable, str(fake)]))
    got = []
    a = agent.Agent(load_game("delve"), tmp_path, got.append)
    threading.Thread(target=a.start, args=(text, "r001"), daemon=True).start()     # (one that hangs fails the test, no more)
    t0 = time.time()
    while not any(m["kind"] in ("done", "error") for m in got) and time.time() - t0 < 30:
        if stop_after is not None and time.time() - t0 > stop_after:
            a.stop()
            stop_after = None
        time.sleep(0.05)
    return got


def test_steps_and_result_reach_the_window(tmp_path, monkeypatch):
    monkeypatch.setattr(agent.tempfile, "tempdir", str(tmp_path))
    got = run(tmp_path, monkeypatch, "슬라임이 너무 빨라요")
    assert all(m["t"] == "agent" for m in got)
    steps = [m["text"] for m in got if m["kind"] == "step"]
    assert any("게임 도구: replay_bug_report" in s for s in steps)
    assert any("수정: lib.rs" in s for s in steps)
    assert got[-1] == {"t": "agent", "kind": "done", "text": "슬라임 속도를 낮췄습니다"}
    assert not list(tmp_path.glob("dive_agent_*")), "the files it was run through are gone"
    # what the run used is written down beside the engine's own AI calls (dive/ai.py), outside their limit
    from dive import ai
    today = ai.status(tmp_path)["today"]
    assert (today["agent_runs"], today["agent_tokens"], today["calls"]) == (1, 9340, 0)


def test_stop_ends_the_agent(tmp_path, monkeypatch):
    got = run(tmp_path, monkeypatch, "slow", stop_after=1.0)
    assert got[-1]["kind"] == "error" and "멈춤" in got[-1]["text"]


RESULT = 'import json, subprocess, sys, time\nprint(json.dumps({"type": "result", "is_error": False, "result": "끝냈습니다"}))\n'


@pytest.mark.parametrize("code, kind, text", [
    ("import sys\nfor _ in range(200): sys.stderr.write('warning ' * 12 + '\\n')\n" + RESULT, "done", "끝냈습니다"),
    ("""print('[1]\\n"x"\\n{"type": "assistant", "message": {"content": "words"}}\\n{"type": "assistant", "message": null}')\n""" + RESULT, "done", "끝냈습니다"),
    (RESULT + "sys.stdout.flush()\nsubprocess.Popen([sys.executable, '-c', 'import time; time.sleep(25)'])\n", "done", "끝냈습니다"),
    ("import sys\nsys.exit('error: unknown option --effort')", "error", "AI 실행 실패: error: unknown option --effort"),
    ("import sys\nprint('{\"type\": \"result\", \"is_error\": true, \"result\": \"Please run /login\"}')\nsys.exit(1)", "error", "AI 실행 실패: Please run /login"),
    ("import sys\nsys.exit(3)", "error", "AI 실행 실패: 종료 코드 3"),
], ids=["many warnings", "lines of another form", "a program of its own lives on", "an option it does not know", "not logged in", "without a word"])
def test_every_run_ends_with_the_program_and_in_its_words(tmp_path, monkeypatch, code, kind, text):
    """None of these reads what it is asked. With no end told, the window would take no other prompt."""
    since = time.time()
    got = run(tmp_path, monkeypatch, "x", code=code)
    assert got[-1] == {"t": "agent", "kind": kind, "text": text} and time.time() - since < 20


def test_an_ai_that_hangs_can_be_stopped_with_all_it_started(tmp_path, monkeypatch):
    code = ("import subprocess, sys, time\nchild = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
            f"open({str(tmp_path / 'child')!r}, 'w').write(str(child.pid))\ntime.sleep(60)\n")
    since = time.time()
    got = run(tmp_path, monkeypatch, "x" * 100_000, stop_after=3.0, code=code)
    assert "멈춤" in got[-1]["text"] and time.time() - since < 20
    child = int((tmp_path / "child").read_text())
    while feedback.pid_alive(child) and time.time() - since < 20:
        time.sleep(0.05)
    assert not feedback.pid_alive(child)


def test_with_no_claude_code_the_window_says_what_to_do(tmp_path, monkeypatch):
    monkeypatch.delenv("DIVE_AGENT_CMD", raising=False)
    monkeypatch.setattr(agent.shutil, "which", lambda name: None)
    got = []
    agent.Agent(load_game("delve"), tmp_path, got.append).start("x", "r001")
    assert [m["kind"] for m in got] == ["error"] and "설치하고 로그인하거나" in got[0]["text"]


def test_the_agent_is_confined(monkeypatch):
    """Edits only in the game's folders, no shell, the private folders unreadable, no API key."""
    monkeypatch.setattr(agent.shutil, "which", lambda name: name)  # the command line, with or without Claude Code installed
    cmd = agent.claude_command("sonnet", Path("cfg.json"), "delve") if not __import__("os").environ.get(
        "DIVE_AGENT_CMD") else None
    if cmd is None:
        return
    allowed = cmd[cmd.index("--allowedTools") + 1:cmd.index("--disallowedTools")]
    assert set(allowed) == {"Read", "Glob", "Grep", "Edit(games/delve/**)", "Edit(native/games/delve/**)",
                            "Write(games/delve/**)", "Write(native/games/delve/**)", "mcp__delve"}
    # the level being played may be changed too, where it is the repository's own and not private
    assert agent.level_folder(agent.ROOT / "levels/tilerun_1.txt") == "levels" and agent.level_folder(agent.ROOT / "runtime/x.txt") is None
    assert agent.level_folder(agent.ROOT / "games/delve/levels/delve_1.txt") == "games/delve/levels"
    assert agent.level_folder(Path("C:/elsewhere/levels/a.txt") if __import__("os").name == "nt" else Path("/elsewhere/levels/a.txt")) is None
    more = agent.claude_command("sonnet", Path("cfg.json"), "tilerun", "levels")
    assert {"Edit(levels/**)", "Write(levels/**)"} <= set(more[more.index("--allowedTools") + 1:more.index("--disallowedTools")])
    denied = cmd[cmd.index("--disallowedTools") + 1:cmd.index("--no-session-persistence")]
    assert "Read(runtime/**)" in denied and "Read(.env*)" in denied
    assert "dontAsk" in cmd and "--strict-mcp-config" in cmd and "claude-sonnet-5-5" in cmd
