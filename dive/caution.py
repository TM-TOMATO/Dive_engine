"""A second look at a change before the user accepts it (M6, the review aid): one question to Haiku.

A request from the play window that changed files waits in the review queue (dive/review.py). The
user sees the diff and the agent's own account of it. With the engine's AI calls on (dive/ai.py), a
model that did not make the change reads the diff against the game's specification and the request,
and says whether anything in it deserves a closer look: a rule the specification states removed or
weakened, a rule changed that the request did not ask about, a check made to pass by a special case.
Its answer is shown beside the change as "주의" with the reasons. It decides nothing: accepting and
reverting stay with the user.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

from . import ai
from . import tidy as T

DIFF_CHARS = 24000
SYSTEM = "You review one change to a game before a person accepts it. Answer with the JSON asked for and nothing else."

PROMPT = """An AI agent changed the code of a game to do what a person asked. Before the person accepts
the change, read its diff against the game's specification and say whether anything in it needs a
closer look.

Flag the change ONLY for one of these, and name the lines:
1. It removes or weakens a behaviour that the specification states (a rule, a value, a timing).
2. It changes how the game behaves somewhere the request is not about, and the specification does
   not ask for that change.
3. It makes a symptom go away by a special case (one level, one entity, one tick, a test's own
   values) instead of by the rule.
A change that does what was asked and leaves every other rule as the specification states it is
fine: do not flag it for style, for comments, for added tests, or because you would have written it
another way. When unsure, do not flag.

=== WHAT THE PERSON ASKED ===
{request}

=== SPECIFICATION ===
{spec}

=== THE CHANGE (unified diff; "-" lines were there before, "+" lines are there now) ===
{diff}

Return ONLY JSON: {{"flag": true | false, "reasons": ["<which lines, and which rule of the specification or which part of the request they go against>"]}}
"""


def question(spec: str, request: str, diff: str) -> str:
    if len(diff) > DIFF_CHARS:
        diff = diff[:DIFF_CHARS] + "\n... (the rest of the diff is left out)"
    return PROMPT.format(request=request.strip() or "(nothing was written)",
                         spec=spec.strip() or "(the game has no specification document)", diff=diff)


def read_answer(text: str) -> dict:
    """{"flag", "reasons", "read"}; an answer that cannot be read flags nothing."""
    m = re.search(r"\{.*\}", text, re.S)
    try:
        d = json.loads(m.group(0)) if m else {}
    except ValueError:
        d = {}
    if not isinstance(d, dict):
        d = {}
    rs = d.get("reasons")
    reasons = [str(x).strip()[:400] for x in rs if str(x).strip()][:4] if isinstance(rs, list) else []
    return {"flag": d.get("flag") is True, "reasons": reasons if d.get("flag") is True else [], "read": bool(d)}


def code_first(diff: str) -> str:
    """The diff with the files of code (.rs, .py) before the rest: when a long change has to be cut,
    what is left out is levels and looks, not rules. (dive/review.py writes "--- label/path" per file.)"""
    parts: list[list[str]] = []
    for ln in diff.split("\n"):
        if not parts or (ln.startswith("--- ") and "/" in ln):
            parts.append([])
        parts[-1].append(ln)
    parts.sort(key=lambda p: not p[0].split(" (")[0].endswith((".rs", ".py")))    # (stable: the order within each kind stays)
    return "\n".join(ln for p in parts for ln in p)


def look(home: Path, change: dict, diff: str | None = None) -> dict:
    """Ask once about this change (a change.json of dive/review.py; `diff`: its whole diff, where
    the change's own was cut for the window). ai.AiOff / ai.AiLimit when it may not be asked.
    {"flag", "reasons", "part": the change was too long to be read whole}."""
    ref = f"{change.get('id', '')}@{change.get('at', '')}"
    ai.check(home, "review_aid", ref)
    diff = code_first(diff if diff else "\n".join(change.get("diff") or []))
    r = ai.ask(home, "review_aid", question(T.spec_text(home), change.get("request", ""), diff), system=SYSTEM, ref=ref)
    out = read_answer(r["text"])
    return {"flag": out["flag"], "reasons": out["reasons"], "part": len(diff) > DIFF_CHARS}
