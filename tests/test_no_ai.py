"""Everything the engine does works with no AI at all (M6-6): the engine's own AI calls are off
until the user turns them on, and a PC without the `claude` command is the same as off."""

import json
import shutil
import types
from pathlib import Path

import pytest

from dive import ai, hunt, load_game, play, remote, similar, tidy
from dive import recorder as R

ROOT = Path(__file__).resolve().parents[1]
JUMP = [[5, {"type": "move", "dir": 1}], [30, {"type": "jump", "pressed": True}], [45, {"type": "jump", "pressed": False}]]


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    (tmp_path / "levels").mkdir()
    shutil.copy(ROOT / "levels/tilerun_1.txt", tmp_path / "levels/tilerun_1.txt")
    (tmp_path / "docs").mkdir()
    (tmp_path / "docs/spec.md").write_text("# Rules\nA jump lasts at most 40 ticks.", encoding="utf-8")
    return tmp_path


@pytest.fixture
def no_claude(monkeypatch):
    """A PC where `claude` is not installed (only dive.ai looks for it)."""
    monkeypatch.setattr(ai, "shutil", types.SimpleNamespace(which=lambda name: None))


def _file(home: Path, rid: str, comment: str) -> dict:
    g = load_game("tilerun")
    scene = g.parse_scene((home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), "tilerun_1")
    w = remote.new_world(g, scene, 0)
    snap0 = w.snapshot()
    by: dict = {}
    for t, c in JUMP:
        by.setdefault(t, []).append(c)
    r = w.run(200, by, hash_every=R.HASH_INTERVAL)
    rep = dict(hunt._report(g, scene, 0, snap0, JUMP, r["hashes"], 200), id=rid, status="open", user_comment=comment, notes=[])
    (home / "bug_reports").mkdir(exist_ok=True)
    (home / "bug_reports" / f"{rid}.json").write_text(json.dumps(rep), encoding="utf-8")
    return rep


def _work(home: Path) -> list[str]:
    """The hunt, a report, its replay, the look-alike hints and the window's helpers; what they said."""
    g = load_game("tilerun")
    said: list[str] = []
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=said.append)
    assert r["episodes"] == 6 and r["judged"]["asked"] == 0 and r["judged"]["new"] == [], "the hunt's own layers ran; nothing was asked"
    _file(home, "r001", "점프가 이상해요")
    rep = _file(home, "r002", "점프가 이상함")
    assert R.replay(rep, game=g).divergence_tick is None
    assert isinstance(similar.for_home(home, g), dict), "look-alike hints need no AI"
    sent: list[dict] = []
    t = play.Tidier(g, home, sent.append, old=set())
    t.step()                                    # (the window's own tidying of new reports)
    assert t.one("r001", asked=True) is False
    with pytest.raises(ai.AiOff):
        tidy.tidy(home, g, "r001")
    assert "tidy" not in json.loads((home / "bug_reports/r001.json").read_text(encoding="utf-8")), "the report stays as it was filed"
    assert tidy.question(g, home, rep), "the material itself needs no AI (the gateway gives it to the user's own AI)"
    assert not (home / "ai_usage.jsonl").exists() and ai.status(home)["today"]["calls"] == 0, "no call was made or counted"
    return said + [m["text"] for m in sent if m.get("t") == "notice"]


def test_with_the_ai_calls_off_everything_else_works(home, monkeypatch):
    monkeypatch.setattr(ai, "RUN", lambda *a: pytest.fail("a model was asked"))
    assert ai.status(home)["enabled"] is False, "off until the user turns it on"
    said = _work(home)
    assert "AI 도움이 꺼져 있습니다" in said and not any("AI 판정" in s for s in said), "off is not worth a line in the hunt"


def test_without_the_claude_command_it_is_the_same_as_off(home, no_claude):
    ai.set_enabled(home, True)
    st = ai.status(home)
    assert st["enabled"] is True and st["claude"] is False
    said = _work(home)
    assert "정리 안 함: `claude` 명령이 없습니다" in said
    r = hunt.hunt(load_game("tilerun"), home, episodes=6, ticks=300, workers=2, say=said.append, judge=True)
    assert "claude" in r["judged"]["skipped"] and any("AI 판정 안 함" in s and "claude" in s for s in said), "asked for by name: it says why not"


def test_the_one_question_of_a_report_is_not_spent_when_nothing_could_be_asked(home, monkeypatch):
    g = load_game("tilerun")
    _file(home, "r001", "점프가 이상해요")
    ai.set_enabled(home, True)
    monkeypatch.setattr(ai, "shutil", types.SimpleNamespace(which=lambda name: None))
    with pytest.raises(ai.AiOff):
        tidy.tidy(home, g, "r001")
    monkeypatch.setattr(ai, "RUN", lambda model, prompt, system: {
        "text": '{"start": 28, "end": 50, "entities": [1], "summary": "착지가 늦다", "visible": true}', "usage": {}})
    assert tidy.tidy(home, g, "r001")["start"] == 28, "once a model can be asked, the report's question is still there"
