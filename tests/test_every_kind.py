"""What a platformer never shows: a game of few moves, lists in the state, two players, a crowd, bodies
that are round and stand at 3.7, a recording of one moment. The recorder, the assertions, the tile
module and the gateway's tools, on small games made here."""

import asyncio
import json
import random
import re
import time
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace

import pytest

from dive import Game, assertion_lint as AL, assertions as A, recorder as R, remote as RM
from dive.modules import physics_tile2d, tilemap2d
from dive.rng import Pcg32

FEW = {"from": "keyframe", "to": "end"}


def table(tmp_path) -> Game:
    """Two seats, a hand of cards, a crowd of chips that is there only when somebody asks for it."""
    g = Game("table")
    g.source_dir = tmp_path         # (its sources, for the build id: none)
    g.component("seat", score=0, x=0)
    g.prefab("seat", components={"seat": {}}, tags=["controllable"])
    g.prefab("chip", components={"seat": {}})
    g.global_state(hand=[3, 5, 5, 8], purse={"gold": 4, "gems": 1}, noise=0, restless=False)
    g.scene_parser = lambda game, text, name: SimpleNamespace(name=name, text=text)
    g.many = ("chip",)

    @g.command("play", card=int)
    def play(w, c):
        if c["card"] in w.g["hand"]:
            w.g["hand"].remove(c["card"])
            w.emit("played", c["entity"], card=c["card"])

    @g.command("leave")
    def leave(w, c):
        w.despawn(c["entity"])

    @g.command("die")
    def die(w, c):
        w.entities[c["entity"]]["alive"] = False

    @g.command("chips", n=int)
    def chips(w, c):
        for _ in range(c["n"]):
            w.spawn("chip")

    @g.command("shake", on=bool)
    def shake(w, c):
        w.g["restless"] = c["on"]

    @g.command("noise", n=int)
    def noise(w, c):
        w.g["noise"] = c["n"]

    @g.system("timers")
    def every_tick(w):
        for n in range(w.g["noise"]):
            w.emit("click", 0, n=n)
        if w.g["restless"]:
            for e in w.query("chip"):
                e["x"] += 1

    @g.on_setup
    def setup(w):
        w.spawn("seat")
        w.spawn("seat")
        w.emit("dealt", 0)
    return g


def sit(g: Game, **kw) -> R.Session:
    return R.Session(g, g.parse_scene("a table", "table"), 1, **kw)


def judge(g, frames, kind, pred, **more):
    return A.evaluate({"kind": kind, "range": FEW, "pred": pred, **more}, frames, None, frames[-1]["tick"] + 1, g)


# -------------------------------------------------------------------- recorder
def test_a_report_of_a_slow_game_holds_its_last_moves(tmp_path):
    """Thirty commands or ten minutes, whichever is less; in a game of many commands half a minute as before."""
    g = table(tmp_path)
    slow, seven = sit(g), sit(g, keyframes_kept=7)
    for n in range(45):         # a move every ten seconds
        for s in (slow, seven):
            s.dispatch({"type": "play", "card": 100 + n, "entity": 1})
            s.step(600)
    rep = slow.make_report("the move before last", "r1")
    cards = [i["cmd"]["card"] for i in rep["input_history"]]
    assert cards[-1] == 144 and 30 <= len(cards) <= 32, "the last thirty moves, and not all of them"
    few = seven.make_report("as measured so far", "r2")
    assert few["trigger_tick"] - few["keyframe_tick"] == 7 * 300, "a number of keyframes that is asked for is kept to"
    res = R.replay(rep, game=g)
    assert res.divergence_tick is None and res.hashes_checked > 100 and len(res.frames) == rep["trigger_tick"] - rep["keyframe_tick"]

    busy = sit(g)
    for n in range(3000):
        busy.dispatch({"type": "play", "card": n + 100, "entity": 1})
        busy.step(1)
    assert busy.tick - busy.make_report("", "r3")["keyframe_tick"] <= 7 * 300
    still = sit(g)
    still.step(40_000)
    assert R.TICKS_KEPT - 300 <= still.tick - still.make_report("", "r4")["keyframe_tick"] <= R.TICKS_KEPT + 300
    paused = sit(g)
    g.outside = ("noise",)
    for n in range(20):         # what the window sends by itself does not push the player's moves out
        paused.dispatch({"type": "play", "card": 100 + n, "entity": 1})
        for _ in range(10):
            paused.dispatch({"type": "noise", "n": 0, "entity": 1})
            paused.step(60)
    assert sum(R.by_player(g, i["cmd"]) for i in paused.make_report("", "r5")["input_history"]) == 20


def test_a_heavy_state_keeps_the_recording_short(tmp_path, monkeypatch):
    """Past a size it holds the last five moves and no more, and past another only the usual keyframes."""
    g = table(tmp_path)
    monkeypatch.setattr(R, "REPLAY_SIZE", 2_000_000)
    s = sit(g)
    s.dispatch({"type": "chips", "n": 60, "entity": 1})
    for n in range(12):         # a move every fifteen seconds
        s.dispatch({"type": "play", "card": 100 + n, "entity": 1})
        s.step(900)
    size = len(json.dumps(s.world.snapshot(), separators=(",", ":")))
    assert 7 * 300 * size > R.REPLAY_SIZE
    assert [i["cmd"]["card"] for i in s.make_report("", "r1")["input_history"]] == [107, 108, 109, 110, 111]
    s.step(9000)
    assert s.make_report("", "r2")["input_history"][-1]["cmd"]["card"] == 111, "however long ago"
    monkeypatch.setattr(R, "REPLAY_MOST", 4_000_000)
    s.step(300)
    assert len(s.keyframes) == 7


def test_a_command_the_one_before_it_made_impossible_is_not_recorded(tmp_path):
    g = table(tmp_path)
    s = sit(g)
    s.step(3)
    for c in ({"type": "leave", "entity": 2}, {"type": "play", "card": 5, "entity": 2}, {"type": "play", "card": 5, "entity": 1},
              {"type": "play", "card": 5, "entity": 1}):
        s.dispatch(c)
    s.step(2)
    assert [(x["tick"], x["cmd"]["type"], x["cmd"]["entity"]) for x in s.left_out] == [(3, "play", 2)]
    assert "not controllable" in s.left_out[0]["why"]
    assert [i["cmd"] for i in s.input_log] == [{"type": "leave", "entity": 2}] + [{"type": "play", "card": 5, "entity": 1}] * 2
    assert s.world.g["hand"] == [3, 8]
    s.step(1)
    assert s.left_out == []
    rep = s.make_report("", "r1")
    assert R.replay(rep, game=g).divergence_tick is None and not R.replay(rep, game=g).refused


def test_a_report_of_the_first_moment(tmp_path):
    """Filed on a title screen, before the first tick: one frame, one state to compare."""
    g = table(tmp_path)
    rep = json.loads(json.dumps(sit(g).make_report("the title is cut off", "r1")))
    assert rep["trigger_tick"] == rep["keyframe_tick"] == 0 and rep["focus_entities"] == [1, 2]
    res = R.replay(rep, game=g)
    assert len(res.frames) == 1 and res.hashes_checked == 1 and res.divergence_tick is None
    four = {"cmp": [{"fn": "len", "arg": {"path": "world.hand"}}, "==", 4]}
    for rng in (FEW, {"from": "trigger-30", "to": "trigger"}, {"from": "start", "to": "trigger"}):
        assert A.evaluate({"kind": "always", "range": rng, "pred": four}, res.frames, None, 0, g)["pass"]
        assert not A.evaluate({"kind": "never", "range": rng, "pred": four}, res.frames, None, 0, g)["pass"]
    assert len(R.replay(rep, game=g, extra_ticks=5).frames) == 5
    rep["state_hashes"] = [[0, "another"]]
    assert R.replay(rep, game=g).divergence_tick == 0


def test_the_last_moment_is_compared_too(tmp_path):
    g = table(tmp_path)
    s = sit(g)
    s.step(20)
    rep = s.make_report("", "r1")
    assert [t for t, _ in rep["state_hashes"]] == [20] and R.replay(rep, game=g).hashes_checked == 1
    rep["input_history"] = [{"tick": 10, "src": "ai", "cmd": {"type": "play", "card": 5, "entity": 1}}]
    assert R.replay(rep, game=g).divergence_tick == 20


def test_a_command_the_rules_died_on_at_the_end_is_no_other_course(tmp_path):
    """A candidate of a crash ends with the command that the rules die on while they check it. It is refused
    again when the play is made again, and that was "reproduced": false on the very build that has the crash."""
    g = table(tmp_path)
    s = sit(g)
    s.step(20)
    rep = s.make_report("", "r1")

    def again(*ticks):
        given = [{"tick": t, "src": "hunt", "cmd": {"type": "play", "card": 5, "entity": 9}} for t in ticks]
        return R.replay({**rep, "input_history": given}, game=g, extra_ticks=1)
    res = again(20)
    assert [r["tick"] for r in res.refused] == [20] and res.divergence_tick is None and res.hashes_checked == 1
    assert again(19).divergence_tick == again(19, 20).divergence_tick == 19, "one on the way there is"


def test_only_the_asked_part_of_a_replay_is_kept(tmp_path):
    g = table(tmp_path)
    s = sit(g)
    s.dispatch({"type": "chips", "n": 5, "entity": 1})
    s.dispatch({"type": "shake", "on": True, "entity": 1})
    s.step(200)
    rep = s.make_report("", "r1")
    whole = R.replay(rep, game=g)
    assert R.replay(rep, game=g, window=(50, 60)).frames == whole.frames[50:61]
    assert R.replay(rep, game=g, window=(50, 60)).hashes_checked == whole.hashes_checked
    assert R.crowd(g) == ("chip",) and R.crowd(g, {"chip"}) == ()
    thin = R.replay(rep, game=g, without=R.crowd(g)).frames
    assert [{e["kind"] for e in f["ents"].values()} for f in (thin[0], whole.frames[0])] == [{"seat"}, {"seat", "chip"}]
    # what does not change is one object, whatever the length of the recording
    assert whole.frames[8]["ents"][1] is whole.frames[150]["ents"][1] and whole.frames[8]["ents"][3] is not whole.frames[9]["ents"][3]
    assert [f["ents"][3]["x"] for f in whole.frames[:5]] == [1, 2, 3, 4, 5]


def test_a_replay_that_does_not_fit_says_what_to_do(tmp_path, monkeypatch):
    g = table(tmp_path)
    s = sit(g)
    s.dispatch({"type": "chips", "n": 50, "entity": 1})
    s.dispatch({"type": "shake", "on": True, "entity": 1})
    s.step(200)
    rep = s.make_report("", "r1")
    monkeypatch.setattr(R, "MOST_ENTITIES", 1000)
    with pytest.raises(R.TooLarge, match="MANY"):
        R.replay(rep, game=g)
    assert len(R.replay(rep, game=g, without=("chip",)).frames) == 200
    assert len(R.replay(rep, game=g, window=(190, 199)).frames) == 10


def test_the_event_log_says_from_where_it_is_whole(tmp_path):
    g = table(tmp_path)
    s = sit(g)
    s.step(1)
    assert s.events_from == 0 and [e["type"] for e in s.event_log] == ["dealt"], "what the setup told is not lost"
    s.dispatch({"type": "noise", "n": 70, "entity": 1})
    s.step(400)
    per_tick = {t: sum(e["tick"] == t for e in s.event_log) for t in range(s.tick)}
    assert s.events_from > 0 and all(per_tick[t] == 70 for t in range(s.events_from, s.tick))
    assert per_tick[s.events_from - 1] < 70


def test_the_player_is_who_still_lives(tmp_path):
    g = table(tmp_path)
    s = sit(g)
    assert R.players(s.world) == [1, 2] and R.players(s.world, 1) == [1]
    s.dispatch({"type": "die", "entity": 1})
    s.step(1)
    assert R.players(s.world) == [2] and s.make_report("", "r1")["focus_entities"] == [2]
    s.dispatch({"type": "die", "entity": 2})
    s.step(1)
    assert R.players(s.world) == [1, 2], "nobody lives: whoever is there"


# ------------------------------------------------------------------ assertions
def test_a_judgement_counts_and_looks_into_lists(tmp_path):
    g = table(tmp_path)
    s = sit(g)
    s.step(1)
    s.dispatch({"type": "play", "card": 5, "entity": 1})
    s.step(3)
    f = R.replay(s.make_report("", "r1"), game=g).frames

    def of(fn, path):
        return {"fn": fn, "arg": {"path": path}}

    def is_(a, b):
        return {"cmp": [a, "==", b]}
    assert judge(g, f, "count", is_(of("len", "world.hand"), 4), op="==", value=1)["pass"]
    assert judge(g, f, "never", is_(of("len", "world.hand"), 3))["first_fail_tick"] == 1
    assert judge(g, f, "count", is_(of("distinct", "world.hand"), 3), op="==", value=4)["pass"]
    assert judge(g, f, "never", {"cmp": [of("sum", "world.hand"), "<", 21]})["first_fail_tick"] == 1
    assert judge(g, f, "always", is_(of("max", "world.hand"), 8))["pass"] and judge(g, f, "always", is_(of("min", "world.hand"), 3))["pass"]
    assert judge(g, f, "always", is_(of("sum", "world.purse"), 5))["pass"] and judge(g, f, "always", is_(of("len", "world.purse"), 2))["pass"]
    hand, purse = {"path": "world.hand"}, {"path": "world.purse"}
    assert judge(g, f, "always", {"contains": [hand, 8]})["pass"] and judge(g, f, "never", {"contains": [hand, 7]})["pass"]
    assert judge(g, f, "always", {"contains": [purse, "gems"]})["pass"] and judge(g, f, "never", {"contains": [purse, "wood"]})["pass"]
    assert judge(g, f, "never", {"and": [{"contains": [hand, 5]}, is_({"path": "world.hand.1"}, 8)]})["pass"]
    # the old forms of min and max are untouched, and what is no list says so
    assert judge(g, f, "always", is_({"fn": "min", "args": [4, {"path": "world.hand.0"}]}, 3))["pass"]
    for bad in (of("len", "world.tick"), {"fn": "len", "args": [1, 2]}, {"fn": "size", "arg": hand}):
        with pytest.raises(A.AssertionError_):
            judge(g, f, "always", is_(bad, 1))
    empty = [{**f[0], "world": {"hand": []}}]
    assert not judge(g, empty, "eventually", is_(of("max", "world.hand"), 0))["pass"], "nothing is the largest of nothing"
    assert judge(g, empty, "always", is_(of("sum", "world.hand"), 0))["pass"]


def test_a_misspelt_name_is_told(tmp_path):
    """A comparison with nothing is false: without a word a `never` would pass for good."""
    g = table(tmp_path)
    s = sit(g)
    s.step(5)
    f = R.replay(s.make_report("", "r1"), game=g).frames
    out = judge(g, f, "never", {"cmp": [{"path": "world.purse.golds"}, "<", 0]})
    assert out["pass"] and out["no_value"] == ["world.purse.golds"] and "misspelt" in out["warning"]
    out = judge(g, f, "never", {"any": "chp", "pred": {"cmp": [{"path": "$e.x"}, "<", 0]}})
    assert out["pass"] and out["no_value"] == ["chp"]
    out = judge(g, f, "never", {"any": "seat", "pred": {"cmp": [{"path": "$e.y"}, "<", 0]}})
    assert out["no_value"] == ["$e.y"]
    for fine in ({"cmp": [{"path": "world.purse.gold"}, "<", 0]}, {"cmp": [{"path": "player.score"}, "<", 0]},
                 {"any": "chip", "pred": {"cmp": [{"path": "$e.x"}, "<", 0]}}, {"cmp": [{"prev": "world.noise"}, "<", 0]}):
        assert "warning" not in judge(g, f, "never", fine), fine
    # a value that is there and says nothing yet is no mistake
    maybe = [{**x, "world": {**x["world"], "winner": None}} for x in f]
    assert "warning" not in judge(g, maybe, "never", {"cmp": [{"path": "world.winner"}, "==", 1]})


def test_a_missing_field_is_named(tmp_path):
    g = Game("g", modules=[tilemap2d, physics_tile2d])
    frames = [{"tick": 0, "ents": {1: {"id": 1, "kind": "dot", "alive": True, "x": 1}}, "input": {}, "events": [], "world": {}}]
    g.component("at", x=0)
    g.prefab("dot", components={"at": {}}, tags=["controllable"])
    with pytest.raises(A.AssertionError_, match="'y'"):
        judge(g, frames, "never", {"overlaps_solid": "player"})
    with pytest.raises(A.AssertionError_, match="bottom"):
        judge(g, frames, "never", {"cmp": [{"path": "player.bottom"}, "<", 0]})


def test_what_is_remembered_between_ticks_changes_no_answer(tmp_path):
    """ticks_since, count_events and streak remember what they found: the same as counted anew each time."""
    g = table(tmp_path)
    rnd = random.Random(4)
    frames, x = [], 0
    for t in range(400):
        x += rnd.random() < 0.2
        events = [{"tick": t, "type": rnd.choice(("beep", "boop")), "who": rnd.randrange(3)} for _ in range(rnd.randrange(3)) if rnd.random() < 0.3]
        frames.append({"tick": t, "ents": {1: {"id": 1, "kind": "seat", "alive": True, "x": x}}, "input": {}, "events": events, "world": {}})
    start = 30
    order = [*range(start, 400), *(rnd.randrange(400) for _ in range(300))]
    ev = A.Evaluator(frames, None, start, 399, g)
    forms = {"since": {"ticks_since": "beep", "where": {"who": 2}}, "before": {"ticks_since": "beep", "exclude_current": True},
             "all": {"count_events": "beep"}, "kinds": {"count_events": "boop", "distinct": "who"}, "same": {"streak": "player.x"}}

    def has(j, type_, **where):
        return [e for e in frames[j]["events"] if e["type"] == type_ and all(e[k] == v for k, v in where.items())]
    for i in order:
        got = {k: ev.value(v, i, {}) for k, v in forms.items()}
        same = 1
        while i - same >= 0 and frames[i - same]["ents"][1]["x"] == frames[i]["ents"][1]["x"]:
            same += 1
        assert got == {
            "since": next((i - j for j in range(i, -1, -1) if has(j, "beep", who=2)), A.NEVER),
            "before": next((i - j for j in range(i - 1, -1, -1) if has(j, "beep")), A.NEVER),
            "all": sum(len(has(j, "beep")) for j in range(start, i + 1)),
            "kinds": len({e["who"] for j in range(start, i + 1) for e in has(j, "boop")}),
            "same": same}, i


def test_the_players_next_life_and_the_other_player(tmp_path):
    g = table(tmp_path)

    def seat(i, alive, score):
        return {i: {"id": i, "kind": "seat", "alive": alive, "score": score}}
    # the body stays where it fell, and another is the player now; then both are dead, and it is still that other
    # one, also when its body is taken away
    ents = [seat(1, True, 1), {**seat(1, False, 1), **seat(4, True, 2)}, {**seat(1, False, 1), **seat(4, False, 2)}, seat(1, False, 1)]
    frames = [{"tick": t, "ents": e, "input": {}, "events": [], "world": {}} for t, e in enumerate(ents)]
    ev = A.Evaluator(frames, None, 0, 3, g)
    assert [ev.value({"path": "player.score"}, i, {}) for i in range(4)] == [1, 2, 2, None]


def test_turns_and_money_are_no_ticks():
    """since_start is how much a value changed: a boundary of ticks only for the tick itself."""
    def a(path):
        return {"kind": "always", "pred": {"cmp": [{"since_start": path}, "<=", 5]}}
    asked = []
    AL.tick_shift_failures(a("world.gold"), lambda x: asked.append(x) or True)
    assert not asked
    AL.tick_shift_failures(a("world.tick"), lambda x: asked.append(x) or True)
    assert asked


# ------------------------------------------------------------------- tile maps
def maze():
    g = Game("maze", modules=[tilemap2d, physics_tile2d], config={"tile": 10})
    g.component("ball", x=0, y=0, r=0)
    g.prefab("ball", components={"ball": {}}, tags=["controllable"], glyph="o", place=lambda w, tx, ty, m: {"x": 10 * tx + 5, "y": 10 * ty + 5})
    g.prefab("dot", components={"ball": {}}, glyph=",")
    return g


def test_real_numbers_and_round_bodies_on_a_tile_map():
    g = maze()
    sc = g.parse_scene("#####\n#...#\n#..##\n#####", "m")

    def at(**ball):
        frames = [{"tick": 0, "ents": {1: {"id": 1, "kind": "ball", "alive": True, **ball}}, "input": {}, "events": [], "world": {}}]
        ev = A.Evaluator(frames, sc, 0, 0, g)
        return ev.pred({"overlaps_solid": "player"}, 0, {}), ev.value({"tile_at": [{"path": "player.x"}, {"path": "player.y"}]}, 0, {})
    assert at(x=15.5, y=15.25, r=4.0) == (False, ".") and at(x=13.9, y=15.0, r=4.0) == (True, ".")
    # a round body near the corner of the block at (30, 20): its square would reach in, the circle does not
    assert at(x=26.0, y=16.0, r=5.0) == (False, ".") and at(x=27.0, y=17.0, r=5.0) == (True, ".")
    assert at(x=9.5, y=15.0) == (True, "#") and at(x=10.0, y=15.0) == (False, "."), "no size: the point itself"
    # a box is as it ever was: touching is not reaching in
    assert at(x=10, y=10, w=20, h=10)[0] is False and at(x=10, y=10, w=20.5, h=10)[0] is False and at(x=10, y=10, w=20, h=20)[0] is False
    assert at(x=10, y=10, w=21, h=11)[0] is True and at(x=9.5, y=10, w=5, h=5)[0] is True
    assert list(physics_tile2d.tile_span(10, 10, 10)) == [1] and list(physics_tile2d.tile_span(9, 12, 10)) == [0, 1, 2]
    assert list(physics_tile2d.tile_span(-1, 1, 10)) == [-1] and list(physics_tile2d.tile_span(10.5, 9.5, 10)) == [1]
    two = {1: {"id": 1, "kind": "ball", "alive": True, "x": 0.0, "y": 0.0, "r": 3.0}, 2: {"id": 2, "kind": "ball", "alive": True, "x": 4.0, "y": 4.0, "r": 3.0}}
    frames = [{"tick": 0, "ents": two, "input": {}, "events": [], "world": {}}]
    both = {"entities_overlap": ["ball", "ball"]}
    assert A.Evaluator(frames, sc, 0, 0, g).pred(both, 0, {})
    two[2]["x"] = two[2]["y"] = 4.3     # (the squares still overlap)
    assert not A.Evaluator(frames, sc, 0, 0, g).pred(both, 0, {}) and not A.Evaluator(frames, sc, 0, 0, g).pred({"overlaps": ["e:1", "e:2"]}, 0, {})


def test_tile_spans_are_what_they_were_for_whole_numbers():
    for lo in range(-25, 26):
        for size in range(1, 30):
            assert physics_tile2d.tile_span(lo, size, 10) == range(lo // 10, (lo + size - 1) // 10 + 1)


def test_a_look_around_in_a_crowd_names_the_nearest():
    g = maze()
    row = "." * 40
    sc = g.parse_scene("\n".join([row] * 20 + [row[:20] + "o" + row[21:]] + [row] * 19), "m")
    from dive import World
    w = World(g, sc, 0)
    for n in range(300):
        w.spawn("dot", x=205 + (n % 60) - 30, y=205 + n // 60)
    seen = tilemap2d.observe(w, 1, 8)
    assert len(seen["nearby"]) == tilemap2d.NEARBY_MOST and seen["more_nearby"] == {"dot": 260}
    far = max(b["dx"] ** 2 + b["dy"] ** 2 for b in seen["nearby"])
    assert far < 1.5 and len(json.dumps(seen)) < 8000
    for n in range(262):
        w.despawn(302 - n - 1)
    assert "more_nearby" not in tilemap2d.observe(w, 1, 8)


@pytest.mark.parametrize("text,rows,seed", [
    ("#.#\n...", ["#.#", "..."], None),
    ('{"seed": 7}\n---\n#.#\n...', ["#.#", "..."], 7),
    ("---\n#.#\n...", ["#.#", "..."], None),
    ('{"seed": 7}\r\n---  \r\n#.#\r\n...\r\n', ["#.#", "..."], 7),
    ("\n\n#.#\n\n...\n\n", ["#.#", "...", "..."], None),
    ("#.#\n---\n...", ["#.#", "---", "..."], None),        # a row of the map that happens to be ---
    ('{"note": "a --- b"}\n---\n---\n#.#', ["---", "#.#"], None)])
def test_the_header_is_what_stands_above_a_line_of_three_dashes(text, rows, seed):
    g = Game("g", modules=[tilemap2d], config={"tiles": {".": "empty", "#": "solid", "-": "oneway"}})
    sc = g.parse_scene(text, "l")
    assert list(sc.rows) == rows
    with pytest.raises(ValueError):
        g.parse_scene("\n  \n", "l")


# --------------------------------------------------------------------- remote
def test_what_the_rules_are_built_from(tmp_path):
    """A story in a text file, a level compiled in, a crate of its own beside: a change to any of them builds anew."""
    crate = tmp_path / "native" / "games" / "tale"
    helper = tmp_path / "native" / "games" / "dice"
    for d in (crate / "src" / "target", crate / "tests", crate / "target", crate / "story" / "examples", crate / ".git", helper / "src",
              tmp_path / "native" / "dive_core" / "src", tmp_path / "games" / "tale" / "levels"):
        d.mkdir(parents=True)
    files = {
        tmp_path / "native" / "Cargo.toml": "[workspace]\n", tmp_path / "native" / "dive_core" / "Cargo.toml": "", tmp_path / "native" / "dive_core" / "src" / "lib.rs": "",
        crate / "Cargo.toml": '[dependencies]\ndice = { path = "../dice" }\ncore = { path = "../../dive_core" }\nelse = { path = "../../../../elsewhere" }\n',
        crate / "src" / "lib.rs": 'const A: &str = include_str!("../story/one.txt");\nconst B: &str = include_str!(\n  "../../../../games/tale/levels/first.txt");\n'
                                  'const C: &str = include_str!("../tests/quiz.txt");\n',
        crate / "story" / "one.txt": "once", crate / "tests" / "t.rs": "", helper / "Cargo.toml": "", helper / "src" / "lib.rs": "",
        # (what cargo and the tests make lies at the crate's root: further in the names are the game's own)
        crate / "tests" / "quiz.txt": "", crate / "src" / "target" / "mod.rs": "", crate / "story" / "examples" / "a.txt": "",
        crate / "target" / "out.rs": "", crate / ".git" / "HEAD": "",
        tmp_path / "games" / "tale" / "levels" / "first.txt": "#", tmp_path / "games" / "tale" / "levels" / "second.txt": "#"}
    for p, text in files.items():
        p.write_text(text, encoding="utf-8")
    game = SimpleNamespace(name="tale", config={"rust": {"dir": "native/games/tale", "package": "tale"}})
    names = [p.relative_to(tmp_path).as_posix() for p in RM.rust_sources(game, tmp_path)]
    assert len(names) == len(set(names))
    assert set(names) == {p.relative_to(tmp_path).as_posix() for p in files} - {
        "native/games/tale/tests/t.rs", "native/games/tale/target/out.rs", "native/games/tale/.git/HEAD", "games/tale/levels/second.txt"}
    before = RM.source_hash(game, tmp_path)
    for p in (crate / "story" / "one.txt", helper / "src" / "lib.rs", tmp_path / "games" / "tale" / "levels" / "first.txt",
              crate / "src" / "target" / "mod.rs", crate / "tests" / "quiz.txt", crate / "story" / "examples" / "a.txt"):
        p.write_text(p.read_text(encoding="utf-8") + "and more", encoding="utf-8")
        now = RM.source_hash(game, tmp_path)
        assert now != before, p
        before = now
    (tmp_path / "games" / "tale" / "levels" / "second.txt").write_text("other", encoding="utf-8")
    assert RM.source_hash(game, tmp_path) == before


def test_draws_below_a_large_number():
    """below(n) reaches past 32 bits, and small n draw what they always drew."""
    assert [Pcg32(3).below(6) for _ in range(3)] == [Pcg32(3).next_u32() % 6] * 3, "one draw, as ever"
    big = [Pcg32(s).below(10**12) for s in range(200)]
    assert max(big) > 2**32 and all(0 <= x < 10**12 for x in big)


# -------------------------------------------------------------------- gateway
@pytest.fixture()
def gate(tmp_path, monkeypatch):
    from dive.gateway import server as D
    g = table(tmp_path)
    (tmp_path / "levels").mkdir()
    for name in ("table", "첫 판", "a+b (2)"):
        (tmp_path / "levels" / f"{name}.txt").write_text("a table", encoding="utf-8-sig")   # (as an editor may save it)
    monkeypatch.setattr(D, "REPORTS", tmp_path / "bug_reports")
    monkeypatch.setattr(D, "REGRESSION", tmp_path / "regression")
    monkeypatch.setattr(D, "_level_dirs", lambda: [tmp_path / "levels"])
    monkeypatch.setattr(D, "GAME", "table")
    monkeypatch.setattr(D, "HUB", False)
    for k, v in {"game": g, "build": R.build_id(g), "worlds": {}, "snapshots": {}}.items():
        monkeypatch.setitem(D._state, k, v)
    monkeypatch.setitem(D._NAMES, "table", {"player", "world", "$e"} | g.field_names())
    monkeypatch.setattr(D, "_pre_change", lambda *a: {"pass": False})
    return D


def test_every_level_the_list_names_opens(gate):
    names = gate.list_levels()["levels"]
    assert sorted(names) == ["a+b (2)", "table", "첫 판"]
    assert all(gate._session(gate.create_world(n)["world_id"]).scene.text == "a table" for n in names)
    for bad in ("../levels/table", "", "levels/table", "none"):
        assert gate.create_world(bad)["error"] == "LEVEL_NOT_FOUND"


def test_two_players_are_both_named(gate):
    w = gate.create_world("table")["world_id"]
    out = gate.dispatch_action(w, "play", {"card": 5})
    assert out["entity"] == 1 and out["other_players"] == [2]
    assert "entity" not in gate.dispatch_action(w, "play", {"card": 3}, entity_id=2)
    out = gate.step_simulation(w, 1)
    assert out["player"]["id"] == 1 and [p["id"] for p in out["other_players"]] == [2]
    gate.dispatch_action(w, "die", entity_id=1)
    out = gate.step_simulation(w, 1)
    assert out["player"]["id"] == 2 and "other_players" not in out
    assert "entity" not in gate.dispatch_action(w, "play", {"card": 8})


def test_the_second_player_is_the_second_and_the_state_is_what_it_is(gate):
    """(A command that went to the first, a look that gave the first, a list shown as nothing, the seed
    forgotten: no test saw any of it.)"""
    w = gate.create_world("table", seed=7)["world_id"]
    gate.dispatch_action(w, "die", entity_id=2)
    gate.step_simulation(w, 1)
    snap = gate._session(w).world.snapshot()
    assert [(e["id"], e["alive"]) for e in snap["entities"]] == [(1, True), (2, False)]
    for e in snap["entities"]:
        out = gate.inspect_entity(w, e["id"])
        assert out["ok"] and {k: out.get(k) for k in e} == e
    state = {k: v for k, v in snap.items() if k not in ("entities", "rng")}
    assert gate.inspect_world(w)["state"] == state and state["hand"] == [3, 5, 5, 8] and state["purse"] == {"gold": 4, "gems": 1}
    assert gate.inspect_world(w, ["hand"])["state"] == {"hand": [3, 5, 5, 8]}
    assert gate._load_report(gate.dump_bug_report(w, "x")["report_id"])["seed"] == 7


def test_where_things_are_in_a_game_without_a_map(gate, monkeypatch):
    """The overview gives the places, up in the air too, and it is what a look around points to."""
    g = gate.G()
    g.component("at", x=0, y=0)
    g.component("high", z=0.0)
    g.prefab("ship", components={"at": {}})
    g.prefab("bird", components={"at": {}, "high": {}})
    g.prefab("ball", components={"at": {}}, brief={"x": "x", "y": "y"})
    g.prefab("ring", components={"at": {}}, brief={"pos": "x"})
    w = gate.create_world("table")["world_id"]
    world = gate._session(w).world
    world.spawn("ship", x=3, y=4)
    world.spawn("bird", x=1.25, y=2, z=3.14159)
    world.spawn("ball", x=7, y=8)
    world.spawn("ring", x=9, y=1)
    seat, _, ship, bird, ball, ring = gate.query_entities(w)["entities"]
    assert ship["pos"] == [3, 4] and bird["pos"] == [1.25, 2, 3.142]
    assert "pos" not in seat and ball == {"id": 5, "kind": "ball", "x": 7, "y": 8} and ring["pos"] == 9, "a line of seats, and two that say it themselves"
    out = gate.observe_surroundings(w)
    assert out["error"] == "NO_OBSERVER" and all(t in out["hint"] for t in ("query_entities gives the places", "inspect_entity", "inspect_world"))
    monkeypatch.setattr(gate, "FEEDBACK", False)
    assert "inspect_world" not in gate.observe_surroundings(w)["hint"], "the launcher's agent has no such tool"
    monkeypatch.setattr(gate, "EVALUATION", True)
    assert gate.query_entities(w, kind="ship")["entities"] == [{"id": 3, "kind": "ship"}]


def test_a_misspelt_question_is_refused(gate):
    """The answers read as if nothing had happened and nobody were there."""
    w = gate.create_world("table")["world_id"]
    for until in ({"type": "played"}, {"events": "played"}, {"event": 5}, {"event": "played", "where": [5]}, {"event": "played", "by": 2}):
        assert gate.step_simulation(w, 10, until=until)["error"] == "BAD_UNTIL"
    assert gate.step_simulation(w, 1)["tick"] == 1, "and nothing was played"
    out = gate.query_entities(w, kind="seet")
    assert out["error"] == "NO_SUCH_KIND" and "seat, chip" in out["hint"]
    assert gate.query_entities(w, kind="chip")["total"] == 0 and gate.query_entities(w, limit=0)["error"] == "BAD_LIMIT"
    assert gate.get_event_log(w, type="delt")["types_in_the_log"] == ["dealt"]
    assert "types_in_the_log" not in gate.get_event_log(w, type="dealt")


def test_what_nobody_foresaw_is_told_with_its_cause(gate, monkeypatch):
    """The SDK said that the tool failed, and no more; and it wrote every number of a list on a line of its own."""
    def ask(name, **args):
        (told,) = asyncio.run(gate.mcp.call_tool(name, args)).content
        return told.text
    in_one_line = json.dumps(gate.list_levels(), ensure_ascii=False)
    assert ask("list_levels") == in_one_line and "첫 판" in in_one_line
    monkeypatch.setattr(gate, "EVALUATION", True)
    assert "\n" in ask("list_levels") and json.loads(ask("list_levels")) == json.loads(in_one_line), "an evaluation run gets it as ever"
    monkeypatch.setattr(gate, "_level_dirs", lambda: 1 / 0)
    with pytest.raises(Exception, match="^Error executing tool list_levels$"):
        ask("list_levels")
    monkeypatch.setattr(gate, "EVALUATION", False)
    out = json.loads(ask("list_levels"))
    assert out["error"] == "TOOL_FAILED" and re.fullmatch(r"ZeroDivisionError: division by zero at dive/gateway/server\.py:\d+", out["hint"])

    def does_not_build():
        raise RM.BuildError("src/lib.rs:1:1: error")
    monkeypatch.setattr(gate, "_level_dirs", does_not_build)
    assert json.loads(ask("list_levels")) == {"ok": False, "error": "BUILD_FAILED", "hint": "src/lib.rs:1:1: error"}


def test_a_world_whose_process_is_gone_is_told(gate, monkeypatch):
    """(Its rules never failed: another world's hung, and that ended the process of both.)"""
    def gone(*a, **k):
        raise RM.RemoteError("game process is not running (rebuilt or crashed); create the world again")
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 5)
    with monkeypatch.context() as m:
        m.setattr(R.Session, "step", gone)
        out = gate.step_simulation(w, 5)
    assert out["error"] == "WORLD_GONE" and "up to tick 5" in out["hint"] and f"dump_bug_report({w!r}" in out["hint"]


def test_rules_that_build_and_do_not_start_are_told_once(gate, monkeypatch):
    """(What they declare can be wrong. Every tool said that it had failed, and no more.)"""
    def wrong(game):
        raise RM.RemoteError("the game declares the command 'play' with a field 'card' of an unknown kind")
    monkeypatch.setattr(gate, "_reload_order", lambda: [])
    monkeypatch.setattr(gate.S, "load_game", lambda name: gate.G())
    monkeypatch.setattr(RM, "backend", lambda game: "rust")
    monkeypatch.setattr(RM, "source_hash", lambda *a: "")
    monkeypatch.setattr(RM, "process", wrong)
    gate._state["build"] = "the one before"     # (the code was edited)
    told = gate.core_status()["notice"]
    assert "does not start" in told and "unknown kind" in told and "notice" not in gate.core_status()
    monkeypatch.setattr(gate, "_fresh", lambda: told)
    assert "notice" not in gate.core_status(), "of calls sent together, another one has told it"
    gate._unsaid[0] = f"code changed but {told}"
    assert "notice" not in gate._err("BUILD_FAILED", told), "it is the reason of the refusal"


def test_a_game_that_was_deleted_keeps_nobody_from_the_next(gate, tmp_path):
    """(Whether it is as it was read is asked when another game is used for the first time.)"""
    gone = Game("gone", config={"rust": {"dir": "native/games/gone", "package": "gone", "only": True}})
    gone.source_dir = tmp_path
    assert not gate._as_read({"game": gone, "build": "its last"})


def test_reports_made_at_the_same_moment_are_all_kept(gate):
    w = gate.create_world("table")["world_id"]
    assert gate.dump_bug_report(w, "first")["report_id"] == "r001"
    with ThreadPoolExecutor(8) as pool:
        ids = list(pool.map(lambda n: gate.dump_bug_report(w, f"number {n}")["report_id"], range(24)))
    assert sorted(ids) == [f"r{n:03d}" for n in range(2, 26)]
    assert [gate._load_report(rid)["user_comment"] for rid in ids] == [f"number {n}" for n in range(24)]


def test_what_the_user_set_by_hand_is_told(gate, tmp_path, monkeypatch):
    """The window starts with it, whatever the default is: an AI that is not told changes the default, and nothing is seen."""
    from dive import agent, making
    monkeypatch.setattr(making, "game_dir", lambda game: tmp_path)
    dark, glow = {"key": "dark", "value": 44}, {"key": "glow", "value": 70}
    (tmp_path / "look.json").write_text(json.dumps({"tools": {"tune": [dark, glow]}}), encoding="utf-8")
    for nothing in (None, "{}", "[", '["dark"]'):
        if nothing:
            (tmp_path / "tune.json").write_text(nothing, encoding="utf-8")
        assert gate.get_direction()["tune"] == [dark, glow] and "set_by_the_user" not in gate.get_direction()
    (tmp_path / "tune.json").write_text('{"dark": 80, "speed": 3}', encoding="utf-8-sig")   # (as some editors save it)
    out = gate.get_direction()
    assert out["tune"] == [{**dark, "set_by_the_user": 80}, glow]
    assert "games/table/tune.json" in out["set_by_the_user"] and "take them out of tune.json" in out["set_by_the_user"]
    assert "games/{game}/tune.json" in agent.PROMPT


def test_an_evaluation_run_is_answered_as_ever(gate, monkeypatch):
    """(What the tools have learned to say since is for the others: its results are compared over the years.)"""
    monkeypatch.setattr(gate, "EVALUATION", True)
    w = gate.create_world("table")["world_id"]
    assert gate.step_simulation(w, 3, until={"events": "played"})["stop_reason"] == "ticks_done"
    assert gate.query_entities(w, kind="seet") == {"ok": True, "total": 0, "entities": [], "next_cursor": None}
    assert gate.query_entities(w, limit=0)["ok"] and "types_in_the_log" not in gate.get_event_log(w, type="delt")
    assert gate.observe_surroundings(w)["hint"] == "this game has no spatial observation; use inspect_world (the state) or query_entities"
    rid = gate.dump_bug_report(w, "x")["report_id"]
    (told,) = asyncio.run(gate.mcp.call_tool("replay_bug_report", {"report_id": rid})).content
    assert "\n" not in told.text and json.loads(told.text)["ok"], "the two with long lists always came as one line"
    monkeypatch.setattr(gate, "_reload_order", lambda: [])
    monkeypatch.setattr(gate.S, "load_game", lambda name: gate.G())
    gate._state["build"] = "the one before"     # (the code was edited)
    out = gate.query_entities(w)
    assert out["error"] == "WORLD_NOT_FOUND" and "notice" not in out
    gate._state["build"] = "the one before"
    assert "reloaded" in gate.core_status()["notice"]


def test_a_command_that_became_impossible_is_told(gate):
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "leave", entity_id=2)
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=2)
    out = gate.step_simulation(w, 5)
    assert [(x["tick"], x["cmd"]["type"]) for x in out["not_done"]] == [(0, "play")]
    assert "not_done" not in gate.step_simulation(w, 5)


def test_a_replay_of_a_slow_game_shows_the_last_move(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 50)
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
    gate.step_simulation(w, 2000)
    rid = gate.dump_bug_report(w, "the five is still there")["report_id"]
    out = gate.replay_bug_report(rid, fields=["score", "world.hand"])
    assert out["reproduced"] is True and out["window"] == [50, 2050]
    # (from what to what: the state before the move, the one after it)
    assert [(r["t"], r["world"]["hand"]) for r in out["trace"] if "world" in r] == [(49, [3, 5, 5, 8]), (50, [3, 5, 8])]
    assert out["trace"][-1]["t"] == 2049 and len(out["trace"]) == 4
    assert [e["type"] for e in out["events"]] == ["played"]
    # asked for ticks, it gives those
    out = gate.replay_bug_report(rid, from_tick=48, to_tick=51)
    assert [r["t"] for r in out["trace"]] == [48, 49, 50, 51] and "window" not in out
    # and a game in which something moves all the time still shows its last second
    gate.dispatch_action(w, "chips", {"n": 1}, entity_id=1)
    gate.dispatch_action(w, "shake", {"on": True}, entity_id=1)
    gate.step_simulation(w, 1000)
    rid = gate.dump_bug_report(w, "it shakes")["report_id"]
    out = gate.replay_bug_report(rid, entities=[3], fields=["x"])
    ts = [r["t"] for r in out["trace"]]
    assert ts[0] == 2049 and ts[-60:] == list(range(2990, 3050)) and len(ts) <= 90 and "rows_left_out" in out


def test_a_replay_shows_one_place_of_a_list_and_names_what_is_nowhere(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 50)
    gate.dispatch_action(w, "play", {"card": 3}, entity_id=1)
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "the wrong card went")["report_id"]
    out = gate.replay_bug_report(rid, fields=["score", "points", "world.hand.0", "world.purse.gold", "world.hands", "world.hand.99"], from_tick=48)
    assert [(r["t"], r["world"]["hand.0"]) for r in out["trace"] if "hand.0" in r.get("world", {})] == [(48, 3), (50, 5)]
    assert out["trace"][0]["world"]["purse.gold"] == 4 and out["trace"][0]["1"] == {"score": 0, "points": None}
    assert out["no_value"] == ["points", "world.hands", "world.hand.99"]
    assert "no_value" not in gate.replay_bug_report(rid, fields=["score", "world.hand"])


def test_a_report_without_a_state_to_compare_is_not_called_reproduced(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    assert gate.replay_bug_report(rid)["reproduced"] is True
    gate._save_report(dict(gate._load_report(rid), state_hashes=[]))        # as an older engine wrote it
    out = gate.replay_bug_report(rid)
    assert out["reproduced"] is None and "reproduced_note" in out
    gate._save_report(dict(gate._load_report(rid), build_id="another"))
    assert gate.replay_bug_report(rid)["reproduced"] is False


def test_long_reports_are_shown_by_their_ends(gate):
    w = gate.create_world("table")["world_id"]
    for n in range(500):
        gate.dispatch_action(w, "play", {"card": 1000 + n}, entity_id=1)
        gate.step_simulation(w, 1)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    out = gate.get_bug_report(rid)
    cards = [i["cmd"]["card"] for i in out["inputs"]]
    assert len(cards) == 200 and cards[0] == 1000 and cards[-1] == 1499 and out["inputs_left_out"].startswith("300 ")
    out = gate.get_bug_report(rid, from_tick=200, to_tick=205)
    assert [i["tick"] for i in out["inputs"]] == list(range(200, 206)) and "inputs_left_out" not in out
    rep = gate._load_report(rid)
    gate._save_report(dict(rep, level={"name": "table", "text": "x" * 50_000}))
    out = gate.get_bug_report(rid)
    assert len(out["level_map"]) == gate.LEVEL_CHARS and "50000" in out["level_map_cut"]


def test_a_check_in_which_the_rules_refused_nearly_everything_says_so(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    for _ in range(3):
        gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
        gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    gate._save_report(dict(gate._load_report(rid), input_history=[
        {"tick": 10 + n, "src": "ai", "cmd": {"type": "play", "card": 5, "entity": 1 if n == 0 else 9}} for n in range(6)]))
    out = gate.check_assertion_robustness(rid, {"kind": "eventually", "range": FEW, "pred": {"event": "played"}})
    assert "refused most of the commands in original" in out["verdict"] and "jitter1" in out["verdict"]
    assert out["runs"][0]["refused"] == "5 of 6" and "refused" not in out["runs"][-1]


def test_the_suite_runs_the_tests_of_the_game_in_use(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    fine = {"kind": "always", "range": FEW, "pred": {"contains": [{"path": "world.hand"}, 3]}}
    assert gate.promote_to_regression(rid, fine, "mine")["ok"]
    out = gate.promote_to_regression(rid, {"kind": "never", "range": FEW, "pred": {"contains": [{"path": "world.hnd"}, 3]}}, "typo")
    assert "world.hnd" in out["warning"]
    other = json.loads((gate.REGRESSION / "mine.json").read_text(encoding="utf-8"))
    other["report"]["game"] = "swarm"
    (gate.REGRESSION / "other.json").write_text(json.dumps(other), encoding="utf-8")
    out = gate.run_regression_suite()
    assert sorted(out["passed"]) == ["mine", "typo"] and not out["failed"] and out["tests_of_other_games"] == 1
    assert gate.promote_to_regression(rid, {"kind": "never", "pred": {"nonsense": 1}}, "x")["error"] == "BAD_ASSERTION"
    # (one that the rules of today break)
    (gate.REGRESSION / "broken.json").write_text(json.dumps({**other, "name": "broken", "assertion": {**fine, "kind": "never"},
                                                             "report": gate._load_report(rid)}), encoding="utf-8")
    out = gate.run_regression_suite()
    assert [x["test"] for x in out["failed"]] == ["broken"] and "mine" in out["passed"] and "broken" not in out["passed"]


STANDS_STILL = """
import json, subprocess, sys, time
from pathlib import Path
home = Path(sys.argv[sys.argv.index("--home") + 1])
subprocess.Popen([sys.executable, "-c", "import sys, time\\nfor _ in range(600):\\n    open(sys.argv[1], 'a').write('.')\\n    time.sleep(0.1)", str(home / "beat")])
for cid, game in (("h002", "table"), ("h003", "chess")):
    c = {"id": cid, "game": game, "level": {"name": "table"}, "candidate": {"rule": "crash:1", "kind": "crash", "tick": 3, "detail": "x"}}
    (home / "candidates" / f"{cid}.json").write_text(json.dumps(c), encoding="utf-8")
(home / "asked.json").write_text(json.dumps(sys.argv[1:]), encoding="utf-8")
time.sleep(60)
"""


def test_a_hunt_that_does_not_end_is_ended_with_all_it_started(gate, tmp_path, monkeypatch):
    """Only the hunt was ended, and the answer waited for what its workers still held: it never came."""
    for f in ("engine/dive/__init__.py", "engine/dive/hunt.py", "candidates/h001.json"):
        (tmp_path / f).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / f).write_text({"hunt.py": STANDS_STILL, "h001.json": '{"id": "h001"}'}.get(f.split("/")[-1], ""), encoding="utf-8")
    monkeypatch.setattr(gate, "ROOT", tmp_path / "engine")
    monkeypatch.setattr(gate, "HOME", tmp_path)
    assert gate.HUNT_SECONDS + 30 <= gate.HUNT_ENDED <= 900, "it has the time to end by itself"
    monkeypatch.setattr(gate, "HUNT_ENDED", 6)
    t0 = time.time()
    out = gate.hunt_bugs(episodes=5)
    assert time.time() - t0 < 30 and out["error"] == "HUNT_TOO_LONG" and not out["ok"]
    assert out["new"] == [{"id": "h002", "level": "table", "rule": "crash:1", "kind": "crash", "tick": 3, "detail": "x"}]
    asked = json.loads((tmp_path / "asked.json").read_text(encoding="utf-8"))
    assert asked[asked.index("--seconds") + 1] == str(gate.HUNT_SECONDS)
    beat = (tmp_path / "beat").stat().st_size
    time.sleep(1)
    assert beat == (tmp_path / "beat").stat().st_size, "what the hunt had started is gone, too"


STANDS_STILL_TOO = """
import os, subprocess, sys, time
subprocess.Popen([sys.executable, "-c", "import sys, time\\nfor _ in range(600):\\n    open(sys.argv[1], 'a').write('.')\\n    time.sleep(0.1)", os.environ["BEAT"]])
time.sleep(60)
"""


def test_the_replay_on_the_code_from_before_is_ended_with_all_it_started(tmp_path, monkeypatch):
    from dive.gateway import server as D
    monkeypatch.setattr(D, "_PRE_SCRIPT", STANDS_STILL_TOO)
    monkeypatch.setattr(D, "PRE_SECONDS", 5)
    monkeypatch.setattr(D, "_left_out", lambda *a: ())
    monkeypatch.setenv("BEAT", str(tmp_path / "beat"))
    t0 = time.time()
    assert D._pre_change({}, {}, 0) == {"error": "pre-change replay timed out"} and time.time() - t0 < 30
    beat = (tmp_path / "beat").stat().st_size
    time.sleep(1)
    assert beat == (tmp_path / "beat").stat().st_size, "what it had started is gone, too"


def test_too_much_for_a_look_at_every_tick(gate, monkeypatch):
    """A crowd is left out unless the question is about it; and then a short window still works."""
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "chips", {"n": 50}, entity_id=1)
    gate.dispatch_action(w, "shake", {"on": True}, entity_id=1)
    gate.step_simulation(w, 100)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    monkeypatch.setattr(R, "MOST_ENTITIES", 1000)
    seat = {"kind": "never", "range": FEW, "pred": {"cmp": [{"path": "player.score"}, "<", 0]}}
    chip = {"kind": "never", "range": FEW, "pred": {"any": "chip", "pred": {"cmp": [{"path": "$e.x"}, ">", 50]}}}
    assert gate.evaluate_assertion(rid, seat)["pass"] and gate.replay_bug_report(rid)["ok"]
    assert gate.evaluate_assertion(rid, chip)["error"] == "TOO_LARGE"
    assert gate.replay_bug_report(rid, entities=[7], from_tick=80, to_tick=90)["trace"][0]["7"]["x"] == 81
    monkeypatch.setattr(R, "MOST_ENTITIES", 1_000_000)
    assert gate.evaluate_assertion(rid, chip)["first_fail_tick"] == 50


def test_the_event_log_tells_what_it_let_go(gate):
    w = gate.create_world("table")["world_id"]
    assert "complete_from" not in gate.get_event_log(w)
    gate.dispatch_action(w, "noise", {"n": 100}, entity_id=1)
    gate.step_simulation(w, 300)
    out = gate.get_event_log(w, limit=3)
    assert out["complete_from"] >= 100 and out["complete_from"] == out["events"][0]["tick"] or out["events"][0]["tick"] + 1
    assert "complete_from" not in gate.get_event_log(w, from_tick=out["complete_from"])
