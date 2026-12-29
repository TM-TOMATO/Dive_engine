"""Determinism lint for game code (games/<name>/*.py). Runs at load time and in the tests.

Errors: imports that bring outside state into the simulation (clock, OS, threads, network,
global random) and iterating sets (order is not fixed across runs).
Warnings (integer-physics games, config "integer_only": True): float literals and true division.
"""

from __future__ import annotations

import ast
from pathlib import Path

BANNED_MODULES = {"time", "random", "os", "sys", "threading", "multiprocessing", "datetime", "socket",
                  "subprocess", "asyncio", "secrets", "uuid", "concurrent"}


def check_source(src: str, name: str = "<game>", integer_only: bool = True) -> tuple[list[str], list[str]]:
    errors, warnings = [], []
    tree = ast.parse(src, name)
    for node in ast.walk(tree):
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            mods = [a.name for a in node.names] if isinstance(node, ast.Import) else [node.module or ""]
            for m in mods:
                if m.split(".")[0] in BANNED_MODULES:
                    errors.append(f"{name}:{node.lineno}: import {m!r} is not allowed in game code "
                                  "(it makes the simulation depend on outside state)")
        elif isinstance(node, ast.For) and isinstance(node.iter, (ast.Set, ast.SetComp)):
            errors.append(f"{name}:{node.lineno}: iterating a set: order is not fixed, iterate a sorted list")
        elif isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id in ("hash", "id"):
            errors.append(f"{name}:{node.lineno}: {node.func.id}() differs between runs")
        if integer_only:
            if isinstance(node, ast.Constant) and isinstance(node.value, float):
                warnings.append(f"{name}:{node.lineno}: float literal {node.value} in an integer-physics game")
            elif isinstance(node, ast.BinOp) and isinstance(node.op, ast.Div):
                warnings.append(f"{name}:{node.lineno}: true division '/' gives a float; use '//'")
    return errors, warnings


def check_game(pkg_dir: Path, integer_only: bool = True) -> tuple[list[str], list[str]]:
    errors, warnings = [], []
    for f in sorted(Path(pkg_dir).glob("*.py")):
        e, w = check_source(f.read_text(encoding="utf-8"), f"{Path(pkg_dir).name}/{f.name}", integer_only)
        errors += e
        warnings += w
    return errors, warnings
