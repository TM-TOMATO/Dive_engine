"""Dive Engine: a deterministic, AI-first game engine kernel.

The kernel knows nothing about dimensions or genres. A game (games/<name>/) declares its
components, prefabs, commands and systems on a `Game`; modules (dive/modules/) add reusable
pieces such as a tilemap or tile physics.
"""

from .schema import STAGES, Enum, Game, load_game, rust_game
from .world import CommandError, World

__all__ = ["STAGES", "CommandError", "Enum", "Game", "World", "load_game", "rust_game"]
