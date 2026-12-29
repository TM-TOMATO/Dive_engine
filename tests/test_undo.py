"""An undo in the play window brings back what the request changed, that and nothing else, or says why not
(dive/review.py and the launcher's Router; the queue itself: test_review.py)."""

import json
import threading
import time
from pathlib import Path
from unittest import mock

import pytest

from dive import feedback, play, review

LOOK, RULES, TUNE = "games/g/look.json", "native/games/g/src/lib.rs", "games/g/tune.json"


@pytest.fixture
def g(tmp_path):
    """A small repository and play home of a game "g"."""
    class Place:
        repo, home = tmp_path / "repo", tmp_path / "home"

        def write(self, name: str, text: str) -> Path:
            """(a file of the game, by the name a change lists it under)"""
            p = self.home / name.removeprefix("home/") if name.startswith("home/") else self.repo / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text, encoding="utf-8")
            return p

        def read(self, name: str) -> str | None:
            p = self.repo / name
            return p.read_text(encoding="utf-8") if p.is_file() else None
    g = Place()
    g.write(LOOK, "look 1")
    g.write(RULES, "rules 1")
    g.ch = review.Changes(g.home, "g", g.repo)
    return g


class OwnAi:
    """The launcher's own agent: at work from `start` until it is stopped."""
    model, home = "sonnet", None

    def __init__(self):
        self.emit, self.at_work = lambda m: None, False

    def busy(self):
        return self.at_work

    def start(self, text, report, history=None):
        self.at_work = True

    def stop(self):
        if self.at_work:
            self.at_work = False
            self.emit({"t": "agent", "kind": "error", "text": "멈춤"})


@pytest.fixture
def window(g, monkeypatch):
    """The launcher's part between the window and a chat. `sent` is what the window is told."""
    monkeypatch.setattr(play.Router, "LOOK_S", 0.1)
    monkeypatch.setattr(play.Router, "second_look", lambda self, c: self.read.append(c["id"]))
    box = feedback.Inbox(g.home, "g")
    box.open_window("l")
    routers = []

    def router(fallback: bool = False) -> play.Router:
        r = play.Router(box, OwnAi(), (sent := []).append, fallback, lambda: True, g.ch)
        r.sent, r.read = sent, []
        routers.append(r)
        return r
    yield router
    for r in routers:
        r.close()


def until(what) -> None:
    end = time.time() + 20
    while not what():
        assert time.time() < end, "it does not come"
        time.sleep(0.02)


def gone(p: Path) -> bool:
    """Take a file away that the window's threads read all the time. On Windows it cannot go at the very moment
    one of them has it open (WinError 32): the next try does it."""
    try:
        p.unlink(missing_ok=True)
        return True
    except PermissionError:
        return False


def files(c: dict) -> list[str]:
    return [f["path"] for f in c["files"]]


def in_use(p: Path):
    """While this lasts, another program has the file open for itself."""
    read = Path.read_bytes

    def busy(q):
        if q.resolve() == p.resolve():
            raise PermissionError(13, "Permission denied")
        return read(q)
    return mock.patch.object(Path, "read_bytes", busy)


def test_what_the_user_does_while_a_prompt_waits_is_not_the_chats(g, window):
    """No chat is connected: the prompt may wait for an hour, and the user goes on by hand."""
    r = window()
    old = g.ch.begin()
    g.write(LOOK, "look 2")
    g.ch.end(old, "an earlier request")
    r.start("제목을 바꿔 줘", "r001")
    g.write("games/g/levels/mine.txt", "my level")
    g.write(RULES, "rules by hand")
    until(lambda: (r.before or {}).get(RULES) == b"rules by hand")
    # nobody is at work yet: what is in the list can be decided
    r.decide("c001", "revert")
    assert g.read(LOOK) == "look 1" and "되돌림" in r.sent[-2]["text"]
    q = r.inbox.wait(5, "Codex")["request"]
    r.decide("c001", "accept")
    assert any("AI가 작업하는 중" in m.get("text", "") for m in r.sent)
    g.write(LOOK, "look by the chat")
    r.inbox.reply(q["id"], "done", "바꿨습니다")
    until(lambda: r.current is None)
    assert files(g.ch.get("c002")) == [LOOK]
    r.decide("c002", "revert")
    assert [g.read(n) for n in (LOOK, "games/g/levels/mine.txt", RULES)] == ["look 1", "my level", "rules by hand"]


def test_a_chat_that_takes_the_prompt_during_a_look_has_its_first_edit_listed(g, window):
    r = window()
    look = r.look
    r.start("더 빠르게", "r001")

    def meanwhile(last=None):
        if r.inbox.take():
            g.write(LOOK, "look 2")
        return look(last)
    r.look = meanwhile
    until(r.working)
    r.inbox.reply(r.current, "done", "했습니다")
    until(lambda: r.current is None)
    assert files(g.ch.get("c001")) == [LOOK]


def test_a_file_that_is_as_it_was_is_not_read_again(g):
    """They are looked at every second for as long as a prompt waits."""
    first = g.ch.begin()
    g.write(RULES, "rules by hand")
    again = g.ch.begin(first)
    assert again[LOOK] is first[LOOK] and again[RULES] == b"rules by hand"


def test_what_the_user_sets_in_the_window_stays(g, window):
    """The window says when it has written tune.json; an AI that writes it is undone like anywhere else."""
    r = window(fallback=True)

    def request(work) -> dict:
        r.start("x", "r001")
        work()
        r.ai.stop()
        return g.ch.list()[-1]

    def by_hand(text: str):
        g.write(TUNE, text)
        play._serve({"t": "tuned"}, r, None, g.home, "g", None, None, None)

    c = request(lambda: (g.write(LOOK, "look 2"), by_hand("speed 5")))
    assert files(c) == [LOOK]
    g.ch.revert(c["id"])
    assert (g.read(LOOK), g.read(TUNE)) == ("look 1", "speed 5")
    # "make my values the defaults": they go into the rules, and an undo brings them back
    c = request(lambda: (g.write(RULES, "speed is 5"), (g.repo / TUNE).unlink()))
    assert files(c) == [TUNE, RULES]
    g.ch.revert(c["id"])
    assert (g.read(RULES), g.read(TUNE)) == ("rules 1", "speed 5")
    # values set by an AI, and set again by hand after its request: the rest can be undone
    c = request(lambda: (g.write(LOOK, "look 3"), g.write(TUNE, "speed 9")))
    by_hand("speed 7")
    r.decide(c["id"], "revert")
    assert (g.read(LOOK), g.read(TUNE)) == ("look 1", "speed 7") and "손으로 맞춘 값은 그대로" in r.sent[-2]["text"]
    # a tune.json that did not read, which the window has put aside before it wrote the new values
    c = request(lambda: (g.write(LOOK, "look 4"), g.write(TUNE + ".bad", "speed 7,"), by_hand("speed 8")))
    assert files(c) == [LOOK]
    g.ch.revert(c["id"])
    assert (g.read(LOOK), g.read(TUNE), g.read(TUNE + ".bad")) == ("look 1", "speed 8", "speed 7,")


def test_a_level_painted_in_the_tools_while_an_ai_works_stays(g, window):
    """The window says which file it has written; what the AI did is undone like anywhere else, in a level too."""
    own, chat = window(fallback=True), window()
    levels = ["games/g/levels/l.txt", "home/levels/l.txt", "home/rooms/l.txt"]

    def request(r, level: Path, look: str | None, *work) -> dict | None:
        """A request in which the AI writes look.json, and then it ("AI") or its user in the tools ("level",
        "level_undo": as the window calls it) writes the level. Its change, if there is one."""
        n = len(g.ch.list())
        r.start("x", "r001")
        q = r.inbox.wait(5, "Codex")["request"] if r is chat else None
        if look:
            g.write(LOOK, look)
        for by, text in work:
            level.write_text(text, encoding="utf-8")
            if by != "AI":
                play._serve({"t": "by_hand", "what": by, "name": level.name, "path": str(level)}, r, None, g.home, "g", None, None, None)
        if q:
            r.inbox.reply(q["id"], "done", "했습니다")
        else:
            r.ai.stop()
        until(lambda: r.current is None)
        return g.ch.list()[-1] if len(g.ch.list()) > n else None

    for r, name in [*((own, x) for x in levels), (chat, levels[1])]:
        level = g.write(name, "map 1")
        for work, listed in [
            ([("level", "map 2")], [LOOK]),
            ([("level", "map 3"), ("level_undo", "map 2")], [LOOK]),
            ([("level", "map 2"), ("AI", "map 4")], sorted([LOOK, name])),
        ]:
            c = request(r, level, "look 2", *work)
            assert files(c) == listed, (name, work)
            r.decide(c["id"], "revert")
            assert (g.read(LOOK), level.read_text(encoding="utf-8")) == ("look 1", "map 2"), (name, work)
        assert request(r, level, None, ("level", "map 5")) is None, "the AI has changed nothing"
    # (one that lies in none of the game's folders)
    assert files(request(chat, g.write("home/mine/l.txt", "map 1"), "look 2", ("level", "map 2"))) == [LOOK]


def test_a_regression_test_of_another_game_is_no_part_of_a_change(g):
    """The tests of all games of a home lie in one folder, and two games may be worked on at once."""
    before = g.ch.begin()
    g.write(LOOK, "look 2")
    other = g.write("home/regression/other.json", json.dumps({"report": {"game": "h"}}))
    own = g.write("home/regression/own.json", json.dumps({"report": {"game": "g"}}))
    c = g.ch.end(before, "x")
    assert files(c) == [LOOK, "home/regression/own.json"]
    g.ch.revert(c["id"])
    assert other.exists() and not own.exists()


def test_a_file_of_which_there_is_no_copy_is_left_alone(g, monkeypatch):
    """A song too large to keep, made smaller by the request, looked like a new file: the undo deleted it."""
    monkeypatch.setattr(review, "MAX_FILE", 100)
    small, large, held = "games/g/small.wav", "games/g/large.wav", "games/g/held.wav"
    g.write(small, "s" * 50)
    g.write(large, "L" * 200)
    with in_use(g.write(held, "h")):    # (at one of the two looks: the undo would delete it too)
        before = g.ch.begin()
    g.write(small, "S" * 300)
    g.write(large, "l" * 60)
    g.write(held, "H" * 9)
    g.write(LOOK, "look 2")
    c = g.ch.end(before, "x")
    assert files(c) == [LOOK] and all(any(n in line and "보관하지 못함" in line for line in c["diff"]) for n in (small, large, held))
    g.ch.revert(c["id"])
    assert [g.read(n) for n in (LOOK, small, large, held)] == ["look 1", "S" * 300, "l" * 60, "H" * 9]


def test_what_was_undone_can_be_looked_at_again(g):
    before = g.ch.begin()
    song = g.write("games/g/song.ogg", "a new song")
    c = g.ch.end(before, "x")
    g.ch.revert(c["id"])
    assert not song.exists() and (g.ch.dir / c["id"] / "after/games/g/song.ogg").read_text(encoding="utf-8") == "a new song"


def test_an_undo_that_meets_a_file_in_use_undoes_nothing_and_goes_through_later(g, monkeypatch):
    before = g.ch.begin()
    g.write(LOOK, "look 2")
    g.write(RULES, "rules 2")
    g.write("games/g/new.wav", "sound")
    c = g.ch.end(before, "x")
    put, held = review._put, [True]

    def busy(p, data):
        if held[0] and p.name == "lib.rs" and data == b"rules 1":
            raise PermissionError(13, "Permission denied")
        put(p, data)
    monkeypatch.setattr(review, "_put", busy)
    now = lambda: [g.read(n) for n in (LOOK, "games/g/new.wav", RULES)]  # noqa: E731
    with pytest.raises(review.ReviewError, match="아무것도 되돌리지 않았습니다.*lib.rs.*닫고 다시"):
        g.ch.revert(c["id"])
    assert now() == ["look 2", "sound", "rules 2"]
    with in_use(g.repo / LOOK), pytest.raises(review.ReviewError, match="아무것도 되돌리지 않았습니다.*look.json.*닫고 다시"):
        g.ch.revert(c["id"])
    held[0] = False
    g.ch.revert(c["id"])
    assert now() == ["look 1", None, "rules 1"]


@pytest.mark.parametrize("damage", [lambda p: p.write_bytes(b"\0" * 7), lambda p: p.unlink()])
def test_a_damaged_copy_is_not_put_over_the_games_file(g, damage):
    """After a power cut a file that was written just before may be all zeros, or gone."""
    before = g.ch.begin()
    g.write(LOOK, "look 2")
    g.write(RULES, "rules 2")
    c = g.ch.end(before, "x")
    kept = g.ch.dir / c["id"] / "before" / RULES
    damage(kept)
    with pytest.raises(review.ReviewError, match="lib.rs.*손상"):
        g.ch.revert(c["id"])
    assert (g.read(LOOK), g.read(RULES)) == ("look 2", "rules 2") and g.ch.get(c["id"])["status"] == "pending"
    assert (g.ch.dir / c["id"] / "before" / LOOK).exists() and (g.ch.dir / c["id"] / "after" / RULES).exists()


def test_what_an_ai_did_until_the_window_was_closed_can_be_undone(g, window):
    """By a chat, and by the launcher's own AI."""
    for n, fallback in enumerate((False, True)):
        r = window(fallback)
        until(lambda: gone(r.inbox.dir / "listener.json"))
        r.start("더 빠르게", "r001")
        q = None if fallback else r.inbox.wait(5, "Codex")["request"]
        g.write(RULES, "rules 2")
        r.close()
        c = g.ch.pending()[-1]
        assert c["id"] == f"c00{n + 1}" and files(c) == [RULES] and c["result"] == "창을 닫아 끝까지 가지 않음"
        assert r.inbox.recent(1)[0]["status"] == "cancelled"
        assert q is None or r.inbox.reply(q["id"], "done", "했습니다")["cancelled"], "the chat hears of it"
        g.ch.revert(c["id"])
        assert g.read(RULES) == "rules 1" and r.read == [], "no AI is asked to read it: the launcher ends now"


def test_a_window_that_closes_while_the_launcher_looks_at_the_request_is_no_stop_by_the_user(g, window, monkeypatch):
    r = window(False)
    r.start("더 빠르게", "r001")
    r.inbox.wait(5, "Codex")
    g.write(RULES, "rules 2")
    look = r.inbox.request

    def closes_just_before(rid):
        if threading.current_thread() is r.follower and not r.closed:
            r.closed = True
            r.inbox.cancel(rid)
        return look(rid)
    monkeypatch.setattr(r.inbox, "request", closes_just_before)
    r.follower.join(10)
    assert g.ch.pending()[-1]["result"] == r.CLOSED and not any("멈춤" in m.get("text", "") for m in r.sent)


def stopped(r: play.Router, g, look: str) -> str:
    """A chat takes a prompt and changes the look; then the user presses stop."""
    r.start("더 빠르게", "r001")
    rid = r.inbox.wait(5, "Codex")["request"]["id"]
    g.write(LOOK, look)
    r.stop()
    until(lambda: r.current is None)
    return rid


def test_what_comes_after_a_stop_is_a_change_of_its_own(g, window):
    """The chat hears of a stop at its next word only, and the user goes on by hand at once. In no list, the chat's
    edits would stand in the way of the undo; in the stopped change, the undo would take the user's work."""
    r, mine = window(), "games/g/levels/mine.txt"
    rid = stopped(r, g, "look 2")
    g.write(mine, "my level")
    g.write(RULES, "rules 2")
    assert r.inbox.reply(rid, "text", "빠르게 했습니다")["cancelled"]
    until(lambda: len(g.ch.list()) == 2)
    assert files(g.ch.get("c001")) == [LOOK] and files(g.ch.get("c002")) == [mine, RULES]
    assert g.ch.get("c002")["request"] == "멈춘 뒤에 바뀐 것 (손으로 고친 것도 들어 있을 수 있습니다): 더 빠르게"
    r.decide("c001", "revert")
    assert [g.read(n) for n in (LOOK, mine, RULES)] == ["look 1", "my level", "rules 2"]
    # it went on at the same file, and this time it says nothing and waits again: the later one is undone first
    stopped(r, g, "look 3")
    g.write(LOOK, "look 4")
    assert r.inbox.wait(2, "Codex")["request"] is None
    until(lambda: len(g.ch.list()) == 4)
    r.decide("c003", "revert")
    assert "나중 변경 c004부터" in r.sent[-2]["text"] and g.read(LOOK) == "look 4"
    r.decide("c004", "revert")
    r.decide("c003", "revert")
    assert g.read(LOOK) == "look 1"


def test_what_the_launchers_own_ai_does_is_not_listed_as_a_stopped_chats(g, window):
    r = window(fallback=True)
    r.inbox.beat("Codex")
    rid = stopped(r, g, "look 2")
    until(lambda: gone(r.inbox.dir / "listener.json"))    # (no chat is connected any more; its last word is still to come)
    r.start("더 느리게", "r002")
    g.write(RULES, "rules 2")
    r.inbox.reply(rid, "text", "했습니다")
    until(lambda: not r.follower.is_alive())
    r.ai.stop()
    assert [(c["request"], files(c)) for c in g.ch.list()] == [("더 빠르게", [LOOK]), ("더 느리게", [RULES])]
