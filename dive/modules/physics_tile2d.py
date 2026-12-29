"""Integer AABB-vs-tile physics: gravity, X then Y resolution, one-way tiles, riding carriers.

Components:
  body     x, y, w, h, vx, vy, prev_x, prev_y   (every positioned entity)
  falling  grounded                              (falls and collides; prefab tag "dynamic")
  rider    riding                                (can stand on "carrier" entities, e.g. platforms)
Tags: "dynamic" (this module moves it each tick), "carrier" (riders can land on and ride it;
the carrier needs fields dx, dy = its movement this tick, see movers).
Config: tile, gravity, max_fall, and tile kinds "solid" / "oneway" in tilemap2d's `tiles`.
Event: "landed" {on: carrier id or "tile"} when a rider becomes grounded.
"""

from __future__ import annotations


def overlap(a: dict, b: dict) -> bool:
    return (a["x"] < b["x"] + b["w"] and b["x"] < a["x"] + a["w"]
            and a["y"] < b["y"] + b["h"] and b["y"] < a["y"] + a["h"])


def tile_span(lo, size, tile) -> range:
    """Tile indices covered by [lo, lo+size), for whole numbers and for others."""
    return range(int(lo // tile), int(-(-(lo + size) // tile)))


def _chars(world, kind: str) -> frozenset:
    cache = world.game.__dict__.setdefault("_tile_kinds", {})
    cs = cache.get(kind)
    if cs is None:
        cs = cache[kind] = frozenset(c for c, k in world.game.config.get("tiles", {}).items() if k == kind)
    return cs


def solid_tiles(world, e: dict) -> list[tuple[int, int]]:
    tile, tile_of = world.game.config["tile"], world.scene.tile
    solid = _chars(world, "solid")
    xs = range(e["x"] // tile, (e["x"] + e["w"] - 1) // tile + 1)
    return [(tx, ty) for ty in range(e["y"] // tile, (e["y"] + e["h"] - 1) // tile + 1) for tx in xs
            if tile_of(tx, ty) in solid]


def is_floor(world, ch: str) -> bool:
    return ch in _chars(world, "solid") or ch in _chars(world, "oneway")


def step_body(world, e: dict) -> None:
    cfg = world.game.config
    if not e["alive"]:
        return
    e["prev_x"], e["prev_y"] = e["x"], e["y"]
    e["vy"] = min(e["vy"] + cfg["gravity"], cfg["max_fall"])
    cdx = cdy = 0
    plat = world.entities.get(e.get("riding", 0))
    if plat is not None:
        cdx, cdy = plat["dx"], plat["dy"]
    _move_x(world, e, e["vx"] + cdx)
    _move_y(world, e, e["vy"] + cdy, cdy)


def _move_x(world, e: dict, dx: int) -> None:
    if dx == 0:
        return
    tile = world.game.config["tile"]
    e["x"] += dx
    hits = solid_tiles(world, e)
    if not hits:
        return
    if dx > 0:
        e["x"] = min(tx for tx, _ in hits) * tile - e["w"]
    else:
        e["x"] = (max(tx for tx, _ in hits) + 1) * tile
    e["vx"] = 0


def _move_y(world, e: dict, dy: int, carry_dy: int) -> None:
    tile = world.game.config["tile"]
    rider = "riding" in e
    was_grounded = e["grounded"]
    prev_bottom = e["y"] + e["h"]
    prev_riding = e.get("riding", 0)
    e["grounded"] = False
    if rider:
        e["riding"] = 0
    e["y"] += dy
    hits = solid_tiles(world, e)
    if hits:
        if dy > 0:
            e["y"] = min(ty for _, ty in hits) * tile - e["h"]
            e["grounded"] = True
        else:
            e["y"] = (max(ty for _, ty in hits) + 1) * tile
        e["vy"] = 0
    elif e["vy"] >= 0:
        land_top = _oneway_tile_top(world, e, prev_bottom)
        land_plat = None
        if rider:
            for p in world.query(tag="carrier"):
                eff = prev_bottom + (carry_dy if p["id"] == prev_riding else 0)
                top, ptop = p["y"], p["prev_y"]
                if (e["x"] < p["x"] + p["w"] and p["x"] < e["x"] + e["w"]
                        and eff <= max(top, ptop) and e["y"] + e["h"] > top
                        and (land_top is None or top < land_top)):
                    land_top, land_plat = top, p
        if land_top is not None:
            e["y"] = land_top - e["h"]
            e["vy"] = 0
            e["grounded"] = True
            if land_plat is not None:
                e["riding"] = land_plat["id"]
    if rider and e["grounded"] and not was_grounded:
        world.emit("landed", e["id"], on=e["riding"] or "tile")


def _oneway_tile_top(world, e: dict, prev_bottom: int) -> int | None:
    tile, sc = world.game.config["tile"], world.scene
    oneway = _chars(world, "oneway")
    bottom = e["y"] + e["h"]
    for ty in range(prev_bottom // tile, (bottom - 1) // tile + 1):
        top = ty * tile
        if prev_bottom <= top < bottom:
            if any(sc.tile(tx, ty) in oneway for tx in tile_span(e["x"], e["w"], tile)):
                return top
    return None


def physics(world) -> None:
    if _NATIVE is not None and _native_physics(world):
        return
    for e in world.query(tag="dynamic"):
        step_body(world, e)


# ------------------------------------------------- assertion DSL (docs/phase0/assertion_dsl.md)
# A body is a box x, y, w, h (x, y its top left corner); one without w and h is a circle of radius r
# about x, y, or, without that too, the point x, y.
def _shape(e: dict) -> tuple:
    """(left, top, width, height, radius: None for a box)."""
    if "w" in e or "h" in e:
        return e["x"], e["y"], e["w"], e["h"], None
    r = e.get("r", 0)
    return e["x"] - r, e["y"] - r, 2 * r, 2 * r, r


EPS = 1e-9      # (as in physics3d) what real numbers put edge to edge is off by a hair of rounding


def _real(*numbers) -> bool:
    return any(isinstance(n, float) for n in numbers)


def _deeper(a: tuple, b: tuple, hair: float) -> bool:
    """The insides of two shapes reach into each other, by more than a hair."""
    if a[4] is None:
        a, b = b, a
    if not a[4] and b[4] is None:       # two boxes, or a point and a box
        return (a[0] < b[0] + b[2] - hair and b[0] < a[0] + a[2] - hair
                and a[1] < b[1] + b[3] - hair and b[1] < a[1] + a[3] - hair)
    x, y, r = a[0] + a[4], a[1] + a[4], a[4]
    if b[4] is None:
        dx, dy = max(b[0] - x, 0, x - (b[0] + b[2])), max(b[1] - y, 0, y - (b[1] + b[3]))
    else:
        dx, dy, r = x - b[0] - b[4], y - b[1] - b[4], r + b[4]
    r = max(0, r - hair)
    return dx * dx + dy * dy < r * r


def _meet(a: tuple, b: tuple) -> bool:
    """The insides reach into each other: of whole numbers exactly, of real ones by more than rounding."""
    return _deeper(a, b, 0) and (not _real(*a, *b) or _deeper(a, b, EPS))


def _touch(a: dict, b: dict) -> bool:
    return _meet(_shape(a), _shape(b))


def _half(size, at):
    """Half a size, to be added to `at`: of whole numbers a whole one, else the exact half."""
    return size / 2 if _real(size, at) else size // 2


DERIVED = {
    "bottom": lambda e: e["y"] + e["h"],
    "right": lambda e: e["x"] + e["w"],
    "cx": lambda e: e["x"] + _half(e["w"], e["x"]),
    "cy": lambda e: e["y"] + _half(e["h"], e["y"]),
}


def _p_overlaps_solid(ev, ref, i, env) -> bool:
    e = ev.entity(ref, i, env)
    if e is None or not e.get("alive", True):
        return False
    tile = ev.game.config["tile"]
    solid = frozenset(c for c, k in ev.game.config.get("tiles", {}).items() if k == "solid")
    x, y, w, h, r = shape = _shape(e)
    point = r == 0
    for ty in (int(y // tile),) if point else tile_span(y, h, tile):
        for tx in (int(x // tile),) if point else tile_span(x, w, tile):
            if ev.scene.tile(tx, ty) in solid and (point or _meet(shape, (tx * tile, ty * tile, tile, tile, None))):
                if ev.trace is not None:
                    ev.trace[f"{ref}.box@{ev.frames[i]['tick']}"] = [x, y, w, h]
                    ev.trace[f"solid_tile@{ev.frames[i]['tick']}"] = [tx, ty]
                return True
    return False


def _p_crossed_oneway(ev, ref, i, env) -> bool:
    """Moved from at-or-above a one-way surface's top to below it this tick while horizontally
    overlapping it (= fell through it). Surfaces: one-way tiles and "carrier" entities."""
    e, pe = ev.entity(ref, i, env), ev.entity(ref, i - 1, env, i)
    if e is None or pe is None or not e["alive"] or not pe["alive"]:
        return False
    tile = ev.game.config["tile"]
    oneway = frozenset(c for c, k in ev.game.config.get("tiles", {}).items() if k == "oneway")
    carriers = ev.game.kinds_with("carrier")
    prev_bottom, bottom = pe["y"] + pe["h"], e["y"] + e["h"]
    surfaces = []
    for ty in range(int(prev_bottom // tile), int(-(-bottom // tile))):
        if any(ev.scene.tile(tx, ty) in oneway for tx in tile_span(e["x"], e["w"], tile)):
            surfaces.append(("tile", ty * tile, ty * tile))
    prev_ents = ev.frames[i - 1]["ents"]
    for p in ev.frames[i]["ents"].values():
        if p["kind"] in carriers and p["id"] in prev_ents:
            if e["x"] < p["x"] + p["w"] and p["x"] < e["x"] + e["w"]:
                surfaces.append((f"{p['kind']}:{p['id']}", prev_ents[p["id"]]["y"], p["y"]))
    for name, prev_top, top in surfaces:
        if prev_bottom <= prev_top and bottom > top:
            if ev.trace is not None:
                t = ev.frames[i]["tick"]
                ev.trace[f"crossed@{t}"] = {"surface": name, "prev_bottom": prev_bottom,
                                            "bottom": bottom, "prev_top": prev_top, "top": top}
            return True
    return False


def _p_overlaps(ev, refs, i, env) -> bool:
    ra, rb = refs
    a, b = ev.entity(ra, i, env), ev.entity(rb, i, env)
    hit = a is not None and b is not None and _touch(a, b)
    if ev.trace is not None:
        t = ev.frames[i]["tick"]
        for r, e in ((ra, a), (rb, b)):
            ev.trace[f"{r}.box@{t}"] = None if e is None else list(_shape(e)[:4])
    return hit


def _p_entities_overlap(ev, kinds, i, env) -> bool:
    ka, kb = kinds
    ents = [e for e in ev.frames[i]["ents"].values() if e["alive"] and e["kind"] in (ka, kb)]
    # (a thousand bullets and one boss are a thousand pairs: a bullet is not held against the other bullets)
    other = {ka: [e for e in ents if e["kind"] == kb], kb: [e for e in ents if e["kind"] == ka]}
    for a in ents:
        for b in other[a["kind"]]:
            if a["id"] < b["id"] and _touch(a, b):
                if ev.trace is not None:
                    ev.trace[f"overlap@{ev.frames[i]['tick']}"] = [a["id"], b["id"]]
                return True
    return False


def dsl(game) -> None:
    """Register this module's assertion-DSL pieces (graders call it with the reference copy)."""
    game.derived.update(DERIVED)
    game.predicates.update(overlaps_solid=_p_overlaps_solid, crossed_oneway=_p_crossed_oneway,
                           overlaps=_p_overlaps, entities_overlap=_p_entities_overlap)


def install(game) -> None:
    dsl(game)
    game.config.setdefault("tile", 16 * 256)
    game.component("body", x=0, y=0, w=0, h=0, vx=0, vy=0, prev_x=0, prev_y=0)
    game.component("falling", grounded=False)
    game.component("rider", riding=0)
    game.system("physics")(physics)


# ------------------------------------------------- native fast path (M2 prototype, native/)
def source_hash() -> str:
    """Hash of the Python sources the native copy must match: this file and tilemap2d.py."""
    import hashlib
    from pathlib import Path
    h = hashlib.sha256()
    here = Path(__file__).parent
    for name in ("physics_tile2d.py", "tilemap2d.py"):
        h.update((here / name).read_bytes().replace(b"\r\n", b"\n"))
    return h.hexdigest()[:16]


def _load_native():
    """`dive_native` is a Rust copy of physics() above. It is used only when it was built from
    exactly these sources, so an edit here (an agent's fix, an eval bug patch) runs the Python
    code. DIVE_NATIVE=0 turns it off."""
    import os
    if os.environ.get("DIVE_NATIVE", "1") == "0":
        return None
    try:
        import dive_native
    except ImportError:
        return None
    return dive_native if dive_native.BUILT_FOR == source_hash() else None


def _native_physics(world) -> bool:
    sc, game = world.scene, world.game
    grid = getattr(sc, "_dive_grid", None)
    if grid is None or grid[0] is not sc.rows or grid[1] is not game:
        solid = "".join(sorted(_chars(world, "solid")))
        oneway = "".join(sorted(_chars(world, "oneway")))
        grid = (sc.rows, game, _NATIVE.TileGrid(sc.rows, sc.edge_x, sc.edge_y, solid, oneway))
        sc._dive_grid = grid
    cfg = game.config
    return _NATIVE.physics(world, grid[2], cfg["tile"], cfg["gravity"], cfg["max_fall"])


_NATIVE = _load_native()
