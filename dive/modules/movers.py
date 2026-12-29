"""Entities that shuttle between two points (moving platforms).

Component `mover`: ax, ay (start), bx, by (target), speed (units per tick), toward_b,
dx, dy (movement this tick, read by physics_tile2d riders). Needs the `body` component.
Runs in stage "movers", before intent and physics.
"""

from __future__ import annotations


def _clamp(v: int, lo: int, hi: int) -> int:
    return lo if v < lo else hi if v > hi else v


def _sign(v: int) -> int:
    return (v > 0) - (v < 0)


def move_all(world) -> None:
    for p in world.query():
        if "toward_b" not in p:
            continue
        tx, ty = (p["bx"], p["by"]) if p["toward_b"] else (p["ax"], p["ay"])
        dx = _clamp(tx - p["x"], -p["speed"], p["speed"])
        dy = _clamp(ty - p["y"], -p["speed"], p["speed"])
        p["prev_x"], p["prev_y"] = p["x"], p["y"]
        p["x"] += dx
        p["y"] += dy
        p["dx"], p["dy"] = dx, dy
        p["vx"], p["vy"] = _sign(tx - p["prev_x"]) * p["speed"], _sign(ty - p["prev_y"]) * p["speed"]
        if p["x"] == tx and p["y"] == ty:
            p["toward_b"] = not p["toward_b"]


def install(game) -> None:
    game.component("mover", ax=0, ay=0, bx=0, by=0, speed=64, toward_b=True, dx=0, dy=0)
    game.system("movers")(move_all)
