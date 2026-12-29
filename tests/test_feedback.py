"""Play window prompt -> the user's own chat agent (dive/feedback.py, the gateway tools, the launcher's
Router), without a real window or agent."""

import asyncio
import errno
import importlib
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

from dive import feedback, load_game, making, play

ROOT = Path(__file__).resolve().parent.parent


def test_inbox_round_trip(tmp_path):
    box = feedback.Inbox(tmp_path, "delve")
    assert box.window() is None and box.listener() is None
    box.open_window("delve_1")  # this test process stands in for the launcher
    assert box.window()["level"] == "delve_1"
    assert box.wait(0.1, "chat") == {"window_open": True, "request": None}
    assert box.listener() == "chat"  # it just waited: fresh heartbeat
    rid = box.put("슬라임이 너무 빨라요", "r001")
    got = box.wait(1, "chat")["request"]
    assert got["id"] == rid and got["text"] == "슬라임이 너무 빨라요" and got["report"] == "r001"
    assert box.take() is None  # taken once
    assert box.reply(rid, "text", "속도를 낮추는 중") == {"cancelled": False}
    assert box.reply(rid, "done", "낮췄습니다") == {"cancelled": False}
    assert [m["kind"] for m in box.replies(rid)] == ["text", "done"]
    assert box.request(rid)["state"] == "done"
    box.close_window()
    assert box.wait(5, "chat") == {"window_open": False}  # the agent stops at once


def test_stop_in_the_window_cancels(tmp_path):
    box = feedback.Inbox(tmp_path, "delve")
    box.open_window("delve_1")
    rid = box.put("x", "r001")
    box.wait(1, "chat")
    box.cancel(rid)
    assert box.reply(rid, "text", "...")["cancelled"] is True


def test_a_dead_window_is_closed(tmp_path):
    box = feedback.Inbox(tmp_path, "delve")
    p = subprocess.Popen([sys.executable, "-c", "pass"])
    p.wait()
    (box.dir).mkdir(parents=True)
    (box.dir / "window.json").write_text(json.dumps({"pid": p.pid, "level": "x"}), encoding="utf-8")
    assert box.window() is None
    assert feedback.pid_alive(os.getpid())
    # a power cut leaves the file, and its number goes to a program of today (this one)
    (box.dir / "window.json").write_text(json.dumps({"pid": os.getpid(), "level": "x", "since": time.time() - 86400}), encoding="utf-8")
    assert box.window() is None and feedback.open_games(tmp_path) == []
    box.open_window("x")
    assert box.window()["level"] == "x" and feedback.open_games(tmp_path) == ["delve"]


def test_a_window_on_its_way_is_not_open_yet(tmp_path):
    """It is built first, for minutes at the first time."""
    box = feedback.Inbox(tmp_path, "delve")
    box.opening("delve_1")
    assert box.window() is None and box.coming()["level"] == "delve_1" and feedback.open_games(tmp_path) == []
    box.open_window("delve_1")
    assert box.window() and box.coming() is None and feedback.open_games(tmp_path) == ["delve"]
    # what the open window says is wrong with look.json, until it reads it well
    assert box.refused() is None
    box.refuse("look.json: unknown field `hudd`")
    assert box.refused() == "look.json: unknown field `hudd`"
    box.refuse(None)
    assert box.refused() is None
    box.refuse("again")
    box.close_window()
    assert box.refused() is None
    box.open_window("delve_1")
    assert box.refused() is None, "that was another window"


def test_a_heartbeat_passes_whoever_reads_it(tmp_path):
    """The launcher reads every second what a waiting chat writes twice a second. (Windows: a file that is open
    for reading cannot be replaced, and one that is being replaced cannot be opened.)"""
    box, over, seen = feedback.Inbox(tmp_path, "delve"), threading.Event(), set()
    box.beat("chat")

    def read():
        while not over.is_set():
            seen.add(box.listener())
    t = threading.Thread(target=read)
    t.start()
    try:
        for _ in range(300):
            box.beat("chat")
    finally:
        over.set()
        t.join()
    assert seen == {"chat"}
    box.open_window("delve_1")
    with (box.dir / "window.json").open():
        box.close_window()      # (nor deleted: the launcher ends all the same)


def test_two_threads_may_end_one_request(tmp_path):
    """The stop button and the watch over the request, in the same moment."""
    box, failed = feedback.Inbox(tmp_path, "delve"), []
    rids = [box.put(str(i), "r001") for i in range(20) if not time.sleep(0.002)]

    def cancel():
        try:
            for rid in rids:
                box.cancel(rid)
        except OSError as e:
            failed.append(e)
    threads = [threading.Thread(target=cancel) for _ in range(4)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert failed == [] and {box.request(rid)["state"] for rid in rids} == {"cancelled"}


def test_one_request_goes_to_one_chat(tmp_path, monkeypatch):
    a, b = feedback.Inbox(tmp_path, "delve"), feedback.Inbox(tmp_path, "delve")
    rid = a.put("문을 더 크게", "r001")
    seen = b.peek()
    monkeypatch.setattr(b, "peek", lambda: dict(seen))     # (both look in the same moment)
    assert a.take()["id"] == rid and b.take() is None
    assert a.request(rid)["state"] == "taken"


def test_a_damaged_letter_or_a_strange_one_costs_no_more_than_its_line(tmp_path):
    """After a power cut a letter of the work log may be half there; and a text may hold what other programs
    take for the end of a line."""
    box = feedback.Inbox(tmp_path, "delve")
    box.log("Codex", "하나", "done")
    p = box.dir / "worklog.jsonl"
    p.write_bytes(p.read_bytes().replace("하나".encode(), "하나".encode()[:-1]))
    box.log("Codex", "둘", "done")
    assert box.recent(5)[-1]["request"] == "둘"
    # the last line may be cut short, or end in zeros: the next one does not go with it
    for text, damage in (("셋", lambda b: b[:-9]), ("넷", lambda b: b + b"\0" * 9)):
        p.write_bytes(damage(p.read_bytes()))
        box.log("Codex", text, "done")
    assert [e["request"] for e in box.recent(5)][1:] == ["셋", "넷"]
    rid = box.put("x", "r001")
    box.take()
    box.reply(rid, "text", "한 줄\u2028다음 줄")
    box.reply(rid, "done", "끝")
    assert [(m["kind"], m["text"]) for m in box.replies(rid)] == [("text", "한 줄\u2028다음 줄"), ("done", "끝")]


def test_a_value_set_again_by_hand_changes_its_own_line_and_no_other(tmp_path):
    """The lines before it are what others asked and did, whatever is in them."""
    for case, log in (("as it is written", lambda b: b), ("as Windows wrote it before", lambda b: b.replace(b"\n", b"\r\n")),
                      ("cut short", lambda b: b[:-9])):
        box = feedback.Inbox(tmp_path, case)
        for end in "\u2028\u2029\u0085":    # (the ends of a line in a text pasted from a web page)
            box.log("Codex", f"한 줄{end}다음 줄", "done")
        p = box.dir / "worklog.jsonl"
        p.write_bytes(before := log(p.read_bytes()))
        for v in (5, 6, 7):
            box.relog("사용자", f"조정값 speed = {v}")
        after = p.read_bytes()
        assert after.startswith(before), case
        assert json.loads(after[len(before):])["result"] == "조정값 speed = 7", case


def test_two_programs_write_into_one_work_log_at_the_same_moment(tmp_path):
    """The gateway writes what a chat did, the launcher what is set by hand (the last line anew while a slider is dragged)."""
    chat = ("import sys; from dive import feedback; box = feedback.Inbox(sys.argv[1], 'delve'); print('ready', flush=True)\n"
            "for n in range(40): box.log('Codex', str(n), 'done')")
    box, n = feedback.Inbox(tmp_path, "delve"), 0
    with subprocess.Popen([sys.executable, "-c", chat, str(tmp_path)], cwd=ROOT, stdout=subprocess.PIPE) as p:
        p.stdout.readline()
        while n == 0 or p.poll() is None:
            n += 1
            box.relog("사용자", f"조정값 speed = {n}")
            time.sleep(0.005)   # (a slider rests too: on a slow disk the chat would wait until it gives up)
    rows = [json.loads(line) for line in feedback.lines(box.dir / "worklog.jsonl")]
    assert [e["request"] for e in rows if e["by"] == "Codex"] == [str(k) for k in range(40)]
    assert [e["result"] for e in rows if e["by"] != "Codex"][-1] == f"조정값 speed = {n}"


def test_a_log_that_cannot_be_locked_is_written_all_the_same(tmp_path, monkeypatch):
    module, name = ("msvcrt", "locking") if os.name == "nt" else ("fcntl", "flock")
    box, tries = feedback.Inbox(tmp_path, "delve"), []
    monkeypatch.setattr(feedback.time, "sleep", lambda s: None)
    # (a disk that knows no locks: at once; a program that hangs and holds it: after a while)
    for error, waits in ((OSError(errno.EINVAL, "no locks here"), False), (PermissionError(errno.EACCES, "in use"), True)):
        tries.clear()

        def refuse(*a):
            tries.append(a)
            raise error
        monkeypatch.setattr(importlib.import_module(module), name, refuse)
        box.log("Codex", str(error), "done")
        assert box.recent(1)[0]["request"] == str(error) and (len(tries) > 1) == waits, error


def test_a_new_window_ends_what_an_earlier_one_left(tmp_path):
    """A chat was at a request when the power went: nobody is connected any more. What ended days ago goes."""
    box = feedback.Inbox(tmp_path, "delve")
    box.open_window("delve_1")
    asked = {}
    for text in ("days ago", "today", "under way"):
        asked[text] = rid = box.put(text, "r001")
        assert box.wait(1, "chat")["request"]["id"] == rid
        if text != "under way":
            box.reply(rid, "done", "했습니다")
        time.sleep(0.002)   # (an id is a time)
    old = box.dir / "requests" / f"{asked['days ago']}.json"
    os.utime(old, (time.time() - 5 * 86400,) * 2)
    (box.dir / "listener.json").write_text(json.dumps({"seen": time.time() - 60, "client": "chat"}), encoding="utf-8")
    assert box.listener() == "chat", "(it works on what it took)"
    box.open_window("delve_1")
    assert box.listener() is None and box.request(asked["under way"])["state"] == "cancelled"
    assert box.request(asked["today"])["state"] == "done" and box.replies(asked["today"])
    left = sorted(p.name.split(".")[0] for d in ("requests", "replies") for p in (box.dir / d).iterdir())
    assert not old.exists() and asked["days ago"] not in left and len(left) == 5, left


class FakeAgent:
    model = "haiku"

    def __init__(self):
        self.started, self.histories = [], []
        self.emit = lambda m: None

    def busy(self):
        return False

    def start(self, text, report, history=None):
        self.started.append((text, report))
        self.histories.append(history)

    def stop(self):
        pass


def test_what_was_asked_before_is_told_whatever_was_set_by_hand_since(tmp_path):
    for what in ("tune", "level", "level_undo"):
        ai = FakeAgent()
        r = play.Router(feedback.Inbox(tmp_path, what), ai, lambda m: None, True, lambda: True)
        for n in range(6):
            r.inbox.log("Claude", f"문 {n}을 더 크게", "done")
        for n in range(7):
            r.by_hand({"what": what, "name": f"손 {n}", "value": n})
        r.start("그 문을 조금만 작게", "r002")
        told = " ".join(e["request"] + e["result"] for e in ai.histories[0])
        assert re.findall(r"[문손] \d", told) == [f"문 {n}" for n in range(1, 6)] + [f"손 {n}" for n in range(2, 7)], what
    # (each stands where it was done, and nothing is told from before the first that was asked)
    box = feedback.Inbox(tmp_path, "both")
    for n, status in enumerate(("by_hand", "done", "by_hand", "by_hand", "by_hand", "error")):
        box.log("x", "", status, str(n))
    assert [e["result"] for e in box.recent(2)] == ["1", "3", "4", "5"] and box.recent(0) == []


def test_a_stop_with_nothing_under_way_frees_the_window(tmp_path):
    """Its button is "stop" as long as it takes the AI for working: it takes no prompt then."""
    sent, ai = [], FakeAgent()
    r = play.Router(feedback.Inbox(tmp_path, "delve"), ai, sent.append, True, lambda: True)

    class Proc:
        stdout = [json.dumps({"t": "agent_stop"})]
    play.serve_window(Proc(), r)
    assert sent == [{"t": "agent", "kind": "error", "text": "멈출 AI 작업이 없습니다"}]
    # with one under way its own end says so
    r.ai_job = {"text": "x", "report": "r001"}
    play.serve_window(Proc(), r)
    assert len(sent) == 1 and r.ai_job["stopped"]
    # and what a chat is at is told to the chat
    r.current = r.inbox.put("문을 더 크게", "r001")
    play.serve_window(Proc(), r)
    assert len(sent) == 1


def test_a_file_somebody_reads_right_now_is_written_a_moment_later(tmp_path, monkeypatch):
    # (Windows refuses to put a file in the place of one that is open: the window's thread reads the requests)
    real, tries = os.replace, []

    def replace(a, b):
        tries.append(b)
        if len(tries) < 4:
            raise PermissionError(5, "in use")
        real(a, b)
    monkeypatch.setattr(os, "replace", replace)
    feedback._write(tmp_path / "x.json", {"a": 1})
    assert len(tries) == 4 and feedback._read(tmp_path / "x.json") == {"a": 1}


def test_what_the_launcher_fails_at_is_said_and_it_goes_on(tmp_path, monkeypatch):
    """Its end would leave a window with nobody behind it, where the AI is at work for ever."""
    sent, ai = [], FakeAgent()
    ai.emit = sent.append
    r = play.Router(feedback.Inbox(tmp_path, "delve"), ai, sent.append, True, lambda: True)
    monkeypatch.setattr(ai, "start", lambda *a, **k: 1 / 0)
    monkeypatch.setattr(r, "decide", lambda *a: 1 / 0)

    class Proc:
        stdout = ["null", "[1]", *(json.dumps(m) for m in ({"t": "agent", "text": "x", "report": "r001"}, {"t": "change", "id": "c001", "do": "revert"}))]
    play.serve_window(Proc(), r)
    assert [(m["t"], m.get("kind")) for m in sent] == [("agent", "error"), ("notice", None)]
    assert all("ZeroDivisionError" in m["text"] for m in sent) and not r.working()


def test_router_prefers_the_chat_then_falls_back(tmp_path):
    box = feedback.Inbox(tmp_path, "delve")
    box.open_window("delve_1")
    sent, ai, alive = [], FakeAgent(), [True]
    r = play.Router(box, ai, sent.append, True, lambda: alive[0])
    r.start("보석을 분홍색으로", "r001")  # no chat listens: the launcher's own agent
    assert ai.started == [("보석을 분홍색으로", "r001")]

    # a chat agent waits (as wait_for_player_request does) and answers
    def chat():
        q = box.wait(10, "Claude Code")["request"]
        box.reply(q["id"], "text", "look.json 수정 중")
        box.reply(q["id"], "done", "분홍색으로 바꿨습니다")
    t = threading.Thread(target=chat)
    t.start()
    time.sleep(0.3)
    r.start("열쇠를 보라색으로", "r002")
    t.join()
    t0 = time.time()
    while not any(m.get("kind") == "done" for m in sent) and time.time() - t0 < 10:
        time.sleep(0.05)
    assert ai.started == [("보석을 분홍색으로", "r001")]  # not the fallback this time
    kinds = [(m["kind"], m["text"]) for m in sent if m["t"] == "agent"]
    assert kinds[0][0] == "step" and "Claude Code" in kinds[0][1]
    assert ("text", "look.json 수정 중") in kinds and kinds[-1] == ("done", "분홍색으로 바꿨습니다")
    alive[0] = False

    # the shared work log has both, whichever agent did the work
    ai.emit({"t": "agent", "kind": "done", "text": "보석 색을 바꿨습니다"})  # the fallback's first job ends
    t0 = time.time()
    while len(box.recent(10)) < 2 and time.time() - t0 < 5:
        time.sleep(0.05)
    log = box.recent(10)
    assert {(e["by"], e["request"], e["status"]) for e in log} == {
        ("Claude Code", "열쇠를 보라색으로", "done"), ("자동 실행 (haiku)", "보석을 분홍색으로", "done")}, log
    assert any(e["result"] == "분홍색으로 바꿨습니다" and e["report"] == "r002" for e in log)
    assert ai.histories == [[]]  # the first job had no history yet

    # no chat and no auto-run (the default): the request waits for a chat, nothing runs by itself
    sent.clear()
    box2, ai2, alive2 = feedback.Inbox(tmp_path / "other", "delve"), FakeAgent(), [True]
    box2.open_window("delve_1")
    r2 = play.Router(box2, ai2, sent.append, False, lambda: alive2[0])
    r2.start("문을 더 크게", "r003")
    assert sent[-1]["kind"] == "step" and "게임 피드백 받아줘" in sent[-1]["text"] and ai2.started == []
    r2.start("또", "r004")
    assert sent[-1]["kind"] == "error" and "앞 요청" in sent[-1]["text"], "one at a time, waiting included"
    # a chat connects later and gets it
    q = box2.wait(5, "Codex")["request"]
    assert q["text"] == "문을 더 크게" and q["report"] == "r003"
    box2.reply(q["id"], "done", "문을 키웠습니다")
    t0 = time.time()
    while not any(m.get("kind") == "done" for m in sent) and time.time() - t0 < 5:
        time.sleep(0.05)
    kinds = [(m["kind"], m["text"]) for m in sent if m["t"] == "agent"]
    assert kinds[-1] == ("done", "문을 키웠습니다") and any(k == "step" and "대화창이 받았습니다 (Codex)" in t for k, t in kinds)
    t0 = time.time()
    while not box2.recent(5) and time.time() - t0 < 5:    # (the log is written just after the window is told)
        time.sleep(0.05)
    assert box2.recent(5)[-1]["by"] == "Codex"
    # waiting can be given up with the stop button; the report stays
    t0 = time.time()
    while r2.current and time.time() - t0 < 5:
        time.sleep(0.05)
    r2.start("창문도", "r005")
    r2.stop()
    t0 = time.time()
    while r2.current and time.time() - t0 < 5:
        time.sleep(0.05)
    assert sent[-1]["kind"] == "error" and "기다리지 않습니다" in sent[-1]["text"]
    # a request still waiting when its window ended is not handed to a chat of a later window
    r2.start("지붕도", "r006")
    alive2[0] = False
    box2.open_window("delve_1")
    assert box2.wait(0.2, "Codex", poll_s=0.05)["request"] is None


def test_the_window_is_told_when_the_chat_waits_for_its_user(tmp_path):
    """A chat that asks for approval works no further until the user looks at it: the window says
    so, from the client's own hook where there is one, else from a taken request gone silent."""
    box = feedback.Inbox(tmp_path, "delve")
    box.open_window("delve_1")
    r = play.Router(box, FakeAgent(), lambda m: None, False, lambda: True)
    assert r.attention() is None
    # the client's hook (Claude Code: Notification / permission_prompt) runs this, its JSON on stdin
    out = subprocess.run([sys.executable, "-m", "dive.feedback", "approval", "--home", str(tmp_path)], capture_output=True, text=True,
                         input=json.dumps({"hook_event_name": "Notification", "message": "Claude needs your permission to use Bash"}), timeout=60)
    assert (out.returncode, out.stdout) == (0, ""), "nothing is said to the client: it asks as usual"
    assert r.attention() == {"sure": True, "text": "Claude needs your permission to use Bash"}
    time.sleep(0.05)
    box.sign()      # the client calls a tool again: it was answered
    assert r.attention() is None
    # no hook: a request taken, then nothing
    r.HINT_S = 0.3
    r.current = box.put("문을 더 크게", "r001")
    assert box.take() and r.attention() is None
    time.sleep(0.5)
    assert r.attention() == {"sure": False, "text": ""}
    box.reply(r.current, "text", "보고 있습니다")      # (the reply is a heartbeat too)
    assert r.attention() is None
    # ... or it waits for the user's pick, which is made in the window
    offers = play.Offers(making.Choices(tmp_path, "delve"), load_game("delve"), tmp_path / "delve_1.txt", tmp_path, lambda m: None, lambda: True, r)
    offers.shown = "c001"
    time.sleep(0.5)
    assert r.attention() is None
    offers.shown = None
    assert r.attention() is None, "the chat has the pick only now"
    time.sleep(0.5)
    assert r.attention() == {"sure": False, "text": ""}
    # no window of this home open: the hook writes nothing
    other = tmp_path / "other"
    assert feedback.main(["approval", "--home", str(other)]) == 0 and not (other / "play_feedback").exists()


def test_one_wait_fits_a_client_that_cuts_tool_calls_short(tmp_path):
    """Codex ends a tool call after a minute: for it one wait is 45 s, and the window names it."""
    code = ("from dive.gateway import server as S\n"
            "def c(name):\n"
            "    info = type('I', (), {'name': name, 'title': None})\n"
            "    return type('C', (), {'session': type('S', (), {'client_params': type('P', (), {'client_info': info})})})\n"
            "print(S._longest_wait(c('codex-mcp-client')), S._client(c('codex-mcp-client')), S._longest_wait(c('claude-code')),"
            " S._client(c('claude-code')), S._longest_wait(None), S._client(None) == '대화창 에이전트')")
    env = {k: v for k, v in os.environ.items() if k != "DIVE_WAIT_S"}
    env.update(DIVE_GAME="delve", DIVE_HOME=str(tmp_path), DIVE_FEEDBACK="1", PYTHONIOENCODING="utf-8")
    out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, encoding="utf-8", env=env, timeout=120)
    assert out.stdout.split() == ["45", "Codex", "600", "Claude", "Code", "600", "True"], out.stdout + out.stderr[-800:]
    out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, encoding="utf-8", env=dict(env, DIVE_WAIT_S="30"), timeout=120)
    assert out.stdout.split()[0] == "30" and out.stdout.split()[2] == "30", "set by hand for another such client"


def _gateway_tools(env_extra):
    code = ("import asyncio; from dive.gateway import server as S; "
            "print(sorted(t.name for t in asyncio.run(S.mcp.list_tools()))); print(S.mcp.instructions or '')")
    env = {k: v for k, v in os.environ.items() if k not in ("DIVE_INSTRUCTIONS", "TILERUN_INSTRUCTIONS", "DIVE_FEEDBACK")}
    env.update(DIVE_GAME="delve", **env_extra)
    out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, env=env, cwd=ROOT,
                         encoding="utf-8", timeout=600)
    assert out.returncode == 0, out.stderr[-2000:]
    return out.stdout


def test_gateway_offers_feedback_but_not_in_evaluations():
    on = _gateway_tools({})
    assert "wait_for_player_request" in on and "reply_to_player" in on and "open_play_window" in on
    assert "recent_work" in on and "log_work" in on and "Shared work log" in on
    assert "ask them ONCE" in on and "There is no shell" not in on
    for off in ({"DIVE_INSTRUCTIONS": "e"}, {"DIVE_FEEDBACK": "0"}):  # evaluation runs, the launcher's agent
        out = _gateway_tools(off)
        assert "wait_for_player_request" not in out and "The play window" not in out and "There is no shell" in out


def test_the_window_sees_a_chat_work_whether_or_not_it_says_so(tmp_path, monkeypatch):
    """A chat that takes a request and reports nothing (some clients send only the end) still
    shows in the window: the gateway says which tool it called, the launcher which files changed.
    A request the chat never ended is ended when it waits for the next; the summary it does
    send comes with a word to say it in the chat too; the list holds this game's reports only."""
    import dive.gateway.server as D
    monkeypatch.setattr(D, "HOME", tmp_path)
    monkeypatch.setattr(D, "REPORTS", tmp_path / "bug_reports")
    monkeypatch.setattr(D, "GAME", "delve")
    monkeypatch.setattr(D, "FEEDBACK", True)
    monkeypatch.setitem(D._job, "rid", None)
    monkeypatch.setitem(D._state, "game", load_game("delve"))
    monkeypatch.setitem(D._state, "build", build := D.R.build_id(D.G()))
    (tmp_path / "bug_reports").mkdir()
    for rid, game in (("r001", "delve"), ("r002", "tilerun"), ("r003", None)):
        rep = {"id": rid, "status": "open", "user_comment": "x", "level": {"name": "l"}, "keyframe_tick": 0, "trigger_tick": 1,
               "build_id": build, **({"game": game} if game else {})}
        (tmp_path / "bug_reports" / f"{rid}.json").write_text(json.dumps(rep), encoding="utf-8")
    box = feedback.Inbox(tmp_path, "delve")
    box.open_window("delve_1")
    sent, alive = [], [True]
    r = play.Router(box, FakeAgent(), sent.append, False, lambda: alive[0])
    steps = lambda: [m["text"] for m in sent if m.get("kind") == "step"]  # noqa: E731

    r.saw("look")
    assert steps() == [], "nobody works on a request: a changed file is not progress"
    box.beat("Codex")
    r.start("문을 더 크게", "r001")
    got = D.wait_for_player_request(5)
    assert got["request"]["text"] == "문을 더 크게" and "reply_to_player" in got["next"]
    # the tools it calls are said in the window (the same one twice in a row, once)
    assert [x["id"] for x in D.list_bug_reports()["reports"]] == ["r001", "r003"], "another game's report is not listed"
    D.list_bug_reports()
    D.get_direction()
    r.saw("building")
    r.saw("building")
    r.saw("swap")
    t0 = time.time()
    while len(steps()) < 5 and time.time() - t0 < 5:
        time.sleep(0.05)
    assert sorted(steps()[1:]) == sorted(["리포트 목록을 봄", "게임의 방향을 읽음", play.Router.SEEN["building"], play.Router.SEEN["swap"]]), steps()
    # it waits for the next request without having ended this one: ended for it
    D.reply_to_player(got["request"]["id"], "문을 키우는 중")
    assert D.wait_for_player_request(5)["request"] is None
    t0 = time.time()
    while r.current and time.time() - t0 < 5:
        time.sleep(0.05)
    done = [m for m in sent if m.get("kind") == "done"]
    assert len(done) == 1 and "요약을 남기지 않았습니다" in done[0]["text"] and r.current is None
    assert box.recent(1)[0]["status"] == "done" and "봄" not in box.recent(1)[0]["result"], "a step is not the chat's summary"
    # ... and with not a word on it, it may never have reached the chat: it is not done, and handed out once more
    r.start("문을 더 작게", "r001")
    got = D.wait_for_player_request(5)
    again = D.wait_for_player_request(5)
    assert again["request"] == got["request"] and "you were given this request before" in again["next"]
    assert box.request(got["request"]["id"])["state"] == "taken" and not box.replies(got["request"]["id"])
    assert D.wait_for_player_request(5)["request"] is None
    t0 = time.time()
    while r.current and time.time() - t0 < 5:
        time.sleep(0.05)
    assert sent[-1]["kind"] == "error" and "답하지 않았습니다" in sent[-1]["text"] and box.recent(1)[0]["status"] == "error"
    # the usual end: the summary goes to the window, with a word to say it in the chat too
    r.start("열쇠를 보라색으로", "r001")
    q = D.wait_for_player_request(5)["request"]
    out = D.reply_to_player(q["id"], "보라색으로 바꿨습니다", done=True)
    assert out["ok"] and "in the chat" in out["next"] and D._job["rid"] is None
    assert "next" not in D.reply_to_player(q["id"], "덧붙임")
    alive[0] = False


def test_one_connection_serves_every_game(tmp_path, monkeypatch):
    """With no game named, the gateway is one connection for every game of the repository: a
    request from any open play window is taken and the tools go to its game; a report names its
    game; use_game says what the tools' descriptions say when the connection is for one game."""
    import dive.gateway.server as D
    out = subprocess.run([sys.executable, "-c", "import asyncio; from dive.gateway import server as S; "
                          "t = {x.name: x.description for x in asyncio.run(S.mcp.list_tools())}; "
                          "print(S.HUB, S.mcp.name, 'list_games' in t, 'use_game' in t, 'use_game lists them' in t['dispatch_action']); "
                          "print(S.mcp.instructions)"], capture_output=True, text=True, cwd=ROOT, encoding="utf-8", timeout=600,
                         env={k: v for k, v in os.environ.items() if k not in ("DIVE_GAME", "DIVE_INSTRUCTIONS", "TILERUN_INSTRUCTIONS", "DIVE_FEEDBACK")}
                         | {"DIVE_HOME": str(tmp_path), "PYTHONIOENCODING": "utf-8"})
    assert out.returncode == 0, out.stderr[-2000:]
    assert out.stdout.splitlines()[0] == "True dive True True True"
    assert "every game of the repository" in out.stdout and "games/<game>/look.json" in out.stdout and "games/tilerun/" not in out.stdout
    assert D.PINNED and not D.HUB and "list_games" not in _gateway_tools({}), "a connection for one game is as it was"
    assert "DIVE_GAME=tilerun" in D.use_game("delve")["hint"] and D.GAME == "tilerun"

    monkeypatch.setattr(D, "HOME", tmp_path)
    monkeypatch.setattr(D, "REPORTS", tmp_path / "bug_reports")
    monkeypatch.setattr(D, "GAME", "tilerun")
    monkeypatch.setattr(D, "PINNED", False)
    monkeypatch.setattr(D, "HUB", True)
    monkeypatch.setattr(D, "FEEDBACK", True)
    monkeypatch.setattr(D, "_others", {})
    for k in ("game", "worlds", "snapshots", "build", "n"):
        monkeypatch.setitem(D._state, k, D._state[k])
    monkeypatch.setitem(D._job, "rid", None)
    monkeypatch.setattr(D, "_changed", [False])

    assert [g["name"] for g in D.list_games()["games"] if g["in_use"]] == ["tilerun"]
    assert D.wait_for_player_request(5) == {"ok": True, "window_open": False}, "no window of any game is open"
    delve, swarm = feedback.Inbox(tmp_path, "delve"), feedback.Inbox(tmp_path, "swarm")
    delve.open_window("delve_1")
    swarm.open_window("arena_1")
    assert {g["name"] for g in D.list_games()["games"] if g["window_open"]} == {"delve", "swarm"}
    shutil.copytree(ROOT / "levels", tmp_path / "levels")      # (Tilerun's levels are the home's)
    made = D.create_world("tilerun_1")
    assert made["ok"], made
    rid = swarm.put("적을 더 빠르게", "r001")
    got = D.wait_for_player_request(5)
    assert got["request"]["id"] == rid and got["game"] == "swarm" and D.GAME == "swarm" and got["game_in_use"] == "swarm"
    assert "aim" in got["now_on"]["commands"] and "drone" in got["now_on"]["entity_kinds"] and "native/games/swarm" in got["now_on"]["code"]
    assert delve.listener() and swarm.listener(), "the chat is there for both windows"
    assert D.step_simulation(made["world_id"], 1)["ok"] is False, "a world of the game left is not this game's"
    assert D.use_game("delve")["game"] == "delve"      # the chat looks at another game meanwhile
    assert D.reply_to_player(rid, "빠르게 했습니다", done=True)["ok"], "the answer goes to the request's own window"
    assert swarm.request(rid)["state"] == "done" and [m["kind"] for m in swarm.replies(rid)][-1] == "done"
    # the older of two waiting requests first, whichever window it is from; game=... is one window's only
    a = delve.put("문을 더 크게", "r002")
    time.sleep(0.05)
    b = swarm.put("총알을 크게", "r003")
    assert D.wait_for_player_request(5, game="swarm")["request"]["id"] == b and D.GAME == "swarm"
    D.reply_to_player(b, "했습니다", done=True)
    got = D.wait_for_player_request(5)
    assert got["request"]["id"] == a and got["game"] == "delve" and "now_on" in got
    D.reply_to_player(a, "했습니다", done=True)
    # back in the first game, its world is still there
    assert D.use_game("tilerun")["ok"] and D.step_simulation(made["world_id"], 1)["ok"]
    assert D.use_game("nope")["error"] == "NO_SUCH_GAME"
    # a report names its game: the tools go there
    (tmp_path / "bug_reports").mkdir()
    (tmp_path / "bug_reports" / "r009.json").write_text(json.dumps({"id": "r009", "game": "swarm", "status": "open", "user_comment": "x", "level": {"name": "arena_1"}, "keyframe_tick": 0, "trigger_tick": 1, "build_id": "b"}), encoding="utf-8")
    assert D._load_report("r009")["game"] == "swarm" and D.GAME == "swarm"
    assert D.list_bug_reports()["game"] == "swarm"
