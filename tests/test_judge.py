"""The hunt's third layer (M6-5, dive/judge.py): a model reads some unflagged plays against the spec."""

import json
import shutil
from pathlib import Path

import pytest

from dive import ai, hunt, judge, load_game, play, remote
from dive import recorder as R

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    (tmp_path / "levels").mkdir()
    shutil.copy(ROOT / "levels/tilerun_1.txt", tmp_path / "levels/tilerun_1.txt")
    return tmp_path


@pytest.fixture
def model(monkeypatch):
    """Calls the first play it is shown a bug, the rest fine; the questions asked are in the list."""
    asked = []

    def run(model, prompt, system):
        asked.append(prompt)
        if len(asked) == 1:
            return {"text": '{"verdict": "bug", "tick": 40, "rule": "A jump lasts at most 40 ticks", "evidence": "still rising at t40"}', "usage": {}}
        return {"text": '{"verdict": "ok", "tick": null, "rule": "", "evidence": ""}', "usage": {}}
    monkeypatch.setattr(ai, "RUN", run)
    return asked


@pytest.fixture
def judged(home, monkeypatch):
    """Six plays of a hunt. judged(answer) has them read by a model that says `answer` to every question (or
    fails with it): (the result, what the hunt's last line has of it, how often the model was asked)."""
    ai.set_enabled(home, True)
    ai.set_limit(home, "per_day", 1000)
    (home / "docs").mkdir()
    (home / "docs/spec.md").write_text("# Rules\nA jump lasts at most 40 ticks.", encoding="utf-8")
    g, text = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    remote.process(g)
    hunt._init("tilerun", {"tilerun_1": text}, [], hunt.player_commands(g)[0], 60)
    plays = [hunt._one(t) for t in hunt.tasks_for(["tilerun_1"], 6, 0)]

    def read(answer='{"verdict": "ok"}', flags=(), play=None, **how) -> tuple[dict, list[str], int]:
        asked = []

        def run(model, prompt, system):
            asked.append(prompt)
            if isinstance(answer, Exception):
                raise answer
            return {"text": answer, "usage": {}}
        monkeypatch.setattr(ai, "RUN", run)
        out = judge.judge_hunt(home, g, [{**p, "flags": list(flags), **(play or {})} for p in plays], {"tilerun_1": text}, 60, R.build_id(g), **how)
        return out, hunt.unsaid({"judged": out}), len(asked)
    return read


def test_which_plays_are_shown():
    plays = [{"id": i, "flags": [], "ticks": 900, "stats": {"ev:jumped": 5 + i % 3, "end:x": 1000}} for i in range(60)]
    plays[7]["stats"]["ev:jumped"] = 80                         # stands out
    plays[9]["stats"]["ev:died"] = 3                            # something the others never had
    plays[11]["flags"] = [{"rule": "x"}]                        # the hunt's own checks have this one
    plays[13]["ticks"] = 0                                      # never ran
    got = judge.pick(plays, 20, seed=1)
    ids = [p["id"] for p in got]
    assert len(ids) == 20 == len(set(ids)) and {7, 9} <= set(ids[:10]) and 11 not in ids and 13 not in ids
    assert ids == [p["id"] for p in judge.pick(plays, 20, seed=1)] != [p["id"] for p in judge.pick(plays, 20, seed=2)]
    assert judge.pick(plays[:5], 20) == plays[:5], "fewer than asked for: all of them"


def test_only_a_clear_bug_is_a_bug():
    assert judge.read_answer('```json\n{"verdict": "BUG", "tick": 12, "rule": "r", "evidence": "e"}\n```')["verdict"] == "bug"
    for text in ("I think this is a bug.", '{"verdict": "maybe"}', "[]", '{"verdict": "bug", "tick": 3}', '{"verdict": "ok"}'):
        assert (a := judge.read_answer(text))["verdict"] == "ok" and a["read"] is (text == '{"verdict": "ok"}'), text
    assert judge.read_answer('{"verdict": "bug", "tick": "soon"}')["tick"] is None
    # thought again, a note with braces behind it, an answer inside another object
    for text in ('{"verdict": "ok"} No, wait: {"verdict": "bug", "rule": "r"}', '{"verdict": "bug", "rule": "r"} (its state {x} is odd)',
                 '{"answer": {"verdict": "bug", "rule": "r"}}'):
        assert (a := judge.read_answer(text))["verdict"] == "bug" and a["rule"] == "r" and a["read"], text
    assert judge.read_answer('{"verdict": "bug", "rule": "half a pair \\ud83d"}')["rule"] == "half a pair ?", "a file cannot hold it"


def test_a_hunt_has_its_unflagged_plays_read_when_the_user_turned_it_on(home, model):
    g = load_game("tilerun")
    quiet = lambda s: None  # noqa: E731
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=quiet)
    assert model == [] and r["judged"]["asked"] == 0 and "dive.ai on" in r["judged"]["skipped"], "off: nothing asked"
    ai.set_enabled(home, True)
    said = []
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=said.append, judge=True)
    assert model == [] and "specification" in r["judged"]["skipped"] and any("명세 문서가 없습니다" in s for s in said)
    (home / "docs").mkdir()
    (home / "docs/spec.md").write_text("# Rules\nA jump lasts at most 40 ticks.", encoding="utf-8")
    ai.set_limit(home, "hunt_judge_per_ref", 4)
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=said.append)
    j = r["judged"]
    assert len(model) == 4 and j["asked"] == 4 and j["bugs"] == 1 and "already asked 4" in j["skipped"], "the limit per hunt holds"
    q = model[0]
    assert "A jump lasts at most 40 ticks." in q and "the recording ends at t300" in q and "The commands were given at random" in q
    assert "Clarifications of the specification" in q and "friction" in q, "what the game's invariants.json tells the judge"
    assert "tilerun_1" not in q
    # a "bug" is a candidate like the hunt's other findings: a report that replays, for a person to decide
    (new,) = j["new"]
    c = hunt.Candidates(home).get(new["id"])
    assert c["candidate"]["kind"] == "judged" and c["candidate"]["tick"] == 40 and "A jump lasts at most 40 ticks" in c["candidate"]["detail"]
    assert "AI가 명세와 다르다고 봄" in c["user_comment"] and c["trigger_tick"] == 100
    assert R.replay(c, game=g).divergence_tick is None
    assert ai.status(home)["today"]["by_purpose"] == {"hunt_judge": 4}
    # the same hunt again on the same build plays the same plays: those read already are not read
    # again (M6 review: three presses spent the day's calls on the same questions); the rest are
    first = set(judge.read_plays(home, "tilerun", r["build"]))
    assert len(first) == 4 and new["rule"] in first
    model.clear()
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=said.append)
    (second,) = r["judged"]["new"]
    assert second["rule"] not in first and len(model) == 2 and len(hunt.Candidates(home).all()) == 2
    assert any("앞서 읽은 4판은 빼고" in s for s in said)
    model.clear()
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=said.append)
    assert model == [] and r["judged"]["asked"] == 0 and "read already" in r["judged"]["skipped"]
    assert judge.read_plays(home, "tilerun", "another build") == set(), "a new build is read afresh"
    # "stop" ends the reading too: no further play is asked about
    (home / "hunt_read.json").unlink()
    model.clear()
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=said.append, stop=lambda: len(model) >= 1)
    assert len(model) == 1 and r["judged"]["asked"] == 1 and r["judged"]["skipped"] == "stopped"
    # --no-judge
    model.clear()
    assert "judged" not in hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=quiet, judge=False) and model == []


def test_an_answer_nobody_can_read_is_no_answer(home, judged):
    """It counted as "read, no bug", and the play was never asked about again."""
    for answer in ("no idea", '{"verdict": "bug"}'):
        out, told, asked = judged(answer)
        assert asked == out["asked"] == out["unreadable"] == 6 and out["new"] == [] and told == ["AI의 답을 알아볼 수 없던 판 6개"]
    assert judged()[1:] == ([], 6), "asked about again, and read"
    out, told, asked = judged()
    assert (told, asked) == ([], 0) and "read already" in out["skipped"]


def test_a_play_that_cannot_be_shown_has_another_read_in_its_place(home, judged, monkeypatch):
    """The first that was too large ended the reading, and was the first to be picked in the next hunt."""
    question, tried = judge.question, []

    def too_large(game, spec, rep):
        tried.append(rep["seed"])
        if rep["seed"] == 0 or len(tried) > 6:
            raise R.TooLarge("too much changes")
        return question(game, spec, rep)
    monkeypatch.setattr(judge, "question", too_large)
    monkeypatch.setattr(judge, "pick", lambda left, n, *_: left[:n])
    monkeypatch.setattr(judge, "PICK", 3)
    out, told, asked = judged()
    assert tried[0] == 0 and len(set(tried)) == 4 and asked == 3 and out["not_shown"] == ["too much changes"] and told == ["AI에게 보여 주지 못한 판 1개"]
    out, told, asked = judged()
    assert 0 not in tried[4:] and asked == 2 and told == []
    (home / "hunt_read.json").unlink()
    monkeypatch.setattr(judge, "PICK", 2)       # (and where none can be shown not all of the hunt is tried)
    out, told, asked = judged()
    assert asked == 0 and told == ["AI가 읽지 못함: 보여 줄 수 있는 판이 없음", "AI에게 보여 주지 못한 판 4개"]


def test_a_reading_that_did_not_come_about_is_said(home, judged, monkeypatch):
    out, told, _ = judged(RuntimeError("Please run /login"))
    assert out["asked"] == 0 and told == ["AI가 읽지 못함: the AI call failed: Please run /login"]
    ai.set_limit(home, "hunt_judge_per_ref", 2)
    assert judged()[1:] == ([], 2), "as many as the user lets one hunt ask: that is no failure"
    ai.set_limit(home, "hunt_judge_per_ref", 20)
    ai.set_limit(home, "per_day", ai.status(home)["today"]["calls"] + 1)
    for n, begin in ((1, "AI가 1판만 읽음: 한도에 닿음 (today's limit"), (0, "AI가 읽지 못함: 한도에 닿음 (today's limit")):
        _, (told,), asked = judged()
        assert asked == n and told.startswith(begin)
    ai.set_limit(home, "per_day", 1000)
    stop = iter(["", "시간이 다 되었습니다"])
    assert judged(stop=lambda: next(stop))[1:] == (["AI가 1판만 읽음: 시간이 다 되었습니다"], 1)

    def fails(e: Exception):
        def f(*a):
            raise e
        return f
    edited = (["AI가 읽지 못함: 그사이 규칙이 바뀌었습니다"], 0)
    with monkeypatch.context() as m:
        looks = [False]     # (edited while the play is played once more for the question)
        m.setattr(hunt, "changed", lambda *a: looks.pop() if looks else True)
        assert judged()[1:] == edited, "a play of other rules is not shown"
        looks.append(False)
        m.setattr(judge, "as_report", fails(remote.BuildError("the new rules do not compile")))
        assert judged()[1:] == edited
        m.setattr(judge, "as_report", fails(AssertionError("the new rules are built for nothing")))
        assert judged()[1:] == edited
    with monkeypatch.context() as m:
        m.setattr(ai, "check", fails(ai.AiOff(ai.NO_CLAUDE)))
        assert judged()[1:] == (["AI가 읽지 못함: `claude` 명령이 없습니다"], 0), "it is on: the user thinks that it reads"
    ai.set_enabled(home, False)
    assert judged()[1:] == ([], 0) and len(judged(wanted=True)[1]) == 1, "off is off, unless it was asked for by name"


def test_a_rule_the_user_dismissed_hides_no_play_from_the_model(home, judged):
    """A wrong rule flags every play: nothing was read, and the reason given was that all had been."""
    wrong = {"rule": "wrong", "kind": "invariant", "tick": 3, "detail": "made up"}
    out, told, asked = judged(flags=[wrong])
    assert asked == 0 and out["skipped"] == "every play of this hunt was flagged by wrong" and told == ["AI가 읽지 못함: 모든 판이 걸림 (wrong)"]
    g, store = load_game("tilerun"), hunt.Candidates(home)
    text = (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    rep = judge.as_report(g, "tilerun_1", text, {"seed": 0, "ticks": 60, "played": []})
    hunt._candidate(store, g, R.build_id(g), wrong, 6, 6, rep)
    assert judged(flags=[wrong])[2] == 0, "it waits: what it shows is not to be found once more"
    store.dismiss("h001")
    assert judged(flags=[wrong])[1:] == ([], 6)
    assert judged(flags=[wrong, {**wrong, "rule": "another"}])[2] == 0
    # (a play that died has no end to be read, whatever was decided about its crash)
    assert judged(flags=[wrong], play={"stats": None})[1:] == (["AI가 읽지 못함: 모든 판이 걸림 (wrong)"], 0)


def test_a_candidate_that_cannot_be_kept_leaves_nothing_behind(home, judged, monkeypatch):
    g, store, said = load_game("tilerun"), hunt.Candidates(home), []
    rep = judge.as_report(g, "tilerun_1", (home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), {"seed": 0, "ticks": 60, "played": []})
    with pytest.raises(ValueError):
        hunt._candidate(store, g, "b1", {"rule": "r", "kind": "judged", "tick": 3, "detail": "half a pair \ud83d"}, 1, 1, rep)
    assert list(store.dir.iterdir()) == []

    def full(*a):
        raise OSError("no space left on device")
    monkeypatch.setattr(hunt.os, "replace", full)
    monkeypatch.setattr(judge, "keep_read", lambda *a: None)
    out, _, asked = judged('{"verdict": "bug", "rule": "r"}', say=said.append)
    assert asked == out["bugs"] == 6 and out["new"] == [] == list(store.dir.iterdir()) and sum("no space left" in s for s in said) == 6


def test_what_was_too_long_to_be_read_is_said(home, model):
    """A rule the model never saw is a rule nobody checked."""
    ai.set_enabled(home, True)
    (home / "docs").mkdir()
    (home / "docs/a_story.md").write_text("s" * 60_000, encoding="utf-8")
    (home / "docs/rules.md").write_text("RULE-X", encoding="utf-8")
    said = []
    r = hunt.hunt("tilerun", home, episodes=2, ticks=60, workers=1, say=said.append)
    left = "specification: a_story.md (the last 20008 characters)"
    assert r["judged"]["asked"] == 2 and r["judged"]["left_out"] == [left] and any("보여 주지 못하는" in x and left in x for x in said)
    assert all("RULE-X" in q and "Left out here: a_story.md" in q for q in model)
    # a level in JSON is cut too; and nothing is said where nothing was cut
    (home / "docs/a_story.md").unlink()
    song = json.dumps({"notes": list(range(3000))})
    beat = type("Beat", (), {"config": {"level_ext": ".json"}})
    assert judge._left_out(home, beat, {"long": song, "short": "{}"}) == [f"level long: the last {len(song) - 6000} characters"]
    beat.config["level_ext"] = ".beat"      # (whatever its files are called)
    assert judge._left_out(home, beat, {"long": song, "short": "{}"}) == [f"level long: the last {len(song) - 6000} characters"]
    (home / "hunt_read.json").unlink()
    said.clear()
    r = hunt.hunt("tilerun", home, episodes=2, ticks=60, workers=1, say=said.append)
    assert r["judged"]["asked"] == 1 and r["judged"]["left_out"] == [] and not any("보여 주지 못하는" in x for x in said)


def test_a_play_that_is_read_replays_as_it_was_played(home, monkeypatch):
    """Asked for in parts, like the hunt that played it: rules that take their time are waited for only so
    long at once. And with what the making of the level emitted."""
    g, text, asked = load_game("tilerun"), (home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), []
    played = hunt.episode(g, "tilerun_1", text, 3, hunt.script_for(hunt.player_commands(g)[0], 5, 900), 900)
    run, new_world, dealt = remote.RemoteWorld.run, remote.new_world, [{"type": "dealt", "tick": 0, "cards": [3, 1]}]

    def spy(self, ticks, *a, **k):
        asked.append(ticks)
        return run(self, ticks, *a, **k)

    def deals(*a):
        w = new_world(*a)
        w.events = dealt
        return w
    monkeypatch.setattr(remote.RemoteWorld, "run", spy)
    monkeypatch.setattr(remote, "new_world", deals)
    rep = judge.as_report(g, "tilerun_1", text, {**played, "seed": 3})
    assert sum(asked) == 900 and max(asked) <= hunt.PART and rep["setup_events"] == dealt
    assert rep["state_hashes"][-1] == [900, played["hash"]] and [[i["tick"], i["cmd"]] for i in rep["input_history"]] == played["played"]
    assert R.replay(rep, game=g).divergence_tick is None


def test_the_window_is_told_what_the_judge_read(home, model, monkeypatch):
    g = load_game("tilerun")
    ai.set_enabled(home, True)
    (home / "docs").mkdir()
    (home / "docs/spec.md").write_text("# Rules\nA jump lasts at most 40 ticks.", encoding="utf-8")
    ai.set_limit(home, "hunt_judge_per_ref", 3)
    run, sent = ai.RUN, []
    monkeypatch.setattr(ai, "RUN", lambda *a: run(*a) if len(model) < 2 else {"text": "no idea", "usage": {}})
    h = play.Hunts(g, home, sent.append)
    play.Hunts.EPISODES, keep = 6, play.Hunts.EPISODES
    try:
        h.do("start")
        h.thread.join(120)
    finally:
        play.Hunts.EPISODES = keep
    done = next(m for m in sent if m.get("state") == "done")
    assert "AI가 2판 읽음" in done["text"] and "새 후보 1개" in done["text"] and "AI의 답을 알아볼 수 없던 판 1개" in done["text"]
    assert sent[-1] == {"t": "reports"} and any(m["t"] == "ai" and m["calls"] == 3 for m in sent)
