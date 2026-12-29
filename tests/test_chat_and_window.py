"""What a chat hears of the play window through the gateway: a wait it has given up, a window that is still being
built or did not come, work that the window refuses, and choices that take longer than its client waits."""

import json
import os
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

from dive import feedback, load_game, making, play, recorder, remote

ROOT = Path(__file__).resolve().parents[1]


def until(what, seconds: float = 30.0) -> None:
    end = time.time() + seconds
    while not what():
        assert time.time() < end, "it does not come"
        time.sleep(0.05)


class Chat:
    """A chat's side of MCP by hand, line by line: what its client sends when the user presses Esc is a line too."""

    def __init__(self, home: Path):
        env = {k: v for k, v in os.environ.items() if k not in ("DIVE_INSTRUCTIONS", "TILERUN_INSTRUCTIONS", "DIVE_FEEDBACK", "DIVE_WAIT_S")}
        self.p = subprocess.Popen([sys.executable, "-X", "utf8", "-m", "dive.gateway.server"], cwd=ROOT, text=True, encoding="utf-8",
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env | {"DIVE_HOME": str(home), "DIVE_GAME": "tilerun"})
        self.n = 0
        self.answer(self.ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "claude-code", "version": "1"}))
        self.tell("notifications/initialized")

    def tell(self, method: str, **params) -> None:
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params}) + "\n")
        self.p.stdin.flush()

    def ask(self, method: str, **params) -> int:
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        return self.n

    def call(self, tool: str, **args) -> int:
        return self.ask("tools/call", name=tool, arguments=args)

    def answer(self, n: int) -> dict:
        m = next(m for m in map(json.loads, self.p.stdout) if m.get("id") == n)
        return json.loads(m["result"]["content"][0]["text"]) if "content" in m["result"] else m["result"]


def test_a_wait_that_the_chat_has_given_up_takes_no_request(tmp_path):
    """The user presses Esc to ask the chat something, or closes it: nobody would hear of the next prompt."""
    box = feedback.Inbox(tmp_path, "tilerun")
    box.open_window("tilerun_1")
    chat = Chat(tmp_path)

    def quiet() -> bool:
        seen = box.waited()
        time.sleep(1.5)
        return box.waited() == seen
    try:
        wait = chat.call("wait_for_player_request", timeout_s=60)
        until(box.listener)
        chat.tell("notifications/cancelled", requestId=wait, reason="the user pressed Esc")
        until(quiet)
        rid = box.put("더 높이", "r001")
        assert quiet() and box.request(rid)["state"] == "pending", "nobody waits any more"
        assert chat.answer(chat.call("wait_for_player_request", timeout_s=5))["request"]["id"] == rid
        assert chat.answer(chat.call("reply_to_player", request_id=rid, message="했습니다", done=True))["ok"]
        # the chat has ended while it waited: its gateway ends too
        chat.call("wait_for_player_request", timeout_s=60)
        seen = box.waited()
        until(lambda: box.waited() > seen)
        chat.p.stdin.close()
        chat.p.wait(20)
    finally:
        chat.p.kill()
        box.close_window()


def test_a_chat_that_ends_while_the_user_picks_ends_its_gateway(tmp_path):
    feedback.Inbox(tmp_path, "tilerun").open_window("tilerun_1")
    chat = Chat(tmp_path)
    try:
        chat.call("offer_choices", title="색", timeout_s=60, choices=[{"label": n, "files": {"look.json": json.dumps({"title": n})}} for n in ("하나", "둘")])
        until(making.Choices(tmp_path, "tilerun").waiting)
        chat.p.stdin.close()
        chat.p.wait(20)
    finally:
        chat.p.kill()


@pytest.fixture
def gate(tmp_path, monkeypatch):
    """The gateway's tools, in a home of their own."""
    import dive.gateway.server as gate
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    monkeypatch.setattr(gate, "HOME", tmp_path)
    monkeypatch.setattr(gate, "REPORTS", tmp_path / "bug_reports")
    monkeypatch.setattr(gate, "FEEDBACK", True)
    monkeypatch.setattr(gate, "_job", {"rid": None, "said": "", "game": None})
    monkeypatch.setattr(gate, "_opened", {})
    monkeypatch.setitem(gate._state, "build", recorder.build_id(gate.G()))      # (of these rules)
    return gate


# in the launcher's place: `play.main` as far as the inbox is concerned
BUILDS = """
import sys, time
from dive import feedback
box = feedback.Inbox(sys.argv[1], "tilerun")
box.opening("tilerun_1")
time.sleep(3)
box.open_window("tilerun_1")
box.put("더 높이", "r001")
time.sleep(60)
"""
FAILS = "import sys; sys.exit('Rust build failed:\\nerror: expected `;`')"


def test_the_chat_waits_for_the_window_that_it_opened(gate, tmp_path, monkeypatch):
    """The window is built first, for minutes at the first time: it is not closed, and not opened twice."""
    started, popen, code = [], subprocess.Popen, [BUILDS]

    def launch(cmd, **kw):
        assert cmd[1:] == ["-X", "utf8", "-m", "dive.play", "--game", "tilerun"]
        started.append((popen([sys.executable, "-X", "utf8", "-c", code[0], str(tmp_path)], **kw), kw))
        return started[-1][0]
    monkeypatch.setattr(gate.subprocess, "Popen", launch)
    try:
        assert gate.open_play_window("nowhere")["error"] == "LEVEL_NOT_FOUND" and not started
        out = gate.open_play_window()
        assert out["ok"] and out["opening"] and "opened" not in out
        assert gate.open_play_window()["opening"] and len(started) == 1
        assert gate.offer_choices("색", [])["error"] == "NO_WINDOW"
        got = gate.wait_for_player_request(30)
        assert got["window_open"] and got["request"]["text"] == "더 높이"
        assert gate.open_play_window()["already_open"] and len(started) == 1
        if os.name == "nt":     # (with DETACHED_PROCESS an empty black window stands beside the game)
            assert started[0][1]["creationflags"] & (subprocess.CREATE_NO_WINDOW | subprocess.DETACHED_PROCESS) == subprocess.CREATE_NO_WINDOW
        started[0][0].kill()
        started[0][0].wait()
        until(lambda: not feedback.Inbox(tmp_path, "tilerun").window())     # (Windows: the program itself is its child)
        gate._job["rid"] = None
        gate._opened.clear()

        # one that does not come: the chat hears why, once
        code[0] = FAILS
        assert gate.open_play_window()["opening"]
        got = gate.wait_for_player_request(30)
        assert got["window_open"] is False and "expected `;`" in got["failed"]
        assert gate.wait_for_player_request(5) == {"ok": True, "window_open": False}
        assert gate.open_play_window()["opening"] and len(started) == 3
        started[2][0].wait()
        out = gate.open_play_window()
        assert out["error"] == "OPEN_FAILED" and "expected `;`" in json.dumps(out) and len(started) == 3
        assert gate.open_play_window()["opening"] and len(started) == 4
    finally:
        for p, _ in started:
            p.kill()
            p.wait()


def test_a_wait_that_ends_while_the_window_is_built_says_so(gate, tmp_path):
    feedback.Inbox(tmp_path, "tilerun").opening("tilerun_1")
    got = gate.wait_for_player_request(5)
    assert got["window_open"] and got["opening"] and got["request"] is None and "still being built" in got["next"]


def says(box: feedback.Inbox, error: str | None) -> None:
    """The window's line to its launcher when it has read look.json again."""
    play._serve({"t": "look", "error": error}, SimpleNamespace(inbox=box), None, None, "", None, None, None)


def test_a_request_is_not_done_while_the_window_refuses_the_work(gate, tmp_path, monkeypatch):
    """The user sees the notice in the window, the chat does not: it would say "done" of a game that did not change."""
    box = feedback.Inbox(tmp_path, "tilerun")
    box.open_window("tilerun_1")
    rid = box.put("더 높이", "r001")
    assert gate.wait_for_player_request(5)["request"]["id"] == rid

    def built(game):
        raise remote.BuildError("Rust build failed:\nerror[E0308]: mismatched types\n --> src/lib.rs:10:5")
    monkeypatch.setattr(play, "serve_binary", built)
    gate._job["rules"] = "as they were"
    done = lambda: gate.reply_to_player(rid, "했습니다", done=True)  # noqa: E731
    out = done()
    assert out["error"] == "BUILD_FAILED" and "E0308" in json.dumps(out)
    assert box.request(rid)["state"] == "taken" and box.replies(rid) == [], "the request stays open"
    # the rules build now, and the window refuses the look
    monkeypatch.setattr(play, "serve_binary", lambda game: Path("rules"))
    says(box, "look.json: unknown field `hudd` at line 3")
    out = done()
    assert out["error"] == "LOOK_REFUSED" and "`hudd`" in json.dumps(out) and box.request(rid)["state"] == "taken"
    # told once: somebody else may be writing that file, and the line has moved
    says(box, "look.json: unknown field `hudd` at line 14")
    assert done()["ok"] and box.request(rid)["state"] == "done" and [m["text"] for m in box.replies(rid)] == ["했습니다"]


def test_a_chat_that_only_waits_on_after_a_refusal_gets_the_request_again(gate, tmp_path):
    """Its summary was not shown: ended for it, the window would say "done" of what it refuses."""
    box = feedback.Inbox(tmp_path, "tilerun")
    box.open_window("tilerun_1")
    rid = box.put("더 높이", "r001")
    assert gate.wait_for_player_request(5)["request"]["id"] == rid
    assert gate.reply_to_player(rid, "시작합니다")["ok"]
    says(box, "look.json: unknown field `hudd` at line 3")
    assert gate.reply_to_player(rid, "했습니다", done=True)["error"] == "LOOK_REFUSED"
    got = gate.wait_for_player_request(5)
    assert got["request"]["id"] == rid and "you were given this request before" in got["next"] and box.request(rid)["state"] == "taken"
    # (no more often than that)
    assert gate.wait_for_player_request(5)["request"] is None and box.replies(rid)[-1]["kind"] == "error"
    # one that never had a word ends when its window has gone without ending it: there is nobody to work on it for
    rid = box.put("더 낮게", "r002")
    assert gate.wait_for_player_request(5)["request"]["id"] == rid
    box.close_window()
    assert gate.wait_for_player_request(5) == {"ok": True, "window_open": False} and box.replies(rid)[-1]["kind"] == "error"


def test_the_window_has_a_moment_to_read_the_look(gate, tmp_path, monkeypatch):
    """Its launcher tells it of look.json within a second, but only after it has built the rules."""
    look = tmp_path / "look.json"
    monkeypatch.setattr(play, "look_file", lambda game: look)
    box = feedback.Inbox(tmp_path, "tilerun")
    box.open_window("tilerun_1")
    rid = box.put("더 높이", "r001")
    assert gate.wait_for_player_request(5)["request"]["id"] == rid
    soon = lambda words: threading.Timer(0.5, says, (box, words)).start()  # noqa: E731
    look.write_text("{,}", encoding="utf-8")
    soon("look.json: a comma too many")
    assert gate.reply_to_player(rid, "했습니다", done=True)["error"] == "LOOK_REFUSED"
    # the rules have changed too, and their build took longer than such a moment
    says(box, None)
    os.utime(look, (time.time() - 60,) * 2)
    gate._job["rules"] = "as they were"
    monkeypatch.setattr(play, "serve_binary", lambda game: soon("look.json: a comma is missing"))
    assert gate.reply_to_player(rid, "했습니다", done=True)["error"] == "LOOK_REFUSED"


@pytest.mark.skipif(not shutil.which("cargo") or (os.name != "nt" and not os.environ.get("DISPLAY")), reason="needs cargo and a display")
def test_the_window_tells_the_launcher_what_it_refuses(tmp_path):
    g, wrong, control = load_game("delve"), tmp_path / "wrong.json", tmp_path / "control.jsonl"
    wrong.write_text('{"hudd": []}', encoding="utf-8")
    control.write_text("".join(json.dumps({"t": "look", "file": str(f)}) + "\n" for f in (wrong, play.look_file(g))), encoding="utf-8")
    r = subprocess.run(play.command(g, play.find_level(g, "delve_1", tmp_path), tmp_path, 0, tools=False)
                       + ["--live", "--ticks", "5", "--mute", "--control", str(control), "--screenshot", str(tmp_path / "s.png")],
                       capture_output=True, text=True, encoding="utf-8", timeout=300)
    said = [json.loads(x) for x in r.stdout.splitlines() if x.startswith("{")]
    first, second = [m["error"] for m in said if m["t"] == "look"]
    assert "hudd" in first and second is None, r.stderr


def test_a_pick_is_found_when_the_client_waits_no_longer(gate, tmp_path, monkeypatch):
    """Codex ends a tool call after a minute, and with it the answer that has the choice's id."""
    codex = SimpleNamespace(session=SimpleNamespace(client_params=SimpleNamespace(client_info=SimpleNamespace(name="codex-mcp-client", title=None))))
    monkeypatch.setitem(gate.SHORT_WAIT, "codex", 5)
    feedback.Inbox(tmp_path, "tilerun").open_window("tilerun_1")
    since = time.time()
    out = gate.offer_choices("색", [{"label": n, "files": {"look.json": json.dumps({"title": n})}} for n in ("하나", "둘")], ctx=codex)
    assert out["pending"] and time.time() - since < 20
    assert gate.wait_for_choice(timeout_s=600, ctx=codex)["choice_id"] == out["choice_id"]
    making.Choices(tmp_path, "tilerun").answer(out["choice_id"], 1)
    assert gate.wait_for_choice()["label"] == "둘", "the last one offered, picked by now"


@pytest.fixture()
def hub(gate, monkeypatch):
    """One connection for every game, with Tilerun in use."""
    for k, v in {"GAME": "tilerun", "PINNED": False, "HUB": True, "_others": {}, "_changed": [False], "_unsaid": [None]}.items():
        monkeypatch.setattr(gate, k, v)
    for k in ("game", "worlds", "snapshots", "build", "n"):
        monkeypatch.setitem(gate._state, k, gate._state[k])
    return gate


def test_a_request_handed_out_before_the_connection_began_is_answered_in_its_own_window(hub, tmp_path):
    box = feedback.Inbox(tmp_path, "swarm")
    box.open_window("arena_1")
    ids = []
    for text in ("더 빠르게", "더 크게"):
        box.put(text, "r001")
        ids.append(hub.wait_for_player_request(5)["request"]["id"])
        hub._job["rid"] = None      # (the client is started again: nothing is known of it, and the first game is in use)
        assert hub.use_game("tilerun")["ok"]
    assert "next" not in hub.reply_to_player(ids[0], "봅니다") and hub.reply_to_player(ids[0], "했습니다", done=True)["ok"]
    assert (box.request(ids[0])["state"], [m["text"] for m in box.replies(ids[0])]) == ("done", ["봅니다", "했습니다"])
    box.cancel(ids[1])
    for done in (False, True):
        out = hub.reply_to_player(ids[1], "봅니다", done)
        assert out["cancelled"] and out["next"].startswith("the user stopped") and "wait_for_player_request again" in out["next"]
    assert hub.reply_to_player("q1", "x")["error"] == "NO_SUCH_REQUEST"


def test_the_game_of_a_request_is_told_as_it_is_now(hub, tmp_path, monkeypatch):
    box, read = feedback.Inbox(tmp_path, "swarm"), []
    box.open_window("arena_1")
    monkeypatch.setattr(hub, "_fresh", lambda: read.append(hub.GAME))
    rid = box.put("더 빠르게", "r001")
    assert hub.wait_for_player_request(5)["now_on"]["game"] == "swarm" and read == ["swarm"]
    hub.reply_to_player(rid, "했습니다", done=True)
    assert hub.use_game("tilerun")["ok"]

    def slip():
        raise hub.DoesNotLoad("the code changed, and swarm does not load any more: SyntaxError")
    monkeypatch.setattr(hub, "_fresh", slip)
    rid = box.put("더 크게", "r002")
    out = hub.wait_for_player_request(5)
    assert out["error"] == "GAME_NOT_USED" and "SyntaxError" in out["hint"] and hub.GAME == "tilerun"
    assert box.request(rid)["state"] == "done" and "SyntaxError" in box.replies(rid)[-1]["text"]


def test_no_answer_fails_because_the_window_cannot_be_told_of_it(gate, monkeypatch):
    """(a slip in dive/feedback.py itself)"""
    monkeypatch.setattr(gate, "_signed", [0.0])
    monkeypatch.setattr(gate, "_inbox", lambda *_: 1 / 0)
    assert gate.list_levels()["ok"] and gate._signed != [0.0]


def test_who_reads_the_direction_hears_what_is_wrong_with_the_files(gate, tmp_path, monkeypatch):
    monkeypatch.setattr(remote, "ROOT", tmp_path / "repo")
    own = tmp_path / "repo/games/tilerun"
    own.mkdir(parents=True)
    (own / "direction.md").write_bytes("어둡게".encode("cp949") + b", dark")
    out = gate.get_direction()
    assert "dark" in out["direction"] and "save it as UTF-8" in out["not_whole"]
    assert "refused" not in out and "refused" not in gate.check_style()
    box = feedback.Inbox(tmp_path, "tilerun")
    box.open_window("tilerun_1")
    box.refuse("hudd: no such part")
    (own / "direction.md").write_text("어둡게", encoding="utf-8")
    out = gate.get_direction()
    assert (out["direction"], out["refused"], gate.check_style()["refused"]) == ("어둡게", *["hudd: no such part"] * 2) and "not_whole" not in out


def test_a_choice_may_name_its_files_from_the_repository_on(tmp_path, monkeypatch):
    """As the documents and the other tools name them. The pick would go to a folder that no game reads."""
    monkeypatch.setattr(remote, "ROOT", tmp_path / "repo")
    own = tmp_path / "repo/games/tilerun"
    own.mkdir(parents=True)
    c = making.Choices(tmp_path / "home", "tilerun")
    offer = lambda *names: c.offer("색", [{"label": str(i), "files": {n: json.dumps({"title": str(i)})}} for i, n in enumerate(names)])  # noqa: E731
    cid = offer("games/tilerun/look.json", ".\\games\\tilerun\\look.json", "./look.json")
    assert [list(i["files"]) for i in c.get(cid)["items"]] == [["look.json"]] * 3
    c.apply(cid, 1)
    assert json.loads((own / "look.json").read_text(encoding="utf-8")) == {"title": "1"} and [p.name for p in own.iterdir()] == ["look.json"]
    with pytest.raises(making.ChoiceError, match="games/swarm/look.json.*inside games/tilerun/"):
        offer("look.json", "games/swarm/look.json")
