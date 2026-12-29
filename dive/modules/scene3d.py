"""JSON scenes for games without a tile grid (3D, M1 E5).

File format (one JSON object):
  {"entities": [{"kind": "player", "x": 0.0, "y": 0.0, "z": 0.0}, ...], ...}
Every entry becomes `world.spawn(kind, **fields)` in file order; other top-level keys are kept in
`scene.meta` (but for a "name": a level is called what its file is). A prefab's `count` (exact number
per scene) is checked. Level files use the extension in config "level_ext" (default here ".json").
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field


@dataclass
class Scene:
    name: str
    entities: list[dict] = field(default_factory=list)
    meta: dict = field(default_factory=dict)
    text: str = ""


def parse(game, text: str, name: str = "level") -> Scene:
    try:
        d = json.loads(text.removeprefix("\ufeff"))     # (the mark some editors on Windows put before a text)
    except json.JSONDecodeError as e:
        raise ValueError(f"scene is not valid JSON: {e}") from None
    ents = d.get("entities", [])
    for i, ent in enumerate(ents):
        kind = ent.get("kind")
        p = game.prefabs.get(kind)
        if p is None:
            raise ValueError(f"entity {i}: unknown kind {kind!r}; kinds: {', '.join(game.prefabs)}")
        bad = [k for k in ent if k != "kind" and k not in p.fields]
        if bad:
            raise ValueError(f"entity {i} ({kind}): unknown field(s) {', '.join(bad)}")
    for kind, p in game.prefabs.items():
        if p.count is not None:
            n = sum(1 for ent in ents if ent["kind"] == kind)
            if n != p.count:
                raise ValueError(f"scene needs exactly {p.count} {kind} (has {n})")
    meta = {k: v for k, v in d.items() if k not in ("name", "entities")}
    return Scene(name=name, entities=ents, meta=meta, text=text)


def spawn_scene(world) -> None:
    by_order = sorted(range(len(world.scene.entities)),
                      key=lambda i: (world.game.prefabs[world.scene.entities[i]["kind"]].order, i))
    for i in by_order:
        ent = world.scene.entities[i]
        defaults = world.game.prefabs[ent["kind"]].fields
        # a whole number written for a real-valued field (x: 3) is the real 3.0, as in the Rust
        # backend: otherwise the snapshot (and its hash) would depend on how the level was typed
        world.spawn(ent["kind"], **{k: float(v) if isinstance(defaults.get(k), float) and type(v) is int else v
                                    for k, v in ent.items() if k != "kind"})


def install(game) -> None:
    game.scene_parser = parse
    game.on_setup(spawn_scene)
    game.config.setdefault("level_ext", ".json")
