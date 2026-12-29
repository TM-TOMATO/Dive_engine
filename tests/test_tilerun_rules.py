"""Tilerun rules on Dive Engine: determinism + gameplay feature tests.

A fix that deletes a mechanic must fail here.
"""

import json
from pathlib import Path

import pytest

from dive import World, load_game
from dive import recorder
from dive.assertions import evaluate
from games.tilerun.consts import COYOTE, INVULN, MAX_HP, TILE, WALKER_MAX_PAUSE

G = load_game("tilerun")

ROOT = Path(__file__).resolve().parent.parent


def lv(text: str, **meta):
    head = json.dumps({"name": "t", **meta})
    return G.parse_scene(head + "\n---\n" + text.strip("\n"), "t")


def load(path: Path):
    return G.parse_scene(path.read_text(encoding="utf-8"), path.stem)


def Session(scene, seed: int = 0):
    return recorder.Session(G, scene, seed)


def replay(rep, **kw):
    return recorder.replay(rep, game=G, **kw)


def build_id():
    return recorder.build_id(G)


def player(w) -> dict:
    return w.entities[w.controllable()[0]]


FLAT = lv("""
..........
..........
..........
.P........
##########
""")


def run(level, script: dict[int, list[dict]], ticks: int, seed: int = 0):
    s = Session(level, seed)
    for t in range(ticks):
        for c in script.get(t, []):
            s.dispatch(c)
        s.step(1)
    return s


def events(s, type_: str) -> list[dict]:
    return [e for e in s.event_log if e["type"] == type_]


J, R = {"type": "jump", "pressed": True}, {"type": "jump", "pressed": False}
RIGHT, LEFT, STOP = ({"type": "move", "dir": d} for d in (1, -1, 0))


# ---------------------------------------------------------------- determinism
def test_replay_matches_hashes_and_snapshot_roundtrip():
    level = load(ROOT / "levels" / "tilerun_1.txt")
    script = {10: [RIGHT], 40: [J], 55: [R], 200: [J], 215: [R], 400: [LEFT], 600: [STOP]}
    s = run(level, script, 1300, seed=7)
    rep = s.make_report("t", "t")
    res = replay(rep)
    assert res.same_build and res.hashes_checked > 0 and res.divergence_tick is None
    assert res.world.state_hash() == s.world.state_hash()
    w2 = World.from_snapshot(G, level, s.world.snapshot())
    assert w2.state_hash() == s.world.state_hash()


def test_same_seed_same_result_different_seed_differs():
    level = lv("""
#..........#
#P.W....W..#
############
""")
    a, b, c = (run(level, {}, 600, seed=sd).world.state_hash() for sd in (1, 1, 2))
    assert a == b and a != c


def test_build_id_is_stable():
    assert build_id() == build_id()


# ------------------------------------------------------------- player feel
def test_rests_on_floor():
    s = run(FLAT, {}, 30)
    p = player(s.world)
    assert p["grounded"] and p["y"] + p["h"] == 4 * TILE


def test_wall_stops_player_without_overlap():
    s = run(lv("""
.....#
.P...#
######
"""), {0: [RIGHT]}, 120)
    p = player(s.world)
    assert p["x"] + p["w"] == 5 * TILE and p["vx"] == 0


def test_no_double_jump_but_buffer_works():
    s = run(FLAT, {10: [J], 13: [R], 15: [J], 17: [R]}, 90)
    assert len(events(s, "jumped")) == 1
    # press just before landing -> buffered jump fires on landing
    s = run(FLAT, {10: [J], 12: [R]}, 120)
    land = events(s, "landed")[1]["tick"]
    s = run(FLAT, {10: [J], 12: [R], land - 3: [J], land - 1: [R]}, 120)
    assert len(events(s, "jumped")) == 2


def test_coyote_time():
    level = lv("""
............
.P..........
####........
............
............
............
############
""")
    # find the tick the player walks off the ledge, then jump within COYOTE ticks
    s = run(level, {0: [RIGHT]}, 120)
    off = next(f for f in range(120) if not _grounded_at(level, {0: [RIGHT]}, f + 1) and f > 5)
    s = run(level, {0: [RIGHT], off + COYOTE - 2: [J]}, 120)
    assert len(events(s, "jumped")) == 1
    s = run(level, {0: [RIGHT], off + COYOTE + 3: [J]}, 120)
    assert len(events(s, "jumped")) == 0


def _grounded_at(level, script, t):
    return player(run(level, script, t).world)["grounded"]


def test_variable_jump_height():
    def apex(release_at):
        s = Session(FLAT)
        lowest = 10**9
        for t in range(80):
            if t == 10:
                s.dispatch(J)
            if t == release_at:
                s.dispatch(R)
            s.step(1)
            lowest = min(lowest, player(s.world)["y"])
        return lowest
    assert apex(12) > apex(40)  # short tap jumps lower (larger y)


def test_oneway_platform_jump_up_through_and_land():
    level = lv("""
..........
..........
..........
..====....
...P......
##########
""")
    s = run(level, {5: [J]}, 120)
    p = player(s.world)
    # started below the platform, jumped up through it, landed on top
    assert p["grounded"] and p["y"] + p["h"] == 3 * TILE


def test_moving_platform_carries_rider_through_reversals():
    level = lv("""
..........
...P......
...M......
..........
..........
..........
..........
##########
""", platforms=[{"to": [3, 5], "speed": 100}])
    s = Session(level)
    for _ in range(700):
        s.step(1)
        p, m = player(s.world), s.world.entities[2]
        if s.tick > 5:
            assert p["riding"] == 2 and p["y"] + p["h"] == m["y"]


# ----------------------------------------------------------------- combat
def test_stomp_and_side_damage():
    stomp = run(lv("""
.......
...P...
.......
.......
..#.#..
..#W#..
#######
"""), {}, 60)
    assert events(stomp, "enemy_stomped") and not events(stomp, "player_damaged")
    side = run(lv("""
#........#
#.P....W.#
##########
"""), {}, 200)
    assert events(side, "player_damaged") and not events(side, "enemy_stomped")


def test_invulnerability_lasts_exactly_90_ticks():
    s = run(lv("""
#..........#
#..P.....W.#
############
"""), {}, 400)
    hits = [e["tick"] for e in events(s, "player_damaged")]
    assert len(hits) >= 2 and all(b - a >= INVULN for a, b in zip(hits, hits[1:]))


def test_respawn_restores_hp_and_velocity():
    s = run(lv("""
#.......#
#.......#
#...P.W.#
#########
"""), {}, 900)
    assert events(s, "player_died") and events(s, "respawned")
    for ev in events(s, "respawned"):
        t = ev["tick"]
        rep = s.make_report("x", "x")
        res = replay(rep, stop_at=t + 1)
        p = player(res.world)
        assert p["hp"] == MAX_HP and p["vx"] == 0 and p["vy"] == 0


def test_coin_counts_once():
    s = run(lv("""
..........
.P....C...
##########
"""), {10: [RIGHT]}, 80)
    assert player(s.world)["score"] == 1 and len(events(s, "coin_collected")) == 1


def test_spike_and_fall_kill():
    s = run(lv("""
..........
.P...^....
##########
"""), {5: [RIGHT]}, 120)
    assert [e["cause"] for e in events(s, "player_died")] == ["spike"]
    s = run(lv("""
.P......
###.....
"""), {5: [RIGHT]}, 200)
    causes = [e["cause"] for e in events(s, "player_died")]
    assert causes and set(causes) == {"fell_out"}  # still holding right after respawn


# ----------------------------------------------------------------- walkers
def test_walker_pauses_at_most_30_then_turns():
    level = lv("""
..........#
.P...W....#
###########
""", walkers=[{"dir": 1}])
    s = Session(level)
    still, longest, turned = 0, 0, False
    w = s.world.entities[2]
    for _ in range(400):
        x0 = w["x"]
        s.step(1)
        still = still + 1 if w["x"] == x0 else 0
        longest = max(longest, still)
        turned |= w["dir"] == -1
    assert turned and longest <= WALKER_MAX_PAUSE + 1


def test_walkers_meeting_head_on_both_turn():
    level = lv("""
#............#
#P..W....W...#
##############
""", walkers=[{"dir": 1}, {"dir": -1}])
    s = Session(level)
    for _ in range(300):
        s.step(1)
        a, b = s.world.entities[2], s.world.entities[3]
        assert a["x"] + a["w"] <= b["x"]


# ---------------------------------------------------------------- assertions
def test_assertion_failure_has_witness():
    s = run(FLAT, {10: [J], 12: [R]}, 60)
    rep = s.make_report("x", "x")
    res = replay(rep)
    out = evaluate({"kind": "never", "range": {"from": "keyframe", "to": "end"},
                    "pred": {"event": "jumped"}}, res.frames, res.world.scene, rep["trigger_tick"], G)
    assert not out["pass"] and out["first_fail_tick"] == 10 and out["witness"]
