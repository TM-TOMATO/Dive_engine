"""Delve, Dive Engine's second game (M1 E4): rules, determinism, record/replay and the MCP gateway.

The game lives only in games/delve/; nothing under dive/ was changed to build it.
"""

import json
import os
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path

from dive import World, load_game, recorder
from dive.assertions import evaluate
from dive.lint import check_game
from games.delve import consts as C

G = load_game("delve")
ROOT = Path(__file__).resolve().parent.parent
LEVEL = ROOT / "games" / "delve" / "levels" / "delve_1.txt"


def lv(text: str):
    return G.parse_scene('{"name": "t"}\n---\n' + text.strip("\n"), "t")


def world(text: str, seed: int = 0) -> World:
    return World(G, lv(text), seed)


def run(w: World, ticks: int, cmds=None) -> list[dict]:
    events = list(w.step(cmds or []))
    for _ in range(ticks - 1):
        events += w.step([])
    return events


def P(w):
    return w.entities[w.controllable()[0]]


def first(w, kind):
    return w.query(kind=kind)[0]


def move(dx, dy):
    return [{"type": "move", "dx": dx, "dy": dy}]


ATTACK = [{"type": "attack", "pressed": True}]
RELEASE = [{"type": "attack", "pressed": False}]


# ---------------------------------------------------------------- movement
def test_axis_and_diagonal_speed():
    w = world("#######\n#.....#\n#..P..#\n#.....#\n#######")
    x, y = P(w)["x"], P(w)["y"]
    run(w, 1, move(1, 0))
    assert (P(w)["x"] - x, P(w)["y"] - y) == (C.SPEED, 0)
    x, y = P(w)["x"], P(w)["y"]
    run(w, 1, move(-1, 1))
    assert (P(w)["x"] - x, P(w)["y"] - y) == (-C.DIAG, C.DIAG)


def test_walls_block():
    w = world("#####\n#P..#\n#####")
    run(w, 120, move(1, -1))
    p = P(w)
    assert p["x"] + p["w"] == 4 * C.TILE and p["y"] == C.TILE


def test_facing_keeps_held_direction():
    w = world("#######\n#..P..#\n#######")
    assert (P(w)["face_x"], P(w)["face_y"]) == (0, 1)
    run(w, 1, move(1, 0))
    assert (P(w)["face_x"], P(w)["face_y"]) == (1, 0)
    run(w, 1, move(1, 1))  # right still held: keep facing right
    assert (P(w)["face_x"], P(w)["face_y"]) == (1, 0)
    run(w, 1, move(0, 1))
    assert (P(w)["face_x"], P(w)["face_y"]) == (0, 1)
    run(w, 1, move(0, 0))  # standing still keeps the last facing
    assert (P(w)["face_x"], P(w)["face_y"]) == (0, 1)


# ------------------------------------------------------------------- sword
def test_one_hit_per_swing_and_cooldown():
    w = world("########\n#.PS...#\n########")
    s = first(w, "slime")
    s["stun"] = 10 ** 6  # hold it still: this test is about the sword
    run(w, 1, move(1, 0))
    run(w, 1, move(0, 0))
    ev = run(w, C.SWING_TICKS + 2, ATTACK)
    assert [e["type"] for e in ev].count("swing") == 1
    assert [e["type"] for e in ev].count("enemy_hit") == 1 and s["hp"] == C.SLIME_HP - 1
    ev = run(w, 2, RELEASE) + run(w, 1, ATTACK)  # pressed again inside the cooldown: dropped
    assert "swing" not in [e["type"] for e in ev]
    run(w, C.SWING_COOLDOWN, RELEASE)
    ev = run(w, 3, ATTACK)
    assert [e["type"] for e in ev] .count("swing") == 1 and not s["alive"]
    assert "enemy_killed" in [e["type"] for e in ev]


def test_holding_attack_swings_once():
    w = world("#######\n#..P..#\n#######")
    ev = run(w, 200, ATTACK)
    assert [e["type"] for e in ev].count("swing") == 1


def test_hit_slime_is_knocked_away_and_stunned():
    w = world("########\n#.PS...#\n########")
    s = first(w, "slime")
    run(w, 1, move(1, 0))
    x0 = s["x"]
    run(w, 1, move(0, 0) + ATTACK)
    assert s["stun"] > 0
    run(w, 4)
    assert s["x"] > x0


# ------------------------------------------------------- damage and death
def test_contact_damage_invulnerability_and_knockback():
    w = world("#########\n#...P...#\n#.......#\n#########")
    p, s = P(w), None
    s = w.spawn("slime", x=p["x"] + 4 * C.SUB, y=p["y"], w=C.S_W, h=C.S_H, stun=10 ** 6)
    ev = run(w, 1)
    assert [e["type"] for e in ev] == ["player_damaged"] and p["hp"] == C.MAX_HP - 1
    assert p["vx"] < 0  # pushed away from the slime (it is to the right)
    ev = run(w, C.INVULN - 2)
    assert "player_damaged" not in [e["type"] for e in ev]


def test_pit_returns_to_last_safe_spot():
    w = world("#######\n#P.o..#\n#######")
    w.step(move(1, 0))
    for _ in range(60):
        falls = [e for e in w.step([]) if e["type"] == "fell_in_pit"]
        if falls:
            break
    assert falls and falls[0]["hp"] == C.MAX_HP - 1
    p = P(w)
    assert (p["x"] + p["w"] - 1) // C.TILE < 3  # back on a spot that does not touch the pit
    assert p["invuln"] == C.INVULN - 1  # timers already ran this tick


def test_death_and_respawn():
    w = world("#######\n#P.o..#\n#######")
    P(w)["hp"] = 1
    ev = run(w, 40, move(1, 0))
    assert [e for e in ev if e["type"] == "player_died"][0]["cause"] == "pit"
    ev = run(w, C.RESPAWN_DELAY + 2, move(0, 0))
    p = P(w)
    assert "respawned" in [e["type"] for e in ev] and p["alive"] and p["hp"] == C.MAX_HP
    assert (p["x"], p["y"]) == (p["spawn_x"], p["spawn_y"]) and p["deaths"] == 1


# ------------------------------------------------------ items and the exit
def test_door_needs_key_then_exit_completes():
    w = world("#########\n#P..D..E#\n#########")
    run(w, 90, move(1, 0))
    p, d = P(w), first(w, "door")
    assert d["alive"] and p["x"] + p["w"] <= d["x"]  # locked: blocked
    w = world("#########\n#Pk.D..E#\n#########")
    ev = run(w, 120, move(1, 0))
    types = [e["type"] for e in ev]
    assert types.index("key_collected") < types.index("door_opened") < types.index("level_complete")
    assert P(w)["keys"] == 0 and w.g["completed"] and types.count("level_complete") == 1


def test_doors_block_slimes():
    w = world("##########\n#P.#.SD..#\n##########")
    s = first(w, "slime")
    for _ in range(600):
        w.step([])
        assert s["x"] + s["w"] <= first(w, "door")["x"]


def test_heart_only_when_hurt_and_gems():
    w = world("########\n#Phg...#\n########")
    ev = run(w, 60, move(1, 0))
    types = [e["type"] for e in ev]
    assert "heart_collected" not in types and "gem_collected" in types
    assert len(w.query(kind="heart")) == 1 and P(w)["gems"] == 1
    P(w)["hp"] = 2
    ev = run(w, 90, move(-1, 0))
    assert "heart_collected" in [e["type"] for e in ev] and P(w)["hp"] == 3


# ------------------------------------------------------------------ slimes
def test_wandering_slimes_never_walk_into_pits():
    text = ("###########\n#P#.......#\n###.ooooo.#\n#...o.S.o.#\n#...o...o.#\n"
            "#...ooooo.#\n#...S.....#\n###########")
    w = world(text, seed=3)
    ev = run(w, 3000)
    assert "enemy_fell" not in [e["type"] for e in ev]
    assert all(s["alive"] for s in w.query(kind="slime"))
    moved = {e["id"]: (e["x"], e["y"]) for e in w.query(kind="slime")}
    assert moved != {e["id"]: (e["x"], e["y"]) for e in world(text, seed=3).query(kind="slime")}


def test_slime_chases_when_close():
    w = world("##########\n#P....S..#\n##########")
    s = first(w, "slime")
    x0 = s["x"]
    ev = run(w, 30)
    assert "slime_noticed" in [e["type"] for e in ev] and s["chasing"] and s["x"] < x0


# ------------------------------------------------- determinism and replay
def _random_play(seed: int, ticks: int):
    from dive.rng import Pcg32
    r = Pcg32(seed + 100)
    sc = G.parse_scene(LEVEL.read_text(encoding="utf-8"), "delve_1")
    ses = recorder.Session(G, sc, seed)
    for _ in range(ticks):
        if r.below(10) == 0:
            ses.dispatch({"type": "move", "dx": r.below(3) - 1, "dy": r.below(3) - 1})
        if r.below(8) == 0:
            ses.dispatch({"type": "attack", "pressed": r.below(2) == 0})
        ses.step(1)
    return ses


def test_lint_clean():
    errors, warnings = check_game(ROOT / "games" / "delve")
    assert errors == []
    assert all("game.py" in w and "'/'" in w for w in warnings) and len(warnings) == 1  # _px (display only)


def test_same_inputs_same_hash_and_seed_matters():
    a, b = _random_play(7, 900), _random_play(7, 900)
    assert a.world.state_hash() == b.world.state_hash()
    assert _random_play(8, 900).world.state_hash() != a.world.state_hash()


def test_report_replays_exactly():
    ses = _random_play(11, 1500)
    rep = ses.make_report("test", "r001")
    assert rep["game"] == "delve"
    res = recorder.replay(json.loads(json.dumps(rep)))  # game comes from the report
    assert res.same_build and res.hashes_checked > 0 and res.divergence_tick is None
    assert res.world.state_hash() == ses.world.state_hash()
    snap = World.from_snapshot(G, ses.scene, ses.world.snapshot())
    assert snap.state_hash() == ses.world.state_hash()


def test_assertion_dsl_on_delve():
    ses = _random_play(5, 1200)
    rep = ses.make_report("test", "r001")
    res = recorder.replay(rep, game=G)
    never_in_wall = {"kind": "never", "range": {"from": "keyframe", "to": "end"},
                     "pred": {"overlaps_solid": "player"}}
    hp_bounded = {"kind": "always", "range": {"from": "keyframe", "to": "end"},
                  "pred": {"cmp": [{"path": "player.hp"}, "<=", C.MAX_HP]}}
    for a in (never_in_wall, hp_bounded):
        out = evaluate(a, res.frames, ses.scene, rep["trigger_tick"], G)
        assert out["pass"], out


def test_random_play_reaches_the_rules():
    """Smoke check that long random play exercises combat and never breaks the walls."""
    seen = Counter()
    for seed in range(4):
        ses = _random_play(seed, 3000)
        seen.update(e["type"] for e in ses.event_log)
        p = P(ses.world)
        assert 0 <= p["hp"] <= C.MAX_HP
    assert seen["swing"] and seen["slime_noticed"] and seen["player_damaged"]


def test_delve_1_can_be_cleared():
    """A waypoint autopilot (key -> door -> middle room -> exit, swinging as it goes) clears the
    level on several seeds: the shipped level is playable from start to exit."""
    sc = G.parse_scene(LEVEL.read_text(encoding="utf-8"), "delve_1")
    route = [(3, 5), (4, 3), (8, 3), (11, 3), (11, 5), (10, 6), (10, 9), (18, 9), (18, 10)]
    for seed in range(5):
        ses = recorder.Session(G, sc, seed)
        w, i, last = ses.world, 0, None
        for t in range(2400):
            p = P(w)
            if p["alive"]:
                gx, gy = route[i][0] * C.TILE + C.TILE // 2, route[i][1] * C.TILE + C.TILE // 2
                cx, cy = p["x"] + p["w"] // 2, p["y"] + p["h"] // 2
                d = ((gx - cx > 200) - (gx - cx < -200), (gy - cy > 200) - (gy - cy < -200))
                if d == (0, 0) and i < len(route) - 1:
                    i += 1
                if d != last:
                    ses.dispatch({"type": "move", "dx": d[0], "dy": d[1]})
                    last = d
            ses.dispatch({"type": "attack", "pressed": t % 12 < 6})
            ses.step(1)
            if w.g["completed"]:
                break
        types = [e["type"] for e in ses.event_log]
        assert w.g["completed"], (seed, Counter(types))
        assert types.index("key_collected") < types.index("door_opened") < types.index("level_complete")


# ------------------------------------------------------------- MCP gateway
GATEWAY_SCRIPT = r"""
import json
from dive.gateway import server as D
out = {"levels": D.list_levels()["levels"], "help": D.dispatch_action.__doc__ or ""}
w = D.create_world("delve_1", seed=2)["world_id"]
out["bad"] = D.dispatch_action(w, "jump", {"pressed": True}).get("error")
assert D.dispatch_action(w, "move", {"dx": 1, "dy": 1})["ok"]
s = D.step_simulation(w, 30)
out["player"] = s["player"]
out["obs"] = D.observe_surroundings(w)
out["kinds"] = sorted({e["kind"] for e in D.query_entities(w)["entities"]})
rid = D.dump_bug_report(w, "gateway test")["report_id"]
r = D.replay_bug_report(rid)
out["reproduced"] = r["reproduced"]
a = {"kind": "never", "range": {"from": "keyframe", "to": "end"}, "pred": {"overlaps_solid": "player"}}
out["eval"] = D.evaluate_assertion(rid, a)["pass"]
rob = D.check_assertion_robustness(rid, a)
out["robust"] = rob["ok"] and all(x["pass"] for x in rob["runs"])
print(json.dumps(out))
"""


def test_gateway_runs_delve(tmp_path):
    shutil.copytree(ROOT / "games" / "delve" / "levels", tmp_path / "levels")
    env = dict(os.environ, DIVE_GAME="delve", DIVE_HOME=str(tmp_path), PYTHONPATH=str(ROOT))
    env.pop("TILERUN_HOME", None)
    r = subprocess.run([sys.executable, "-c", GATEWAY_SCRIPT], capture_output=True, text=True,
                       env=env, cwd=tmp_path, encoding="utf-8")
    assert r.returncode == 0, r.stderr[-3000:]
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert out["levels"] == ["delve_1"]
    assert out["bad"] == "BAD_COMMAND"
    assert out["player"]["kind"] == "player" and "hp" in out["player"]
    assert "S=slime" in out["obs"]["legend"] and out["obs"]["self"]["kind"] == "player"
    assert {"player", "slime", "door", "key", "gem", "heart", "exit"} <= set(out["kinds"])
    assert out["reproduced"] and out["eval"] and out["robust"]
