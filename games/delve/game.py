"""Delve on Dive Engine: a small top-down dungeon action game (rules: games/delve/docs/game_spec.md).

FROZEN PYTHON REFERENCE. The game's rules live in Rust (native/games/delve/, decision 2026-12-15)
and the tools take its declarations from there (Game::describe). This copy only runs with
DIVE_BACKEND=python, to check that the two still agree (the tests): do not
develop the game here.

Built from the same modules as Tilerun with no engine changes: tilemap2d for the map,
physics_tile2d with gravity 0 for wall collision, triggers for contact queries. Doors are
entities that physics_tile2d does not know about, so this game blocks them itself (stage
"physics", after the module's system).

Tick order (dive.STAGES): intent (player) -> ai (slimes) -> physics (move, then doors)
-> interactions (sword, contact damage, pickups, exit) -> hazards (pits, death) -> timers.
"""

from __future__ import annotations

from dive import Enum, Game
from dive.modules import physics_tile2d, tilemap2d, triggers
from dive.modules.physics_tile2d import overlap, tile_span

from . import consts as C
from .consts import sign

game = Game("delve", modules=[tilemap2d, physics_tile2d, triggers], config={
    "tile": C.TILE, "gravity": 0, "max_fall": 1 << 30,  # top-down: no gravity
    "tiles": {".": "empty", "#": "solid", "o": "pit"},  # "." is the floor (tilemap2d's empty tile)
    "about": ("Headless deterministic top-down dungeon action game core. Positions are integer "
              "sub-pixels (256 per px, 4096 per tile); y grows downward; 60 ticks = 1 s."),
    "units": "sub-pixels: 256/px, 4096/tile",
    "inspect_units": "positions/velocities in sub-pixels (256 per px, 4096 per tile)",
    "legend": "#=wall o=pit @=self S=slime D=door k=key g=gem h=heart E=exit",
    "trace_fields": ["x", "y", "vx", "vy", "hp"],
    # the same rules in Rust (M2 C): used when DIVE_BACKEND=rust (dive/remote.py)
    "rust": {"package": "delve", "dir": "native/games/delve"},
})
game.global_state(input={"dx": 0, "dy": 0, "attack": False}, completed=False)

game.component("health", hp=C.MAX_HP, invuln=0, knock=0)
game.component("swordsman", face_x=0, face_y=1, swing=0, cooldown=0, swing_id=0, atk_buf=0)
game.component("bag", gems=0, keys=0, deaths=0)
game.component("respawn", respawn_timer=0, spawn_x=0, spawn_y=0, safe_x=0, safe_y=0)
game.component("slime_ai", hp=C.SLIME_HP, stun=0, hit_by=0, chasing=False, wx=0, wy=0, wander=0)
game.component("door_state", locked=True)


# ------------------------------------------------------------------ prefabs
def _px(v: int) -> float:
    return round(v / C.SUB, 1)


def _box(x: int, y: int, w: int, h: int) -> dict:
    return {"x": x, "y": y, "w": w, "h": h, "prev_x": x, "prev_y": y}


def _centred(tx: int, ty: int, w: int, h: int) -> dict:
    return _box(tx * C.TILE + (C.TILE - w) // 2, ty * C.TILE + (C.TILE - h) // 2, w, h)


def _place_player(w, tx, ty, m):
    b = _centred(tx, ty, C.P_W, C.P_H)
    return {**b, "spawn_x": b["x"], "spawn_y": b["y"], "safe_x": b["x"], "safe_y": b["y"]}


def _place_slime(w, tx, ty, m):
    return _centred(tx, ty, C.S_W, C.S_H)


def _place_item(w, tx, ty, m):
    return _centred(tx, ty, C.ITEM, C.ITEM)


def _place_tile(w, tx, ty, m):
    return _box(tx * C.TILE, ty * C.TILE, C.TILE, C.TILE)


game.prefab("player", glyph="P", order=0, count=1, tags=["controllable", "dynamic"], place=_place_player,
            components={"body": {}, "falling": {}, "health": {}, "swordsman": {}, "bag": {}, "respawn": {}},
            map_char="@", brief={"vel": lambda e: [_px(e["vx"]), _px(e["vy"])], "hp": "hp",
                                 "facing": lambda e: [e["face_x"], e["face_y"]], "gems": "gems",
                                 "keys?": "keys", "swing?": "swing", "invuln?": "invuln"})
game.prefab("slime", glyph="S", tags=["dynamic", "enemy"], place=_place_slime,
            components={"body": {}, "falling": {}, "slime_ai": {}},
            brief={"hp": "hp", "chasing?": "chasing", "stun?": "stun"})
game.prefab("door", glyph="D", place=_place_tile, components={"body": {}, "door_state": {}})
game.prefab("key", glyph="k", place=_place_item, components={"body": {}})
game.prefab("gem", glyph="g", place=_place_item, components={"body": {}})
game.prefab("heart", glyph="h", place=_place_item, components={"body": {}})
game.prefab("exit", glyph="E", place=_place_tile, components={"body": {}})


def player(w) -> dict:
    """The controllable player (Delve has exactly one)."""
    pid = getattr(w, "_pid", None)
    if pid is None:
        pid = w._pid = w.controllable()[0]
    return w.entities[pid]


def centre(e: dict) -> tuple[int, int]:
    return e["x"] + e["w"] // 2, e["y"] + e["h"] // 2


def over_pit(w, x: int, y: int) -> bool:
    return w.scene.tile(x // C.TILE, y // C.TILE) == "o"


def touches_pit(w, e: dict) -> bool:
    return any(w.scene.tile(tx, ty) == "o" for ty in tile_span(e["y"], e["h"], C.TILE)
               for tx in tile_span(e["x"], e["w"], C.TILE))


def sword_box(p: dict) -> dict:
    """The sword hitbox in front of the player (facing is one of the 4 directions)."""
    cx, cy = centre(p)
    if p["face_x"] > 0:
        return {"x": p["x"] + p["w"], "y": cy - C.SWORD_W // 2, "w": C.REACH, "h": C.SWORD_W}
    if p["face_x"] < 0:
        return {"x": p["x"] - C.REACH, "y": cy - C.SWORD_W // 2, "w": C.REACH, "h": C.SWORD_W}
    if p["face_y"] < 0:
        return {"x": cx - C.SWORD_W // 2, "y": p["y"] - C.REACH, "w": C.SWORD_W, "h": C.REACH}
    return {"x": cx - C.SWORD_W // 2, "y": p["y"] + p["h"], "w": C.SWORD_W, "h": C.REACH}


# ----------------------------------------------------------------- commands
@game.command("move", dx=Enum(-1, 0, 1), dy=Enum(-1, 0, 1), doc="held until changed; y grows downward")
def move(w, cmd):
    w.g["input"]["dx"], w.g["input"]["dy"] = cmd["dx"], cmd["dy"]


@game.command("attack", pressed=bool, doc="press to swing the sword, then release")
def attack(w, cmd):
    if cmd["pressed"] and not w.g["input"]["attack"]:
        player(w)["atk_buf"] = 1
    w.g["input"]["attack"] = cmd["pressed"]


# ------------------------------------------------------------------ systems
@game.system("intent")
def player_intent(w):
    p = player(w)
    buf, p["atk_buf"] = p["atk_buf"], 0
    if not p["alive"]:
        return
    if p["knock"] > 0:  # knocked back: keep the knockback velocity, ignore input
        p["knock"] -= 1
        if p["knock"] == 0:
            p["vx"] = p["vy"] = 0
        return
    dx, dy = w.g["input"]["dx"], w.g["input"]["dy"]
    v = C.DIAG if dx and dy else C.SPEED
    p["vx"], p["vy"] = dx * v, dy * v
    if dx or dy:
        keep = (p["face_x"] and p["face_x"] == dx) or (p["face_y"] and p["face_y"] == dy)
        if not keep:
            p["face_x"], p["face_y"] = (dx, 0) if dx else (0, dy)
    if buf and p["cooldown"] == 0:
        p["swing"] = C.SWING_TICKS
        p["cooldown"] = C.SWING_COOLDOWN
        p["swing_id"] += 1
        w.emit("swing", p["id"], facing=[p["face_x"], p["face_y"]])


DIRS = ((0, 0), (1, 0), (-1, 0), (0, 1), (0, -1))


@game.system("ai")
def slime_ai(w):
    p = player(w)
    pcx, pcy = centre(p)
    for s in w.query(kind="slime", alive=True):
        if s["stun"] > 0:
            s["stun"] -= 1
            if s["stun"] <= C.STUN - C.KNOCK_TICKS:
                s["vx"] = s["vy"] = 0
            continue
        scx, scy = centre(s)
        if p["alive"] and abs(pcx - scx) <= C.CHASE_RADIUS and abs(pcy - scy) <= C.CHASE_RADIUS:
            if not s["chasing"]:
                w.emit("slime_noticed", s["id"])
            s["chasing"] = True
            sx, sy = sign(pcx - scx), sign(pcy - scy)
        else:
            s["chasing"] = False
            s["wander"] -= 1
            if s["wander"] <= 0:
                s["wx"], s["wy"] = DIRS[w.rng.below(len(DIRS))]
                s["wander"] = C.WANDER_MIN + w.rng.below(C.WANDER_MAX - C.WANDER_MIN + 1)
            sx, sy = s["wx"], s["wy"]
        v = C.SLIME_SPEED * 181 // 256 if sx and sy else C.SLIME_SPEED
        s["vx"], s["vy"] = sx * v, sy * v
        # never walk into a pit: drop the axis whose step would put the centre over one
        if s["vx"] and over_pit(w, scx + s["vx"], scy):
            s["vx"] = 0
        if s["vy"] and over_pit(w, scx + s["vx"], scy + s["vy"]):
            s["vy"] = 0
        if not s["chasing"] and (sx or sy) and not (s["vx"] or s["vy"]):
            s["wander"] = 0  # blocked by a pit: pick a new direction next tick


@game.system("physics")
def doors(w):
    """Closed doors block every moving body. The player opens one by walking into it with a key."""
    closed = w.query(kind="door", alive=True)
    if not closed:
        return
    p = player(w)
    for e in w.query(tag="dynamic", alive=True):
        for d in closed:
            if not d["alive"] or not overlap(e, d):
                continue
            if e is p and p["keys"] > 0:
                p["keys"] -= 1
                d["alive"] = False
                d["locked"] = False
                w.emit("door_opened", p["id"], door_id=d["id"])
                continue
            # push back: undo the x step if the x step alone overlaps, then the y step
            if overlap(dict(e, y=e["prev_y"]), d):
                e["x"] = e["prev_x"]
                e["vx"] = 0
            if overlap(e, d):
                e["y"] = e["prev_y"]
                e["vy"] = 0


@game.system("interactions")
def interactions(w):
    p = player(w)
    if not p["alive"]:
        return
    if p["swing"] > 0:
        box = sword_box(p)
        pcx, pcy = centre(p)
        for s in w.query(kind="slime", alive=True):
            if s["hit_by"] == p["swing_id"] or not overlap(box, s):
                continue
            s["hit_by"] = p["swing_id"]  # one hit per swing
            s["hp"] -= 1
            w.emit("enemy_hit", p["id"], enemy_id=s["id"], hp=s["hp"])
            if s["hp"] <= 0:
                s["alive"] = False
                s["vx"] = s["vy"] = 0
                w.emit("enemy_killed", p["id"], enemy_id=s["id"])
                continue
            scx, scy = centre(s)
            kx, ky = sign(scx - pcx), sign(scy - pcy)
            if not (kx or ky):
                kx, ky = p["face_x"], p["face_y"]
            s["stun"] = C.STUN
            s["chasing"] = False
            s["vx"], s["vy"] = kx * C.KNOCK, ky * C.KNOCK
    remove = []
    for e in triggers.touching(w, p):
        k = e["kind"]
        if k == "slime":
            if p["invuln"] == 0:
                _damage(w, p, e)
                if not p["alive"]:
                    return
        elif k == "gem":
            p["gems"] += 1
            remove.append(e["id"])
            w.emit("gem_collected", p["id"], gem_id=e["id"])
        elif k == "key":
            p["keys"] += 1
            remove.append(e["id"])
            w.emit("key_collected", p["id"], key_id=e["id"])
        elif k == "heart" and p["hp"] < C.MAX_HP:
            p["hp"] += 1
            remove.append(e["id"])
            w.emit("heart_collected", p["id"], hp=p["hp"])
        elif k == "exit" and not w.g["completed"]:
            w.g["completed"] = True
            w.emit("level_complete", p["id"])
    for i in remove:
        w.despawn(i)


def _damage(w, p: dict, by: dict) -> None:
    p["hp"] -= 1
    p["invuln"] = C.INVULN
    pcx, pcy = centre(p)
    bcx, bcy = centre(by)
    kx, ky = sign(pcx - bcx), sign(pcy - bcy)
    if not (kx or ky):
        kx, ky = -p["face_x"], -p["face_y"]
    p["vx"], p["vy"] = kx * C.KNOCK, ky * C.KNOCK
    p["knock"] = C.KNOCK_TICKS
    w.emit("player_damaged", p["id"], by=by["id"], hp=p["hp"])
    if p["hp"] <= 0:
        _kill(w, p, "enemy")


@game.system("hazards")
def hazards(w):
    p = player(w)
    if p["alive"]:
        cx, cy = centre(p)
        if over_pit(w, cx, cy):
            p["hp"] -= 1
            w.emit("fell_in_pit", p["id"], hp=p["hp"])
            if p["hp"] <= 0:
                _kill(w, p, "pit")
            else:
                p["x"], p["y"] = p["safe_x"], p["safe_y"]
                p["prev_x"], p["prev_y"] = p["x"], p["y"]
                p["vx"] = p["vy"] = 0
                p["knock"] = 0
                p["invuln"] = C.INVULN
        elif not touches_pit(w, p):
            p["safe_x"], p["safe_y"] = p["x"], p["y"]
    elif p["respawn_timer"] == 0:
        _respawn(w, p)
    for s in w.query(kind="slime", alive=True):  # knocked into a pit
        if over_pit(w, *centre(s)):
            s["alive"] = False
            s["vx"] = s["vy"] = 0
            w.emit("enemy_fell", s["id"])


def _kill(w, p: dict, cause: str) -> None:
    p["alive"] = False
    p["vx"] = p["vy"] = 0
    p["knock"] = 0
    p["swing"] = 0
    p["deaths"] += 1
    p["respawn_timer"] = C.RESPAWN_DELAY
    w.emit("player_died", p["id"], cause=cause)


def _respawn(w, p: dict) -> None:
    p["alive"] = True
    p["x"], p["y"] = p["spawn_x"], p["spawn_y"]
    p["prev_x"], p["prev_y"] = p["x"], p["y"]
    p["safe_x"], p["safe_y"] = p["x"], p["y"]
    p["vx"] = p["vy"] = 0
    p["hp"] = C.MAX_HP
    p["invuln"] = 0
    p["cooldown"] = 0
    w.emit("respawned", p["id"])


@game.system("timers")
def timers(w):
    p = player(w)
    if p["alive"]:
        for k in ("invuln", "swing", "cooldown"):
            if p[k] > 0:
                p[k] -= 1
    elif p["respawn_timer"] > 0:
        p["respawn_timer"] -= 1
