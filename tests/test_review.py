"""The review queue (M4-3, dive/review.py): what a request from the play window changed, kept or undone."""

import json
import shutil
import subprocess
import time
from pathlib import Path

import pytest

from dive import feedback, load_game, play, review

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture
def place(tmp_path):
    """A small repository and play home of a game "g"."""
    repo, home = tmp_path / "repo", tmp_path / "home"
    (repo / "games/g").mkdir(parents=True)
    (repo / "native/games/g/src").mkdir(parents=True)
    (repo / "native/games/g/target").mkdir()
    (repo / "games/g/look.json").write_text('{"a": 1,\n "b": 2}\n', encoding="utf-8")
    (repo / "games/g/hero.png").write_bytes(b"\x89PNG\0\1\2")
    (repo / "native/games/g/src/lib.rs").write_text("fn speed() -> i64 { 3 }\n", encoding="utf-8")
    (repo / "native/games/g/target/big.bin").write_bytes(b"\0" * 10)
    (home / "bug_reports").mkdir(parents=True)
    (home / "bug_reports/r001.json").write_text(json.dumps({"id": "r001", "status": "resolved", "notes": []}), encoding="utf-8")
    return repo, home, review.Changes(home, "g", repo)


def test_a_request_that_changed_files_is_kept_or_undone(place):
    repo, home, ch = place
    look, rules, png = repo / "games/g/look.json", repo / "native/games/g/src/lib.rs", repo / "games/g/hero.png"
    before = ch.begin()
    assert sorted(before) == ["games/g/hero.png", "games/g/look.json", "native/games/g/src/lib.rs"]  # not target/
    assert ch.end(before, "nothing") is None and ch.list() == []

    # an agent edits a text file, a picture, adds a file and a regression test, removes nothing
    look.write_text('{"a": 1,\n "b": 3,\n "c": 4}\n', encoding="utf-8")
    png.write_bytes(b"\x89PNG\0\7\7")
    (repo / "games/g/levels").mkdir()
    (repo / "games/g/levels/new.txt").write_text("#P#\n", encoding="utf-8")
    (home / "regression").mkdir()
    (home / "regression/t1.json").write_text("{}", encoding="utf-8")
    c = ch.end(before, "b를 3으로", "r001", "자동 실행 (sonnet)", "바꿨습니다")
    assert c["id"] == "c001" and c["status"] == "pending"
    assert [(f["path"], f["kind"], f["added"], f["removed"], f["text"]) for f in c["files"]] == [
        ("games/g/hero.png", "modified", 0, 0, False), ("games/g/levels/new.txt", "added", 1, 0, True),
        ("games/g/look.json", "modified", 2, 1, True), ("home/regression/t1.json", "added", 1, 0, True)]
    assert '- "b": 2}' in c["diff"] and '+ "b": 3,' in c["diff"] and "--- games/g/look.json" in c["diff"]
    w = ch.for_window()
    assert w["t"] == "changes" and [i["id"] for i in w["items"]] == ["c001"] and w["items"][0]["request"] == "b를 3으로"

    # a second request changes the same text file again and the rules
    before = ch.begin()
    look.write_text('{"a": 1,\n "b": 5,\n "c": 4}\n', encoding="utf-8")
    rules.write_text("fn speed() -> i64 { 9 }\n", encoding="utf-8")
    assert ch.end(before, "더 빠르게", "r002")["id"] == "c002"

    # the first cannot be undone under the second: nothing is touched, and it says which file and why
    with pytest.raises(review.ReviewError, match=r"games/g/look.json.*c002"):
        ch.revert("c001")
    assert png.read_bytes() == b"\x89PNG\0\7\7" and (repo / "games/g/levels/new.txt").exists()
    assert [c["id"] for c in ch.pending()] == ["c001", "c002"]

    # newest first works: every file back, added files gone, the report open again
    assert ch.revert("c002")["status"] == "reverted"
    assert rules.read_text(encoding="utf-8") == "fn speed() -> i64 { 3 }\n" and '"b": 3' in look.read_text(encoding="utf-8")
    ch.revert("c001")
    assert look.read_text(encoding="utf-8") == '{"a": 1,\n "b": 2}\n' and png.read_bytes() == b"\x89PNG\0\1\2"
    assert not (repo / "games/g/levels/new.txt").exists() and not (home / "regression/t1.json").exists()
    rep = json.loads((home / "bug_reports/r001.json").read_text(encoding="utf-8"))
    assert rep["status"] == "open" and "c001" in rep["notes"][-1]["note"]
    assert ch.pending() == [] and [c["status"] for c in ch.list()] == ["reverted", "reverted"]
    with pytest.raises(review.ReviewError, match="이미"):
        ch.accept("c001")
    with pytest.raises(review.ReviewError, match="없습니다"):
        ch.revert("c009")

    # accepting keeps the files and drops the copies
    before = ch.begin()
    rules.unlink()
    c = ch.end(before, "규칙 지우기")
    assert c["files"][0]["kind"] == "removed" and (ch.dir / "c003/before/native/games/g/src/lib.rs").exists()
    assert ch.accept("c003")["status"] == "accepted"
    assert not rules.exists() and not (ch.dir / "c003/before").exists() and ch.get("c003")["decided"]


def test_the_folders_a_game_names_are_watched(place):
    """A game may keep its levels in folders of its own (config level_dirs) and its rules in another
    crate (rust_game(crate=...)): a change there is listed and undone like any other."""
    repo, home, plain = place
    song, rules = home / "charts/hard/song1.chart", repo / "native/rules/beat/src/lib.rs"
    level, first = home / "levels/old.txt", repo / "native/games/g/src/lib.rs"
    for f in (song, rules, level, home.parent / "shared/song2.chart"):
        f.parent.mkdir(parents=True)
        f.write_text("1\n", encoding="utf-8")
    ch = review.Changes(home, "g", repo, {"level_dirs": ["charts", "../shared", "."], "rust": {"package": "beat", "dir": "native/rules/beat/"}})
    before = ch.begin()
    # (not what lies outside of the home, and not the whole home: its reports and these changes are in it)
    assert sorted(before) == ["games/g/hero.png", "games/g/look.json", "home/charts/hard/song1.chart", "native/rules/beat/src/lib.rs"]
    song.write_text("2\n", encoding="utf-8")
    rules.write_text("2\n", encoding="utf-8")
    c = ch.end(before, "더 빠른 곡으로")
    assert [(f["path"], f["kind"]) for f in c["files"]] == [("home/charts/hard/song1.chart", "modified"), ("native/rules/beat/src/lib.rs", "modified")]
    ch.revert("c001")
    assert song.read_text(encoding="utf-8") == rules.read_text(encoding="utf-8") == "1\n"

    # a change from the time before the game had named them
    before = plain.begin()
    level.write_text("2\n", encoding="utf-8")
    first.write_text("2\n", encoding="utf-8")
    assert [f["path"] for f in plain.end(before, "넓게")["files"]] == ["home/levels/old.txt", "native/games/g/src/lib.rs"]
    assert ch.revert("c002")["status"] == "reverted"
    assert level.read_text(encoding="utf-8") == "1\n" and "3" in first.read_text(encoding="utf-8")
    with pytest.raises(review.ReviewError, match="not a watched file"):
        ch._where("home/saves/g/save.json")


class FakeAgent:
    model = "haiku"

    def __init__(self, edit, emit):
        self.edit, self.emit = edit, emit

    def busy(self):
        return False

    def start(self, text, report, history=None):
        if self.edit:
            self.edit()

    def stop(self):
        pass


def test_the_launcher_records_each_request_and_does_what_the_window_decides(place):
    repo, home, ch = place
    look = repo / "games/g/look.json"
    sent = []
    ai = FakeAgent(lambda: look.write_text('{"a": 7}\n', encoding="utf-8"), sent.append)
    r = play.Router(feedback.Inbox(home, "g"), ai, sent.append, True, lambda: True, ch)
    r.show_changes()
    assert sent == [{"t": "changes", "items": []}]

    r.start("a를 7로", "r001")
    ai.emit({"t": "agent", "kind": "done", "text": "바꿨습니다"})
    new = [m for m in sent if m["t"] == "changes" and m.get("new")]
    assert len(new) == 1 and new[0]["new"] == "c001" and new[0]["items"][0]["by"] == "자동 실행 (haiku)"
    assert sent.index(new[0]) > sent.index({"t": "agent", "kind": "done", "text": "바꿨습니다"})

    # a request that changed nothing leaves no change
    ai.edit = None
    r.start("그냥 질문", "r002")
    ai.emit({"t": "agent", "kind": "done", "text": "답"})
    assert len(ch.list()) == 1

    # the chat agent's work is recorded the same way
    box = r.inbox
    box.open_window("g_1")

    def chat():
        q = box.wait(10, "Claude Code")["request"]
        (repo / "native/games/g/src/lib.rs").write_text("fn speed() -> i64 { 4 }\n", encoding="utf-8")
        box.reply(q["id"], "done", "속도를 올렸습니다")
    import threading
    t = threading.Thread(target=chat)
    t.start()
    time.sleep(0.3)
    r.start("더 빠르게", "r003")
    t.join()
    t0 = time.time()
    while len(ch.list()) < 2 and time.time() - t0 < 10:
        time.sleep(0.05)
    assert [(c["id"], c["by"], c["files"][0]["path"]) for c in ch.pending()] == [
        ("c001", "자동 실행 (haiku)", "games/g/look.json"), ("c002", "Claude Code", "native/games/g/src/lib.rs")]
    while r.current and time.time() - t0 < 10:
        time.sleep(0.05)

    # the window's buttons
    sent.clear()
    r.decide("c001", "revert")
    assert look.read_text(encoding="utf-8") == '{"a": 1,\n "b": 2}\n'
    assert "c001 되돌림" in sent[0]["text"] and [i["id"] for i in sent[-1]["items"]] == ["c002"]
    assert box.recent(1)[0]["status"] == "reverted"
    r.decide("c002", "accept")
    assert sent[-1]["items"] == [] and "fn speed() -> i64 { 4 }" in (repo / "native/games/g/src/lib.rs").read_text(encoding="utf-8")
    r.decide("c002", "revert")  # already decided: said, nothing done
    assert "이미" in sent[-2]["text"]


def test_the_window_lists_changes_and_asks_the_launcher(tmp_path, monkeypatch):
    """The tools popup shows what waits ("리뷰"), and its buttons ask the launcher on stdout."""
    import os
    if os.name != "nt" and not os.environ.get("DISPLAY"):
        pytest.skip("no display")
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("delve")
    level = ROOT / "games/delve/levels/delve_1.txt"
    item = {"id": "c001", "at": "2026-12-20 10:00", "by": "자동 실행 (sonnet)", "request": "슬라임을 더 느리게", "report": "r001",
            "files": [{"path": "native/games/delve/src/lib.rs", "kind": "modified", "added": 1, "removed": 1, "text": True},
                      {"path": "games/delve/slime.png", "kind": "modified", "added": 0, "removed": 0, "text": False}],
            "diff": ["--- native/games/delve/src/lib.rs", "@@ -10,3 +10,3 @@", "-    const SLIME: i64 = 2;", "+    const SLIME: i64 = 1;"]}
    base = play.command(g, level, tmp_path, 0) + ["--ticks", "5", "--mute"]
    ins = tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")

    def shot(name, lines):
        ctl = tmp_path / f"{name}.jsonl"
        ctl.write_text("".join(json.dumps(x, ensure_ascii=False) + "\n" for x in lines), encoding="utf-8")
        out = tmp_path / f"{name}.png"
        r = subprocess.run(base + ["--inputs", str(ins), "--screenshot", str(out), "--control", str(ctl)],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180)
        assert r.returncode == 0, r.stderr
        tools = out.with_name(f"{name}_tools.png")
        return tools.read_bytes(), [json.loads(x) for x in r.stdout.splitlines() if x.startswith("{")]

    none, asked = shot("none", [{"t": "changes", "items": []}])
    assert asked == []
    one, asked = shot("one", [{"t": "changes", "items": [item], "new": "c001"}])
    assert one != none and asked == []
    _, asked = shot("do", [{"t": "changes", "items": [item]}, {"t": "do_change", "id": "c001", "do": "revert"}])
    assert asked == [{"t": "change", "id": "c001", "do": "revert"}]
    shutil.copy(tmp_path / "one_tools.png", tmp_path / "keep.png")
