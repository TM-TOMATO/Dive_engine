"""ASCII tile scenes.

File format: an optional JSON header, a line `---`, then the tile grid (1 character = 1 tile). Blank
lines above and below the grid are not part of it; one between its rows is a row of empty tiles.
A level is called what its file is: a "name" in the header may be that of the level it was copied from.
Game config (Game(config=...)):
  tile        size of one tile in world units (default 16 * 256)
  tiles       static tile characters, e.g. {".": "empty", "#": "solid", "=": "oneway", "^": "spikes"}
  edge_x      tile reported left/right of the grid (default the first "solid" tile)
  edge_y      tile reported above/below the grid (default ".")
  cell        for a game whose entities stand on whole tiles and have no x and y in world units: the
              names of the two fields that hold the tile, e.g. ["col", "row"]
Entity characters are the prefabs' `glyph`. A prefab with `meta="walkers"` takes, in reading order,
one entry of the header list "walkers" per instance.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field

DEFAULT_TILES = {".": "empty", "#": "solid"}


@dataclass
class Scene:
    name: str
    rows: list[str]
    spawns: list[tuple[str, int, int]] = field(default_factory=list)  # (glyph, tx, ty)
    meta: dict = field(default_factory=dict)
    text: str = ""
    edge_x: str = "#"
    edge_y: str = "."

    @property
    def width(self) -> int:
        return len(self.rows[0]) if self.rows else 0

    @property
    def height(self) -> int:
        return len(self.rows)

    def tile(self, tx: int, ty: int) -> str:
        """Hot path (called per tile per body per tick): no property calls. Left/right of the grid
        is edge_x, above/below is edge_y (edge_x wins in the corners)."""
        rows = self.rows
        if 0 <= ty < len(rows):
            row = rows[ty]
            return row[tx] if 0 <= tx < len(row) else self.edge_x
        if tx < 0 or not rows or tx >= len(rows[0]):
            return self.edge_x
        return self.edge_y


def header_lines(lines: list[str]) -> int | None:
    """How many lines the header has: up to the first line that is exactly `---`. None: no header, all
    of it is the map (no such line, or what is above it is neither JSON nor blank: a row of the map)."""
    n = next((i for i, ln in enumerate(lines) if ln.rstrip() == "---"), None)
    if n is None:
        return None
    first = next((ln.lstrip() for ln in lines[:n] if ln.strip()), "{")
    return n if first.startswith("{") else None


def split(game, text: str) -> tuple[str, list[str]]:
    """A level file as its header's text ("" without one) and the rows of its map as they are written."""
    # (some editors on Windows put a mark of the encoding before the text)
    every = [ln.rstrip("\r") for ln in text.removeprefix("\ufeff").split("\n")]
    n = header_lines(every)
    # (spaces are a row of the map only where the space is one of its characters)
    space = " " in game.config.get("tiles", DEFAULT_TILES) or any(p.glyph == " " for p in game.prefabs.values())
    lines = ["" if not space and not ln.strip() else ln for ln in every[0 if n is None else n + 1:]]
    while lines and not lines[0]:
        lines.pop(0)
    while lines and not lines[-1]:
        lines.pop()
    return "\n".join(every[:n or 0]).strip(), lines


def parse(game, text: str, name: str = "level") -> Scene:
    tiles = game.config.get("tiles", DEFAULT_TILES)
    glyphs = {p.glyph for p in game.prefabs.values() if p.glyph}
    head, lines = split(game, text)
    meta: dict = json.loads(head) if head else {}
    if not lines:
        raise ValueError("empty level")
    width = max(len(ln) for ln in lines)
    empty = next(c for c, k in tiles.items() if k == "empty")
    rows: list[str] = []
    spawns: list[tuple[str, int, int]] = []
    for ty, ln in enumerate(lines):
        ln = ln.ljust(width, empty)
        out = []
        for tx, ch in enumerate(ln):
            if ch in glyphs:
                spawns.append((ch, tx, ty))
                out.append(empty)
            elif ch in tiles:
                out.append(ch)
            else:
                raise ValueError(f"unknown tile {ch!r} at {tx},{ty}")
        rows.append("".join(out))
    solid = next((c for c, k in tiles.items() if k == "solid"), "#")
    return Scene(name=meta.get("name", name), rows=rows, spawns=spawns, meta=meta, text=text,
                 edge_x=game.config.get("edge_x", solid), edge_y=game.config.get("edge_y", empty))


def read(game, text: str, name: str = "level") -> Scene:
    """The level of the file `name`: that is what it is called, whatever its header says."""
    scene = parse(game, text, name)
    scene.name = name
    return scene


def spawn_scene(world) -> None:
    """Create the scene's entities: by prefab `order`, then reading order."""
    game, sc = world.game, world.scene
    by_glyph = {p.glyph: p for p in game.prefabs.values() if p.glyph}
    for p in by_glyph.values():
        if p.count is not None:
            n = sum(1 for g, _, _ in sc.spawns if g == p.glyph)
            if n != p.count:
                raise ValueError(f"level needs exactly {'one' if p.count == 1 else p.count} {p.glyph}")
    metas = {p.meta: list(sc.meta.get(p.meta, [])) for p in by_glyph.values() if p.meta}
    for order in sorted({p.order for p in by_glyph.values()}):
        for g, tx, ty in sc.spawns:
            p = by_glyph[g]
            if p.order != order:
                continue
            m = (metas[p.meta].pop(0) if metas[p.meta] else {}) if p.meta else {}
            fields = p.place(world, tx, ty, m) if p.place else {}
            world.spawn(p.kind, **fields)


# ------------------------------------------------------------- assertion DSL + observation
def _v_tile_at(ev, spec, i, env):
    """Level tile (static map character) under a point given in world units."""
    x, y = (ev.value(c, i, env) for c in spec["tile_at"])
    if x is None or y is None:
        return None
    tile = ev.game.config["tile"]
    ch = ev.scene.tile(int(x // tile), int(y // tile))
    if ev.trace is not None:
        ev.trace[f"tile_at({x},{y})@{ev.frames[i]['tick']}"] = ch
    return ch


def _place(game, e: dict) -> tuple | None:
    """Where an entity is, in tiles (fractions of one too); None for one that is nowhere on the map."""
    names, tile = game.config.get("cell"), 1
    if not names:
        names, tile = ("x", "y"), game.config.get("tile")
    x, y = e.get(names[0]), e.get(names[1])
    return None if x is None or y is None or not tile else (x / tile, y / tile)


def _half(size, at):
    """Half a size, to be added to `at`: of whole numbers a whole one, else the exact half."""
    return size / 2 if isinstance(size, float) or isinstance(at, float) else size // 2


def _cell(game, e: dict) -> tuple[int, int] | None:
    """The tile an entity's middle is on (a body with no w and h is a point, or round about its x, y)."""
    if game.config.get("cell"):
        at = _place(game, e)
        return at and (int(at[0]), int(at[1]))
    tile = game.config.get("tile")
    if e.get("x") is None or e.get("y") is None or not tile:
        return None
    return int((e["x"] + _half(e.get("w", 0), e["x"])) // tile), int((e["y"] + _half(e.get("h", 0), e["y"])) // tile)


def entity_brief(game, e: dict) -> dict:
    """Token-lean summary: id, kind, position in tiles (1 decimal), the prefab's `brief` fields."""
    out = {"id": e["id"], "kind": e["kind"]}
    at = _place(game, e)
    if at:
        out["pos"] = [round(at[0], 1), round(at[1], 1)]
    if not e["alive"]:
        out["alive"] = False
    p = game.prefabs.get(e["kind"])
    for label, src in (p.brief.items() if p else ()):
        v = src(e) if callable(src) else e.get(src)
        if label.endswith("?"):
            if not v:
                continue
            label = label[:-1]
        out[label] = v
    return out


NEARBY_MOST = 40


def observe(world, entity_id: int, radius: int = 6) -> dict:
    """ASCII terrain around an entity plus nearby entities (positions in tiles): the nearest ones, and
    how many more of each kind there are. The kinds there are very many of (Game::MANY) come after the
    others: they get what is left of the list and of the map's cells."""
    game, many = world.game, getattr(world.game, "many", ())
    me = world.entities.get(entity_id)
    if me is None:
        raise KeyError(f"entity {entity_id} does not exist (despawned or never existed)")
    at = _cell(game, me)
    if at is None:
        raise ValueError(f"entity {entity_id} ({me['kind']}) has no place on the map: the view reads x and y in world units (the "
                         "config's \"tile\" says how many make a tile), or the two fields the config names as \"cell\" ([\"col\", \"row\"])")
    cx, cy = at
    x0, y0 = cx - radius, cy - radius
    sc = world.scene
    empty = next(c for c, k in game.config.get("tiles", DEFAULT_TILES).items() if k == "empty")
    grid = [list(sc.tile(x, y) for x in range(x0, cx + radius + 1)) for y in range(y0, cy + radius + 1)]
    mx, my = _place(game, me)
    near = []
    for e in world.query():
        if e["id"] == entity_id or not e["alive"]:
            continue
        there = _cell(game, e)
        if there is None or abs(there[0] - cx) > radius or abs(there[1] - cy) > radius:
            continue
        x, y = _place(game, e)
        near.append((x - mx, y - my, e))
    for _, _, e in sorted(near, key=lambda n: n[2]["kind"] in many):
        ex, ey = _cell(game, e)
        gy, gx = ey - y0, ex - x0
        if grid[gy][gx] == empty:
            p = game.prefabs.get(e["kind"])
            grid[gy][gx] = (p.map_char if p and p.map_char else "?")
    more: dict[str, int] = {}
    if len(near) > NEARBY_MOST:
        by_far = sorted(near, key=lambda n: (n[2]["kind"] in many, n[0] ** 2 + n[1] ** 2, n[2]["id"]))
        for _, _, e in by_far[NEARBY_MOST:]:
            more[e["kind"]] = more.get(e["kind"], 0) + 1
        kept = {e["id"] for _, _, e in by_far[:NEARBY_MOST]}
        near = [n for n in near if n[2]["id"] in kept]
    nearby = []
    for dx, dy, e in near:
        b = entity_brief(game, e)
        b["dx"], b["dy"] = round(dx, 1), round(dy, 1)
        del b["pos"]
        nearby.append(b)
    grid[cy - y0][cx - x0] = "@"
    recent = [ev for ev in world.events][-5:]
    return {
        "tick": world.tick,
        "self": entity_brief(game, me),
        "terrain": ["".join(r) for r in grid],
        "terrain_origin": [x0, y0],
        "legend": game.config.get("legend") or _legend(game),
        "nearby": nearby,
        **({"more_nearby": more} if more else {}),
        "events_this_tick": recent,
    }


def _legend(game) -> str:
    tiles = " ".join(f"{c}={k}" for c, k in game.config.get("tiles", DEFAULT_TILES).items() if k != "empty")
    ents = " ".join(f"{p.map_char}={p.kind}" for p in game.prefabs.values() if p.map_char)
    return f"{tiles} @=self {ents}"


def dsl(game) -> None:
    """Register this module's assertion-DSL pieces (graders call it with the reference copy)."""
    game.value_forms["tile_at"] = _v_tile_at


def install(game) -> None:
    game.config.setdefault("tiles", dict(DEFAULT_TILES))
    game.scene_parser = read
    game.on_setup(spawn_scene)
    dsl(game)
    game.observer = observe
    game.briefer = entity_brief
