"""look_at_game: an AI gets the picture of the game window that is open now. The way of a call, gateway ->
launcher -> window and back, over a stand-in for the window's process, and once over the window itself.
(What the window does with it is in native/dive_play/src/window/picture.rs, with its tests.)"""

from __future__ import annotations

import asyncio
import json
import os
import queue
import shutil
import subprocess
import sys
import threading
import time
import uuid
from concurrent.futures import Future, ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_swarm import ROOT, _pixels  # noqa: E402

from dive import ai, feedback, load_game, play, recorder, remote  # noqa: E402
from dive.gateway import server  # noqa: E402

PNG = b"\x89PNG a picture"


class Window:
    """Stands in for the window's process: `told` is what the launcher sent it. As long as it `draws`, it
    saves the picture it is asked for and says what that shows."""

    def __init__(self):
        self.stdin = self.stdout = self
        self.told, self.draws, self.open, self.says = [], True, True, queue.Queue()
        self.shows = {"level": "one", "tick": 7, "menu": "stop"}

    def write(self, line: str) -> None:
        m = json.loads(line)
        self.told.append(m)
        if m["t"] == "picture" and self.draws:
            Path(m["path"]).write_bytes(PNG)
            self.says.put({"t": "picture", "id": m["id"], **self.shows})

    def flush(self) -> None:
        pass

    def poll(self) -> int | None:
        return None if self.open else 0

    def __iter__(self):
        while (m := self.says.get()) is not None:
            yield json.dumps(m) + "\n"


def until(what) -> None:
    end = time.time() + 10
    while not what():
        assert time.time() < end, "it did not come to that"
        time.sleep(0.01)


def later(fn) -> Future:
    """The call, made beside the test."""
    pool = ThreadPoolExecutor(1)
    call = pool.submit(fn)
    pool.shutdown(wait=False)
    return call


@pytest.fixture
def opened(tmp_path, monkeypatch):
    """A game with its window open: the launcher's two threads over a stand-in, and the gateway at work on the
    game. `src` and `build` stand for the sources of the rules and their build, `kinds` is what the window was
    told since it opened, `calls` are the calls under way, by their files."""
    own, home = tmp_path / "repo" / "games" / "reef", tmp_path / "home"
    (own / "levels").mkdir(parents=True)
    (own / "levels" / "one.txt").write_text("#", encoding="utf-8")
    (own / "look.json").write_text("{}", encoding="utf-8")
    o = SimpleNamespace(look=own / "look.json", win=Window(), box=feedback.Inbox(home, "reef"),
                        src=lambda: "as it was", build=lambda: "rules")
    o.kinds = lambda: [m["t"] for m in o.win.told]
    o.calls = lambda: list((o.box.dir / "pictures").glob("*/*"))
    monkeypatch.setattr(remote, "ROOT", tmp_path / "repo")
    monkeypatch.setattr(remote, "source_hash", lambda g: o.src())
    monkeypatch.setattr(play, "serve_binary", lambda g: o.build())
    monkeypatch.setattr(recorder, "build_id", lambda g: "b")
    monkeypatch.setattr(play, "POLL_S", 0.02)
    monkeypatch.setattr(play, "SETTLE_S", 0.02)
    monkeypatch.setattr(server, "HOME", home)
    monkeypatch.setattr(server, "GAME", "reef")
    watcher = play.Watcher(SimpleNamespace(name="reef", config={}), own / "levels" / "one.txt", o.win, home)
    o.box.open_window("one")
    threads = [threading.Thread(target=watcher.run, daemon=True),
               threading.Thread(target=play.serve_window, args=(o.win, None, None, home, "reef"), daemon=True)]
    for t in threads:
        t.start()
    until(o.kinds)      # (the first time it says whether the game has a direction)
    o.win.told.clear()
    yield o
    o.win.open = False
    o.win.says.put(None)
    for t in threads:
        t.join(10)
        assert not t.is_alive()


def error(call: Future) -> str:
    out = call.result(10)
    assert len(out) == 1 and out[0]["ok"] is False and "{" not in out[0]["hint"]
    return out[0]["error"]


def test_what_was_changed_before_the_call_is_in_the_picture(opened, monkeypatch):
    calls = []

    def meanwhile() -> str:
        # (the launcher has just seen that look.json is as it was, and is at the sources now)
        if not calls:
            opened.look.write_text("{ }", encoding="utf-8")
            os.utime(opened.look, (2e9, 2e9))
            calls.append(later(server.look_at_game))
            until(opened.box.pictures_asked)
        return "as it was"

    opened.src = meanwhile
    until(lambda: calls)
    shows, picture = calls[0].result(10)
    assert opened.kinds() == ["look", "picture"]
    assert shows == {"ok": True, "game": "reef", "level": "one", "tick": 7, "menu": "stop"} and picture.data == PNG
    assert opened.calls() == [], "its files go with the call"
    # as a client gets it, and with what the window refused: a level, and a look.json, whose words the launcher keeps
    opened.win.shows["refused"] = "level: no"
    assert server.look_at_game()[0]["refused"] == "level: no"
    monkeypatch.setattr(feedback.Inbox, "refused", lambda self: "look.json: no", raising=False)
    got = asyncio.run(server.mcp.call_tool("look_at_game", {})).content
    assert [c.type for c in got] == ["text", "image"] and json.loads(got[0].text)["refused"] == "look.json: no\nlevel: no"


def test_the_picture_waits_until_changed_rules_play(opened, monkeypatch):
    """Sources that are being written, or replaced, are not built yet. A build that fails leaves the old rules in
    the window, and the picture is of them."""
    looks = []      # (one for each time the launcher looks at the sources)

    def replaced() -> str:
        looks.append("")
        raise FileNotFoundError("lib.rs")

    def written() -> str:
        looks.append("a line more ")
        return "".join(looks)

    opened.src = replaced
    call = later(server.look_at_game)
    until(opened.calls)
    monkeypatch.setattr(server, "GAME", "lagoon")   # (another call takes up another game meanwhile)
    until(lambda: len(looks) > 20)
    opened.src = written
    until(lambda: len(looks) > 40)
    assert opened.kinds() == [] and not call.done()
    opened.src = lambda: "all of it"
    assert call.result(10)[0]["game"] == "reef" and opened.kinds() == ["building", "swap", "picture"]
    monkeypatch.setattr(server, "GAME", "reef")
    opened.win.told.clear()

    def fails() -> str:
        raise remote.BuildError("no")

    opened.build, opened.src = fails, lambda: "wrong"
    until(lambda: "build_failed" in opened.kinds())
    assert server.look_at_game()[0]["ok"] and opened.kinds() == ["building", "build_failed", "picture"]


def test_a_call_ends_in_time_and_says_what_it_waited_for(opened, monkeypatch):
    built = threading.Event()
    opened.build = lambda: built.wait(20) and "rules"
    opened.src = lambda: uuid.uuid4().hex   # (being written: never the same twice)
    monkeypatch.setattr(feedback, "PICTURE_S", 0.6)
    call = later(server.look_at_game)
    until(opened.calls)
    opened.src = lambda: "all of it"
    assert error(call) == "BUILDING"
    built.set()
    until(lambda: opened.kinds() == ["building", "swap"])
    monkeypatch.setattr(feedback, "PICTURE_S", 25.0)
    assert server.look_at_game()[0]["ok"]
    assert opened.kinds() == ["building", "swap", "picture"], "nobody waits for the first one any more"
    # the window has the line and does not draw
    opened.win.draws = False
    monkeypatch.setattr(feedback, "PICTURE_S", 2.0)
    assert error(later(server.look_at_game)) == "NOT_DRAWN"
    # after a long build the window has the line only since a moment, and had no time to draw (here the call's file is
    # made old, and a moment is the fifth of a minute)
    opened.src = lambda: uuid.uuid4().hex
    call = later(server.look_at_game)
    until(opened.box.pictures_asked)
    os.utime(opened.box.pictures_asked()[0] / "asked.json", (1e9, 1e9))
    monkeypatch.setattr(feedback, "PICTURE_S", 60.0)
    opened.src = lambda: "other rules"
    assert error(call) == "BUILDING" and opened.kinds()[-3:] == ["building", "swap", "picture"] and opened.calls() == []


def test_two_chats_that_look_at_the_same_time_both_get_the_picture(opened):
    calls = [later(server.look_at_game) for _ in range(2)]
    assert [c.result(10)[0]["ok"] for c in calls] == [True, True]
    assert len({m["id"] for m in opened.win.told}) == len({m["path"] for m in opened.win.told}) == 2


def test_without_a_window_there_is_no_picture(opened, monkeypatch):
    opened.win.draws = False
    # another one is opened on the game, which has not heard of the call; and it closes
    for happens, says in ((lambda: opened.box.open_window("one"), "BUILDING"), (opened.box.close_window, "NO_WINDOW")):
        opened.win.told.clear()
        call = later(server.look_at_game)
        until(opened.kinds)
        happens()   # (the call ends with it, and not after its 25 seconds)
        assert error(call) == says and opened.calls() == []
    monkeypatch.setattr(server, "GAME", "lagoon")
    out = server.look_at_game()
    assert out[0]["error"] == "NO_WINDOW" and "lagoon" in out[0]["hint"]
    lagoon = feedback.Inbox(server.HOME, "lagoon")
    assert not lagoon.dir.exists()
    lagoon.opening("one")   # (else the AI that has just opened it would open another)
    assert server.look_at_game()[0]["error"] == "BUILDING"


def test_what_a_call_that_was_given_up_has_left_goes(tmp_path, monkeypatch):
    """Its client was ended while it waited. A younger one may be somebody's who waits now."""
    monkeypatch.setattr(feedback, "PICTURE_S", 0.2)
    box = feedback.Inbox(tmp_path, "reef")
    box.open_window("one")
    old, young = box.dir / "pictures" / "0a", box.dir / "pictures" / "1b"
    for d in (old, young):
        d.mkdir(parents=True)
        (d / "asked.json").write_text("{}", encoding="utf-8")
    os.utime(old, (1e9, 1e9))
    assert box.picture() == {"error": "BUILDING"} and box.pictures_asked() == [young] and not old.exists()
    # the window says something of a call that has ended, or of none
    for rid in ("0a", "../1b", "", None):
        box.picture_said({"t": "picture", "id": rid, "level": "one", "tick": 1})
    assert [p.name for p in (box.dir / "pictures").rglob("*")] == ["1b", "asked.json"]
    # another launcher has opened a window on the game: that one answers
    here = (box.dir / "window.json").read_text(encoding="utf-8")
    (box.dir / "window.json").write_text(json.dumps(dict(json.loads(here), pid=os.getppid())), encoding="utf-8")
    assert box.pictures_asked() == []
    box.open_window("one")
    assert not young.exists()


# ---- the window itself
needs_window = pytest.mark.skipif(
    (shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir())
    or (os.name != "nt" and not os.environ.get("DISPLAY")), reason="needs the Rust toolchain and a display")

# the launcher over a copy of the game's look.json, which the test changes
LAUNCH = """
import sys
from pathlib import Path
from dive import play
look = Path(sys.argv.pop(1))
play.look_file = lambda game: look
sys.exit(play.main(sys.argv[1:]))
"""


@needs_window
def test_the_open_window_is_seen_as_it_is_now(tmp_path, monkeypatch):
    """What was changed in look.json before the call is in the picture; and a window that another one covers
    gives its picture too."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    monkeypatch.setattr(server, "HOME", tmp_path / "home")
    monkeypatch.setattr(server, "GAME", "tilerun")
    own, level, said = tmp_path / "tilerun", ROOT / "levels" / "tilerun_1.txt", tmp_path / "said.txt"
    (tmp_path / "home").mkdir()
    shutil.copytree(ROOT / "games" / "tilerun", own)
    look = json.loads((own / "look.json").read_text(encoding="utf-8"))
    play.command(load_game("tilerun"), level, tmp_path / "home")    # (built before the clock runs)

    def paint(colour: str) -> None:
        (own / "look.json").write_text(json.dumps(dict(look, background=colour)), encoding="utf-8")

    def share(colour: str) -> float:
        """How much of the picture is of this colour."""
        end = time.time() + 180     # (without a graphics card a window takes its time to open)
        while not (out := server.look_at_game())[0]["ok"]:
            assert time.time() < end and p.poll() is None, (out, said.read_text(encoding="utf-8", errors="replace")[-2000:])
            time.sleep(0.5)
        assert out[0]["game"] == "tilerun" and out[0]["level"] == "tilerun_1" and out[0]["tick"] >= 0
        (tmp_path / "game.png").write_bytes(out[1].data)
        w, h, px = _pixels(tmp_path / "game.png")
        assert w >= 400 and h >= 200, (w, h)
        want = bytes.fromhex(colour[1:])
        return sum(max(abs(a - b) for a, b in zip(px[i:i + 3], want)) <= 3 for i in range(0, len(px), 4)) / (w * h)

    with said.open("wb") as f:
        p = subprocess.Popen([sys.executable, "-X", "utf8", "-c", LAUNCH, str(own / "look.json"), str(level), "--game", "tilerun",
                              "--mute", "--skip-menu", "--no-agent"], cwd=ROOT, stdin=subprocess.DEVNULL, stdout=f, stderr=f,
                             env=dict(os.environ, DIVE_HOME=str(tmp_path / "home"), PYTHONPATH=str(ROOT)), start_new_session=os.name != "nt")
    try:
        assert share(look["background"]) > 0.4
        paint("#5a2e6b")
        assert share("#5a2e6b") > 0.4
        assert "AI가 게임 창의 화면을 봤습니다" in said.read_text(encoding="utf-8", errors="replace")
        if os.name == "nt":     # (some desktops of Linux give a covered window no frames)
            import tkinter
            over = tkinter.Tk()
            over.overrideredirect(True)     # (without a frame, and it takes no focus)
            over.geometry(f"{over.winfo_screenwidth()}x{over.winfo_screenheight()}+0+0")
            over.attributes("-topmost", True)
            over.update()
            paint("#2e6b3a")
            call = later(lambda: share("#2e6b3a"))
            while not call.done():
                over.update()
                time.sleep(0.02)
            over.destroy()
            assert call.result() > 0.4
    finally:
        ai._end_tree(p)
