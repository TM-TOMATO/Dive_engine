"""Toy 3D physics with real-number positions (M1 E5): axis-aligned boxes, gravity on y, static
solid boxes. Proves the kernel (record, replay, assertions, MCP) works for 3D; not a full engine.

Components:
  body3d     x, y, z (min corner), w, h, d (size), vx, vy, vz, prev_x, prev_y, prev_z
  falling3d  grounded                     (gravity applies; lands on solids)
Tags: "dynamic" (moved each tick, collides with solids), "solid" (static box that blocks).
Config: gravity (per tick^2, negative = down), max_fall (positive speed cap).
Axes: y is up. Resolution order X, Z, then Y.

Positions are Python floats. Determinism holds because the same operations run in the same
order (IEEE 754); use only + - * / and comparisons in game code (no math.sin etc., whose
last bit may differ between C libraries). Overlap tests allow EPS so two boxes resolved to
touch are not counted as overlapping after rounding.
"""

from __future__ import annotations

EPS = 1e-9


def overlap3(a: dict, b: dict) -> bool:
    return (a["x"] < b["x"] + b["w"] - EPS and b["x"] < a["x"] + a["w"] - EPS
            and a["y"] < b["y"] + b["h"] - EPS and b["y"] < a["y"] + a["h"] - EPS
            and a["z"] < b["z"] + b["d"] - EPS and b["z"] < a["z"] + a["d"] - EPS)


def _solids(world) -> list[dict]:
    return world.query(tag="solid", alive=True)


def _move(world, e: dict, axis: str, size: str, v: float, solids: list[dict]) -> list[dict]:
    if v == 0:
        return []
    e[axis] += v
    hits = [s for s in solids if s is not e and overlap3(e, s)]
    if hits:
        if v > 0:
            e[axis] = min(s[axis] for s in hits) - e[size]
        else:
            e[axis] = max(s[axis] + s[size] for s in hits)
    return hits


def step_body(world, e: dict, solids: list[dict]) -> None:
    cfg = world.game.config
    e["prev_x"], e["prev_y"], e["prev_z"] = e["x"], e["y"], e["z"]
    falls = "grounded" in e
    if falls:
        e["vy"] = max(e["vy"] + cfg.get("gravity", 0.0), -cfg.get("max_fall", 1e9))
    if _move(world, e, "x", "w", e["vx"], solids):
        e["vx"] = 0.0
    if _move(world, e, "z", "d", e["vz"], solids):
        e["vz"] = 0.0
    was = e.get("grounded", False)
    if falls:
        e["grounded"] = False
    vy = e["vy"]
    if _move(world, e, "y", "h", vy, solids):
        e["vy"] = 0.0
        if falls and vy < 0:
            e["grounded"] = True
    if falls and e["grounded"] and not was:
        world.emit("landed", e["id"])


def physics(world) -> None:
    solids = _solids(world)
    for e in world.query(tag="dynamic", alive=True):
        step_body(world, e, solids)


# ------------------------------------------------------------- assertion DSL + observation
DERIVED = {
    "top": lambda e: e["y"] + e["h"],
    "cx": lambda e: e["x"] + e["w"] / 2,
    "cy": lambda e: e["y"] + e["h"] / 2,
    "cz": lambda e: e["z"] + e["d"] / 2,
}


def _p_overlaps_solid(ev, ref, i, env) -> bool:
    e = ev.entity(ref, i, env)
    if e is None or not e.get("alive", True):
        return False
    solid = ev.game.kinds_with("solid")
    for s in ev.frames[i]["ents"].values():
        if s["kind"] in solid and s["alive"] and s["id"] != e["id"] and overlap3(e, s):
            if ev.trace is not None:
                t = ev.frames[i]["tick"]
                ev.trace[f"{ref}.box@{t}"] = [e[k] for k in ("x", "y", "z", "w", "h", "d")]
                ev.trace[f"solid@{t}"] = s["id"]
            return True
    return False


def _p_overlaps(ev, refs, i, env) -> bool:
    a, b = (ev.entity(r, i, env) for r in refs)
    return a is not None and b is not None and overlap3(a, b)


def _p_entities_overlap(ev, kinds, i, env) -> bool:
    ka, kb = kinds
    ents = [e for e in ev.frames[i]["ents"].values() if e["alive"] and e["kind"] in (ka, kb)]
    # (as in physics_tile2d: only across the two kinds)
    other = {ka: [e for e in ents if e["kind"] == kb], kb: [e for e in ents if e["kind"] == ka]}
    return any(a["id"] < b["id"] and overlap3(a, b) for a in ents for b in other[a["kind"]])


def entity_brief(game, e: dict) -> dict:
    from dive.schema import brief_fields
    out = {"id": e["id"], "kind": e["kind"]}
    if "x" in e:
        out["pos"] = [round(e["x"], 2), round(e["y"], 2), round(e["z"], 2)]
    if not e["alive"]:
        out["alive"] = False
    return brief_fields(game, e, out)


def observe(world, entity_id: int, radius: int = 6) -> dict:
    """Entities within `radius` world units (box distance on every axis), nearest first."""
    me = world.entities.get(entity_id)
    if me is None:
        raise KeyError(f"entity {entity_id} does not exist (despawned or never existed)")
    near = []
    for e in world.query():
        if e["id"] == entity_id or not e["alive"]:
            continue
        gap = max(max(e[a] - (me[a] + me[s]), me[a] - (e[a] + e[s]), 0.0)
                  for a, s in (("x", "w"), ("y", "h"), ("z", "d")))
        if gap <= radius:
            b = entity_brief(world.game, e)
            b["offset"] = [round(e[a] - me[a], 2) for a in ("x", "y", "z")]
            b["gap"] = round(gap, 2)
            near.append(b)
    near.sort(key=lambda b: (b["gap"], b["id"]))
    return {"tick": world.tick, "self": entity_brief(world.game, me), "axes": "x right, y up, z forward",
            "nearby": near, "events_this_tick": world.events[-5:]}


def dsl(game) -> None:
    game.derived.update(DERIVED)
    game.predicates.update(overlaps_solid=_p_overlaps_solid, overlaps=_p_overlaps,
                           entities_overlap=_p_entities_overlap)


def install(game) -> None:
    dsl(game)
    game.config.setdefault("integer_only", False)
    game.component("body3d", x=0.0, y=0.0, z=0.0, w=1.0, h=1.0, d=1.0, vx=0.0, vy=0.0, vz=0.0,
                   prev_x=0.0, prev_y=0.0, prev_z=0.0)
    game.component("falling3d", grounded=False)
    game.system("physics")(physics)
    game.observer = observe
    game.briefer = entity_brief
