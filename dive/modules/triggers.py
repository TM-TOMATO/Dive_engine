"""Overlap queries for pickups, checkpoints, goals and contact damage.

`touching(world, e)`: the other live entities whose boxes overlap `e`, in id order. The game decides
what each contact means (its interactions system).
"""

from __future__ import annotations

from .physics_tile2d import overlap


def touching(world, e: dict) -> list[dict]:
    return [o for o in world.query() if o is not e and o["alive"] and overlap(e, o)]


def install(game) -> None:
    pass
