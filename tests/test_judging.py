"""What a judgement must get right whatever the game is: who "player" is after a death, bodies at real
numbers, names that are nowhere, a null, a crowd that is left out of the frames, ticks that were not
recorded. And what the gateway's tools make of a replay: where it begins, what it leaves out, whose test
a name holds, and what a regression test still tests."""

import asyncio
import itertools
import json
import os
import random
import re
import shutil
from pathlib import Path

import pytest

from dive import Game, World, assertion_lint as AL, assertions as A, hunt, recorder as R, remote as RM, similar
from dive.gateway import server
from dive.modules import physics3d, physics_tile2d, tilemap2d
from test_every_kind import FEW, gate, judge, maze, sit, table  # noqa: F401 - gate is a fixture

ROOT = Path(__file__).resolve().parents[1]
PRE_CHANGE = server._pre_change     # (the fixture `gate` puts another in its place)


def seat(i, alive=True, x=0):
    return {"id": i, "kind": "seat", "alive": alive, "x": x, "score": 0}


def frames_of(rows, **world):
    return [{"tick": t, "ents": {e["id"]: e for e in row}, "input": {}, "events": [], "world": {"tick": t, **world}}
            for t, row in enumerate(rows)]


def judge_in(g, sc, frames, kind, pred, seen=None):
    """As `judge`, on a level of tiles."""
    return A.evaluate({"kind": kind, "range": FEW, "pred": pred}, frames, sc, frames[-1]["tick"] + 1, g, seen)


# --------------------------------------------------------------- who "player" is
def who_lived(frames, i):
    """Who the player is in frame i, word for word as the document has it."""
    def living(j):
        return [k for k, e in frames[j]["ents"].items() if e["alive"]]
    first = next((min(f["ents"]) for f in frames if f["ents"]), None)
    for j in range(i, -1, -1):
        if living(j):
            return first if first in living(j) else min(living(j))
    there = frames[i]["ents"]       # (nobody has lived yet)
    return first if first in there else min(there, default=None)


def lives_and_deaths(rnd, ticks, x=lambda was: 0):
    """Frames with three seats, each living, dead or gone for a while."""
    now, at, rows = {k: rnd.choice("LDG") for k in (1, 2, 3)}, dict.fromkeys((1, 2, 3), 0), []
    for _ in range(ticks):
        now = {k: rnd.choice("LDG") if rnd.random() < 0.3 else v for k, v in now.items()}
        at = {k: x(v) for k, v in at.items()}
        rows.append([seat(k, v == "L", at[k]) for k, v in now.items() if v != "G"])
    return frames_of(rows)


def test_the_player_is_who_lives_and_then_who_lived_last(tmp_path):
    g, rnd = table(tmp_path), random.Random(7)
    for _ in range(300):
        frames = lives_and_deaths(rnd, 12)
        ev = A.Evaluator(frames, None, 0, 11, g)
        for i in rnd.choices(range(12), k=30):      # (in any order: a look back asks an earlier tick)
            assert ev.player_at(i) == who_lived(frames, i), (i, [f["ents"] for f in frames])


def test_a_change_is_asked_of_one_player_and_not_of_two_in_turn(tmp_path):
    """The first of two players far apart dies and stays where it fell. Nobody has jumped."""
    g = table(tmp_path)
    f = frames_of([[seat(1, t < 5, 100), seat(2, True, 900 + t)] for t in range(10)])
    here, before = {"path": "player.x"}, {"prev": "player.x"}
    for change in ({"delta": "player.x"}, {"delta": "player.x", "window": 4}, {"since_start": "player.x"}, {"op": "-", "args": [here, before]}):
        assert judge(g, f, "never", {"cmp": [{"fn": "abs", "arg": change}, ">", 10]})["pass"], change

    def dies(who):
        return {"and": [{"cmp": [{"prev": f"{who}.alive"}, "==", True]}, {"cmp": [{"path": f"{who}.alive"}, "==", False]}]}
    assert judge(g, f, "count", dies("e:1"), op="==", value=1)["pass"], "how a death is asked where another lives on"
    alone = frames_of([[seat(1, t < 5)] for t in range(10)])
    assert judge(g, alone, "count", dies("player"), op="==", value=1)["pass"]


def test_a_streak_is_that_of_one_player(tmp_path):
    g, rnd = table(tmp_path), random.Random(3)
    for _ in range(60):
        frames = lives_and_deaths(rnd, 30, lambda was: was + (rnd.random() < 0.2))
        ev = A.Evaluator(frames, None, 0, 29, g)
        for i in [*range(30), *rnd.choices(range(30), k=30)]:
            who = who_lived(frames, i)
            back = [f["ents"].get(who, {}).get("x") for f in reversed(frames[:i + 1])]
            same = None if back[0] is None else len(list(itertools.takewhile(lambda x: x == back[0], back)))
            assert ev.value({"streak": "player.x"}, i, {}) == same, i


def test_the_player_who_takes_over_below_a_ledge_did_not_fall_through_it():
    g = Game("g", modules=[tilemap2d, physics_tile2d], config={"tile": 10, "tiles": {".": "empty", "-": "oneway"}})
    g.prefab("hero", components={"body": {}}, tags=["controllable"])
    sc = g.parse_scene("...\n...\n---\n...\n...", "l")

    def hero(i, alive, y):
        return {"id": i, "kind": "hero", "alive": alive, "x": 0, "y": y, "w": 5, "h": 5}

    def crossed(*rows):
        return A.Evaluator(frames_of(rows), sc, 0, 1, g).pred({"crossed_oneway": "player"}, 1, {})
    assert not crossed([hero(1, True, 10), hero(2, True, 40)], [hero(1, False, 10), hero(2, True, 40)])
    assert crossed([hero(1, False, 10), hero(2, True, 14)], [hero(1, False, 10), hero(2, True, 17)])


def test_the_player_is_the_one_who_can_be_controlled_now(tmp_path):
    """The player takes over a guard, and who was left is a guard from then on: both of them live."""
    g = table(tmp_path)
    g.prefab("guard", components={"seat": {}})

    def row(played, guard, alive=True):
        return [{**seat(guard, x=10 * guard), "kind": "guard"}, seat(played, alive, 10 * played)]
    ev = A.Evaluator(frames_of([row(1, 2), row(1, 2), row(2, 1), row(2, 1), row(2, 1, alive=False)]), None, 0, 4, g)
    assert [ev.value(path("player.x"), i, {}) for i in range(5)] == [10, 10, 20, 20, 20]
    assert ev.value(path("player.alive"), 4, {}) is False, "the guard who lives on is not the player"


def test_who_comes_back_to_life_below_a_ledge_did_not_fall_through_it():
    g = maze()
    g.config["tiles"] = {"#": "solid", "=": "oneway", ".": "empty"}
    sc = g.parse_scene("#####\n#...#\n#===#\n#...#\n#####", "m")

    def falls(alive):
        rows = [[ball(alive=alive, x=12, y=12, w=4, h=4)], [ball(x=12, y=32, w=4, h=4)]]
        return not judge_in(g, sc, frames_of(rows), "never", {"crossed_oneway": "e:1"})["pass"]
    assert falls(alive=True) is True and falls(alive=False) is False


def test_a_dead_body_in_a_wall_breaks_no_rule():
    g = maze()
    sc = g.parse_scene("#####\n#...#\n#...#\n#####", "m")

    def stuck(alive):
        return not judge_in(g, sc, frames_of([[ball(alive=alive, x=5, y=5, r=3)]]), "never", {"overlaps_solid": "e:1"})["pass"]
    assert stuck(alive=True) is True and stuck(alive=False) is False


# ----------------------------------------------------------- bodies at real numbers
def ball(i=1, **e):
    return {"id": i, "kind": "ball", "alive": True, **e}


def asked(g, sc, form, *bodies):
    """What a predicate or a value says of these bodies."""
    ev = A.Evaluator(frames_of([[ball(n, **b) for n, b in enumerate(bodies, 1)]]), sc, 0, 0, g)
    return ev.pred(form, 0, {}) if set(form) & set(g.predicates) else ev.value(form, 0, {})


def test_what_only_touches_does_not_overlap_at_real_numbers_either():
    """Put edge to edge, real numbers are off by a hair of rounding."""
    g = maze()
    sc = g.parse_scene("#####\n#...#\n#...#\n#...#\n#####", "m")       # (its walls end at 10 and begin at 40)
    wall, two, kinds = {"overlaps_solid": "player"}, {"overlaps": ["e:1", "e:2"]}, {"entities_overlap": ["ball", "ball"]}
    for n in range(1, 60):
        size = n / 7
        for deep, meets in ((0, False), (0.001, True)):
            assert asked(g, sc, wall, {"x": 10 + size - deep, "y": 25.0, "r": size}) is meets, ("a circle beside a wall", size)
            assert asked(g, sc, wall, {"x": 40 - size + deep, "y": 25.0, "w": size, "h": 1.0}) is meets, ("a box beside a wall", size)
            for a, b in (({"r": 0.3}, {"x": 12.6 + size, "r": size}), ({"r": 0.3}, {"x": 12.6, "w": size, "h": 1.0}),
                         ({"w": size, "h": 1.0}, {"x": 12.3 + size, "w": 1.0, "h": 1.0})):
                pair = {"x": 12.3, "y": 25.0, **a}, {"y": 25.0, **b, "x": b["x"] - deep}
                assert asked(g, sc, two, *pair) is meets and asked(g, sc, two, *pair[::-1]) is meets and asked(g, sc, kinds, *pair) is meets, pair
    # (the rules of games use this one: it is as it ever was)
    assert physics_tile2d.overlap({"x": 0.1, "y": 0, "w": 0.2, "h": 1}, {"x": 0.3, "y": 0, "w": 1, "h": 1})


class Counted(dict):
    reads = 0

    def __getitem__(self, k):
        Counted.reads += 1
        return super().__getitem__(k)


@pytest.mark.parametrize("mod,touch", [(physics_tile2d, physics_tile2d._touch), (physics3d, physics3d.overlap3)])
def test_a_thousand_bullets_are_not_held_against_each_other(mod, touch):
    """Two kinds are compared across; what is found is the pair that comparing everybody with everybody finds."""
    g = maze() if mod is physics_tile2d else Game("cave", modules=[physics3d])
    rnd, found = random.Random(2), set()

    def meet(ents, kinds):
        ev = A.Evaluator(frames_of([ents]), None, 0, 0, g)
        ev.trace, Counted.reads = {}, 0
        return ev.pred({"entities_overlap": kinds}, 0, {}), ev.trace.get("overlap@0")
    for _ in range(300):
        ids = rnd.sample(range(1, 99), 14)
        ents = [ball(i, kind=rnd.choice(("dot", "dot", "ball", "mine")), alive=rnd.random() < 0.9, **{k: rnd.randrange(40) for k in "xyz"},
                     **{k: rnd.randrange(1, 9) for k in "whd"}) for i in ids]
        for kinds in (["dot", "ball"], ["ball", "dot"], ["dot", "dot"], ["ball", "ghost"]):
            pair = next(([a["id"], b["id"]] for a in ents for b in ents if a["alive"] and b["alive"] and a["id"] < b["id"]
                         and {a["kind"], b["kind"]} == set(kinds) and touch(a, b)), None)
            met, named = meet(ents, kinds)
            assert met is (pair is not None) and (mod is physics3d or named == pair), (kinds, pair, named)
            found.add(met)
    assert found == {True, False}
    apart = [Counted(ball(n, kind="ball" if n == 500 else "dot", x=10 * n, y=0, z=0, w=5, h=5, d=5)) for n in range(1, 1001)]
    assert meet(apart, ["dot", "ball"])[0] is False and Counted.reads < 50_000, "as many looks as there are bullets, times a few"


def test_whole_numbers_are_compared_exactly():
    """In a grid of subpixels one unit is a depth, and none is none."""
    def meets(a, b):
        if "w" in a and "w" in b:
            return a["x"] < b["x"] + b["w"] and b["x"] < a["x"] + a["w"] and a["y"] < b["y"] + b["h"] and b["y"] < a["y"] + a["h"]
        a, b = (b, a) if "w" in a else (a, b)
        if "w" in b and not a["r"]:
            return b["x"] < a["x"] < b["x"] + b["w"] and b["y"] < a["y"] < b["y"] + b["h"]
        near = [min(max(a[k], b[k]), b[k] + b.get(size, 0)) for k, size in (("x", "w"), ("y", "h"))]
        return (a["x"] - near[0]) ** 2 + (a["y"] - near[1]) ** 2 < (a["r"] + b.get("r", 0)) ** 2
    g, rnd, found = maze(), random.Random(1), set()
    for _ in range(4000):
        a, b = ({"x": rnd.randrange(-6, 7), "y": rnd.randrange(-6, 7), **rnd.choice(({"r": rnd.randrange(5)}, {"w": rnd.randrange(6), "h": rnd.randrange(6)}))}
                for _ in range(2))
        found.add(meets(a, b))
        assert asked(g, None, {"overlaps": ["e:1", "e:2"]}, a, b) == meets(a, b), (a, b)
    assert found == {True, False}
    far = 2 ** 60       # (more than a real number tells apart)
    assert asked(g, None, {"overlaps": ["e:1", "e:2"]}, {"x": far, "y": 0, "w": 2, "h": 2}, {"x": far + 1, "y": 0, "w": 2, "h": 2})


def test_the_middle_of_a_small_body_is_its_middle():
    g = maze()
    sc = g.parse_scene("#####\n#...#\n#...#\n#####", "m")

    def middle(**e):
        return [asked(g, sc, {"path": f"player.{k}"}, e) for k in ("cx", "cy")]
    under = {"tile_at": [{"path": "player.cx"}, {"path": "player.cy"}]}
    assert middle(x=2.0, y=3.0, w=0.8, h=1.6) == [2.4, 3.8] and middle(x=9.7, y=10.0, w=1, h=1) == [10.2, 10.5]
    assert asked(g, sc, under, {"x": 9.7, "y": 10.0, "w": 1, "h": 1}) == ".", "its middle is past the wall"
    assert middle(x=3, y=4, w=5, h=6) == [5, 7] and all(isinstance(v, int) for v in middle(x=3, y=4, w=5, h=6)), "whole numbers as ever"
    # and where the look around says it is
    w = World(g, g.parse_scene("...\n.o.\n...", "m"), 0)
    w.entities[1].update(x=9.7, y=10.0, w=1, h=1)
    assert tilemap2d.observe(w, 1, 1)["terrain_origin"] == [0, 0]


def test_a_field_of_its_own_goes_before_a_made_one():
    """A paddle that is `right` of the net; a round body whose rules keep its middle."""
    g = maze()
    assert asked(g, None, {"path": "player.right"}, {"x": 1, "y": 1, "w": 2, "h": 2, "right": True}) is True
    assert asked(g, None, {"path": "player.cx"}, {"x": 1, "y": 1, "r": 2, "cx": 1.5}) == 1.5
    assert asked(g, None, {"path": "player.right"}, {"x": 1, "y": 1, "w": 2, "h": 2}) == 3


def test_a_look_around_names_the_mine_among_the_sparks():
    g = maze()
    g.prefab("mine", components={"ball": {}}, glyph="*")
    row = "." * 21
    w = World(g, g.parse_scene("\n".join([row] * 10 + [row[:10] + "o" + row[11:]] + [row] * 10), "m"), 0)
    for n in range(60):
        w.spawn("dot", x=105 + n % 5, y=106)
    w.spawn("dot", x=135, y=105)
    w.spawn("mine", x=135, y=105)
    g.many = ("dot",)
    seen = tilemap2d.observe(w, 1, 5)
    assert [b["dx"] for b in seen["nearby"] if b["kind"] == "mine"] == [3.0] and len(seen["nearby"]) == tilemap2d.NEARBY_MOST
    assert seen["more_nearby"] == {"dot": 22} and seen["terrain"][5] == ".....@..*..", "on the map too"
    for e in w.query("dot")[3:]:
        w.despawn(e["id"])
    assert [b["kind"] for b in tilemap2d.observe(w, 1, 5)["nearby"]] == ["dot"] * 3 + ["mine"], "where there is room they are there"


# ------------------------------------------------- a null, and names that are nowhere
def path(p):
    return {"path": p}


def test_a_null_that_is_written_out_asks_for_one(tmp_path):
    g = table(tmp_path)
    f = frames_of([[seat(1)]] * 3, winner=None, gold=0, board=[None, 1], full=[2, 1])

    def always(pred, **more):
        return judge(g, f, "always", pred, **more)["pass"]
    assert always({"cmp": [path("world.winner"), "==", None]}) and always({"cmp": [None, "==", path("world.winner")]})
    assert not always({"cmp": [path("world.winner"), "!=", None]}) and not always({"cmp": [path("world.gold"), "==", None]})
    assert always({"cmp": [path("world.gold"), "!=", None]}) and always({"cmp": [path("world.board.0"), "==", None]})
    assert always({"cmp": [{"use": "who"}, "==", None]}, define={"who": path("world.winner")})
    assert judge(g, f, "count", {"cmp": [{"prev": "world.winner"}, "==", None]}, op="==", value=2)["pass"], "before the first tick there is nothing"
    assert always({"contains": [path("world.board"), None]}) and not always({"contains": [path("world.full"), None]})
    # what is not there is neither null nor something, and is named
    for nowhere in ({"cmp": [path("world.winer"), "==", None]}, {"cmp": [path("world.winer"), "!=", None]}, {"contains": [path("world.winer"), None]}):
        out = judge(g, f, "eventually", nowhere)
        assert not out["pass"] and out["no_value"] == ["world.winer"], nowhere
    # and a null that a path gives is no answer, as ever
    for other in ({"cmp": [path("world.winner"), "==", path("world.winner")]}, {"cmp": [path("world.winner"), "!=", 1]},
                  {"cmp": [path("world.winner"), "<", None]}, {"contains": [path("world.board"), path("world.winner")]}):
        assert not judge(g, f, "eventually", other)["pass"], other


def test_a_name_behind_a_condition_that_never_held_is_told(tmp_path):
    g = table(tmp_path)
    f = frames_of([[seat(1)]] * 4, gold=1)
    rich, lost = {"cmp": [path("world.gold"), ">", 5]}, {"cmp": [path("world.golds"), "<", 0]}

    def told(pred, kind="never", **more):
        out = judge(g, f, kind, pred, **more)
        assert out["pass"] and ("warning" in out) == ("no_value" in out)
        return out.get("no_value")
    assert told({"and": [rich, lost]}) == ["world.golds"]
    assert told({"and": [rich, {"use": "poor"}]}, define={"poor": lost}) == ["world.golds"]
    assert told(lost, "after", when=rich, within=2) == told({"and": [rich]}, "after", when=lost, within=2) == ["world.golds"]
    for form in ("prev", "delta", "streak", "since_start"):
        assert told({"and": [rich, {"cmp": [{form: "world.golds"}, "<", 0]}]}) == ["world.golds"], form

    def each(kind, field):
        return {"and": [rich, {"any": kind, "pred": {"cmp": [path(f"$e.{field}"), "<", 0]}}]}
    assert told(each("seat", "scor")) == ["$e.scor"] and told(each("seat", "score")) is None
    # nobody of that kind was there: then what the game says of it counts
    assert told(each("chip", "score")) is None and told(each("chip", "scor")) == ["$e.scor"]
    assert told(each("chp", "score")) == ["chp"], "the kind is what is misspelt"
    assert told({"and": [rich, {"cmp": [path("player.score"), "<", 0]}]}) is None
    # one that would be refused, had it been read, does not cost the verdict
    g.derived.update(right=lambda e: e["x"] + e["w"], luck=lambda e: 1 / e["score"])
    for made in ("right", "luck"):
        assert told({"and": [rich, {"cmp": [path(f"player.{made}"), "<", 0]}]}) == [f"player.{made}"]


def test_a_misspelt_kind_of_a_pair_is_told():
    """A pair of kinds of which nobody is one never overlaps."""
    g = maze()
    f = frames_of([[ball(x=1, y=1, r=1)]])
    assert judge(g, f, "never", {"entities_overlap": ["ball", "dott"]})["no_value"] == ["dott"]
    assert "warning" not in judge(g, f, "never", {"entities_overlap": ["ball", "dot"]}), "the game has that kind, and there merely was none"


def test_who_is_in_no_frame_is_told():
    """In a card game nobody is the player; number 99 was another play's. What is asked of them is always false."""
    g, there = maze(), set()
    sc = g.parse_scene("#####\n#...#\n#...#\n#####", "m")
    f = frames_of([[ball(5, kind="dot", x=15, y=15, r=1)]] * 3)

    def told(pred):
        out = judge_in(g, sc, f, "never", pred, there)
        assert out["pass"] and ("warning" in out) == ("no_value" in out), pred
        return out.get("no_value")
    assert told({"overlaps_solid": "player"}) == told({"overlaps": ["player", "e:5"]}) == ["player"]
    assert told({"overlaps_solid": "e:99"}) == told({"crossed_oneway": "e:99"}) == ["e:99"]
    assert told({"and": [{"event": "never"}, {"overlaps": ["e:98", "e:99"]}]}) == ["e:98", "e:99"], "also where nothing came to ask it"
    assert told({"overlaps_solid": "e:5"}) is None and told({"any": "dot", "pred": {"overlaps_solid": "$e"}}) is None
    assert there == {"e:5"}, "and over many plays the hunt is told who was there"


def test_an_event_that_did_not_happen_is_told_apart_from_a_mistake(tmp_path):
    """"This never happens" is a good rule: the hunt must not take it for a misspelt one, and the words are mild."""
    g = table(tmp_path)
    f = frames_of([[seat(1)]] * 4)
    f[1]["events"] = [{"tick": 1, "type": "played", "card": 5}]

    def told(pred, kind="never", **more):
        there = set()
        out = A.evaluate({"kind": kind, "range": FEW, "pred": pred, **more}, f, None, 4, g, there)
        assert not {"no_value", "warning"} & set(out) and not there and ("note" in out) == ("no_event" in out)
        return out.get("no_event")

    def many(form, **more):
        return {"cmp": [{form: "played", **more}, ">", 9]}
    assert told({"event": "plaid"}) == ["plaid"] and told({"event": "played"}) is None
    assert told({"event": "played", "where": {"card": 7}}) is None and told({"event": "played", "where": {"crad": 7}}) == ["played.crad"]
    assert told({"event": "played", "where": {"by": None}}) is None, "null: one that says of nobody that it was his"
    assert told(many("count_events", distinct="card")) is None and told(many("count_events", distinct="suit")) == ["played.suit"]
    assert told({"not": many("ticks_since")}) is None and told({"cmp": [{"ticks_since": "plaid", "where": {"card": 5}}, "<", 9]}) == ["plaid"]
    assert told({"event": "played"}, "after", when={"event": "dealt"}, within=2) == ["dealt"]


def test_a_count_of_different_ones_takes_lists_too(tmp_path):
    """A swing says which way it was `facing` as a list. (What is no list compares as ever: 1 and 1.0 are one.)"""
    f = frames_of([[seat(1)]] * 6)
    for t, way in enumerate(([1, 0], [0, 1], [1, 0], {"x": 1, "y": 2}, {"y": 2, "x": 1})):
        f[t]["events"] = [{"tick": t, "type": "swing", "facing": way, "n": [1, 1.0, 2, None, 2][t]}]
    for field in ("facing", "n"):       # (the third of each comes at tick 3, and there is no fourth)
        assert judge(table(tmp_path), f, "count", {"cmp": [{"count_events": "swing", "distinct": field}, "==", 3]}, op="==", value=3)["pass"], field


@pytest.mark.parametrize("kind", A.KINDS)
def test_a_range_without_a_recorded_tick_is_an_error(tmp_path, kind):
    """Over nothing every `always` and every `never` would hold."""
    g = table(tmp_path)
    f = [{**x, "tick": x["tick"] + 100} for x in frames_of([[seat(1)]] * 20)]

    def ask(rng):
        return A.evaluate({"kind": kind, "range": rng, "pred": {"cmp": [path("player.x"), "==", 0]}, "when": {"event": "x"}, "value": 1}, f, None, 120, g)
    for rng, extra in (({"from": 10, "to": 50}, False), ({"to": 99}, False), ({"from": 110, "to": 105}, False),
                       ({"from": "trigger+1", "to": "end"}, True), ({"from": "trigger+1", "to": "trigger+60"}, True)):
        with pytest.raises(A.AssertionError_, match="it has 100 to 119") as e:
            ask(rng)
        assert ("extra_ticks" in str(e.value)) is extra, rng
    for rng in (None, "all", [100, 119]):
        with pytest.raises(A.AssertionError_, match="range must be an object"):
            ask(rng)
    # what is there of it is looked at, as ever
    assert ask({"from": 50, "to": 105})["evaluated_ticks"] == [100, 105] and ask({"from": 110, "to": "trigger+60"})["evaluated_ticks"] == [110, 119]


def test_a_failure_names_the_one_it_was(tmp_path):
    g = table(tmp_path)
    f = frames_of([[seat(1, x=t), seat(2, x=2 * t), seat(3)] for t in range(40)])
    far = {"any": "seat", "pred": {"cmp": [path("$e.x"), ">", 50]}}
    for out in (judge(g, f, "never", far), judge(g, f, "always", {"all": "seat", "pred": {"not": far["pred"]}})):
        assert out["first_fail_tick"] == 26 and out["witness"]["$e@26"] == 2
    assert "$e@0" not in judge(g, f, "always", far)["witness"], "there it was none of them"


def test_a_board_does_not_fill_the_witness(tmp_path):
    """Three hundred looks at one board say no more than three of them."""
    g = table(tmp_path)
    f = frames_of([[seat(1)]] * 400, board=[[(x * y) % 5 for x in range(10)] for y in range(20)])
    still = {"cmp": [{"streak": "world.board"}, ">", 300]}
    out = judge(g, f, "never", {"and": [still, {"not": {"cmp": [path("player.hpp"), ">", 0]}}]})
    assert out["first_fail_tick"] == 300 and len(json.dumps(out)) < 2 * A.WITNESS_CHARS and "witness_cut" in out
    assert out["witness"]["world.board@300"] == f[0]["world"]["board"] and out["witness"]["player.hpp@300"] is None, "what had no value is told all the same"
    assert "witness_cut" not in judge(g, f, "never", {"cmp": [path("world.board"), "!=", 5]})


@pytest.mark.parametrize("parts,cut", [((1, 200), [True, True]), ((None, 200), [True, True]), ((200, None), [False, True]), ((200, 1), [False, False])])
def test_the_witness_of_several_is_that_of_the_last_one(tmp_path, parts, cut):
    """An `any` that finds none tells of the one it looked at last, in the room there is."""
    g, told = table(tmp_path), []
    worms = [{"id": i, "kind": "chip", "alive": True, **({} if n is None else {"body": [[0, k] for k in range(n)]})} for i, n in enumerate(parts, 1)]
    f = frames_of([worms] * 150)
    f[3]["events"] = [{"tick": 3, "type": "ate"}]
    for kind, body, more, tick in (("after", {"contains": [path("$e.body"), [0, 999]]}, {"when": {"event": "ate"}, "within": 100}, 3),
                                   ("always", {"cmp": [{"streak": "$e.body"}, "<", 100]}, {}, 99)):
        out = judge(g, f, kind, {"any": "chip", "pred": body}, **more)
        assert out["first_fail_tick"] == tick and out["witness"][f"$e.body@{tick}"] == worms[1].get("body")
        assert len(json.dumps(out)) < 2 * A.WITNESS_CHARS
        told.append("witness_cut" in out)
    assert told == cut


def test_who_it_was_is_told_where_the_values_take_all_the_room(tmp_path):
    """In a look back of three hundred ticks; and in an `after` that goes on for thousands there are not thousands of names."""
    g = table(tmp_path)
    f = frames_of([[seat(1), seat(2)]] * 3200)
    for x in f:
        x["events"] = [{"tick": x["tick"], "type": "beat"}, *([{"tick": 3, "type": "called"}] if x["tick"] == 3 else [])]
    out = judge(g, f, "never", {"any": "seat", "pred": {"cmp": [{"streak": "$e.x"}, ">", 300]}})
    assert out["witness"]["$e@300"] == 1 and len(out["witness"]) == A.WITNESS_MOST + 1 and "witness_cut" in out
    far = {"cmp": [path("$e.x"), ">", 5]}
    for pred, name in (({"all": "seat", "pred": far}, "$e@3"), ({"and": [{"event": "beat"}, {"any": "seat", "pred": far}]}, "event:beat@3")):
        out = judge(g, f, "after", pred, when={"event": "called"}, within=3000)
        assert out["witness"][name] == 1 and len(out["witness"]) == 2 * A.WITNESS_MOST and "witness_cut" in out


def test_a_streak_of_each_is_its_own(tmp_path):
    g = table(tmp_path)
    still = {"any": "seat", "pred": {"cmp": [{"streak": "$e.x"}, ">", 20]}}
    for first, second in ((1, 0), (0, 1)):      # (one moves, the other stands still)
        f = frames_of([[seat(1, x=first * t), seat(2, x=second * t)] for t in range(30)])
        assert judge(g, f, "never", still)["first_fail_tick"] == 20
        assert judge(g, f, "always", {"all": "seat", "pred": {"cmp": [{"streak": "$e.x"}, "<=", 1]}})["first_fail_tick"] == 1


def test_looking_for_the_names_costs_next_to_nothing(tmp_path, monkeypatch):
    """A recording has up to 36,000 frames; of what stands still they hold the very same entities."""
    g, looked, look = table(tmp_path), [], A.Evaluator._look
    still = {1: seat(1)}
    f = [{**x, "ents": still} for x in frames_of([[]] * 5000, gold=1)]
    monkeypatch.setattr(A.Evaluator, "_look", lambda self, p, *a: looked.append(p) or look(self, p, *a))
    out = judge(g, f, "never", {"and": [{"cmp": [path("world.gold"), ">", 5]}, {"cmp": [path("player.x"), "<", 0]}, {"cmp": [path("e:9.x"), "<", 0]}]})
    assert out["no_value"] == ["e:9.x"] and {p: looked.count(p) for p in set(looked)} == {"world.gold": 5001, "player.x": 1, "e:9.x": 1}


def test_what_an_assertion_saw_is_told_to_who_asks(tmp_path):
    """Over many plays a name that none has a value for is misspelt: one play alone does not know."""
    g, seen = table(tmp_path), set()
    rule = {"kind": "never", "range": FEW, "pred": {"or": [{"cmp": [path("world.boss.hp"), "<", 0]}, {"cmp": [path("world.gold"), "<", 0]},
                                                          {"cmp": [path("world.golds"), "<", 0]}, {"any": "ghost", "pred": {"cmp": [path("$e.x"), "<", 0]}}]}}
    early, late = frames_of([[seat(1)]] * 3, gold=1), frames_of([[seat(1), {**seat(2), "kind": "ghost"}]] * 3, gold=1, boss={"hp": 3})
    out = A.evaluate(rule, early, None, 3, g, seen)
    assert seen == {"world.gold"} and out["no_value"] == ["world.boss.hp", "world.golds", "ghost"]
    assert out == A.evaluate(rule, early, None, 3, g), "the answer itself is the same"
    late = A.evaluate(rule, late, None, 3, g, seen)
    assert seen == {"world.gold", "world.boss.hp", "ghost", "$e.x"} and late["no_value"] == ["world.golds"]
    # a field that only one of two kinds has: the half of the rule that asks the other never holds
    both, seen = [{"any": k, "pred": {"cmp": [path("$e.mood"), "<", 0]}} for k in ("seat", "ghost")], set()
    f = frames_of([[{**seat(1), "mood": 1}, {**seat(2), "kind": "ghost"}]] * 3)
    assert A.evaluate({**rule, "pred": {"or": both}}, f, None, 3, g, seen)["no_value"] == ["$e.mood"] and seen == {"ghost"}


# ------------------------------------------------- which of the crowd is looked at
def test_which_kinds_of_the_crowd_a_question_is_about(tmp_path):
    g = table(tmp_path)
    g.prefab("rock", components={"seat": {}}, tags=["solid"])
    crowd, state = ("chip", "rock"), {"entities": [{"id": 1, "kind": "seat"}, {"id": 12, "kind": "chip"}]}

    def need(*asked, **more):
        return A.kinds_needed(list(asked), crowd, **more)
    assert need(path("e:1.x"), state=state) == set() and need(path("e:12.x"), state=state) == need({"overlaps": ["player", "e:12"]}, state=state) == {"chip"}
    assert need(path("e:1.x"), path("e:99.x"), state=state) == set(crowd), "made later: it may be any of them"
    assert need(path("e:1.x")) == need(path("e:1.x"), state={"entities": []}) == set(crowd)
    assert need({"any": "chip"}, path("e:1.x"), state=state) == {"chip"} and need(path("player.x")) == set()
    assert need({"overlaps_solid": "player"}, game=g) == {"rock"} and need({"overlaps_solid": "player"}) == set()


def in_use(gate, monkeypatch, g):
    """The gateway of the fixture, with another game."""
    monkeypatch.setitem(gate._state, "game", g)
    monkeypatch.setitem(gate._state, "build", R.build_id(g))


def cave(tmp_path):
    """A mole in a wall of blocks, in three dimensions; there are very many blocks."""
    g = Game("table", modules=[physics3d])
    g.source_dir = tmp_path
    g.scene_parser = table(tmp_path).scene_parser
    g.prefab("mole", components={"body3d": {}}, tags=["controllable"])
    g.prefab("block", components={"body3d": {}}, tags=["solid"])
    g.many = ("block",)

    @g.on_setup
    def setup(w):
        w.spawn("mole", x=2.5)
        for n in range(20):
            w.spawn("block", x=float(n))
    return g


STUCK = {"kind": "never", "range": FEW, "pred": {"overlaps_solid": "player"}}


def test_a_wall_of_very_many_blocks_is_a_wall(gate, tmp_path, monkeypatch):
    in_use(gate, monkeypatch, cave(tmp_path))
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 5)
    rid = gate.dump_bug_report(w, "it is in the wall")["report_id"]
    out = gate.evaluate_assertion(rid, STUCK)
    assert out["ok"] and not out["pass"] and out["first_fail_tick"] == 0


def crowded(gate):
    """A report with fifty chips that move all the time: 5,000 states of them in a hundred ticks."""
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "chips", {"n": 50}, entity_id=1)
    gate.dispatch_action(w, "shake", {"on": True}, entity_id=1)
    gate.step_simulation(w, 100)
    return gate.dump_bug_report(w, "x")["report_id"]


def test_one_who_is_named_by_its_id_brings_no_crowd_with_it(gate, monkeypatch):
    rid = crowded(gate)
    monkeypatch.setattr(R, "MOST_ENTITIES", 1000)
    second = {"kind": "never", "range": FEW, "pred": {"cmp": [path("e:2.score"), "<", 0]}}
    assert gate.evaluate_assertion(rid, second)["pass"]
    assert gate.replay_bug_report(rid, entities=[2], fields=["score"], from_tick=0)["trace"][0]["2"] == {"score": 0}
    chip = {"kind": "never", "range": FEW, "pred": {"cmp": [path("e:7.x"), "<", 0]}}
    assert gate.evaluate_assertion(rid, chip)["error"] == gate.replay_bug_report(rid, entities=[7], from_tick=0)["error"] == "TOO_LARGE"


def test_reports_are_compared_with_the_walls_and_without_the_crowd(gate, tmp_path, monkeypatch):
    """What makes two reports look alike is what their recordings break: they are looked at in the same way."""
    s = sit(cave(tmp_path))
    s.step(5)
    assert similar.clues(s.game, s.make_report("", "r1"), [{"name": "stuck", "assertion": STUCK}])["broken"] == ["stuck"]
    rep = gate._load_report(crowded(gate))
    monkeypatch.setattr(R, "MOST_ENTITIES", 1000)
    out = similar.clues(gate.G(), rep, [{"name": "scored", "assertion": {"kind": "always", "pred": {"cmp": [path("e:2.score"), ">", 0]}}}])
    assert out["replayed"] and out["broken"] == ["scored"]


@pytest.mark.parametrize("older", [False, True])
def test_the_code_from_before_leaves_the_crowd_out_too(gate, tmp_path, monkeypatch, older):
    """The replay on the code as it was at the start, in its own process; code that cannot leave a kind out has them all."""
    rid, old = crowded(gate), tmp_path / "orig"
    shutil.copytree(ROOT / "dive", old / "dive", ignore=server._NOT_COPIED)
    (old / "games" / "table").mkdir(parents=True)
    (old / "games" / "__init__.py").touch()
    (old / "games" / "table" / "__init__.py").write_text(
        f"import sys\nfrom pathlib import Path\nsys.path.append({str(Path(__file__).parent)!r})\nfrom test_every_kind import table\n"
        "game = table(Path(__file__).parent)\ngame._linted = True\n", encoding="utf-8")
    recorder = old / "dive" / "recorder.py"
    text, n = re.subn(r"(?m)^MOST_ENTITIES = .*$", f"MOST_ENTITIES = {10**6 if older else 1000}", recorder.read_text(encoding="utf-8"))
    assert n == 1
    if older:
        text += "\n\n_of_now = replay\n\n\ndef replay(report, *, game=None, extra_ticks=0):\n    return _of_now(report, game=game, extra_ticks=extra_ticks)\n"
    recorder.write_text(text, encoding="utf-8")
    monkeypatch.setattr(gate, "_ORIG_ROOT", old)
    monkeypatch.setattr(R, "build_id", lambda *a: "")      # (this game has no folder in either of the two)
    out = PRE_CHANGE(gate._load_report(rid), {"kind": "never", "range": FEW, "pred": {"cmp": [path("e:2.score"), "<", 0]}}, 0)
    assert out.get("pass") is True, out


# --------------------------------------------------------------- the gateway's tools
FIVE = {"kind": "eventually", "range": FEW, "pred": {"event": "played", "where": {"card": 5}}}


def test_a_check_leaves_out_the_run_that_is_too_large_and_names_it(gate, monkeypatch):
    rid = crowded(gate)
    rule = {"kind": "eventually", "range": FEW, "pred": {"any": "chip", "pred": {"cmp": [path("$e.x"), ">", 50]}}}
    monkeypatch.setattr(R, "MOST_ENTITIES", 8000)       # (the inputs played twice make twice as many chips)
    out = gate.check_assertion_robustness(rid, rule)
    runs = {r["run"]: r for r in out["runs"]}
    assert [n for n, r in runs.items() if r["pass"] is None] == ["twice"] and "TOO_LARGE" in runs["twice"]["left_out"]
    assert runs["original"]["pass"] and runs["jitter3"]["pass"] and runs["idle"]["pass"] is False
    assert "robust" in out["verdict"] and "every perturbed run" not in out["verdict"] and out["verdict"].count("twice") == 1
    monkeypatch.setattr(R, "MOST_ENTITIES", 1000)
    assert gate.check_assertion_robustness(rid, rule)["error"] == "TOO_LARGE", "the recording itself cannot be looked at"
    monkeypatch.setattr(R, "MOST_ENTITIES", 1_000_000)
    out = gate.check_assertion_robustness(rid, rule)
    assert all("left_out" not in r for r in out["runs"]) and "every perturbed run" in out["verdict"]


def test_no_run_that_was_looked_at_is_not_robust(gate, monkeypatch):
    rid = crowded(gate)
    rule = {"kind": "eventually", "range": FEW, "pred": {"any": "chip", "pred": {"cmp": [path("$e.x"), ">", 50]}}}
    for most in range(4900, 5400, 5):       # (as many as the recording itself needs, and no more)
        monkeypatch.setattr(R, "MOST_ENTITIES", most)
        if gate.evaluate_assertion(rid, rule)["ok"]:
            break
    out = gate.check_assertion_robustness(rid, rule)
    assert {r["run"]: r["pass"] for r in out["runs"]} == {"original": True, "jitter1": None, "jitter2": None, "jitter3": None, "twice": None, "idle": False}, most
    assert out["verdict"].startswith("not checked")


def deck(tmp_path, empty="stop"):
    """Cards are drawn from the hand. When there is none the rules stop with an error (as those in Rust do, or with one
    of Python's own), do nothing, or leave a number there."""
    g = table(tmp_path)

    @g.command("draw")
    def draw(w, c):
        if w.g["hand"]:
            w.g["hand"] = w.g["hand"][1:]
        elif empty == "stop":
            raise RM.RemoteError("runtime error (panic): draw from an empty deck")
        elif empty == "own":
            w.g["hand"].pop()
        elif empty == "number":
            w.g["hand"] = 0
    return g


def drawn(gate, cards):
    """A report after so many draws, one every twenty ticks."""
    w = gate.create_world("table")["world_id"]
    for _ in range(cards):
        gate.dispatch_action(w, "draw", entity_id=1)
        gate.step_simulation(w, 20)
    return gate.dump_bug_report(w, "x")["report_id"]


HAND = {"kind": "always", "range": FEW, "pred": {"cmp": [{"fn": "len", "arg": path("world.hand")}, ">=", 0]}}


@pytest.mark.parametrize("empty,left_out,why", [("stop", "RULES_FAILED: runtime error (panic): draw from an empty deck", "which is a bug of theirs"),
                                                ("own", "RULES_FAILED: IndexError: pop from empty list", "which is a bug of theirs"),
                                                ("number", "BAD_ASSERTION: ", "it cannot be judged there")])
def test_a_run_that_cannot_be_judged_is_named_and_the_others_are_told(gate, tmp_path, monkeypatch, empty, left_out, why):
    """Three of four cards are drawn: the same inputs once more ask for two that are not there."""
    in_use(gate, monkeypatch, deck(tmp_path, empty))
    out = gate.check_assertion_robustness(drawn(gate, 3), HAND)
    runs = {r["run"]: r for r in out["runs"]}
    assert {n: r["pass"] for n, r in runs.items()} == {"original": True, "jitter1": True, "jitter2": True, "jitter3": True, "twice": None, "idle": True}
    assert runs["twice"]["left_out"].startswith(left_out)
    assert out["verdict"].endswith(f"{why}: twice") and "too much changes" not in out["verdict"]
    # what the recording itself does not allow is an error, as before
    assert gate.check_assertion_robustness(drawn(gate, 5), HAND, extra_ticks=1)["error"] == left_out.split(":")[0]


@pytest.mark.parametrize("empty,why", [("stop", "empty deck"), ("own", "pop from empty list")])
def test_a_test_of_a_crash_plays_the_crash(gate, tmp_path, monkeypatch, empty, why):
    """The command the rules died on is in the report, at the tick after its last one: up to there all is well."""
    in_use(gate, monkeypatch, deck(tmp_path, empty))
    fine, rid = drawn(gate, 2), drawn(gate, 5)
    rep = gate._load_report(rid)
    assert rep["failed_ticks"] == 1 and rep["input_history"][-1]["tick"] == rep["trigger_tick"] and "failed_ticks" not in gate._load_report(fine)
    for ask in (lambda r, **k: gate.evaluate_assertion(r, HAND, **k), gate.replay_bug_report, lambda r, **k: gate.check_assertion_robustness(r, HAND, **k)):
        assert "extra_ticks 1" in ask(rid)["not_reached"] and "not_reached" not in ask(fine)
        assert ask(rid, extra_ticks=1)["error"] == "RULES_FAILED"
    # (one of an older engine has the text alone, and one older than that nothing but the command they died on)
    for name, without in (("r8", ("failed_ticks", "input_history")), ("r9", ("failed_ticks", "failed"))):
        gate._save_report({**{k: v for k, v in rep.items() if k not in without}, "id": name})
    assert [(r["id"], r.get("rules_failed")) for r in gate.list_bug_reports()["reports"]] == [(fine, None), (rid, True), ("r8", True), ("r9", True)]
    assert gate.promote_to_regression(rid, HAND, "empty")["error"] == "RULES_FAILED" and not gate.REGRESSION.exists()

    in_use(gate, monkeypatch, deck(tmp_path, "nothing"))        # mended
    out = gate.promote_to_regression(rid, HAND, "empty")
    assert out["ok"] and out["extra_ticks"] == 1 and "extra_ticks" not in gate.promote_to_regression(fine, HAND, "fine")
    assert gate.run_regression_suite()["passed"] == ["empty", "fine"] and "not_reached" not in gate.evaluate_assertion(rid, HAND, extra_ticks=1)
    in_use(gate, monkeypatch, deck(tmp_path, empty))            # and broken again
    file = gate.REGRESSION / "empty.json"
    test = json.loads(file.read_text(encoding="utf-8"))
    assert test["extra_ticks"] == 1
    del test["report"]["failed_ticks"], test["at_first"]
    for text in (file.read_text(encoding="utf-8"), json.dumps({**test, "extra_ticks": 0})):     # (the second as an older engine kept it)
        file.write_text(text, encoding="utf-8")
        out = gate.run_regression_suite()
        assert out["passed"] == ["fine"] and [(f["test"], why in f["error"]) for f in out["failed"]] == [("empty", True)]


def test_of_rules_that_failed_beside_the_ticks_no_ticks_are_asked_for(gate, tmp_path, monkeypatch):
    """They ended while the window asked them for a drawing: the list tells of it, and no replay comes to it."""
    in_use(gate, monkeypatch, deck(tmp_path))
    rid = drawn(gate, 2)
    why = 'right after this moment, asked for "draw", the rules failed: it ended (a replay of the ticks does not show it: look at Game::draw)'
    gate._save_report({**gate._load_report(rid), "id": "r9", "failed": why, "failed_ticks": 0})
    assert [(r["id"], r.get("rules_failed")) for r in gate.list_bug_reports()["reports"]] == [(rid, None), ("r9", True)]
    assert "not_reached" not in gate.evaluate_assertion("r9", HAND) and gate.promote_to_regression("r9", HAND, "still") == {"ok": True, "test": "still"}


def test_a_test_of_a_crash_is_looked_at_for_as_long_as_was_asked(gate, tmp_path, monkeypatch):
    """Hundreds of ticks at once were to run when the rules failed, and of a crowd so many cannot be looked at. Who asks
    for a few gets those; the crash is played all the same."""
    in_use(gate, monkeypatch, deck(tmp_path))
    rep = gate._load_report(drawn(gate, 5))
    *before, last = rep["input_history"]
    late = dict(rep, id="r9", failed_ticks=200, input_history=[*before, dict(last, tick=last["tick"] + 150)])
    gate._save_report(late)
    assert gate.evaluate_assertion("r9", HAND, extra_ticks=2)["pass"], "up to there all is well"
    assert gate.promote_to_regression("r9", HAND, "late", extra_ticks=2)["error"] == "RULES_FAILED"
    in_use(gate, monkeypatch, deck(tmp_path, "nothing"))        # mended
    assert gate.promote_to_regression("r9", HAND, "late", extra_ticks=2) == {"ok": True, "test": "late"}
    assert gate.run_regression_suite()["passed"] == ["late"]
    for asked, ticks in ((2, 2), (0, 200), (300, 300)):
        assert gate._judge_test(late, HAND, asked)["evaluated_ticks"] == [0, rep["trigger_tick"] + ticks - 1]
    in_use(gate, monkeypatch, deck(tmp_path))                   # and broken again
    assert [f["test"] for f in gate.run_regression_suite()["failed"]] == ["late"]


def test_how_far_a_report_must_be_played_to_see_the_failure(tmp_path):
    def rep(*ticks, **more):
        return {"trigger_tick": 100, "input_history": [{"tick": t, "cmd": {}} for t in ticks], **more}
    assert [R.ticks_to_failure(rep(*ticks)) for ticks in ((), (3, 99), (3, 100), (3, 100, 124))] == [0, 0, 1, 25]
    assert R.ticks_to_failure({"trigger_tick": 100}) == 0, "one that holds no commands does not cost the list of all reports"
    assert R.ticks_to_failure(rep(3, failed_ticks=25)) == R.ticks_to_failure(rep(3, 100, failed_ticks=25)) == 25, "what was written goes before what the commands say"
    text = "right after this moment, within 600 tick(s), the rules failed: 7 of 5 (replay with extra_ticks 600 to see it)"
    assert R.ticks_to_failure(rep(3, 100, failed=text)) == 600, "and so does what the text says, where the number was not yet kept"
    # (a game in Rust runs many ticks at once: they failed in one of these, or in one that is known)
    for e, ticks in ((RuntimeError("stopped"), 25), (RM.Crashed("stopped", 7), 8)):
        s = sit(table(tmp_path))
        s._fail(0, [], 25, e)
        made = s.make_report("", "r1")
        assert made["failed_ticks"] == ticks and f"extra_ticks {ticks} " in made["failed"]


def test_rules_that_die_while_they_check_a_command_fail_its_test(gate, monkeypatch):
    """That command is left out and the play goes on, so nothing breaks the rule: it is a crash all the same."""
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    rule = {"kind": "always", "range": FEW, "pred": {"contains": [path("world.hand"), 3]}}
    assert gate.promote_to_regression(rid, rule, "check")["ok"] and gate.run_regression_suite()["passed"] == ["check"]
    takes = gate.G().validate_command
    monkeypatch.setattr(gate.G(), "validate_command", lambda c, ids: hunt.PANIC + ": index out of bounds" if c["type"] == "play" else takes(c, ids))
    assert gate.evaluate_assertion(rid, rule)["replay"]["rules_failed"].startswith("tick 10: the rules stopped")
    out = gate.replay_bug_report(rid)
    assert out["rules_failed"].startswith("tick 10") and (out["reproduced"], out["divergence_tick"]) == (False, 10), "without that command it is another play"
    gate._save_report({**gate._load_report(rid), "id": "r9", "trigger_tick": 10, "state_hashes": []})
    out = gate.replay_bug_report("r9", extra_ticks=1)
    assert out["reproduced"] is True and "reproduced_note" not in out, "the last command there is: no state to compare, but it crashed again"
    assert gate.promote_to_regression(rid, rule, "check") == gate.check_assertion_robustness(rid, rule)
    assert gate.check_assertion_robustness(rid, rule)["error"] == "RULES_FAILED"
    out = gate.run_regression_suite()
    assert out["passed"] == [] and out["failed"][0]["test"] == "check" and "index out of bounds" in out["failed"][0]["error"]
    # in a perturbed run it is no pass either
    monkeypatch.setattr(gate.G(), "validate_command", lambda c, ids: hunt.PANIC + ": index out of bounds" if c.get("card") == 99 else takes(c, ids))
    perturbed = gate._perturbed
    monkeypatch.setattr(gate, "_perturbed", lambda rep: [
        (n, json.loads(json.dumps(v).replace('"card": 5', '"card": 99')) if n == "twice" else v) for n, v in perturbed(rep)])
    runs = {r["run"]: r for r in gate.check_assertion_robustness(rid, rule)["runs"]}
    assert runs["original"]["pass"] and runs["jitter1"]["pass"] and runs["twice"]["pass"] is None and "RULES_FAILED: tick 10" in runs["twice"]["left_out"]


def test_an_after_that_the_end_cut_short_says_how_many_ticks_are_missing(gate):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
    gate.step_simulation(w, 20)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    rule = {"kind": "after", "range": FEW, "when": {"event": "played"}, "pred": {"cmp": [{"ticks_since": "played"}, "==", 40]}, "within": 40}
    out = gate.evaluate_assertion(rid, rule)
    assert out["pass"] is False and "ends at tick 29, 21 tick(s) before" in out["cut_off"] and "21 more extra_ticks" in out["cut_off"]
    assert "21 more extra_ticks" in gate.promote_to_regression(rid, rule, "waits")["hint"]
    assert "21 more extra_ticks" in gate.check_assertion_robustness(rid, rule)["runs"][0]["cut_off"]
    assert "1 more extra_ticks" in gate.evaluate_assertion(rid, rule, extra_ticks=20)["cut_off"]
    assert gate.evaluate_assertion(rid, rule, extra_ticks=21)["pass"] and gate.promote_to_regression(rid, rule, "waits", extra_ticks=21)["ok"]
    out = gate.evaluate_assertion(rid, {**rule, "within": 19})
    assert out["pass"] is False and "cut_off" not in out, "all of its ticks are there: it is broken"


@pytest.mark.parametrize("wait,after", [(50, 2000), (0, 2000), (50, 60), (0, 60), (0, 30)])
def test_a_replay_begins_with_the_state_before_the_command(gate, wait, after):
    """What a command did is seen beside what was there before: also when it came at the very beginning, or on
    the first tick of the last second. The game names no fields: the hand is no entity's, and is shown."""
    w = gate.create_world("table")["world_id"]
    if wait:
        gate.step_simulation(w, wait)
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
    gate.step_simulation(w, after)
    rid = gate.dump_bug_report(w, "the five is still there")["report_id"]
    out = gate.replay_bug_report(rid)
    assert [(r["t"], r["world"]) for r in out["trace"] if "world" in r] == [(wait - 1, {"hand": [3, 5, 5, 8]}), (wait, {"hand": [3, 5, 8]})]
    assert out["trace"][0]["t"] == wait - 1 and f"tick {wait}" in out["note"] and out["reproduced"] is True
    assert "played" in [e["type"] for e in out["events"]]
    # who asks for ticks gets those
    out = gate.replay_bug_report(rid, from_tick=wait, to_tick=wait + 1, fields=["world.hand"])
    assert [r["t"] for r in out["trace"]] == [wait, wait + 1] and "note" not in out


def test_a_field_of_sand_does_not_fill_the_answer(gate, tmp_path, monkeypatch):
    """What changes of the state is shown beside the player, but not thousands of numbers in every row."""
    def sandy(player):
        g = table(tmp_path)
        g.global_state(sand=[0] * 3000, grains=0)

        @g.system("timers")
        def fall(w):
            w.g["sand"][w.tick] = 1
            w.g["grains"] += 1
            for e in w.query("seat"):
                e["score"] = w.tick
                if not player:
                    w.despawn(e["id"])
        in_use(gate, monkeypatch, g)
        w = gate.create_world("table")["world_id"]
        gate.step_simulation(w, 100)
        return gate.dump_bug_report(w, "x")["report_id"]
    rid = sandy(player=True)
    out = gate.replay_bug_report(rid)
    assert out["trace"][-1]["1"] == {"score": 99} and out["trace"][-1]["world"] == {"grains": 100}
    assert "world.sand" in out["fields_left_out"] and len(json.dumps(out)) < 10_000
    out = gate.replay_bug_report(rid, fields=["world.sand.60"])
    assert [(r["t"], r["world"]["sand.60"]) for r in out["trace"] if "world" in r] == [(40, 0), (60, 1)] and "fields_left_out" not in out
    out = gate.replay_bug_report(sandy(player=False))
    assert len(out["trace"][-1]["world"]["sand"]) == 3000 and "fields_left_out" not in out, "nobody is there: the state is all there is to show"


def report_of(gate, monkeypatch, g, ticks=100, **command):
    """A play of the seats, with one command at tick 10."""
    in_use(gate, monkeypatch, g)
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    if command:
        gate.dispatch_action(w, command.pop("type"), command, entity_id=1)
    gate.step_simulation(w, ticks - 10)
    return gate.dump_bug_report(w, "x")["report_id"]


def test_a_trace_nobody_chose_goes_into_an_answer(gate, tmp_path, monkeypatch):
    """A Life whose board is in the globals, and two snakes whose bodies are their own: all of it in every row.
    What is too long for one row (dust, skin) is named."""
    life, snake = table(tmp_path), table(tmp_path)
    life.global_state(dust=[0] * 9000, cells=[0] * 4096, gold=0)

    @life.system("timers")
    def live(w):
        for e in w.query("seat"):
            w.despawn(e["id"])
        w.g["dust"][w.tick] = w.g["cells"][w.tick] = 1
        w.g["gold"] = w.tick // 70

    @snake.system("timers")
    def crawl(w):
        for e in w.query("seat"):
            body = e.get("body") or [[n, 0] for n in range(200)]
            e["skin"] = [w.tick] * 3000
            e["body"] = [[body[0][0] + 1, 0], *body[:-1]]
    out = gate.replay_bug_report(report_of(gate, monkeypatch, life))
    assert [r["t"] for r in out["trace"]] == [40, 99] and out["trace_truncated"] and "58 from tick 41 to 98" in out["rows_left_out"]
    assert len(json.dumps(out)) < 30_000 and len(out["trace"][1]["world"]["cells"]) == 4096 and out["fields_left_out"].startswith("world.dust: ")
    assert out["trace"][1]["world"]["gold"] == 1, "what changed in between, too"
    rid = report_of(gate, monkeypatch, snake, 1000, type="play", card=5)
    for more, first in (({}, 9), ({"from_tick": 100}, 100)):       # (the first: from the last command on)
        out = gate.replay_bug_report(rid, **more)
        ts = [r["t"] for r in out["trace"]]
        assert ts[0] == first and ts[-1] == 999 and 4 < len(ts) < 20 and 15_000 < len(json.dumps(out)) < 35_000
        assert len(out["trace"][-1]["2"]["body"]) == 200 and "too long an answer" in out["rows_left_out"] and out["fields_left_out"].startswith("skin: ")
    whole = gate.replay_bug_report(rid, fields=["body"], from_tick=940)
    assert len(whole["trace"]) == 60 and not whole["trace_truncated"], "who asks for a field gets it"


@pytest.mark.parametrize("parts", [lambda i, t: 3 if i == 1 else 2000, lambda i, t: 60 * max(0, t - 40)])
def test_what_is_too_long_for_two_rows_is_named(gate, tmp_path, monkeypatch, parts):
    """The first row and the last one are shown in any case: not a body that is long in one of two snakes, or in the end."""
    g = table(tmp_path)

    @g.system("timers")
    def crawl(w):
        for e in w.query("seat"):
            e["x"] += 1
            e["body"] = [[w.tick, n] for n in range(parts(e["id"], w.tick))]
    rid = report_of(gate, monkeypatch, g)
    out = gate.replay_bug_report(rid)
    assert out["trace"][-1] == {"t": 99, "1": {"x": 100}, "2": {"x": 100}} and out["fields_left_out"].startswith("body: ") and len(json.dumps(out)) < 10_000
    # what the game itself names is not shown at any length either; one tick alone has the room of two
    g.config["trace_fields"] = ["body", "x"]
    assert gate.replay_bug_report(rid) == out
    assert len(gate.replay_bug_report(rid, from_tick=60, to_tick=60)["trace"][0]["2"]["body"]) == parts(2, 60)


def test_what_changed_in_the_gap_has_its_room_too(gate, tmp_path, monkeypatch):
    """A board that is the state's: the row after the gap gives it as the last move in the gap left it."""
    g = table(tmp_path)
    g.global_state(cells=[0] * 1900)

    @g.system("timers")
    def live(w):
        for e in w.query("seat"):
            w.despawn(e["id"])
        if w.tick < 60:
            w.g["cells"][w.tick] = 1
    rid = report_of(gate, monkeypatch, g)
    out = gate.replay_bug_report(rid)
    rows = {r["t"]: r for r in out["trace"]}
    assert list(rows) == [40, 41, 42, 43, 96, 97, 98, 99] and len(json.dumps(out)) < gate.TRACE_MOST
    assert rows[96]["world"]["cells"][59] == 1 and "world" not in rows[97]
    assert [r["t"] for r in gate.replay_bug_report(rid, max_rows=6)["trace"]] == [40, 41, 42, 97, 98, 99], "who wants six rows gets no more"


def test_of_a_long_wait_the_moments_are_counted_in_which_something_changed(gate, tmp_path, monkeypatch):
    g = table(tmp_path)

    @g.system("timers")
    def grow(w):
        for e in w.query("seat"):
            if w.tick % 100 == 0:
                e["body"] = [[w.tick, n] for n in range(400)]
    out = gate.replay_bug_report(report_of(gate, monkeypatch, g, 1000, type="play", card=5))
    assert [r["t"] for r in out["trace"]] == [9, 10, 999] and out["rows_left_out"].startswith("10 from tick 11 to 900: ")


def test_a_letter_of_any_alphabet_counts_as_one(gate, tmp_path, monkeypatch):
    """A story with nobody in it, in Korean: written with escapes its page would be six times as long."""
    g, page = table(tmp_path), "가" * 3000
    g.global_state(page="")

    @g.system("timers")
    def turn(w):
        for e in w.query("seat"):
            w.despawn(e["id"])
        w.g["page"] = f"{w.tick // 50}{page}"
    out = gate.replay_bug_report(report_of(gate, monkeypatch, g))
    assert [r["world"]["page"][0] for r in out["trace"] if "world" in r] == ["0", "1"] and not {"fields_left_out", "rows_left_out"} & set(out)
    still = judge(g, frames_of([[seat(1)]] * 9, page=page[:1500]), "never", {"cmp": [{"streak": "world.page"}, ">", 8]})
    assert len(still["witness"]) == 4 and "witness_cut" in still, "as many pages as go into the room"


def test_a_board_is_sent_in_one_line(gate, tmp_path, monkeypatch):
    """An answer that is given as an object the SDK writes with every number on a line of its own."""
    g = table(tmp_path)
    g.global_state(cells=[0] * 4096)

    @g.system("timers")
    def live(w):
        for e in w.query("seat"):
            w.despawn(e["id"])
        w.g["cells"][w.tick] = 1
    rid = report_of(gate, monkeypatch, g)
    empty = {"kind": "never", "range": FEW, "pred": {"cmp": [{"fn": "len", "arg": path("world.cells")}, ">", 0]}}
    for name, args in (("replay_bug_report", {"report_id": rid}), ("evaluate_assertion", {"report_id": rid, "assertion": empty})):
        (told,) = asyncio.run(gate.mcp.call_tool(name, args)).content
        assert json.loads(told.text) == getattr(gate, name)(**args) and 10_000 < len(told.text) < gate.TRACE_MOST
    tool = {t.name: t for t in asyncio.run(gate.mcp.list_tools())}["replay_bug_report"]
    assert tool.description == gate.replay_bug_report.__doc__ and "max_rows" in tool.input_schema["properties"] and tool.output_schema is None


@pytest.mark.parametrize("whose", ["seat", "nobody"])
def test_what_changes_beyond_the_eighth_name_is_named(gate, tmp_path, monkeypatch, whose):
    g, names = table(tmp_path), [f"n{i}" for i in range(11)]
    g.global_state(**dict.fromkeys(names, 0) if whose == "nobody" else {})

    @g.system("timers")
    def count(w):
        for e in w.query("seat"):
            if whose == "nobody":
                w.despawn(e["id"])
        for one in [w.g] if whose == "nobody" else w.query("seat"):
            one.update({n: one.get(n, 0) + 1 for n in names})
    out = gate.replay_bug_report(report_of(gate, monkeypatch, g))
    shown = out["trace"][-1]["world" if whose == "nobody" else "1"]
    assert list(shown) == names[:8] and out["fields_left_out"].split(":")[0].replace("world.", "") == "n8, n9, n10"


@pytest.mark.parametrize("body_stays", [False, True])
@pytest.mark.parametrize("who", [1, 2])
def test_who_died_before_the_report_is_in_the_trace(gate, tmp_path, monkeypatch, who, body_stays):
    """A game gives the player a new entity after a death: the report is of that one, and the question of the other."""
    g = table(tmp_path)

    @g.system("timers")
    def run(w):
        if w.tick == 60:
            w.entities[who]["alive"] = False
            if not body_stays:
                w.despawn(who)
        if w.tick == 80:
            w.spawn("seat")
        for e in w.query("seat"):
            e["x"] += e["alive"]
            e["score"] = e["id"]
    rid = report_of(gate, monkeypatch, g)
    out = gate.replay_bug_report(rid)
    rows = {r["t"]: r for r in out["trace"]}
    assert set(rows[40]) == {"t", "1", "2", "3"} and rows[59][str(who)]["x"] == 60 and rows[99]["3"]["x"] == 20
    assert "score" not in rows[99]["3"], "each has its own, and it never changed"
    assert (rows[99][str(who)] or {}).get("alive", False) is False
    assert set(gate.replay_bug_report(rid, entities=[3])["trace"][0]) == {"t", "3"}, "who names somebody gets that one"
    assert set(gate.replay_bug_report(rid, from_tick=70)["trace"][0]) == {"t", "3", str(3 - who)}, "a body that lay there all that time takes no place"
    # what was pointed at is what the report is about, and where nobody died nobody is added
    gate._save_report(dict(gate._load_report(rid), focus_entities=[3 - who]))
    assert set(gate.replay_bug_report(rid, to_tick=59)["trace"][0]) == {"t", str(3 - who)}
    assert set(gate.replay_bug_report(rid)["trace"][0]) == {"t", "1", "2"}


def test_of_a_squad_that_fell_four_are_shown(gate, tmp_path, monkeypatch):
    """Of the players only: a guard who falls with them is not one."""
    g = table(tmp_path)
    g.prefab("guard", components={"seat": {}})

    @g.system("timers")
    def fight(w):
        if w.tick == 5:
            for kind in ["guard"] + ["seat"] * 7:
                w.spawn(kind)
        if w.tick == 70:
            for e in w.query()[1:]:
                w.despawn(e["id"])
        for e in w.query("seat"):
            e["x"] += 1
    assert list(gate.replay_bug_report(report_of(gate, monkeypatch, g))["trace"][0]) == ["t", "1", "2", "4", "5", "6"]


def test_what_is_held_is_shown(gate, tmp_path, monkeypatch):
    """Held keys are a global `input` in one game, and in another each player has its own."""
    g, own = table(tmp_path), table(tmp_path)
    g.global_state(input={"move": 0})

    @g.command("move", dir=int)
    def move(w, c):
        w.g["input"]["move"] = c["dir"]

    @own.system("timers")
    def hold(w):
        for e in w.query("seat"):
            e["input"] = {"move": e["id"]}
    rid = report_of(gate, monkeypatch, g, type="move", dir=1)
    for held in ("input.move", "world.input.move"):
        out = gate.replay_bug_report(rid, fields=["x", held, "input.fire"])
        assert [(r["t"], r["world"]["input.move"]) for r in out["trace"] if "input.move" in r.get("world", {})] == [(9, 0), (10, 1)]
        assert out["trace"][-1]["1"] == {"x": 0} and out["no_value"] == ["input.fire"]
    assert gate.replay_bug_report(rid, fields=["input"])["trace"][0]["world"] == {"input": {"move": 0}}
    out = gate.replay_bug_report(report_of(gate, monkeypatch, own, 50), fields=["input.move"])
    assert out["trace"][-1] == {"t": 49, "1": {"input.move": 1}, "2": {"input.move": 2}} and "no_value" not in out


def test_several_boards_do_not_fill_the_answer_either(gate, tmp_path, monkeypatch):
    g = table(tmp_path)
    names = [f"board{n}" for n in range(6)]
    g.global_state(**{n: [0] * 1500 for n in names})

    @g.system("timers")
    def fall(w):
        if w.tick == 90:
            for n in names:
                w.g[n][0] += 1
    out = gate.replay_bug_report(report_of(gate, monkeypatch, g))
    assert len(json.dumps(out)) < 3 * gate.TRACE_CHARS and out["fields_left_out"].count("board") >= 4


def test_the_moved_commands_are_moved_and_all_of_them_are_played(gate):
    ticks = [10, 30, 50, 70, 90, 99]
    rep = {"keyframe_tick": 0, "trigger_tick": 100, "input_history": [{"tick": t, "cmd": {"n": n}} for n, t in enumerate(ticks)]}
    runs = {n: r for n, r in gate._perturbed(rep) if n.startswith("jitter")}
    news = {n: [c["tick"] for c in r["input_history"]] for n, r in runs.items()}
    assert len(runs) == 3 and all(new != ticks for new in news.values()) and len({tuple(new) for new in news.values()}) == 3
    assert any(new[-1] >= 100 for new in news.values()), "one goes past the end of the recording"
    assert all(new[-1] < runs[n]["trigger_tick"] for n, new in news.items()), "and is played all the same"


def test_moved_commands_keep_apart_what_was_apart(gate, tmp_path, monkeypatch):
    """The rules can refuse a command until the one before it has taken effect."""
    ticks, together = [10, 11, 12, 12, 13, 14, 14, 14, 15, 40], 0
    rep = {"keyframe_tick": 9, "trigger_tick": 60, "input_history": [{"tick": t, "cmd": {"n": n}} for n, t in enumerate(ticks)]}
    for name, run in gate._perturbed(rep):
        new = [r["tick"] for r in run["input_history"]]
        assert [r["cmd"]["n"] for r in run["input_history"]] == [*range(10)] * {"twice": 2, "idle": 0}.get(name, 1) and new == sorted(new)
        if name.startswith("jitter"):
            pairs = list(zip(itertools.pairwise(new), itertools.pairwise(ticks)))
            assert new[0] >= 9 and all(a < b for (a, b), (s, t) in pairs if s != t), (ticks, new)
            together += sum(a == b for a, b in itertools.pairwise(new))
    assert together, "those of one tick can still come on one"

    g = table(tmp_path)
    g.global_state(called=False)

    @g.command("call")
    def call(w, c):
        w.g["called"] = True

    @g.system("timers")
    def come(w):
        if w.g["called"]:
            w.spawn("seat")
            w.g["called"] = False
    in_use(gate, monkeypatch, g)
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 20)
    gate.dispatch_action(w, "call", entity_id=1)
    gate.step_simulation(w, 1)
    assert "error" not in gate.dispatch_action(w, "play", {"card": 5}, entity_id=3)
    gate.step_simulation(w, 30)
    out = gate.check_assertion_robustness(gate.dump_bug_report(w, "x")["report_id"], FIVE)
    assert {r["run"]: (r["pass"], r.get("refused")) for r in out["runs"] if r["run"].startswith("jitter")} == {f"jitter{n}": (True, None) for n in (1, 2, 3)}


def test_a_name_that_holds_the_test_of_another_report_is_refused(gate):
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
    gate.step_simulation(w, 10)
    first = gate.dump_bug_report(w, "x")["report_id"]
    gate.step_simulation(w, 10)
    second = gate.dump_bug_report(w, "y")["report_id"]
    file = gate.REGRESSION / "mine.json"
    fine = {"kind": "always", "range": FEW, "pred": {"contains": [path("world.hand"), 3]}}
    assert gate.promote_to_regression(first, FIVE, "mine")["ok"] and gate.promote_to_regression(first, fine, "mine")["ok"], "a better assertion for the same report"
    kept = file.read_text(encoding="utf-8")
    assert json.loads(kept)["assertion"] == fine
    out = gate.promote_to_regression(second, fine, "mine")
    assert out["error"] == "NAME_TAKEN" and f"report {first}" in out["hint"] and "table" in out["hint"] and file.read_text(encoding="utf-8") == kept
    # a home holds the tests of several games, each with a report of this number
    theirs = json.loads(kept)
    theirs["report"]["game"] = "swarm"
    for text, whose in ((json.dumps(theirs), "swarm"), ("{}", "unknown"), ("no test", "unknown")):
        file.write_text(text, encoding="utf-8")
        out = gate.promote_to_regression(first, fine, "mine")
        assert out["error"] == "NAME_TAKEN" and whose in out["hint"] and file.read_text(encoding="utf-8") == text
    # the numbers of reports begin anew when the folder is emptied: this one is another
    again = json.loads(kept)
    again["report"]["trigger_tick"] += 5
    file.write_text(json.dumps(again), encoding="utf-8")
    assert gate.promote_to_regression(first, fine, "mine")["error"] == "NAME_TAKEN"


def jumper(tmp_path, bug=False, command="jump", **needs):
    """Who jumps lands after forty ticks. With the bug that takes the score below nothing."""
    g = table(tmp_path)

    @g.command(command, **needs)
    def jump(w, c):
        w.entities[c["entity"]]["x"] = 40

    @g.system("timers")
    def fall(w):
        for e in w.query("seat"):
            e["x"] = max(0, e["x"] - 1)
            if bug and e["x"] == 1:
                e["score"] = -1
    return g


def test_a_test_that_no_longer_tests_is_doubtful(gate, tmp_path, monkeypatch):
    """The mistake is back, but the command of the recording has another name now, or a new part: nobody jumps in it."""
    in_use(gate, monkeypatch, jumper(tmp_path, bug=True))
    w = gate.create_world("table")["world_id"]
    for _ in range(3):
        gate.dispatch_action(w, "jump", entity_id=1)
        gate.step_simulation(w, 60)
    rid = gate.dump_bug_report(w, "the score fell below nothing")["report_id"]
    rule = {"kind": "never", "range": FEW, "pred": {"cmp": [path("player.score"), "<", 0]}}
    assert gate.promote_to_regression(rid, rule, "no_minus")["error"] == "ASSERTION_FAILS"

    def suite(**rules):
        in_use(gate, monkeypatch, jumper(tmp_path, **rules))
        out = gate.run_regression_suite()
        return out["passed"], [f["test"] for f in out["failed"]], out.get("doubtful")
    in_use(gate, monkeypatch, jumper(tmp_path))
    assert gate.promote_to_regression(rid, rule, "no_minus") == {"ok": True, "test": "no_minus"}
    assert suite() == (["no_minus"], [], None) and suite(bug=True) == ([], ["no_minus"], None)
    file = gate.REGRESSION / "no_minus.json"
    test = json.loads(file.read_text(encoding="utf-8"))
    assert test.pop("at_first") == {"refused": 0, "no_value": [], "no_event": []}
    for text in (file.read_text(encoding="utf-8"), json.dumps(test)):       # (the second as an older engine kept it)
        file.write_text(text, encoding="utf-8")
        for changed in ({"command": "leap"}, {"power": int}):
            passed, failed, (d,) = suite(bug=True, **changed)
            assert passed == failed == [] and d["test"] == "no_minus" and "refuse 3 of 3" in d["why"] and "no_minus.json" in d["do"]
    # or the rules have no such field any more, and read the recording's state without it
    test["report"]["keyframe_state"] = json.loads(json.dumps(test["report"]["keyframe_state"]).replace('"score"', '"points"'))
    file.write_text(json.dumps(test), encoding="utf-8")
    passed, failed, (d,) = suite()
    assert passed == failed == [] and "player.score" in d["why"] and "refuse" not in d["why"]


def test_a_test_whose_event_has_another_name_now_is_doubtful(gate, tmp_path, monkeypatch):
    """The mistake is back, and what the rules wait for is called something else: neither is broken by it."""
    def suite(bug=False, jumped="jumped", hard="hard"):
        g = jumper(tmp_path)

        @g.command("jump")
        def jump(w, c):
            w.entities[c["entity"]]["x"] = 40
            w.emit(jumped, c["entity"])

        @g.system("timers")
        def land(w):
            for e in w.query("seat"):
                if e["x"] == 1:
                    w.emit("landed", e["id"], **{hard: bug})
        in_use(gate, monkeypatch, g)
        out = gate.run_regression_suite()
        return out["passed"], [f["test"] for f in out["failed"]], {d["test"]: d["why"] for d in out.get("doubtful", ())}
    suite()
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "jump", entity_id=1)
    gate.step_simulation(w, 80)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    softly = {"event": "landed", "where": {"hard": False}}
    for name, rule in (("lands", {"kind": "after", "when": {"event": "jumped"}, "within": 50, "pred": softly}),
                       ("never_hard", {"kind": "never", "pred": {"event": "landed", "where": {"hard": True}}}),
                       ("nobody_dies", {"kind": "never", "pred": {"event": "died"}})):
        assert gate.promote_to_regression(rid, {**rule, "range": FEW}, name)["ok"]
    assert suite() == (["lands", "never_hard", "nobody_dies"], [], {}), "what never was is not gone"
    assert suite(bug=True) == (["nobody_dies"], ["lands", "never_hard"], {})
    passed, failed, why = suite(bug=True, jumped="leaped", hard="rough")
    assert (passed, failed, set(why)) == (["nobody_dies"], [], {"lands", "never_hard"}) and "jumped" in why["lands"] and "landed.hard" in why["never_hard"]
    # of the events of one that was kept before that was written down nothing is known
    file = gate.REGRESSION / "nobody_dies.json"
    test = json.loads(file.read_text(encoding="utf-8"))
    del test["at_first"]["no_event"]
    file.write_text(json.dumps(test), encoding="utf-8")
    assert suite()[0] == ["lands", "never_hard", "nobody_dies"]


def test_a_test_whose_command_the_mended_rules_refuse_is_a_good_one(gate, tmp_path, monkeypatch):
    """The mistake was that a card could be played that nobody holds. That it is refused now is what the test is for."""
    def cards(mended):
        g = table(tmp_path)
        g.global_state(owed=0)

        @g.command("cheat", card=int)
        def cheat(w, c):
            w.g["owed"] += 1
        takes = g.validate_command
        if mended:
            g.validate_command = lambda c, ids: "that card is not in the hand" if c["type"] == "cheat" else takes(c, ids)
        return g
    rid = report_of(gate, monkeypatch, cards(False), 30, type="cheat", card=77)
    rule = {"kind": "never", "range": FEW, "pred": {"cmp": [path("world.owed"), ">", 0]}}
    assert gate.evaluate_assertion(rid, rule)["pass"] is False
    in_use(gate, monkeypatch, cards(True))
    assert gate.promote_to_regression(rid, rule, "no_foreign_card") == {"ok": True, "test": "no_foreign_card", "refused": "1 of 1"}
    assert gate.run_regression_suite() == {"ok": True, "passed": ["no_foreign_card"], "failed": []}


def test_a_file_that_cannot_be_read_does_not_cost_the_others(gate, monkeypatch):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    fine = {"kind": "always", "range": FEW, "pred": {"contains": [path("world.hand"), 3]}}
    assert gate.promote_to_regression(rid, fine, "fine")["ok"]
    for name, text in (("bare", '{"report": {"game": "table"}}'), ("empty", ""), ("half", '{"name": "half", "rep'), ("list", "[]"), ("notes", '{"note": 1}')):
        (gate.REGRESSION / f"{name}.json").write_text(text, encoding="utf-8")
    out = gate.run_regression_suite()
    assert out["passed"] == ["fine"] and [f["test"] for f in out["failed"]] == ["bare", "empty", "half", "list", "notes"]
    assert all(re.match(r"\w+Error: .", f["error"]) for f in out["failed"]), out["failed"]
    # and one that is cut short while it is written leaves the one before it as it was
    kept = (gate.REGRESSION / "fine.json").read_text(encoding="utf-8")

    def cut(*_):
        raise OSError("the power went")
    with monkeypatch.context() as m, pytest.raises(OSError, match="power"):
        m.setattr(gate.os, "replace", cut)
        gate.promote_to_regression(rid, {**fine, "kind": "eventually"}, "fine")
    assert (gate.REGRESSION / "fine.json").read_text(encoding="utf-8") == kept and gate.run_regression_suite()["passed"] == ["fine"]


@pytest.mark.parametrize("wrong", [
    {"kind": "count", "pred": {"cmp": [path("player.score"), ">=", 0]}}, {"kind": "after", "pred": {"event": "played"}},
    {"kind": "never", "pred": {"cmp": [path("player.kind"), ">", 0]}}, {"kind": "never", "pred": {"cmp": [path("player.score"), ">"]}},
    {"kind": "never", "range": {"from": "trigger-ten"}, "pred": {"event": "played"}}, {"kind": "never", "pred": {"nonsense": 1}}])
def test_a_mistake_in_an_assertion_is_not_the_reports(gate, wrong):
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    said = gate.evaluate_assertion(rid, wrong)
    assert said["error"] == "BAD_ASSERTION" and gate.promote_to_regression(rid, wrong, "x") == said
    assert gate.promote_to_regression("r999", wrong, "x")["error"] == "REPORT_NOT_FOUND"


def test_what_a_long_answer_leaves_out_is_counted(gate):
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "noise", {"n": 10}, entity_id=1)
    gate.step_simulation(w, 40)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    for more in ({}, {"from_tick": 0, "to_tick": 39}):
        out = gate.replay_bug_report(rid, **more)
        clicks = [e for e in out["events"] if e["type"] == "click"]
        assert len(out["events"]) == 100 and out["events_left_out"] + 100 >= 400 and clicks[-1]["tick"] == 39, "the first and the last of them"
    assert "events_left_out" not in gate.replay_bug_report(rid, from_tick=30, to_tick=32)
    # (of the tick before the command only the state is shown)
    gate.dispatch_action(w, "noise", {"n": 1}, entity_id=1)
    gate.step_simulation(w, 60)
    events = gate.replay_bug_report(gate.dump_bug_report(w, "x")["report_id"])["events"]
    assert [e["tick"] for e in events] == list(range(40, 100))
    gate._save_report(dict(gate._load_report(rid), build_id="older", input_history=[
        {"tick": n, "src": "ai", "cmd": {"type": "no_longer"}} for n in range(30)]))
    out = gate.replay_bug_report(rid)
    assert len(out["refused"]) == 20 and out["refused_total"] == 30


def test_a_report_that_cannot_be_written_leaves_no_empty_one_behind(gate, monkeypatch):
    w = gate.create_world("table")["world_id"]
    with monkeypatch.context() as m:
        m.setattr(os, "replace", lambda *_: (_ for _ in ()).throw(OSError(28, "No space left on device")))
        with pytest.raises(OSError):
            gate.dump_bug_report(w, "x")
    assert list(gate.REPORTS.iterdir()) == [] and gate.dump_bug_report(w, "x")["report_id"] == "r001"


def test_a_long_value_of_an_event_is_shown_by_its_beginning(gate, monkeypatch):
    """A hand that is dealt, or a board that is said with every move. And a command that is refused."""
    w = gate.create_world("table")["world_id"]
    gate.step_simulation(w, 70)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    again, board = gate._play_again, [[n, n] for n in range(5000)]

    def dealt(*a, **k):
        res = again(*a, **k)
        for f in res.frames:
            f["events"] = [{"type": "dealt", "tick": f["tick"], "board": board}] if f["tick"] in (30, 40) else []
        return res
    monkeypatch.setattr(gate, "_play_again", dealt)
    out = gate.replay_bug_report(rid)
    assert [e["tick"] for e in out["events"]] == [30, 40] and len(json.dumps(out)) < 9000
    assert all(e["board"].startswith("[[0,0],[1,1],") and e["board"].endswith("... (5000 in all)") for e in out["events"])
    assert "one event has it whole" in out["events_cut"]
    out = gate.replay_bug_report(rid, from_tick=40, to_tick=40)
    assert out["events"][0]["board"] == board and "events_cut" not in out
    gate._save_report(dict(gate._load_report(rid), build_id="older", input_history=[
        {"tick": 5, "src": "ai", "cmd": {"type": "no_longer", "path": board}}]))
    (gone,) = gate.replay_bug_report(rid, from_tick=0, to_tick=2)["refused"]
    assert gone["cmd"]["type"] == "no_longer" and gone["cmd"]["path"].endswith("... (5000 in all)")


def test_without_a_specification_the_games_events_are_no_invention(gate, tmp_path, monkeypatch):
    monkeypatch.setattr(gate, "HOME", tmp_path)
    monkeypatch.setattr(gate, "VARIANT", "d")
    w = gate.create_world("table")["world_id"]
    gate.dispatch_action(w, "play", {"card": 5}, entity_id=1)
    gate.step_simulation(w, 10)
    rid = gate.dump_bug_report(w, "x")["report_id"]
    out = gate.check_assertion_robustness(rid, FIVE)
    assert "unspecified_names" not in out and out["verdict"].startswith("robust")
    counted = {**FIVE, "pred": {"and": [FIVE["pred"], {"cmp": [{"count_events": "played"}, ">", 0]}, {"cmp": [{"ticks_since": "played"}, ">=", 0]}]}}
    assert gate._unspecified_names(counted) == []
    assert gate._unspecified_names({**FIVE, "pred": {"cmp": [path("player.combo"), ">", 1]}}) == ["combo"], "a field is known from the game itself"
    # with one, it is the specification that names them
    (tmp_path / "docs").mkdir()
    (tmp_path / "docs" / "spec.md").write_text("A card that is laid down.", encoding="utf-8")
    assert gate.check_assertion_robustness(rid, FIVE)["unspecified_names"] == ["played"]
    (tmp_path / "docs" / "spec.md").write_text("`played` (card)", encoding="utf-8")
    assert "unspecified_names" not in gate.check_assertion_robustness(rid, FIVE)
    # (a note beside it in the system's own encoding: its names are read, and the tool does not fail)
    (tmp_path / "docs" / "note.md").write_bytes("카드의 `combo`".encode("cp949"))
    assert gate._unspecified_names({**FIVE, "pred": {"cmp": [path("player.combo"), ">", 1]}}) == []


def test_a_name_inside_a_value_is_no_invention_where_the_game_declared_it(gate, tmp_path, monkeypatch):
    """Objects in lists, lists in objects: what the game began with is known, and what is new in it is named."""
    monkeypatch.setattr(gate, "HOME", tmp_path)
    monkeypatch.setattr(gate, "_ORIG_ROOT", None)
    g = table(tmp_path)
    g.component("own", stats={"mana": 1})
    g.prefab("mage", components={"own": {}}, tags=["controllable"])
    g.global_state(deck=[{"suit": "hearts"}], later=[], units={"red": {"n": 1, "morale": 5}}, empty={}, input={"move": 0})
    in_use(gate, monkeypatch, g)
    monkeypatch.delitem(gate._NAMES, "table")
    monkeypatch.setitem(gate._DECLARED, "table", {})
    gate._take_up()

    def named(p):
        defined, asked = ({"cmp": [x, "==", 1]} for x in ({"use": "it"}, path(p)))
        names = gate._unspecified_names({"kind": "never", "define": {"it": path(p)}, "pred": {"and": [defined]}})
        assert gate._unspecified_names({"kind": "never", "pred": {"and": [asked]}}) == names, p
        return names
    for known in ("world.deck.0.suit", "world.units.red.morale", "world.purse.gold", "world.hand.0", "world.input.move", "world.later.0.suit", "world.empty.x",
                  "player.stats.mana"):
        assert named(known) == [], known
    for new, name in (("world.combo", "combo"), ("world.purse.silver", "silver"), ("world.units.red.my_flag", "my_flag"), ("world.deck.0.my_mark", "my_mark"),
                      ("world.units.blue.n", "blue"), ("player.my_timer", "my_timer")):
        assert named(new) == [name], new


def test_the_games_events_are_no_invention_in_a_define_either(gate, tmp_path, monkeypatch):
    monkeypatch.setattr(gate, "HOME", tmp_path)
    rule = {"kind": "never", "range": FEW, "define": {"just_played": {"cmp": [{"ticks_since": "played"}, "<", 5]}}, "pred": {"use": "just_played"}}
    assert gate._unspecified_names(rule) == []
    assert "played" in AL.names_used(rule), "with a specification it is that which names them"
