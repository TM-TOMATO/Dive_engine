"""The engine's own AI calls (M6-3, dive/ai.py): off by default, written down, limited."""

import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

from dive import ai, lang, load_game, play


@pytest.fixture
def calls(monkeypatch):
    """A model that answers "ok" and says what it used; the calls made are in the list."""
    made = []

    def run(model, prompt, system):
        made.append((model, prompt, system))
        if "fail" in prompt:
            raise RuntimeError("no answer")
        return {"text": "ok", "usage": {"input_tokens": 10, "cache_read_input_tokens": 900, "cache_creation_input_tokens": 90, "output_tokens": 7}}
    monkeypatch.setattr(ai, "RUN", run)
    return made


def test_nothing_is_asked_until_the_user_turns_it_on(tmp_path, calls, monkeypatch):
    assert ai.settings(tmp_path) == ai.DEFAULTS and ai.DEFAULTS["enabled"] is False
    with pytest.raises(ai.AiOff):
        ai.ask(tmp_path, "report_cleanup", "tidy this", ref="r001")
    assert calls == [] and not (tmp_path / "ai_usage.jsonl").exists()
    st = ai.status(tmp_path)
    assert st["enabled"] is False and st["today"] == {"calls": 0, "limit": 60, "tokens": 0, "by_purpose": {}, "agent_runs": 0, "agent_tokens": 0}
    # a settings file someone broke by hand is "off", not an error
    (tmp_path / "ai.json").write_text('{"enabled": "yes", "limits": {"per_day": -3, "hunt_judge_per_ref": true}}', encoding="utf-8")
    assert ai.settings(tmp_path) == ai.DEFAULTS
    # what says so names the tab with the switch as the window does (it sent people to a "report tab")
    panel = (Path(ai.__file__).parents[1] / "native/dive_play/src/window/panel.rs").read_text(encoding="utf-8")
    for korean, tab in ((True, "버그"), (False, "Bugs")):
        monkeypatch.setattr(lang, "_korean", korean)
        with pytest.raises(ai.AiOff, match=f'"{tab}"'):
            ai.check(tmp_path, "hunt_judge")
        assert f'"{tab} {{}}"' in panel, f"the window has no tab {tab!r}"


def test_calls_of_two_programs_are_all_written_down(tmp_path):
    """The launcher and the gateway write into one file. On Windows a line went over another's now and then: a call that no limit counted."""
    gateway = ("import sys; from pathlib import Path; from dive import ai; print('ready', flush=True)\n"
               "for n in range(60): ai.record(Path(sys.argv[1]), 'judge', 'haiku', str(n))")
    with subprocess.Popen([sys.executable, "-c", gateway, str(tmp_path)], cwd=Path(ai.__file__).parents[1], stdout=subprocess.PIPE) as p:
        p.stdout.readline()
        for n in range(60):
            ai.record(tmp_path, "tidy", "haiku", str(n))
    said = [(r["purpose"], int(r["ref"])) for r in ai._log(tmp_path)]
    assert sorted(said) == [(who, n) for who in ("judge", "tidy") for n in range(60)]


def test_a_call_is_written_down_and_counted(tmp_path, calls):
    ai.set_enabled(tmp_path, True)
    r = ai.ask(tmp_path, "report_cleanup", "tidy this", system="be short", ref="r001")
    assert r["text"] == "ok" and (r["tokens_in"], r["tokens_out"]) == (1000, 7), "what the cache held is use too"
    assert calls == [("haiku", "tidy this", "be short")]
    start, end = [json.loads(x) for x in (tmp_path / "ai_usage.jsonl").read_text(encoding="utf-8").splitlines()]
    assert start["id"] == end["id"] and start["ok"] is None, "written when it starts and again when it ends"
    (row,) = ai._log(tmp_path)
    assert (row["purpose"], row["ref"], row["model"], row["ok"], row["day"]) == ("report_cleanup", "r001", "haiku", True, ai.today())
    assert "tidy" not in json.dumps(row), "the log holds counts, not what was asked"
    # a call that fails was still made
    with pytest.raises(RuntimeError, match="no answer"):
        ai.ask(tmp_path, "hunt_judge", "fail", ref="hunt1")
    # the play window's agent is the user's own request: shown, not limited
    ai.record(tmp_path, "agent", "sonnet", None, 50_000, 2_000, 41.0)
    st = ai.status(tmp_path)["today"]
    assert st == {"calls": 2, "limit": 60, "tokens": 1007, "by_purpose": {"report_cleanup": 1, "hunt_judge": 1},
                  "agent_runs": 1, "agent_tokens": 52_000}
    assert ai.for_window(tmp_path) | {"claude": True} == {"t": "ai", "enabled": True, "claude": True, "model": "haiku", **st}


def test_a_damaged_log_is_counted_as_far_as_it_can_be_read(tmp_path, calls):
    """(after a power cut) An error here would stop every call and the launcher's own agent."""
    ai.record(tmp_path, "report_cleanup", "haiku", "문")
    p = tmp_path / "ai_usage.jsonl"
    p.write_bytes(p.read_bytes().replace(b'"r', b'"\xeb', 1) + b"\xeb\x00\n")
    ai.record(tmp_path, "report_cleanup", "haiku", "r002")
    assert ai._log(tmp_path)[-1]["ref"] == "r002" and ai.status(tmp_path)["today"]["calls"] >= 1


def test_limits_hold_whatever_the_caller_does(tmp_path, calls, monkeypatch):
    ai.set_enabled(tmp_path, True)
    # once per report
    ai.ask(tmp_path, "report_cleanup", "a", ref="r001")
    with pytest.raises(ai.AiLimit, match="r001"):
        ai.ask(tmp_path, "report_cleanup", "a again", ref="r001")
    ai.ask(tmp_path, "report_cleanup", "b", ref="r002")
    # twenty per hunt (set to 3 here: limits are the user's to change)
    ai.set_limit(tmp_path, "hunt_judge_per_ref", 3)
    for i in range(3):
        ai.ask(tmp_path, "hunt_judge", f"play {i}", ref="hunt1")
    with pytest.raises(ai.AiLimit, match="hunt1"):
        ai.ask(tmp_path, "hunt_judge", "play 3", ref="hunt1")
    ai.ask(tmp_path, "hunt_judge", "play 0", ref="hunt2")
    assert len(calls) == 6
    # one total a day; the agent's runs do not count against it
    ai.record(tmp_path, "agent", "sonnet")
    ai.set_limit(tmp_path, "per_day", 7)
    ai.ask(tmp_path, "hunt_judge", "play 1", ref="hunt2")
    with pytest.raises(ai.AiLimit, match="today"):
        ai.ask(tmp_path, "hunt_judge", "play 2", ref="hunt2")
    assert len(calls) == 7
    # tomorrow the day's count starts again; what was asked of one report stays asked
    monkeypatch.setattr(ai, "today", lambda: "2099-01-01")
    ai.ask(tmp_path, "hunt_judge", "play 2", ref="hunt2")
    with pytest.raises(ai.AiLimit, match="r001"):
        ai.ask(tmp_path, "report_cleanup", "a", ref="r001")
    with pytest.raises(ValueError):
        ai.set_limit(tmp_path, "per_week", 5)
    # off again: nothing more
    ai.set_enabled(tmp_path, False)
    with pytest.raises(ai.AiOff):
        ai.ask(tmp_path, "hunt_judge", "x", ref="hunt9")
    assert len(calls) == 8


def test_the_command_line_shows_and_sets(tmp_path):
    env = dict(os.environ, DIVE_HOME=str(tmp_path))
    run = lambda *a: subprocess.run(["uv", "run", "python", "-X", "utf8", "-m", "dive.ai", *a], capture_output=True, text=True,  # noqa: E731
                                    encoding="utf-8", env=env, timeout=120)
    assert json.loads(run("status").stdout)["enabled"] is False
    assert json.loads(run("on").stdout)["enabled"] is True
    assert json.loads(run("limit", "per_day", "5").stdout)["limits"]["per_day"] == 5
    assert run("limit", "nope", "5").returncode == 2
    assert json.loads(run("off").stdout)["enabled"] is False and json.loads((tmp_path / "ai.json").read_text(encoding="utf-8"))["limits"]["per_day"] == 5


def test_the_window_turns_it_on_and_is_told_the_use(tmp_path, monkeypatch):
    """The launcher's part: the window's on/off, and the line it shows."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")

    class Proc:
        stdout = [json.dumps({"t": "ai", "do": "on"}) + "\n", "not json\n", json.dumps({"t": "ai", "do": "off"}) + "\n"]

    class Router:
        sent = []

        def send(self, m):
            self.sent.append(m)
    play.serve_window(Proc(), Router(), None, tmp_path, "tilerun")
    assert [(m["t"], m["enabled"]) for m in Router.sent] == [("ai", True), ("ai", False)]
    assert ai.settings(tmp_path)["enabled"] is False


def test_the_window_shows_the_line_and_asks(tmp_path, monkeypatch):
    if os.name != "nt" and not os.environ.get("DISPLAY"):
        pytest.skip("no display")
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    from pathlib import Path
    root = Path(__file__).resolve().parents[1]
    base = play.command(load_game("tilerun"), root / "levels/tilerun_1.txt", tmp_path, 0) + ["--ticks", "5", "--mute"]
    (tmp_path / "in.json").write_text("[]", encoding="utf-8")
    ctl = tmp_path / "c.jsonl"
    ctl.write_text(json.dumps(ai.for_window(tmp_path)) + "\n" + json.dumps({"t": "do_ai", "do": "on"}) + "\n", encoding="utf-8")
    r = subprocess.run(base + ["--inputs", str(tmp_path / "in.json"), "--screenshot", str(tmp_path / "s.png"), "--control", str(ctl)],
                       capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180)
    assert r.returncode == 0, r.stderr
    assert [json.loads(x) for x in r.stdout.splitlines() if x.startswith("{")] == [{"t": "ai", "do": "on"}]


def test_two_askers_at_once_cannot_both_pass_a_limit(tmp_path, monkeypatch):
    """(M6 review) Asking whether a call may be made and writing that it is being made are one step."""
    ai.set_enabled(tmp_path, True)
    go, made, out = threading.Event(), [], []

    def slow(model, prompt, system):
        made.append(prompt)
        go.wait(10)
        return {"text": "ok", "usage": {}}
    monkeypatch.setattr(ai, "RUN", slow)

    def one(n):
        try:
            ai.ask(tmp_path, "report_cleanup", f"q{n}", ref="r001")
            out.append("ok")
        except ai.AiLimit:
            out.append("limit")
    ts = [threading.Thread(target=one, args=(i,)) for i in range(4)]
    for t in ts:
        t.start()
    t0 = time.time()
    while out.count("limit") < 3 and time.time() - t0 < 10:
        time.sleep(0.02)
    assert out == ["limit"] * 3 and len(made) == 1, "the others are refused while the first is still on its way"
    go.set()
    for t in ts:
        t.join(10)
    assert sorted(out) == ["limit", "limit", "limit", "ok"] and not (tmp_path / "ai_usage.lock").exists()
    assert ai.status(tmp_path)["today"]["calls"] == 1


def test_a_call_cut_off_counts_and_a_call_that_failed_does_not_use_up_the_things_own_count(tmp_path, calls, monkeypatch):
    ai.set_enabled(tmp_path, True)
    # the window closed while the model was answering: the question was sent
    ai.record(tmp_path, "report_cleanup", "haiku", "r001", ok=None, call="abc123")
    with pytest.raises(ai.AiLimit, match="r001"):
        ai.ask(tmp_path, "report_cleanup", "a", ref="r001")
    assert ai.status(tmp_path)["today"]["calls"] == 1
    # offline, logged out: the report's one question is still there; the day's count has the try
    with pytest.raises(RuntimeError):
        ai.ask(tmp_path, "report_cleanup", "fail", ref="r002")
    assert ai.ask(tmp_path, "report_cleanup", "b", ref="r002")["text"] == "ok"
    assert ai.status(tmp_path)["today"]["calls"] == 3
    # a call that turned out not to be possible was not made
    def gone(model, prompt, system):
        raise ai.AiOff("no claude")
    monkeypatch.setattr(ai, "RUN", gone)
    with pytest.raises(ai.AiOff):
        ai.ask(tmp_path, "report_cleanup", "c", ref="r003")
    assert ai.status(tmp_path)["today"]["calls"] == 3 and all(r["ref"] != "r003" for r in ai._log(tmp_path))


def _alive(pid: int) -> bool:
    if os.name == "nt":
        return str(pid).encode() in subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/NH"], capture_output=True).stdout
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    try:    # (ended and not yet collected is not running)
        return open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        return True


def test_a_call_that_hangs_comes_back_at_the_timeout_and_leaves_nothing_running(tmp_path):
    """(M6 review) `claude` is a .cmd on Windows: ending cmd.exe alone left node holding the pipes."""
    child = tmp_path / "child.py"
    child.write_text("import subprocess, sys, time\n"
                     "p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(300)'])\n"
                     "open(sys.argv[1], 'w').write(str(p.pid))\n"
                     "print('started', flush=True)\n"
                     "time.sleep(300)\n", encoding="utf-8")
    cwd = tmp_path / "cwd"
    cwd.mkdir()
    t0 = time.time()
    with pytest.raises(subprocess.TimeoutExpired):
        ai._run([sys.executable, str(child), str(tmp_path / "pid")], "hello", str(cwd), dict(os.environ), 4)
    assert time.time() - t0 < 40
    pid = int((tmp_path / "pid").read_text())
    t0 = time.time()
    while _alive(pid) and time.time() - t0 < 10:
        time.sleep(0.2)
    assert not _alive(pid), "what the command started is ended with it"
    code, out, err = ai._run([sys.executable, "-X", "utf8", "-c", "import sys; print(sys.stdin.read().upper()); print('e', file=sys.stderr)"],
                             "héllo 한글", str(cwd), dict(os.environ), 60)
    assert (code, out.strip(), err.strip()) == (0, "HÉLLO 한글", "e")
