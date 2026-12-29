"""Deterministic world: the kernel every game runs on.

Rules:
* entities are flat dicts keyed by a monotonically increasing int id
* systems iterate entities in ascending id order (`query`)
* the only randomness is `self.rng` (PCG32), whose state is part of the snapshot
* all outside influence enters through `step(commands)`
"""

from __future__ import annotations

import copy
import hashlib
import json

from .rng import Pcg32
from .schema import Game


class CommandError(ValueError):
    pass


class World:
    def __init__(self, game: Game, scene, seed: int = 0):
        self.game = game
        self.scene = scene
        self.seed = seed
        self.tick = 0
        self.rng = Pcg32(seed)
        self.entities: dict[int, dict] = {}
        self.next_id = 1
        self.g = game.new_globals()
        self.events: list[dict] = []
        self.left_out: list[tuple[int, str]] = []
        self._systems = game.schedule()
        for hook in game.setup_hooks:
            hook(self)

    # ---------------------------------------------------------------- entities
    def spawn(self, kind: str, **fields) -> dict:
        p = self.game.prefabs[kind]
        e = {"id": self.next_id, "kind": kind, "alive": True}
        e.update(copy.deepcopy(p.fields))
        for k, v in fields.items():
            if k not in e:
                raise KeyError(f"{kind} has no field {k!r}")
            e[k] = v
        self.entities[e["id"]] = e
        self.next_id += 1
        return e

    def despawn(self, eid: int) -> None:
        del self.entities[eid]

    def query(self, kind: str | None = None, tag: str | None = None, alive: bool | None = None) -> list[dict]:
        ents = self.entities
        if kind is None and tag is None and alive is None:
            return [ents[i] for i in sorted(ents)]
        kinds = self.game.kinds_with(tag) if tag else None
        out = []
        for i in sorted(self.entities):
            e = self.entities[i]
            if kind is not None and e["kind"] != kind:
                continue
            if kinds is not None and e["kind"] not in kinds:
                continue
            if alive is not None and e["alive"] != alive:
                continue
            out.append(e)
        return out

    def controllable(self) -> list[int]:
        return [e["id"] for e in self.query(tag="controllable")]

    def emit(self, type_: str, entity: int, **data) -> None:
        ev = {"tick": self.tick, "type": type_, "entity": entity}
        ev.update(data)
        self.events.append(ev)

    # ---------------------------------------------------------------- commands
    def validate_command(self, cmd: dict) -> None:
        err = self.game.validate_command(cmd, self.controllable())
        if err:
            raise CommandError(err)

    # -------------------------------------------------------------------- tick
    def step(self, commands: list[dict] | None = None) -> list[dict]:
        """Advance exactly one tick. Returns this tick's events (the first tick's with those of the
        setup). A command after the first is checked once more when its turn comes: one that the ones
        before it made impossible is left out, and named in `left_out` [(its place, why)]."""
        if self.tick:
            self.events = []
        self.left_out = []
        for n, c in enumerate(commands or ()):
            err = self.game.validate_command(c, self.controllable()) if n else None
            if err:
                self.left_out.append((n, err))
            else:
                self.game.commands[c["type"]].handler(self, c)
        for s in self._systems:
            s.fn(self)
        self.tick += 1
        return self.events

    # --------------------------------------------------------------- snapshots
    def snapshot(self) -> dict:
        snap = {"tick": self.tick, "seed": self.seed, "rng": self.rng.state, "next_id": self.next_id}
        snap.update(copy.deepcopy(self.g))
        snap["entities"] = [copy.deepcopy(self.entities[i]) for i in sorted(self.entities)]
        return snap

    @classmethod
    def from_snapshot(cls, game: Game, scene, snap: dict) -> "World":
        w = cls.__new__(cls)
        w.game, w.scene = game, scene
        w.seed, w.tick, w.next_id = snap["seed"], snap["tick"], snap["next_id"]
        w.rng = Pcg32(state=snap["rng"])
        w.g = {k: copy.deepcopy(snap[k]) if k in snap else copy.deepcopy(v) for k, v in game.globals.items()}
        w.events = []
        w.entities = {e["id"]: copy.deepcopy(e) for e in snap["entities"]}
        w._systems = game.schedule()
        w.left_out = []
        return w

    def state_hash(self) -> str:
        blob = json.dumps(self.snapshot(), sort_keys=True, separators=(",", ":"))
        return hashlib.sha256(blob.encode()).hexdigest()[:16]
