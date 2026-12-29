"""Game declarations: components, prefabs, commands, globals and systems.

Entities stay flat dicts (`player.hp`, `e:3.x`): a component is only a named group of fields
with defaults. Two components of one prefab may not declare the same field.
"""

from __future__ import annotations

import copy
import importlib
import math
import re
from dataclasses import dataclass, field
from typing import Callable

# Fixed tick order. Within a stage, systems run in registration order (modules first).
STAGES = ("movers", "intent", "ai", "physics", "interactions", "hazards", "timers")
BASE_FIELDS = ("id", "kind", "alive")


class Enum:
    """Allowed values of a command field, e.g. Enum(-1, 0, 1)."""

    def __init__(self, *values):
        self.values = values

    def ok(self, v) -> bool:
        return any(v == x and type(v) is type(x) for x in self.values)

    def describe(self) -> str:
        vs = [repr(v) if isinstance(v, str) else str(v) for v in self.values]
        return ", ".join(vs[:-1]) + " or " + vs[-1] if len(vs) > 1 else vs[0]


class Range:
    """A number of a command field between two ends, both allowed: Range(int, 0, 24), Range(float, -1.0, 1.0)."""

    def __init__(self, kind, lo, hi):
        self.kind, self.lo, self.hi = kind, kind(lo), kind(hi)

    def ok(self, v) -> bool:
        return _check("", self.kind, v) is None and self.lo <= v <= self.hi

    def describe(self) -> str:
        return f"{'an integer' if self.kind is int else 'a number'} from {self.lo} to {self.hi}"

    def samples(self) -> list:
        """Values to try, both ends among them: every integer while they are few, else some evenly apart."""
        if self.kind is int:
            n = min(self.hi - self.lo, 63)
            return [self.lo + (self.hi - self.lo) * i // n for i in range(n + 1)] if n else [self.lo]
        return [self.lo + (self.hi - self.lo) * i / 16 for i in range(17)]


def _check(name: str, kind, v) -> str | None:
    if hasattr(kind, "ok"):     # Enum, Range (by what it has: this file read again has other classes than the games loaded before)
        return None if kind.ok(v) else f"{name} must be {kind.describe()}"
    if kind is bool:
        return None if isinstance(v, bool) else f"{name} must be true or false"
    if kind is int:
        return None if isinstance(v, int) and not isinstance(v, bool) else f"{name} must be an integer"
    if kind is float:
        return None if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) else f"{name} must be a number"
    if kind is str:
        return None if isinstance(v, str) else f"{name} must be a string"
    return None


@dataclass
class Prefab:
    kind: str
    fields: dict
    tags: frozenset
    glyph: str | None = None
    order: int = 1                       # spawn priority (lower first), then reading order
    count: int | None = None             # exact number required in a scene
    meta: str | None = None              # scene header list that feeds each instance, in reading order
    place: Callable | None = None        # (world, tx, ty, meta) -> field overrides
    brief: dict = field(default_factory=dict)  # observation summary: label -> field name or fn(e);
    #                                            a label ending in "?" is left out when falsy
    map_char: str | None = None          # character in observation maps (default: glyph)


@dataclass
class Command:
    type: str
    fields: dict
    handler: Callable
    doc: str = ""
    dev: bool = False   # for the game's maker only (the developer tools' buttons): not for players, not for the hunt


@dataclass
class System:
    stage: str
    name: str
    fn: Callable


@dataclass
class Game:
    name: str
    modules: list = field(default_factory=list)
    config: dict = field(default_factory=dict)

    def __post_init__(self):
        self.components: dict[str, dict] = {}
        self.prefabs: dict[str, Prefab] = {}
        self.commands: dict[str, Command] = {}
        self.systems: list[System] = []
        self.globals: dict = {}
        self.scene_parser: Callable | None = None
        self.setup_hooks: list[Callable] = []
        self._tag_cache: dict[str, frozenset] = {}
        # extension points used by the assertion evaluator and the gateway (modules fill them)
        self.predicates: dict[str, Callable] = {}   # name -> fn(evaluator, arg, i, env) -> bool
        self.value_forms: dict[str, Callable] = {}  # name -> fn(evaluator, spec, i, env) -> value
        self.observer: Callable | None = None       # fn(world, entity_id, radius) -> dict
        self.derived: dict[str, Callable] = {}      # extra entity path fields, e.g. "bottom": fn(e)
        self.briefer: Callable | None = None        # fn(game, entity) -> token-lean summary dict
        for m in self.modules:
            m.install(self)

    # ------------------------------------------------------------ declarations
    def component(self, name: str, **fields) -> None:
        if name in self.components:
            raise ValueError(f"component {name!r} declared twice")
        self.components[name] = fields

    def prefab(self, kind: str, *, components: dict, tags=(), glyph=None, order=1, count=None,
               meta=None, place=None, brief=None, map_char=None) -> Prefab:
        fields: dict = {}
        owner: dict = {}
        for cname, overrides in components.items():
            if cname not in self.components:
                raise ValueError(f"prefab {kind!r}: unknown component {cname!r}")
            for k, v in {**self.components[cname], **(overrides or {})}.items():
                if k in owner and owner[k] != cname:
                    raise ValueError(f"prefab {kind!r}: field {k!r} in both {owner[k]!r} and {cname!r}")
                if k in BASE_FIELDS:
                    raise ValueError(f"prefab {kind!r}: field {k!r} is reserved")
                if k not in self.components[cname]:
                    raise ValueError(f"prefab {kind!r}: component {cname!r} has no field {k!r}")
                owner[k] = cname
                fields[k] = v
        p = Prefab(kind, fields, frozenset(tags), glyph, order, count, meta, place, dict(brief or {}),
                   map_char or glyph)
        self.prefabs[kind] = p
        self._tag_cache.clear()
        return p

    def command(self, type_: str, *, doc: str = "", **fields):
        def deco(fn):
            self.commands[type_] = Command(type_, fields, fn, doc)
            return fn
        return deco

    def system(self, stage: str):
        if stage not in STAGES:
            raise ValueError(f"unknown stage {stage!r}; stages: {STAGES}")

        def deco(fn):
            self.systems.append(System(stage, fn.__name__, fn))
            return fn
        return deco

    def global_state(self, **defaults) -> None:
        reserved = {"tick", "seed", "rng", "next_id", "entities"}
        for k in defaults:
            if k in reserved:
                raise ValueError(f"global {k!r} is reserved")
        self.globals.update(defaults)

    def on_setup(self, fn):
        self.setup_hooks.append(fn)
        return fn

    # ------------------------------------------------------------------ queries
    def kinds_with(self, tag: str) -> frozenset:
        ks = self._tag_cache.get(tag)
        if ks is None:
            ks = self._tag_cache[tag] = frozenset(k for k, p in self.prefabs.items() if tag in p.tags)
        return ks

    def has_tag(self, kind: str, tag: str) -> bool:
        p = self.prefabs.get(kind)
        return p is not None and tag in p.tags

    def schedule(self) -> list[System]:
        return [s for st in STAGES for s in self.systems if s.stage == st]

    def parse_scene(self, text: str, name: str = "level"):
        from . import remote  # noqa: PLC0415 (remote imports the kernel)
        if remote.backend(self) == "rust":
            # the rules read their levels themselves: a game without a map has no module for it
            return remote.parse_scene(self, text, name)
        if self.scene_parser is None:
            raise RuntimeError(f"game {self.name!r} has no scene parser (install tilemap2d)")
        return self.scene_parser(self, text, name)

    def validate_command(self, cmd: dict, controllable: list[int]) -> str | None:
        """What a world of the Python rules says of a command. (The maker's own, which the Rust rules
        may have declared, are none of theirs.)"""
        t = cmd.get("type")
        ent = cmd.get("entity", controllable[0] if controllable else None)
        if ent not in controllable:
            who = ", ".join(str(i) for i in controllable) or "none"
            return f"entity {ent} is not controllable; controllable entity ids: {who}"
        c = self.commands.get(t)
        if c is None or c.dev:
            names = [repr(n) for n, one in self.commands.items() if not one.dev]
            exp = ", ".join(names[:-1]) + " or " + names[-1] if len(names) > 1 else (names[0] if names else "none")
            return f"unknown command type {t!r}; expected {exp}"
        for k, kind in c.fields.items():
            err = _check(f"{t}.{k}", kind, cmd.get(k))
            if err:
                return err
        return None

    def field_names(self) -> set[str]:
        """Every entity field, kind and global name the game declares (spec'd names)."""
        names = set(BASE_FIELDS) | set(self.prefabs)
        for p in self.prefabs.values():
            names |= set(p.fields)
        for k, v in self.globals.items():
            names.add(k)
            if isinstance(v, dict):
                names |= set(v)
        return names

    def command_help(self, dev: bool = True) -> str:
        """The commands and their fields in words. `dev=False`: without the maker's own."""
        def show(kind):
            if hasattr(kind, "lo"):     # Range, then Enum (as in _check)
                return f"{kind.lo}..{kind.hi}"
            if hasattr(kind, "ok"):
                return "|".join(str(v).lower() if isinstance(v, bool) else str(v) for v in kind.values)
            return {bool: "true|false", int: "int", float: "number", str: "string"}.get(kind, "?")
        lines = []
        for c in self.commands.values():
            if c.dev and not dev:
                continue
            params = ", ".join(f'"{k}": {show(t)}' for k, t in c.fields.items())
            lines.append(f"action_type '{c.type}' params {{{params}}}" + (f" ({c.doc})" if c.doc else "")
                         + (" [the maker's own: not in an exported game]" if c.dev else ""))
        return ";\n".join(lines) + "."

    def brief(self, e: dict, place: bool = True) -> dict:
        """Token-lean entity summary for tools: the position module's `briefer`, else id, kind,
        alive, the prefab's `brief` fields and, with `place`, where it is (its x, y and z)."""
        if self.briefer is not None:
            return self.briefer(self, e)
        out = {"id": e["id"], "kind": e["kind"]}
        if not e["alive"]:
            out["alive"] = False
        out = brief_fields(self, e, out)
        at = {k: round(e[k], 3) for k in ("x", "y", "z") if isinstance(e.get(k), (int, float))}
        if place and "x" in at and "y" in at and "pos" not in out and not at.keys() <= out.keys():  # (or the game says it itself)
            out["pos"] = list(at.values())
        return out

    def new_globals(self) -> dict:
        return copy.deepcopy(self.globals)


def brief_fields(game: Game, e: dict, out: dict) -> dict:
    """Add the prefab's `brief` fields to `out` (labels ending in "?" are left out when falsy)."""
    p = game.prefabs.get(e["kind"])
    for label, src in (p.brief.items() if p else ()):
        v = src(e) if callable(src) else e.get(src)
        if label.endswith("?"):
            if not v:
                continue
            label = label[:-1]
        out[label] = v
    return out


def rust_game(name: str, modules: list, crate: str | None = None, **config) -> Game:
    """A game whose rules exist only in Rust (native/games/<name>/ unless `crate` says otherwise).
    The modules give the tools (map view, observation, assertion DSL); config, commands, prefabs
    and globals come from the crate's Game::describe when the game loads."""
    return Game(name, modules=modules, config={**config, "rust": {"package": name, "dir": crate or f"native/games/{name}",
                                                                   "only": True}})


def games() -> list[str]:
    """The games of this repository: games/<name>/, each a package."""
    from pathlib import Path
    return sorted(p.parent.name for p in (Path(__file__).resolve().parent.parent / "games").glob("*/__init__.py"))


class LoadError(ValueError):
    """load_game's own refusal: its text says all. (A slip in a game's files comes as any other error, whose trace says where.)"""


def load_game(name: str) -> Game:
    """The `game` object of games/<name>/ (importable package `games.<name>`), after the
    determinism lint (dive.lint) has passed where the rules are Python."""
    from pathlib import Path

    from .lint import check_game
    try:
        mod = importlib.import_module(f"games.{name}")
    except ModuleNotFoundError as e:
        if not f"games.{name}.".startswith(f"{e.name}."):   # (something the game imports)
            raise
        mod = None
    if getattr(mod, "__file__", None) is None:  # (what is left of a game that is gone is a folder without an __init__.py)
        raise LoadError(f"no game {name!r} (there are: {', '.join(games())})")
    game = mod.game
    game.source_dir = Path(mod.__file__).parent  # build_id must not re-import (a process may hold several copies of a game)
    # (a game whose rules are Rust's alone has none here: a Python file beside it is a tool of the
    # maker's, such as one that writes the levels, and may read files or draw lots)
    if not (game.config.get("rust") or {}).get("only") and not getattr(game, "_linted", False):
        errors, _ = check_game(Path(mod.__file__).parent, game.config.get("integer_only", True))
        if errors:
            raise LoadError("game code breaks determinism rules:\n" + "\n".join(errors))
        game._linted = True
    from . import remote  # noqa: PLC0415
    if remote.backend(game) == "rust" and getattr(game, "_decl_for", None) is None:
        # the rules are Rust's: take the declarations from the Rust build (builds it if needed)
        try:
            remote.process(game)
            game.decl_error = None
        except (remote.BuildError, remote.RemoteError) as e:
            game.decl_error = str(e)  # the gateway reports it; creating a world fails the same way
    if not re.fullmatch(r"\.\w+", str(ext := game.config.get("level_ext", ".txt"))):
        # (a level's name is its file's without the ending, everywhere: the last dot begins it)
        raise LoadError(f'game {name!r}: "level_ext" is {ext!r}; it must be one ending with its dot, such as ".json" or ".board"')
    return game
