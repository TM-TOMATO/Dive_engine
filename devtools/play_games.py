"""Exports games and plays what came out, with real key presses in a real window.

  uv run python devtools/play_games.py [game ...] [--out DIR]

A game takes part when it has a plan: tests/play_plans/<game>.json (the steps are described in
devtools/play_exported.py). Without names, every game with a plan. Each game is exported as a
player gets it (`dive export`), started from an empty home folder and played through its plan.
Long, and it opens windows.
"""

from __future__ import annotations

import argparse
import json
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(Path(__file__).resolve().parent))

PLANS = ROOT / "tests" / "play_plans"


def one(game: str, out: Path, say=print) -> str | None:
    """Exports and plays one game. Returns what went wrong, or None."""
    import play_exported
    from dive import export
    try:
        plan = json.loads((PLANS / f"{game}.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError) as e:
        return f"plan: {PLANS / (game + '.json')}: {e}"
    t0 = time.monotonic()
    try:
        rec = export.export(game, out=out, log=lambda s: say(f"  {s}"))
    except export.ExportError as e:
        return f"export: {e}"
    exe = Path(rec["path"])
    say(f"  exported {exe.name} ({rec['exe_bytes'] // 1024} KB) in {time.monotonic() - t0:.0f} s")
    with tempfile.TemporaryDirectory() as home:
        try:
            got = play_exported.play(exe, plan, Path(home), say=say)
        except play_exported.PlayError as e:
            return f"play: {e}"
    say(f"  played {len(plan)} steps, {sum(1 for l in got if l.get('t') != 'tick')} things happened")
    return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("games", nargs="*")
    ap.add_argument("--out", type=Path, default=ROOT / "dist")
    a = ap.parse_args()
    games = a.games or sorted(p.stem for p in PLANS.glob("*.json"))
    if not games:
        print("no game has a plan in tests/play_plans")
        return 1
    bad = {}
    for g in games:
        print(f"{g}", flush=True)
        err = one(g, a.out.resolve(), say=lambda s: print(s, flush=True))
        print(f"  {'FAILED: ' + err if err else 'ok'}", flush=True)
        if err:
            bad[g] = err
    print(f"\n{len(games) - len(bad)} of {len(games)} games exported and played" + (f"; failed: {', '.join(bad)}" if bad else ""))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
