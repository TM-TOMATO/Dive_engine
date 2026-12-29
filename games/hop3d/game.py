"""Hop3D: walk on boxes in 3D, jump gaps, collect coins, reach the goal (M1 E5 toy game).

FROZEN PYTHON REFERENCE. The game's rules live in Rust (native/games/hop3d/, decision 2026-12-15)
and the tools take its declarations from there (Game::describe). This copy only runs with
DIVE_BACKEND=python, to check that the two still agree (the tests): do not
develop the game here.

Units: metres, 60 ticks = 1 s; y is up. Positions are floats (dive.modules.physics3d).
Tick order: intent (player) -> physics -> interactions (coins, goal) -> hazards (falling off).
"""

from __future__ import annotations

from dive import Enum, Game
from dive.modules import physics3d, scene3d
from dive.modules.physics3d import overlap3

SPEED = 0.08        # m/tick along one axis
DIAG = SPEED * 0.7071
GRAVITY = -0.012
MAX_FALL = 0.6
JUMP_V = 0.22
KILL_Y = -6.0       # below this the player has fallen off the world

game = Game("hop3d", modules=[scene3d, physics3d], config={
    "gravity": GRAVITY, "max_fall": MAX_FALL,
    "about": ("Headless deterministic toy 3D platformer core. Positions are real numbers in metres "
              "(x right, y up, z forward); 60 ticks = 1 s."),
    "units": "metres (floats)",
    "trace_fields": ["x", "y", "z", "vy", "grounded"],
    "rust": {"package": "hop3d", "dir": "native/games/hop3d"},
})
game.global_state(input={"dx": 0, "dz": 0, "jump": False}, completed=False)
game.component("hopper", jump_buf=0, coins=0, falls=0, spawn_x=0.0, spawn_y=0.0, spawn_z=0.0)

game.prefab("player", order=0, count=1, tags=["controllable", "dynamic"],
            components={"body3d": {"w": 0.6, "h": 1.0, "d": 0.6}, "falling3d": {}, "hopper": {}},
            brief={"vel": lambda e: [round(e["vx"], 3), round(e["vy"], 3), round(e["vz"], 3)],
                   "grounded": "grounded", "coins": "coins"})
game.prefab("block", tags=["solid"], components={"body3d": {}})
game.prefab("coin", components={"body3d": {"w": 0.4, "h": 0.4, "d": 0.4}})
game.prefab("goal", components={"body3d": {}})


def player(w) -> dict:
    return w.entities[w.controllable()[0]]


@game.on_setup
def _remember_spawn(w):
    p = player(w)
    p["spawn_x"], p["spawn_y"], p["spawn_z"] = p["x"], p["y"], p["z"]


@game.command("move", dx=Enum(-1, 0, 1), dz=Enum(-1, 0, 1), doc="held until changed")
def move(w, cmd):
    w.g["input"]["dx"], w.g["input"]["dz"] = cmd["dx"], cmd["dz"]


@game.command("jump", pressed=bool, doc="press to jump when standing")
def jump(w, cmd):
    if cmd["pressed"] and not w.g["input"]["jump"]:
        player(w)["jump_buf"] = 1
    w.g["input"]["jump"] = cmd["pressed"]


@game.system("intent")
def player_intent(w):
    p = player(w)
    dx, dz = w.g["input"]["dx"], w.g["input"]["dz"]
    v = DIAG if dx and dz else SPEED
    p["vx"], p["vz"] = dx * v, dz * v
    if p["jump_buf"] and p["grounded"]:
        p["vy"] = JUMP_V
        p["grounded"] = False
        w.emit("jumped", p["id"])
    p["jump_buf"] = 0


@game.system("interactions")
def interactions(w):
    p = player(w)
    for e in w.query(alive=True):
        if e["kind"] == "coin" and overlap3(p, e):
            e["alive"] = False
            p["coins"] += 1
            w.emit("coin_collected", p["id"], coin_id=e["id"])
        elif e["kind"] == "goal" and not w.g["completed"] and overlap3(p, e):
            w.g["completed"] = True
            w.emit("level_complete", p["id"])


@game.system("hazards")
def hazards(w):
    p = player(w)
    if p["y"] < KILL_Y:
        p["falls"] += 1
        p["x"], p["y"], p["z"] = p["spawn_x"], p["spawn_y"], p["spawn_z"]
        p["vx"] = p["vy"] = p["vz"] = 0.0
        w.emit("fell_off", p["id"])
