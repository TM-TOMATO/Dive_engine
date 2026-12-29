"""M1 E5: the kernel has room for 3D. A toy module with real-number 3-axis positions
(dive/modules/physics3d.py + scene3d.py, game games/hop3d/) records, replays, evaluates
assertions and runs behind the MCP gateway with no 3D code in the kernel itself."""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from dive import World, load_game, recorder
from dive.assertions import evaluate
from dive.lint import check_game
from dive.modules.physics3d import EPS, overlap3
import importlib

H = importlib.import_module("games.hop3d.game")  # the module (the package exports the Game)

G = load_game("hop3d")
ROOT = Path(__file__).resolve().parent.parent
LEVEL = ROOT / "games" / "hop3d" / "levels" / "hop_1.json"
SCENE = G.parse_scene(LEVEL.read_text(encoding="utf-8"), "hop_1")


def scene(*ents):
    return G.parse_scene(json.dumps({"name": "t", "entities": list(ents)}), "t")


def P(w):
    return w.entities[w.controllable()[0]]


FLOOR = {"kind": "block", "x": -5.0, "y": -1.0, "z": -5.0, "w": 20.0, "h": 1.0, "d": 10.0}


def autopilot(seed: int = 0, ticks: int = 900) -> recorder.Session:
    """Walk +x, jump the gap and the step; clears hop_1."""
    ses = recorder.Session(G, SCENE, seed)
    w = ses.world
    ses.dispatch({"type": "move", "dx": 1, "dz": 0})
    for _ in range(ticks):
        p = P(w)
        want = p["grounded"] and (4.6 < p["x"] < 6.0 or 8.7 < p["x"] < 9.6)
        if want != w.g["input"]["jump"]:
            ses.dispatch({"type": "jump", "pressed": want})
        ses.step(1)
        if w.g["completed"]:
            break
    return ses


# --------------------------------------------------------------- the module
def test_positions_are_real_numbers_and_lint_is_clean():
    w = World(G, SCENE)
    w.step([{"type": "move", "dx": 1, "dz": 1}])
    p = P(w)
    assert all(isinstance(p[k], float) for k in ("x", "y", "z", "vx", "vz"))
    assert abs(p["vx"] - H.DIAG) < 1e-12 and p["z"] != 1.7
    assert G.config["integer_only"] is False  # physics3d turns the integer-only warnings off
    assert check_game(ROOT / "games" / "hop3d", G.config["integer_only"]) == ([], [])


def test_scene_errors_are_reported():
    for bad, msg in (("{", "not valid JSON"), ('{"entities": []}', "exactly 1 player"),
                     ('{"entities": [{"kind": "tree"}]}', "unknown kind"),
                     ('{"entities": [{"kind": "player", "hp": 3}]}', "unknown field")):
        try:
            G.parse_scene(bad, "t")
        except ValueError as e:
            assert msg in str(e)
        else:
            raise AssertionError(bad)


def test_walls_stop_flush_on_every_axis():
    wall_x = {"kind": "block", "x": 2.0, "y": 0.0, "z": -1.0, "w": 1.0, "h": 3.0, "d": 3.0}
    wall_z = {"kind": "block", "x": -2.0, "y": 0.0, "z": 2.0, "w": 5.0, "h": 3.0, "d": 1.0}
    w = World(G, scene({"kind": "player", "x": 0.0, "y": 0.0, "z": 0.0}, FLOOR, wall_x, wall_z))
    for _ in range(120):
        w.step([{"type": "move", "dx": 1, "dz": 1}] if w.tick == 0 else [])
    p = P(w)
    assert abs(p["x"] + p["w"] - 2.0) < EPS and abs(p["z"] + p["d"] - 2.0) < EPS
    assert p["vx"] == 0.0 and p["vz"] == 0.0
    assert not any(overlap3(p, b) for b in w.query(kind="block"))


def test_gravity_landing_and_jump_arc():
    w = World(G, scene({"kind": "player", "x": 0.0, "y": 3.0, "z": 0.0}, FLOOR))
    ev = []
    for _ in range(60):
        ev += w.step([])
    p = P(w)
    assert p["grounded"] and p["y"] == 0.0 and [e["type"] for e in ev] == ["landed"]
    w.step([{"type": "jump", "pressed": True}])
    top = 0.0
    for _ in range(60):
        w.step([])
        top = max(top, P(w)["y"])
    assert 1.5 < top < 2.5 and P(w)["grounded"]


def test_falling_off_respawns():
    w = World(G, scene({"kind": "player", "x": 0.0, "y": 0.0, "z": 0.0}))
    ev = []
    for _ in range(120):
        ev += w.step([])
    assert "fell_off" in [e["type"] for e in ev] and P(w)["falls"] >= 1


def test_hop_1_can_be_cleared():
    ses = autopilot()
    types = [e["type"] for e in ses.event_log]
    assert ses.world.g["completed"] and types.count("coin_collected") == 3, types
    assert "fell_off" not in types


# -------------------------------------------------- the kernel, unchanged
def test_same_inputs_same_hash():
    a, b = autopilot(0, 100), autopilot(0, 100)
    assert a.world.state_hash() == b.world.state_hash()
    assert a.world.state_hash() != autopilot(0, 99).world.state_hash()


def test_report_replays_exactly_through_json():
    ses = autopilot()
    rep = json.loads(json.dumps(ses.make_report("3d", "r001")))  # floats survive JSON exactly
    assert rep["game"] == "hop3d"
    res = recorder.replay(rep)
    assert res.same_build and res.hashes_checked > 0 and res.divergence_tick is None
    assert res.world.state_hash() == ses.world.state_hash()
    snap = World.from_snapshot(G, SCENE, json.loads(json.dumps(ses.world.snapshot())))
    assert snap.state_hash() == ses.world.state_hash()


def test_assertions_on_real_numbers():
    ses = autopilot()
    rep = ses.make_report("3d", "r001")
    res = recorder.replay(rep, game=G)
    rng = {"from": "keyframe", "to": "end"}
    ok = [
        {"kind": "never", "range": rng, "pred": {"overlaps_solid": "player"}},
        {"kind": "always", "range": rng, "pred": {"cmp": [{"path": "player.vy"}, ">=", -H.MAX_FALL]}},
        # derived field and float arithmetic: cx is x + w/2, "/" divides exactly on floats
        {"kind": "always", "range": rng, "pred": {"cmp": [
            {"fn": "abs", "args": [{"op": "-", "args": [{"path": "player.cx"}, {"op": "+", "args": [
                {"path": "player.x"}, {"op": "/", "args": [{"path": "player.w"}, 2]}]}]}]}, "<", 1e-9]}},
        {"kind": "eventually", "range": rng, "pred": {"event": "level_complete"}},
        {"kind": "after", "range": rng, "when": {"event": "jumped"},
         "pred": {"cmp": [{"path": "player.vy"}, "<", 0]}, "within": 60},
    ]
    for a in ok:
        out = evaluate(a, res.frames, SCENE, rep["trigger_tick"], G)
        assert out["pass"], (a, out)
    bad = {"kind": "always", "range": rng, "pred": {"cmp": [{"path": "player.y"}, ">=", 0.5]}}
    out = evaluate(bad, res.frames, SCENE, rep["trigger_tick"], G)
    assert not out["pass"] and out["first_fail_tick"] is not None


# ------------------------------------------------------------- MCP gateway
GATEWAY_SCRIPT = r"""
import json
from dive.gateway import server as D
out = {"levels": D.list_levels()["levels"]}
w = D.create_world("hop_1")["world_id"]
out["bad"] = D.dispatch_action(w, "move", {"dx": 2, "dz": 0}).get("error")
assert D.dispatch_action(w, "move", {"dx": 1, "dz": 0})["ok"]
s = D.step_simulation(w, 40, until={"event": "coin_collected"})
out["stop"], out["player"] = s["stop_reason"], s["player"]
out["obs"] = D.observe_surroundings(w, radius=3)
out["ents"] = D.query_entities(w)["entities"]
out["inspect"] = D.inspect_entity(w, 1)
rid = D.dump_bug_report(w, "3d test")["report_id"]
out["reproduced"] = D.replay_bug_report(rid)["reproduced"]
a = {"kind": "never", "range": {"from": "keyframe", "to": "end"}, "pred": {"overlaps_solid": "player"}}
out["eval"] = D.evaluate_assertion(rid, a)["pass"]
rob = D.check_assertion_robustness(rid, a)
out["robust"] = rob["ok"] and all(x["pass"] for x in rob["runs"])
assert D.promote_to_regression(rid, a, "no_clip")["ok"]
out["suite"] = D.run_regression_suite()["passed"]
print(json.dumps(out))
"""


def test_gateway_runs_3d(tmp_path):
    shutil.copytree(ROOT / "games" / "hop3d" / "levels", tmp_path / "levels")
    env = dict(os.environ, DIVE_GAME="hop3d", DIVE_HOME=str(tmp_path), PYTHONPATH=str(ROOT))
    env.pop("TILERUN_HOME", None)
    r = subprocess.run([sys.executable, "-c", GATEWAY_SCRIPT], capture_output=True, text=True,
                       env=env, cwd=tmp_path, encoding="utf-8")
    assert r.returncode == 0, r.stderr[-3000:]
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert out["levels"] == ["hop_1"] and out["bad"] == "BAD_COMMAND"
    assert out["stop"] == "condition_met" and len(out["player"]["pos"]) == 3
    assert out["obs"]["nearby"] and "axes" in out["obs"]
    assert {e["kind"] for e in out["ents"]} == {"player", "block", "coin", "goal"}
    assert isinstance(out["inspect"]["x"], float) and out["inspect"]["units"] == "positions/velocities in metres (floats)"
    assert out["reproduced"] and out["eval"] and out["robust"] and out["suite"] == ["no_clip"]
