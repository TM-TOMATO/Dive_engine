"""The review aid (M6, dive/caution.py): a model that did not make a change reads it before the user decides."""

import json
import os
import subprocess
import time
from pathlib import Path

import pytest

from dive import ai, caution, feedback, load_game, play, review

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture
def place(tmp_path):
    repo, home = tmp_path / "repo", tmp_path / "home"
    (repo / "native/games/g/src").mkdir(parents=True)
    (repo / "games/g").mkdir(parents=True)
    (repo / "native/games/g/src/lib.rs").write_text("const COYOTE: i64 = 6;\nfn speed() -> i64 { 3 }\n", encoding="utf-8")
    (home / "docs").mkdir(parents=True)
    (home / "docs/spec.md").write_text("# Rules\nCoyote time is 6 ticks.", encoding="utf-8")
    return repo, home, review.Changes(home, "g", repo)


@pytest.fixture
def model(monkeypatch):
    asked = []

    def run(model, prompt, system):
        asked.append(prompt)
        return {"text": '```json\n{"flag": true, "reasons": ["COYOTE 6 -> 0: the specification says coyote time is 6 ticks"]}\n```',
                "usage": {"input_tokens": 5000, "output_tokens": 80}}
    monkeypatch.setattr(ai, "RUN", run)
    return asked


class FakeAgent:
    model = "haiku"

    def __init__(self, edit, emit):
        self.edit, self.emit = edit, emit

    def busy(self):
        return False

    def start(self, text, report, history=None):
        self.edit()

    def stop(self):
        pass


def test_the_question_and_the_answer():
    q = caution.question("Coyote time is 6 ticks.", "점프가 가끔 안 돼요", "--- lib.rs\n-const COYOTE: i64 = 6;\n+const COYOTE: i64 = 0;")
    assert "점프가 가끔 안 돼요" in q and "Coyote time is 6 ticks." in q and "+const COYOTE: i64 = 0;" in q
    assert "(the game has no specification document)" in caution.question("", "", "x")
    assert len(caution.question("", "", "x" * 100000)) < 30000, "a huge diff is cut"
    assert caution.read_answer('ok {"flag": true, "reasons": ["a", "", "b"]}') == {"flag": True, "reasons": ["a", "b"], "read": True}
    assert caution.read_answer('{"flag": false, "reasons": ["style"]}') == {"flag": False, "reasons": [], "read": True}
    assert caution.read_answer('{"flag": "yes"}')["flag"] is False and caution.read_answer("no idea") == {"flag": False, "reasons": [], "read": False}


def _wait(what, seconds=10.0):
    t0 = time.time()
    while not what() and time.time() - t0 < seconds:
        time.sleep(0.05)
    return what()


def test_a_change_gets_a_second_look_when_the_user_turned_the_ai_calls_on(place, model):
    repo, home, ch = place
    rules = repo / "native/games/g/src/lib.rs"
    sent = []
    agent = FakeAgent(lambda: rules.write_text(rules.read_text(encoding="utf-8").replace("= 6;", "= 5;"), encoding="utf-8"), sent.append)
    r = play.Router(feedback.Inbox(home, "g"), agent, sent.append, True, lambda: True, ch)
    # off: the change waits as before and nothing is asked
    r.start("점프가 가끔 안 돼요", "")
    agent.emit({"t": "agent", "kind": "done", "text": "고쳤습니다"})
    assert _wait(lambda: len(ch.pending()) == 1)
    time.sleep(0.3)
    assert model == [] and "caution" not in ch.get("c001") and ch.for_window()["items"][0]["caution"] is None
    # on: the next change is read once, and the window is told
    ai.set_enabled(home, True)
    agent.edit = lambda: rules.write_text(rules.read_text(encoding="utf-8").replace("= 5;", "= 0;"), encoding="utf-8")
    r.start("그래도 안 돼요", "")
    agent.emit({"t": "agent", "kind": "done", "text": "다시 고쳤습니다"})
    assert _wait(lambda: "caution" in ch.get("c002")), sent
    c = ch.get("c002")
    assert c["caution"] == {"flag": True, "reasons": ["COYOTE 6 -> 0: the specification says coyote time is 6 ticks"], "part": False}
    assert len(model) == 1 and "그래도 안 돼요" in model[0] and "Coyote time is 6 ticks." in model[0] and "+const COYOTE: i64 = 0;" in model[0]
    assert _wait(lambda: any(m.get("t") == "ai" for m in sent))
    shown = [m for m in sent if m.get("t") == "changes" and not m.get("new")][-1]
    assert shown["items"][-1]["caution"]["flag"] is True, "the window's list carries it"
    assert ai.status(home)["today"]["by_purpose"] == {"review_aid": 1}
    # once per change
    with pytest.raises(ai.AiLimit):
        caution.look(home, c)
    # what it said decides nothing: the change is still the user's to keep or undo
    assert ch.get("c002")["status"] == "pending"
    r.decide("c002", "revert")
    assert "= 5;" in rules.read_text(encoding="utf-8") and ch.caution("c002", {"flag": False}) is False, "a decided change is left alone"


def test_a_long_change_is_read_code_first_and_said_to_be_read_in_part(place, model):
    """(M6 review) The reader got the 400 lines the window shows: with a long change to a level, the
    rules (native/ sorts after games/) were cut off and the window still said "nothing stands out"."""
    repo, home, ch = place
    rules = repo / "native/games/g/src/lib.rs"
    before = ch.begin()
    (repo / "games/g/rooms.json").write_text("\n".join(f'"row {i} of a long level"' for i in range(3000)), encoding="utf-8")
    rules.write_text(rules.read_text(encoding="utf-8").replace("= 6;", "= 0;"), encoding="utf-8")
    c = ch.end(before, "레벨을 길게 해 주세요")
    assert len(c["diff"]) == review.MAX_DIFF + 1 and "COYOTE" not in "\n".join(c["diff"]), "what the window shows is cut before the rules"
    whole = ch.diff_text(c["id"])
    assert "+const COYOTE: i64 = 0;" in whole and len(whole) > caution.DIFF_CHARS
    ai.set_enabled(home, True)
    out = caution.look(home, c, whole)
    assert out["part"] is True and model[0].index("+const COYOTE: i64 = 0;") < model[0].index("row 0 of a long level")
    assert ch.caution(c["id"], out) and ch.for_window()["items"][-1]["caution"]["part"] is True
    # a short change: all of it, as it is
    assert caution.code_first("--- games/g/a.json\n+1\n--- native/games/g/src/lib.rs\n-2\n--- games/g/b.py (added)") == \
        "--- native/games/g/src/lib.rs\n-2\n--- games/g/b.py (added)\n--- games/g/a.json\n+1"
    assert ch.diff_text("c999") == ""


def test_the_window_shows_what_the_second_reader_said(tmp_path, monkeypatch):
    if os.name != "nt" and not os.environ.get("DISPLAY"):
        pytest.skip("no display")
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("delve")
    level = ROOT / "games/delve/levels/delve_1.txt"
    item = {"id": "c001", "at": "2026-12-22 10:00", "by": "자동 실행 (sonnet)", "request": "슬라임을 더 느리게", "report": "",
            "files": [{"path": "native/games/delve/src/lib.rs", "kind": "modified", "added": 1, "removed": 1, "text": True}],
            "diff": ["--- native/games/delve/src/lib.rs", "@@ -10,3 +10,3 @@", "-    const SLIME: i64 = 2;", "+    const SLIME: i64 = 1;"]}
    base = play.command(g, level, tmp_path, 0) + ["--ticks", "5", "--mute"]
    ins = tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")

    def shot(name, it):
        ctl = tmp_path / f"{name}.jsonl"
        ctl.write_text(json.dumps({"t": "changes", "items": [item], "new": "c001"}, ensure_ascii=False) + "\n"
                       + json.dumps({"t": "changes", "items": [it]}, ensure_ascii=False) + "\n", encoding="utf-8")
        out = tmp_path / f"{name}.png"
        r = subprocess.run(base + ["--inputs", str(ins), "--screenshot", str(out), "--control", str(ctl)],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180)
        assert r.returncode == 0, r.stderr
        return out.with_name(f"{name}_tools.png").read_bytes()

    plain = shot("plain", item)
    fine = shot("fine", {**item, "caution": {"flag": False, "reasons": []}})
    flagged = shot("flagged", {**item, "caution": {"flag": True, "reasons": ["SLIME 2 -> 1: 명세의 슬라임 속도는 2입니다"]}})
    part = shot("part", {**item, "caution": {"flag": False, "reasons": [], "part": True}})
    assert len({plain, fine, flagged, part}) == 4, "nothing said, nothing found, a caution, and a change read in part look different"
