"""Tilerun on Dive Engine: a small 2D platformer.

FROZEN PYTHON REFERENCE. The game's rules live in Rust (native/games/tilerun/, decision 2026-12-15)
and the tools take its declarations from there (Game::describe). This copy only runs with
DIVE_BACKEND=python, to check that the two still agree (the tests): do not
develop the game here.

Tick order (dive.STAGES): movers (platforms) -> intent (player) -> ai (walkers) -> physics
-> interactions -> hazards -> timers.
"""

from __future__ import annotations

from dive import Enum, Game
from dive.modules import movers, physics_tile2d, tilemap2d, triggers
from dive.modules.physics_tile2d import overlap, solid_tiles, tile_span

from . import consts as C
from .consts import clamp, sign

game = Game("tilerun", modules=[tilemap2d, physics_tile2d, movers, triggers], config={
    "tile": C.TILE, "gravity": C.GRAVITY, "max_fall": C.MAX_FALL,
    "tiles": {".": "empty", "#": "solid", "=": "oneway", "^": "spikes"},
    # gateway text (dive.gateway): what the AI is told about units and the map legend
    "about": ("Headless deterministic 2D platformer core. Positions are integer sub-pixels "
              "(256 per px, 4096 per tile); 60 ticks = 1 s."),
    "units": "sub-pixels: 256/px, 4096/tile",
    "inspect_units": "positions/velocities in sub-pixels (256 per px, 4096 per tile)",
    "legend": "#=solid ==one-way ^=spike @=self W=walker C=coin M=platform K=checkpoint G=goal",
    "trace_fields": ["x", "y", "vx", "vy", "grounded"],
    # the same rules in Rust (M2 C3): used when DIVE_BACKEND=rust (dive/remote.py)
    "rust": {"package": "tilerun", "dir": "native/games/tilerun"},
})

game.global_state(input={"move": 0, "jump": False}, completed=False)

game.component("health", hp=C.MAX_HP, invuln=0)
game.component("jumper", coyote=0, jump_buf=0, facing=1)
game.component("stats", score=0, deaths=0)
game.component("respawn", respawn_timer=0, spawn_x=0, spawn_y=0, checkpoint=0)
game.component("walker_ai", dir=-1, pause=0)


# ------------------------------------------------------------------ prefabs
def _px(v: int) -> float:
    """sub/tick -> px/tick, 1 decimal (observation summaries)."""
    return round(v / C.SUB, 1)


def _box(x: int, y: int, w: int, h: int) -> dict:
    return {"x": x, "y": y, "w": w, "h": h, "prev_x": x, "prev_y": y}


def _place_player(w, tx, ty, m):
    px, py = tx * C.TILE + (C.TILE - C.P_W) // 2, ty * C.TILE + C.TILE - C.P_H
    return {**_box(px, py, C.P_W, C.P_H), "spawn_x": px, "spawn_y": py}


def _place_walker(w, tx, ty, m):
    return {**_box(tx * C.TILE, ty * C.TILE, C.W_W, C.W_H), "dir": m.get("dir", -1)}


def _place_platform(w, tx, ty, m):
    x, y = tx * C.TILE, ty * C.TILE
    to = m.get("to", [tx, ty])
    return {**_box(x, y, C.PLAT_W, C.PLAT_H), "ax": x, "ay": y, "bx": to[0] * C.TILE, "by": to[1] * C.TILE,
            "speed": m.get("speed", C.PLAT_DEFAULT_SPEED)}


def _place_coin(w, tx, ty, m):
    off = (C.TILE - C.COIN_SIZE) // 2
    return _box(tx * C.TILE + off, ty * C.TILE + off, C.COIN_SIZE, C.COIN_SIZE)


def _place_tile(w, tx, ty, m):
    return _box(tx * C.TILE, ty * C.TILE, C.TILE, C.TILE)


game.prefab("player", glyph="P", order=0, count=1, tags=["controllable", "dynamic"], place=_place_player,
            components={"body": {}, "falling": {}, "rider": {}, "health": {}, "jumper": {}, "stats": {},
                        "respawn": {}},
            map_char="@", brief={"vel": lambda e: [_px(e["vx"]), _px(e["vy"])], "grounded": "grounded",
                                 "hp": "hp", "score": "score", "riding?": "riding", "invuln?": "invuln"})
game.prefab("walker", glyph="W", meta="walkers", tags=["dynamic", "enemy"], place=_place_walker,
            components={"body": {}, "walker_ai": {}, "falling": {}}, brief={"dir": "dir", "paused?": "pause"})
game.prefab("platform", glyph="M", meta="platforms", tags=["carrier"], place=_place_platform,
            components={"body": {}, "mover": {}}, brief={"vel": lambda e: [_px(e["dx"]), _px(e["dy"])]})
game.prefab("coin", glyph="C", place=_place_coin, components={"body": {}})
game.prefab("checkpoint", glyph="K", place=_place_tile, components={"body": {}})
game.prefab("goal", glyph="G", place=_place_tile, components={"body": {}})


def player(w) -> dict:
    """The controllable player (the first controllable entity; Tilerun has exactly one)."""
    pid = getattr(w, "_pid", None)
    if pid is None:
        pid = w._pid = w.controllable()[0]
    return w.entities[pid]


# ----------------------------------------------------------------- commands
@game.command("move", dir=Enum(-1, 0, 1), doc="held until changed")
def move(w, cmd):
    w.g["input"]["move"] = cmd["dir"]


@game.command("jump", pressed=bool, doc="press, then release to cut the jump")
def jump(w, cmd):
    if cmd["pressed"] and not w.g["input"]["jump"]:
        player(w)["jump_buf"] = C.JUMP_BUFFER
    w.g["input"]["jump"] = cmd["pressed"]


# ------------------------------------------------------------------ systems
@game.system("intent")
def player_intent(w):
    p = player(w)
    if not p["alive"]:
        return
    inp = w.g["input"]
    move = inp["move"]
    if move != 0:
        p["vx"] = clamp(p["vx"] + move * C.RUN_ACC, -C.RUN_MAX, C.RUN_MAX)
        p["facing"] = move
    elif p["vx"] > 0:
        p["vx"] = max(0, p["vx"] - C.FRICTION)
    elif p["vx"] < 0:
        p["vx"] = min(0, p["vx"] + C.FRICTION)
    if p["jump_buf"] > 0 and (p["grounded"] or p["coyote"] > 0):
        p["vy"] = C.JUMP_V
        p["jump_buf"] = 0
        p["coyote"] = 0
        p["grounded"] = False
        p["riding"] = 0
        w.emit("jumped", p["id"])
    if not inp["jump"] and p["vy"] < C.JUMP_CUT:
        p["vy"] = C.JUMP_CUT


@game.system("ai")
def walker_ai(w):
    walkers = w.query(kind="walker", alive=True)
    # walker-vs-walker: predict every walker's step from start-of-step state and turn each one
    # whose step would overlap another's predicted spot (so two walkers meeting head-on both
    # turn). A turned walker stays put this tick, which can block the one behind it, so repeat
    # until nothing changes.
    bump: set[int] = set()
    while True:
        spot = {a["id"]: dict(a, x=a["x"] + _walker_step(w, a, bump)) for a in walkers}
        new = {a["id"] for a in walkers
               if spot[a["id"]]["x"] != a["x"]
               and any(b is not a and overlap(spot[a["id"]], spot[b["id"]]) for b in walkers)}
        if not new:
            break
        bump |= new
    for a in walkers:
        if a["id"] in bump:
            a["dir"] = -a["dir"]
            a["vx"] = 0
            continue
        if a["pause"] > 0:
            a["vx"] = 0
            a["pause"] -= 1
            if a["pause"] == 0:
                a["dir"] = -a["dir"]
            continue
        if _walker_blocked(w, a):
            pause = w.rng.below(C.WALKER_MAX_PAUSE + 1)
            if pause == 0:
                a["dir"] = -a["dir"]
            else:
                a["pause"] = pause
                a["vx"] = 0
                continue
        a["vx"] = a["dir"] * C.WALKER_SPEED


def _walker_step(w, a: dict, bump: set[int]) -> int:
    """Horizontal step other walkers should assume for `a` this tick (no RNG draw)."""
    if a["pause"] > 0 or a["id"] in bump:
        return 0
    if _walker_blocked(w, a):
        # it will pause (no step) or turn and step back: assume the step back
        return -a["dir"] * C.WALKER_SPEED
    return a["dir"] * C.WALKER_SPEED


def _walker_blocked(w, a: dict) -> bool:
    nxt = dict(a, x=a["x"] + a["dir"] * C.WALKER_SPEED)
    if solid_tiles(w, nxt):
        return True
    if not a["grounded"]:
        return False
    foot_x = nxt["x"] + nxt["w"] - 1 if a["dir"] > 0 else nxt["x"]
    below = w.scene.tile(foot_x // C.TILE, (a["y"] + a["h"]) // C.TILE)
    return below not in ("#", "=")


@game.system("interactions")
def interactions(w):
    p = player(w)
    if not p["alive"]:
        return
    remove = []
    for e in w.query():
        if e is p or not e["alive"] or not overlap(p, e):
            continue
        k = e["kind"]
        if k == "walker":
            _player_vs_walker(w, p, e)
            if not p["alive"]:
                break
        elif k == "coin":
            p["score"] += 1
            e["alive"] = False
            remove.append(e["id"])
            w.emit("coin_collected", p["id"], coin_id=e["id"])
        elif k == "checkpoint" and p["checkpoint"] != e["id"]:
            p["checkpoint"] = e["id"]
            p["spawn_x"] = e["x"] + (C.TILE - C.P_W) // 2
            p["spawn_y"] = e["y"] + C.TILE - C.P_H
            w.emit("checkpoint_reached", p["id"], checkpoint_id=e["id"])
        elif k == "goal" and not w.g["completed"]:
            w.g["completed"] = True
            w.emit("level_complete", p["id"])
    for i in remove:
        w.despawn(i)


def _player_vs_walker(w, p: dict, e: dict) -> None:
    if p["vy"] > 0 and p["prev_y"] + p["h"] <= e["prev_y"]:
        e["alive"] = False
        e["vx"] = 0
        p["vy"] = C.STOMP_BOUNCE
        p["grounded"] = False
        p["riding"] = 0
        w.emit("enemy_stomped", p["id"], enemy_id=e["id"])
        return
    if p["invuln"] > 0:
        return
    p["hp"] -= 1
    p["invuln"] = C.INVULN
    away = sign((p["x"] + p["w"] // 2) - (e["x"] + e["w"] // 2)) or -p["facing"]
    p["vx"] = away * C.KNOCK_VX
    p["vy"] = C.KNOCK_VY
    p["grounded"] = False
    p["riding"] = 0
    w.emit("player_damaged", p["id"], by=e["id"], hp=p["hp"])
    if p["hp"] <= 0:
        _kill(w, p, "enemy")


@game.system("hazards")
def hazards(w):
    p = player(w)
    if p["alive"]:
        if _touching_spike(w, p):
            _kill(w, p, "spike")
        elif p["y"] >= w.scene.height * C.TILE:
            _kill(w, p, "fell_out")
    elif p["respawn_timer"] == 0:
        _respawn(w, p)


def _touching_spike(w, e: dict) -> bool:
    for ty in tile_span(e["y"], e["h"], C.TILE):
        for tx in tile_span(e["x"], e["w"], C.TILE):
            if w.scene.tile(tx, ty) != "^":
                continue
            box = {"x": tx * C.TILE + C.SPIKE_X0, "y": ty * C.TILE + C.SPIKE_Y0,
                   "w": C.SPIKE_X1 - C.SPIKE_X0, "h": C.TILE - C.SPIKE_Y0}
            if overlap(e, box):
                return True
    return False


def _kill(w, p: dict, cause: str) -> None:
    p["alive"] = False
    p["vx"] = p["vy"] = 0
    p["grounded"] = False
    p["riding"] = 0
    p["deaths"] += 1
    p["respawn_timer"] = C.RESPAWN_DELAY
    w.emit("player_died", p["id"], cause=cause)


def _respawn(w, p: dict) -> None:
    p["alive"] = True
    p["x"], p["y"] = p["spawn_x"], p["spawn_y"]
    p["prev_x"], p["prev_y"] = p["x"], p["y"]
    p["vx"] = p["vy"] = 0
    p["hp"] = C.MAX_HP
    p["invuln"] = 0
    p["coyote"] = 0
    p["jump_buf"] = 0
    w.emit("respawned", p["id"], checkpoint_id=p["checkpoint"])


@game.system("timers")
def timers(w):
    p = player(w)
    if p["alive"]:
        if p["invuln"] > 0:
            p["invuln"] -= 1
        p["coyote"] = C.COYOTE if p["grounded"] else max(0, p["coyote"] - 1)
        if p["jump_buf"] > 0:
            p["jump_buf"] -= 1
    elif p["respawn_timer"] > 0:
        p["respawn_timer"] -= 1
