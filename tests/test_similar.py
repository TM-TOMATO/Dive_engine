"""Look-alike reports (M6-2, dive/similar.py): a hint beside a report, made without AI."""

import json
import shutil
from pathlib import Path

import pytest

from dive import hunt, load_game, play, remote, similar
from dive import recorder as R

ROOT = Path(__file__).resolve().parents[1]
UP = {"kind": "never", "pred": {"cmp": [{"path": "player.vy"}, "<", 0]}}      # broken by any jump


def _clue(level="a", text="", broken=(), events=None):
    return {"level": level, "text": text, "broken": list(broken), "events": events or {}, "replayed": True}


def test_what_makes_two_reports_look_alike():
    c = {
        "r001": _clue("lv1", "동전 하나 먹었는데 점수가 2 올랐어요", ["no_duplicate_coin_pickup"], {"coin_collected": 1.7}),
        "r002": _clue("lv2", "코인을 한 번 먹으면 두 번 세어짐", ["no_duplicate_coin_pickup"], {"coin_collected": 1.0}),
        "r003": _clue("lv1", "벽 옆에서 점프하면 벽에 낌", [], {"jumped": 1.0}),
        "r004": _clue("lv3", "벽 옆에서 점프하면 벽에 끼임", [], {"jumped": 1.0, "landed": 1.0}),
        "r006": _clue("lv1", "벽 근처에서 뛰었더니 캐릭터가 벽 속으로 들어감", [], {"jumped": 1.0}),
        "r005": _clue("lv9", "소리가 너무 큼", [], {}),
    }
    out = similar.rank(c)
    assert out["r001"][0]["id"] == "r002" and out["r002"][0]["id"] == "r001", "the same broken invariant, another level"
    assert any("no_duplicate_coin_pickup" in w for w in out["r001"][0]["why"])
    assert "r003" not in [x["id"] for x in out["r002"]] and "r003" not in [x["id"] for x in out["r001"]], \
        "the same level alone is no look-alike"
    assert "r005" not in out and all(x["id"] != "r005" for row in out.values() for x in row), "nothing in common: no hint"
    # no invariants to go by: only reports worded nearly the same (other people's words for the
    # same thing share too little to tell them from unrelated reports)
    assert [x["id"] for x in out["r004"]] == ["r003"] and "신고문이 거의 같음" in out["r004"][0]["why"]
    assert "r006" not in out
    assert all(len(row) <= similar.TOP and row == sorted(row, key=lambda x: -x["score"]) for row in out.values())
    # a game's first two reports, before there is anything to compare the words with
    two = {"r001": _clue("lv1", "점프가 안 돼요"), "r002": _clue("lv2", "점프가 안 돼요!")}
    assert similar.rank(two)["r002"][0]["id"] == "r001"
    two["r002"]["text"] = "소리가 너무 큼"
    assert similar.rank(two) == {}
    # a hunt candidate has no reporter's words: it is matched by what it breaks
    c["h001"] = _clue("lv7", "", ["no_duplicate_coin_pickup"], {"coin_collected": 1.0})
    assert {x["id"] for x in similar.rank(c)["h001"]} == {"r001", "r002"}
    # and never by level and events alone
    c["h002"] = _clue("lv1", "", [], {"coin_collected": 1.7})
    assert "h002" not in similar.rank(c)


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    (tmp_path / "levels").mkdir()
    shutil.copy(ROOT / "levels/tilerun_1.txt", tmp_path / "levels/tilerun_1.txt")
    # a rule of this home's own: a regression test over the whole play
    (tmp_path / "regression").mkdir()
    (tmp_path / "regression/up.json").write_text(json.dumps({"name": "up", "assertion": UP}), encoding="utf-8")
    return tmp_path


def _file(home: Path, rid: str, comment: str, script: list, ticks: int = 120) -> None:
    g = load_game("tilerun")
    text = (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    scene = g.parse_scene(text, "tilerun_1")
    w = remote.new_world(g, scene, 0)
    snap0 = w.snapshot()
    by: dict = {}
    for t, c in script:
        by.setdefault(t, []).append(c)
    r = w.run(ticks, by, hash_every=R.HASH_INTERVAL)
    rep = dict(hunt._report(g, scene, 0, snap0, script, r["hashes"], ticks), id=rid, status="open", user_comment=comment, notes=[])
    (home / "bug_reports").mkdir(exist_ok=True)
    (home / "bug_reports" / f"{rid}.json").write_text(json.dumps(rep), encoding="utf-8")


JUMP = [[5, {"type": "jump", "pressed": True}], [20, {"type": "jump", "pressed": False}]]


def test_a_homes_reports_and_candidates_are_compared_on_the_rules_as_they_are(home, monkeypatch):
    g = load_game("tilerun")
    _file(home, "r001", "점프하면 위로 올라감", JUMP)
    assert similar.for_home(home, g) == {}, "one report has nothing to look like"
    _file(home, "r002", "가만히 있어도 아무 일도 없음", [])
    _file(home, "r003", "뛰면 위로 올라가요", [[30, {"type": "jump", "pressed": True}], [50, {"type": "jump", "pressed": False}]], 200)
    out = similar.for_home(home, g)
    assert out["r001"][0]["id"] == "r003" and out["r003"][0]["id"] == "r001"
    assert out["r001"][0]["why"][0] == "같은 판정식 위반: regression:up" and "같은 레벨" in out["r001"][0]["why"]
    assert "r002" not in [x["id"] for x in out["r001"]], "the same level alone is no look-alike"
    # the hunt finds the same rule broken: its candidate points at the reports
    r = hunt.hunt(g, home, episodes=6, ticks=300, workers=2, say=lambda s: None)
    assert [c["rule"] for c in r["new"]] == ["regression:up"]
    out = similar.for_home(home, g)
    assert {x["id"] for x in out["h001"]} == {"r001", "r003"} and "h001" in [x["id"] for x in out["r001"]]
    # only new reports are replayed
    monkeypatch.setattr(similar, "clues", lambda *a, **k: pytest.fail("replayed again"))
    assert similar.for_home(home, g) == out
    # a decided candidate no longer stands beside the reports
    hunt.Candidates(home).dismiss("h001")
    assert "h001" not in json.dumps(similar.for_home(home, g))


def test_what_the_maker_did_by_hand_is_no_broken_rule(home):
    """The maker's own commands (the buttons of the "지도" tab) are not the rules' doing: two unrelated
    reports are not alike by what such a button broke, for a moment or for good. What the rules broke
    before it was pressed, or once all was well again, counts."""
    game = load_game("tilerun")
    far, stands = {"cmp": [{"path": "player.x"}, ">", 100000]}, {"cmp": [{"path": "player.grounded"}, "==", True]}
    rules = {"far": {"kind": "never", "pred": far}, "leaps": {"kind": "never", "pred": {"cmp": [{"delta": "player.x"}, ">", 2000]}}, "up": UP,
             "stands": {"kind": "always", "pred": stands}, "returns": {"kind": "after", "when": far, "within": 5, "pred": {"not": far}},
             "lands": {"kind": "after", "when": {"not": stands}, "within": 5, "pred": stands}}
    invariants = [{"name": k, "assertion": a} for k, a in rules.items()]
    text = (home / "levels/tilerun_1.txt").read_text(encoding="utf-8")
    scene = game.parse_scene(text, "tilerun_1")
    pid = remote.new_world(game, scene, 0).snapshot()["entities"][0]["id"]
    put = lambda t, tx: [t, {"type": "dev_move", "id": pid, "tx": tx, "ty": 1}]
    _file(home, "r001", "a", [put(40, 40)])
    _file(home, "r002", "b", [*JUMP, put(40, 40), put(50, 45)])
    _file(home, "r003", "c", [put(0, 10), [100, JUMP[0][1]]])
    _file(home, "r004", "d", [put(119, 40)])     # (in the last tick before the report)
    reports = [json.loads((home / "bug_reports" / f"r00{n}.json").read_text(encoding="utf-8")) for n in (1, 2, 3, 4)]
    seen = R.replay(reports[0], game=game)
    assert [similar.A.evaluate(a["assertion"], seen.frames, seen.world.scene, 120, game)["pass"] for a in invariants] == [False, False, True, False, False, False], "judged like a play five would be broken"
    got = [similar.clues(game, r, invariants) for r in reports]
    # (put into the air it comes down by itself, which is the button's doing; in r003 it stands again before it jumps)
    assert [c["broken"] for c in got] == [[], ["lands", "stands", "up"], ["lands", "stands", "up"], []] and all(c["replayed"] for c in got)

    # pressed so long ago that the recording does not hold it any more: it says so
    def play(*script, ticks: int = 700) -> dict:
        s = R.Session(game, scene, 0, keyframes_kept=1)
        for t, c in script:
            s.step(t - s.tick)
            s.dispatch(c)
        s.step(ticks - s.tick)
        return dict(s.make_report("e", "r005"))
    r = play(put(40, 40), [620, JUMP[0][1]])
    assert r["keyframe_tick"] > 40 and [i["cmd"]["type"] for i in r["input_history"]] == ["jump"] and r["maker_before"] is True
    assert similar.clues(game, r, invariants)["broken"] == ["lands", "stands", "up"]
    del r["maker_before"]
    assert similar.clues(game, r, invariants)["broken"] == ["far", "lands", "returns", "stands", "up"], "what it would be taken for"
    assert "maker_before" not in play([40, JUMP[0][1]]), "a player's command"
    assert all("maker_before" not in play(put(t, 40)) for t in (600, 650)), "one that is there, be it in the very first tick of the recording"
    assert play(put(40, 40), put(650, 45))["maker_before"] is True, "of several the first one counts"
    s = R.Session(game, scene, 0)
    s._log(0, [("player", put(0, 40)[1])], [(0, "no")])
    assert s.maker_from is None and len(s.left_out) == 1, "one that was refused did nothing"


def test_clues_that_older_code_kept_are_not_used(home, monkeypatch):
    g, made, clues = load_game("tilerun"), [], similar.clues
    _file(home, "r001", "a", JUMP)
    _file(home, "r002", "b", JUMP)
    monkeypatch.setattr(similar, "clues", lambda *a, **k: made.append(1) or clues(*a, **k))
    with monkeypatch.context() as m:
        m.setattr(similar, "CLUES", similar.CLUES - 1)
        similar.for_home(home, g)
    for _ in range(2):
        similar.for_home(home, g)
    assert len(made) == 4, "each once by the old code, and once by this"


def test_the_window_and_the_gateway_are_told(home, monkeypatch):
    g = load_game("tilerun")
    _file(home, "r001", "점프하면 위로 올라감", JUMP)
    _file(home, "r002", "뛰면 위로 올라가요", JUMP, 90)
    sent, turns = [], iter([True, True, False])
    monkeypatch.setattr(play.time, "sleep", lambda s: None)
    play.similar_loop(g, home, sent.append, lambda: next(turns))
    assert len(sent) == 1, "told once: nothing changed between the two looks"
    assert sent[0]["t"] == "similar" and sent[0]["of"]["r001"][0]["id"] == "r002" and "score" not in sent[0]["of"]["r001"][0]

    import dive.gateway.server as D
    monkeypatch.setattr(D, "HOME", home)
    monkeypatch.setattr(D, "REPORTS", home / "bug_reports")
    monkeypatch.setattr(D, "GAME", "tilerun")
    monkeypatch.setitem(D._state, "game", g)
    monkeypatch.setitem(D._state, "build", R.build_id(g))     # (else it loads the engine anew under the tests after this one)
    got = D.get_bug_report("r001")
    assert got["similar"][0]["id"] == "r002" and "hint" in got["similar_note"]
    monkeypatch.setattr(D, "FEEDBACK", False)      # evaluation runs: the answer they always had
    assert "similar" not in D.get_bug_report("r001")


def test_reports_that_mean_the_same_are_read_by_the_connected_chat(home, monkeypatch):
    """Two complaints in different words share few letters and break no rule: whether they mean
    the same is read by the agent of the user's chat, through the gateway, and kept."""
    from dive import feedback
    import dive.gateway.server as D
    g = load_game("tilerun")
    for rid, text in (("r001", "코인이 할수 있는게 없음"), ("r002", "가만히 있어도 아무 일도 없음"), ("r003", "코인이 쓸곳이 부족함")):
        _file(home, rid, text, [])
        p = home / "bug_reports" / f"{rid}.json"
        p.write_text(json.dumps(dict(json.loads(p.read_text(encoding="utf-8")), source="human")), encoding="utf-8")
    assert "r003" not in [x["id"] for x in similar.for_home(home, g).get("r001", [])], "the words alone do not say it"

    monkeypatch.setattr(D, "HOME", home)
    monkeypatch.setattr(D, "GAME", "tilerun")
    monkeypatch.setitem(D._state, "game", g)
    monkeypatch.setitem(D._state, "build", R.build_id(g))
    monkeypatch.setattr(D, "FEEDBACK", True)
    feedback.Inbox(home, "tilerun").open_window("tilerun_1")
    got = D.wait_for_player_request(5)      # nothing typed: it comes back at once with the reports to read
    assert got["request"] is None and got["compare"]["judge"] == ["r001", "r002", "r003"]
    assert {"id": "r003", "text": "코인이 쓸곳이 부족함"} in got["compare"]["reports"]
    assert similar.to_compare(home, "tilerun") is None, "handed out: not again right away"
    bad = D.link_similar_reports([{"report_id": "r999", "same_as": []}])
    assert bad["ok"] is False and bad["error"] == "NO_SUCH_REPORT"
    bad = D.link_similar_reports([{"report_id": "r002", "same_as": ["r999", "r003"]}, {"report_id": "r001", "same_as": 5}])
    assert "['r999', '5']" in bad["hint"], "the ones that are not there are named"
    ok = D.link_similar_reports([{"report_id": "r001", "same_as": ["r003"], "why": "코인을 쓸 데가 없다는 말"},
                                 {"report_id": "r002", "same_as": []}, {"report_id": "r003", "same_as": "r001", "why": "코인을 쓸 데가 없다는 말"}])   # (one id is a list of one)
    assert ok["kept"] == ["r001", "r002", "r003"]
    out = similar.for_home(home, g)
    assert out["r001"][0]["id"] == "r003" and out["r003"][0]["id"] == "r001" and out["r001"][0]["why"][0].startswith("같은 뜻의 신고: 코인을 쓸 데가 없다는 말")
    assert "r002" not in out or all(x["id"] not in ("r001", "r003") for x in out["r002"])
    monkeypatch.setattr(similar, "ASK_AGAIN", 0.0)
    assert similar.to_compare(home, "tilerun") is None, "all read"
    # a new report: only it is to be read, beside the words of the others
    _file(home, "r004", "코인으로 살 수 있는 게 없어요", [])
    p = home / "bug_reports" / "r004.json"
    p.write_text(json.dumps(dict(json.loads(p.read_text(encoding="utf-8")), source="human")), encoding="utf-8")
    more = similar.to_compare(home, "tilerun")
    assert more["judge"] == ["r004"] and len(more["reports"]) == 4
    # a chat that does not answer is asked once more, then left alone
    assert similar.to_compare(home, "tilerun")["judge"] == ["r004"] and similar.to_compare(home, "tilerun") is None
