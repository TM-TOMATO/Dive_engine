"""Reports that look alike (M6-2): for a bug report, the other reports and hunt candidates of the
home that may be about the same thing. No AI. A hint beside the report, never a decision: nothing
is closed or merged on it.

What is compared (the weights were measured):
  broken  - the game's invariants (games/<game>/invariants.json) the recording breaks when it is
            replayed on the rules as they are now: the strongest sign, when a game has invariants
  text    - the reporter's words, by shared letter pairs and triples (works for Korean as it is);
            counts as a sign of its own only when two reports are worded nearly the same
  events  - what happened in the last seconds before the report (event types, how often)
  level   - the same level

    python -m dive.similar <game> [--home DIR] [--report ID] [--json]
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sys
import time
from collections import Counter
from pathlib import Path

from . import assertions as A
from . import lang as L
from . import hunt as H
from . import recorder as R
from . import schema as S

CLUES = 4           # counted up when `clues` takes something else from a recording: those kept are of no use then
LAST = 180          # ticks before the report whose events are compared (3 s at 60 a second)
RETRY = 300         # seconds after which a report that could not be replayed is tried again
SHOW = 0.34         # a pair scoring less is not shown
TOP = 3
WORDED_ALIKE = 0.5  # the words of two reports nearly the same (measured: two people's reports of one bug
                    # share almost no wording, under 0.2; unrelated reports reach 0.34)
# How much each sign counts. Broken invariants decide when both recordings break some; without
# them the words and what happened carry it.
W_BROKEN, W_TEXT, W_EVENTS, W_LEVEL = 0.5, 0.25, 0.15, 0.10


def _grams(text: str) -> Counter:
    t = "".join(text.split())
    return Counter(t[i:i + k] for k in (2, 3) for i in range(len(t) - k + 1))


def _cos(a: dict, b: dict) -> float:
    dot = sum(v * b.get(k, 0.0) for k, v in a.items())
    na, nb = math.sqrt(sum(v * v for v in a.values())), math.sqrt(sum(v * v for v in b.values()))
    return dot / (na * nb) if na and nb else 0.0


def _breaks(rule: dict, res: R.ReplayResult, report: dict, game, by_maker: set[int]) -> bool:
    """Do the rules break this invariant in the recording? What a command of the maker's own did (it
    begins in one of the ticks `by_maker`; "hp rises only on a respawn": the heal button) is not their
    doing, for as long as it stays so. What they break before it is, and once it held again."""
    def judge(rule: dict, since: int | None = None) -> dict:
        rng = {} if since is None else {"range": {**rule.get("range", {}), "from": since}}
        return A.evaluate({**rule, **rng}, res.frames, res.world.scene, report["trigger_tick"], game)
    # (what holds for as long as the rule is broken)
    broken = {"always": {**rule, "kind": "never"}, "after": {**rule, "kind": "always", "pred": rule.get("when")}}.get(rule["kind"], {**rule, "kind": "always"})
    r = judge(rule)
    while not r["pass"]:
        t = r.get("first_fail_tick")
        if t not in by_maker:
            return True
        r = judge(broken, t)
        if r["pass"]:       # (it stays so to the end)
            return False
        r = judge(rule, r["first_fail_tick"])
    return False


def clues(game, report: dict, invariants: list[dict], last: int = LAST) -> dict:
    """What a report is compared by. The recording is replayed on the rules as they are now; a
    report that cannot be replayed (another game's level, rules that fail) keeps level and text."""
    out = {"level": report["level"]["name"], "text": "" if report.get("candidate") else report.get("user_comment", ""),
           "broken": [], "events": {}, "replayed": False}
    if report.get("candidate", {}).get("kind") == "invariant":
        out["broken"] = [report["candidate"]["rule"]]      # (what the hunt found; the replay below adds the rest)
    try:
        crowd = R.crowd(game)   # (left out of the frames, but for what an invariant is about)
        need = A.kinds_needed([a["assertion"] for a in invariants], crowd, game, report["keyframe_state"]) if crowd else ()
        res = R.replay(report, game=game, without=R.crowd(game, need))
    except Exception:  # noqa: BLE001 - a hint: whatever stops the replay, the rest still compares
        return out
    out["replayed"] = True
    broken = set(out["broken"])
    by_maker = {r["tick"] for r in report["input_history"] if R.by_maker(game, r["cmd"])}
    if report.get("maker_before"):      # (what is broken from the first moment on may be what that one did)
        by_maker.add(res.frames[0]["tick"])
    for a in invariants:
        try:
            if _breaks(a["assertion"], res, report, game, by_maker):
                broken.add(a["name"])
        except Exception:  # noqa: BLE001 - a broken invariant is not this report's business
            continue
    out["broken"] = sorted(broken)
    ev = Counter(e["type"] for f in res.frames[-last:] for e in f["events"])
    out["events"] = {k: round(1 + math.log(v), 3) for k, v in ev.items()}
    return out


def score(a: dict, b: dict, text_a: dict, text_b: dict) -> tuple[float, list[str]]:
    """How alike two reports' clues are (0..1) and why, in the user's words. No why: not shown.
    The same level and the same kind of events are not enough alone (in a small game most reports
    share both): the two must break the same invariant or be worded nearly the same."""
    why, s = [], 0.0
    ba, bb = set(a["broken"]), set(b["broken"])
    if ba or bb:
        both = ba & bb
        s += W_BROKEN * len(both) / len(ba | bb)
        if both:
            why.append(L.t("같은 판정식 위반: ", "breaks the same check: ") + ", ".join(sorted(both)[:3]))
    t = _cos(text_a, text_b) if a["text"] and b["text"] else 0.0
    s += W_TEXT * t
    if t >= WORDED_ALIKE:
        why.append(L.t("신고문이 거의 같음", "nearly the same words"))
    e = _cos(a["events"], b["events"])
    s += W_EVENTS * e
    if e >= 0.8 and a["events"]:
        why.append(L.t("직전에 비슷한 일이 일어남", "something alike happened just before"))
    if a["level"] == b["level"]:
        s += W_LEVEL
        why.append(L.t("같은 레벨", "the same level"))
    if not (ba or bb):      # no invariants to go by: the other signs are all there is
        s /= 1 - W_BROKEN
    if not (ba & bb or t >= WORDED_ALIKE):
        why = []
    return round(s, 3), why


def vectors(all_clues: dict[str, dict]) -> dict[str, dict]:
    """Each report's words as weighted letter groups: a group every report has counts for little.
    (As if there were a few more in other words: of a game's first two reports, both the same, every
    group would else be one that "every report has", and nothing would count.)"""
    grams = {i: _grams(c["text"]) for i, c in all_clues.items()}
    df = Counter(g for c in grams.values() for g in c)
    n = len(grams) + 3
    return {i: {g: (1 + math.log(c)) * math.log((n + 1) / (df[g] + 1)) for g, c in cs.items()} for i, cs in grams.items()}


def rank(all_clues: dict[str, dict], top: int = TOP, show: float = SHOW) -> dict[str, list[dict]]:
    """{id: [{"id", "score", "why"}]} best first, for every report that has a look-alike."""
    ids = sorted(all_clues)
    vec = vectors(all_clues)
    out = {}
    for i in ids:
        row = []
        for j in ids:
            if i != j:
                s, why = score(all_clues[i], all_clues[j], vec[i], vec[j])
                if s >= show and why:
                    row.append({"id": j, "score": s, "why": why})
        if row:
            out[i] = sorted(row, key=lambda x: (-x["score"], x["id"]))[:top]
    return out


# ------------------------------------------------------------------ a home's reports
SKIP_STATUS = ("dismissed", "promoted")     # a candidate decided: its report (or nothing) stands for it


def _reports(home: Path, game: str) -> dict[str, tuple[Path, dict]]:
    out = {}
    for d, pat in (("bug_reports", "*.json"), ("candidates", "h*.json")):
        for p in sorted((home / d).glob(pat)) if (home / d).is_dir() else []:
            try:
                r = json.loads(p.read_text(encoding="utf-8"))
                if r.get("game", "tilerun") == game and r.get("status") not in SKIP_STATUS and "level" in r:
                    out[str(r["id"])] = (p, r)
            except (ValueError, KeyError, TypeError, OSError):
                continue
    return out


# ------------------------------------------------------------------ alike in meaning
# Two reports of one thing in different words share few letters ("코인이 할수 있는게 없음" and
# "코인이 쓸곳이 부족함": 0.19, the bar is 0.5), and no invariant is broken by a complaint about
# the design. Whether they mean the same is a reading, and the reader is the agent of the user's
# own chat while one is connected (the gateway hands it the texts and takes its answer). What it
# said is kept in <home>/similar_said.json: {game: {report id: {"same": [ids], "why", "by"}}}.
ASK_AGAIN = 120.0   # seconds before reports handed to a chat that did not answer are handed out again
ASK_TIMES = 2       # ... and how many times at most
TEXTS = 40          # the newest reports whose words are given


def _said_file(home: Path) -> Path:
    return Path(home) / "similar_said.json"


def said(home: Path, game: str) -> dict:
    try:
        d = json.loads(_said_file(home).read_text(encoding="utf-8")).get(game) or {}
    except (OSError, ValueError, AttributeError):
        return {}
    return d if isinstance(d, dict) else {}


def _keep_said(home: Path, game: str, mine: dict) -> None:
    try:
        whole = json.loads(_said_file(home).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        whole = {}
    whole = whole if isinstance(whole, dict) else {}
    whole[game] = mine
    R.write_whole(_said_file(home), json.dumps(whole, ensure_ascii=False, indent=1))


def _worded(home: Path, game: str) -> dict[str, str]:
    """The reports a person worded (a hunt's candidate has no words of a person's), by id."""
    return {rid: " ".join(str(r.get("user_comment") or "").split())[:300] for rid, (p, r) in _reports(home, game).items()
            if p.parent.name == "bug_reports" and r.get("source", "human") == "human" and str(r.get("user_comment") or "").strip()}


def to_compare(home: Path, game: str, mark: bool = True) -> dict | None:
    """What to hand a chat agent: {"reports": [{"id", "text"}], "judge": [ids]} - the reports not
    yet read for their meaning (`judge`) among the words of the newest ones. None: nothing to
    ask (fewer than two worded reports, all read, or asked just now). `mark`: note that they
    were handed out."""
    texts = _worded(home, game)
    if len(texts) < 2:
        return None
    mine, now = said(home, game), time.time()
    asked = mine.get("_asked") or {}
    judge = [i for i in sorted(texts) if i not in mine
             and (asked.get(i) or [0, 0])[1] < ASK_TIMES and now - (asked.get(i) or [0, 0])[0] > ASK_AGAIN]
    if not judge:
        return None
    if mark:
        for i in judge:
            asked[i] = [now, (asked.get(i) or [0, 0])[1] + 1]
        mine["_asked"] = asked
        _keep_said(home, game, mine)
    show = sorted(texts)[-TEXTS:]
    return {"reports": [{"id": i, "text": texts[i]} for i in sorted(set(show) | set(judge))], "judge": judge}


def say(home: Path, game: str, links: list[dict], by: str = "") -> dict:
    """Keep a chat agent's answer: [{"report_id", "same_as": [ids], "why"}]. An item with an unknown id is
    refused, and that id named; a report said to be like none is remembered as read."""
    texts = _worded(home, game)
    mine, kept, bad = said(home, game), [], []
    for link in links if isinstance(links, list) else []:
        rid = str((link or {}).get("report_id") or "")
        same = (link or {}).get("same_as") or []
        same = [str(x) for x in (same if isinstance(same, list) else [same]) if str(x) != rid]
        if unknown := [x or "?" for x in (rid, *same) if x not in texts]:
            bad += unknown
            continue
        mine[rid] = {"same": sorted(set(same)), "why": " ".join(str(link.get("why") or "").split())[:200], "by": by}
        kept.append(rid)
    if kept:
        _keep_said(home, game, mine)
    return {"kept": kept, "unknown": list(dict.fromkeys(bad))}


def by_meaning(home: Path, game: str) -> dict[str, list[dict]]:
    """{id: [{"id", "score", "why"}]} from what was said, both ways, for reports still there."""
    there, out = _reports(home, game), {}
    for rid, v in said(home, game).items():
        if rid.startswith("_") or rid not in there or not isinstance(v, dict):
            continue
        why = [L.t("같은 뜻의 신고", "a report that means the same") + (f": {v['why']}" if v.get("why") else "") + (L.t(f" ({v['by']}의 판단)", f" (as {v['by']} judged)") if v.get("by") else "")]
        for other in v.get("same") or []:
            if other in there:
                for a, b in ((rid, other), (other, rid)):
                    if all(x["id"] != b for x in out.setdefault(a, [])):
                        out[a].append({"id": b, "score": 1.0, "why": why})
    return out


def state(home: Path) -> tuple:
    """Changes when a report or candidate is added, changed or removed (what to poll)."""
    out = []
    try:
        out.append(("similar_said.json", _said_file(home).stat().st_mtime_ns))
    except OSError:
        pass
    for d in ("bug_reports", "candidates"):
        try:
            out += sorted((e.name, e.stat().st_mtime_ns) for e in os.scandir(home / d) if e.name.endswith(".json"))
        except OSError:
            continue
    return tuple(out)


def for_home(home: Path, game) -> dict[str, list[dict]]:
    """Look-alikes among the home's reports and waiting candidates of this game. Clues are kept in
    <home>/similar_cache.json per report file and build, so only new reports are replayed."""
    if isinstance(game, str):
        game = S.load_game(game)
    reps = _reports(home, game.name)
    if len(reps) < 2:
        return {}
    meant = by_meaning(home, game.name)
    build = R.build_id(game)
    invariants = H.load_invariants(game, home)[0]
    rules = H.says([CLUES, [[a.get("name"), a.get("assertion")] for a in invariants]])      # (what they say, not how many)
    cache_file = home / "similar_cache.json"
    try:
        cache = json.loads(cache_file.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        cache = {}
    all_clues, keep = {}, {}
    for rid, (p, r) in reps.items():
        key = f"{rid}:{p.stat().st_mtime_ns}:{build}:{rules}"
        c = cache.get(key)
        if not c or (not c.get("replayed") and time.time() - c.get("tried", 0) > RETRY):
            c = clues(game, r, invariants)
            if not c["replayed"]:   # (kept for a while only: the rules may have been busy building)
                c["tried"] = time.time()
        all_clues[rid], keep[key] = c, c
    if keep != cache:
        R.write_whole(cache_file, json.dumps(keep, ensure_ascii=False))
    out = rank(all_clues)
    for rid, rows in meant.items():     # what was read as the same comes first
        out[rid] = (rows + [x for x in out.get(rid, []) if all(x["id"] != r["id"] for r in rows)])[:TOP]
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="dive.similar", description=__doc__.split("\n")[0])
    ap.add_argument("game")
    ap.add_argument("--home", default=os.environ.get("DIVE_HOME", "."))
    ap.add_argument("--report")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args(argv)
    out = for_home(Path(a.home).resolve(), a.game)
    if a.report:
        out = {a.report: out.get(a.report, [])}
    if a.json:
        print(json.dumps(out, ensure_ascii=False))
    else:
        for rid, row in out.items():
            for x in row:
                print(f"{rid}  ~  {x['id']}  {x['score']:.2f}  {'; '.join(x['why'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
