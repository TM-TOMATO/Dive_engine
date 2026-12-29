"""Static helpers for checking acceptance assertions (Dive gateway; copied from the frozen v1 core).

names_used: field / kind / event names an assertion refers to (for the "names the spec does not define" lint).
tick_shift_failures: shift every tick constant by one tick and report the shifts that flip PASS to FAIL.
"""

from __future__ import annotations

import copy
from typing import Callable

def names_used(a, out: set[str] | None = None, events: bool = True, judged: Callable | None = None) -> set[str]:
    """Field, entity-kind and event names an assertion refers to. `events=False`: without the events and
    what is asked of them ("where"). `judged` says which names of a path count (all, without it)."""
    out = set() if out is None else out
    if isinstance(a, dict):
        for k, v in a.items():
            if k in ("path", "prev", "delta", "streak", "since_start") and isinstance(v, str):
                ref, _, rest = v.partition(".")
                parts = rest.split(".") if judged is None else judged(ref, rest.split("."))
                out.update(x for x in parts if x and not x.replace(",", "").lstrip("-").isdigit()
                           and "," not in x)
                if not ref.startswith("e:"):
                    out.add(ref)
            elif k in ("any", "all") and isinstance(v, str):
                out.add(v)
            elif k in ("event", "ticks_since", "count_events") and isinstance(v, str):
                out.update([v] if events else [])
            elif k == "where" and isinstance(v, dict):
                out.update(v if events else [])
            elif k == "entities_overlap" and isinstance(v, list):
                out.update(x for x in v if isinstance(x, str))
            if k != "define" or not isinstance(v, dict):
                names_used(v, out, events, judged)
            else:
                for d in v.values():
                    names_used(d, out, events, judged)
    elif isinstance(a, list):
        for x in a:
            names_used(x, out, events, judged)
    return out


TICKISH = ("ticks_since", "streak")


def tickish(x, defs: dict, depth: int = 0) -> bool:
    if depth > 8:
        return False
    if isinstance(x, dict):
        # (since_start is how much a value changed: ticks only when the value is the tick)
        if any(k in x for k in TICKISH) or x.get("since_start") == "world.tick":
            return True
        if isinstance(x.get("use"), str) and x["use"] in defs:
            return tickish(defs[x["use"]], defs, depth + 1)
        return any(tickish(v, defs, depth + 1) for v in x.values())
    if isinstance(x, list):
        return any(tickish(v, defs, depth + 1) for v in x)
    return False


def int_sites(x, path: list, out: list) -> None:
    if isinstance(x, bool):
        return
    if isinstance(x, int):
        out.append(path)
    elif isinstance(x, dict):
        for k, v in x.items():
            if k not in TICKISH and k not in ("path", "prev", "delta", "since_start", "where", "use", "event"):
                int_sites(v, path + [k], out)
    elif isinstance(x, list):
        for i, v in enumerate(x):
            int_sites(v, path + [i], out)


def tick_sites(node, path: list, defs: dict, out: list) -> None:
    """Paths to integer literals compared against a tick count (or after.within)."""
    if isinstance(node, dict):
        c = node.get("cmp")
        if isinstance(c, list) and len(c) == 3:
            for side, other in ((0, 2), (2, 0)):
                if tickish(c[side], defs) and not tickish(c[other], defs):
                    int_sites(c[other], path + ["cmp", other], out)
        for k, v in node.items():
            tick_sites(v, path + [k], defs, out)
    elif isinstance(node, list):
        for i, v in enumerate(node):
            tick_sites(v, path + [i], defs, out)


def tick_shift_failures(assertion: dict, passes: Callable[[dict], bool], errors: tuple = (ValueError,),
                        limit: int = 12) -> list[dict]:
    """passes(assertion) evaluates on the original recording. Returns [{"at", "change"}] for each +-1 tick
    shift of a tick constant (compared against ticks_since, streak or the change of world.tick, or
    after.within) that FAILS."""
    defs = assertion.get("define") or {}
    sites: list = []
    tick_sites(assertion, [], defs, sites)
    if isinstance(assertion.get("within"), int) and assertion.get("kind") == "after":
        sites.append(["within"])
    out = []
    for path in sites[:limit]:
        for d in (-1, 1):
            a = copy.deepcopy(assertion)
            node = a
            for k in path[:-1]:
                node = node[k]
            v = node[path[-1]]
            if v + d < 0:
                continue
            node[path[-1]] = v + d
            try:
                ok = passes(a)
            except errors:
                continue
            if not ok:
                out.append({"at": "/".join(map(str, path)), "change": f"{v} -> {v + d}"})
    return out
