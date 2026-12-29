"""Judging plays of a hunt against the game's specification (M6-5): the hunt's third layer.

The hunt's own checks find a play that crashes or breaks an invariant. A play that breaks a rule
nobody wrote an invariant for passes them. So, when the user has the engine's AI calls on
(dive/ai.py) and the game has a specification (<home>/docs/*.md), some of the plays that nothing
flagged are shown to Haiku, one question each: does this recording contradict a rule the
specification states? A "yes" becomes a candidate like any other finding of the hunt, for a person
to look at. It is never more than that: the model is wrong often enough (docs/dev/hunting.md
has the numbers).

Which plays: the most unusual ones by plain statistics (how often each event happened, where the
controlled entity ended) and as many picked at random; 20 in all for one hunt at most (the limit
"hunt_judge_per_ref" of dive/ai.py).

What the specification leaves out and the game does on purpose can be written down for the judge in
games/<game>/invariants.json: "judge_notes": ["...", ...].
"""

from __future__ import annotations

import json
import random
import statistics
import time
from pathlib import Path

from . import ai
from . import lang as L
from . import hunt as H
from . import recorder as R
from . import remote as RM
from . import tidy as T

PICK = 20           # plays shown to the model in one hunt: half the most unusual, half at random
SYSTEM = "You are a QA tester reading one recorded play of a game against its specification. Answer with the JSON asked for and nothing else."

PROMPT = """You review one recorded play of the game "{game}". The commands were given at random.
Compare what happened with the game's specification. Report a bug ONLY if the recording shows a
concrete behaviour that contradicts a rule stated in the specification: cite the rule and the tick.
What the specification allows is not a bug, however odd the play looks. If nothing contradicts it,
answer "ok". When unsure, answer "ok".
The state rows are samples: what happens between two rows is not shown (a body can meet a wall or a
ceiling, stop or turn in between). A difference that a tick not shown could explain is not a bug,
and neither is one that rests only on your own arithmetic over many ticks.
{notes}
=== ABOUT THE GAME ===
{about}

=== SPECIFICATION ===
{spec}

=== LEVEL ===
{level}

=== RECORDING ===
{trace}

Return ONLY JSON: {{"verdict": "bug" | "ok", "tick": <tick or null>, "rule": "<the rule of the specification that is broken>", "evidence": "<what the recording shows>"}}
"""


def notes(game) -> list[str]:
    try:
        d = json.loads((RM.ROOT / "games" / game.name / "invariants.json").read_text(encoding="utf-8-sig"))
        return [str(x) for x in d.get("judge_notes", []) if str(x).strip()]
    except (OSError, ValueError, AttributeError):
        return []


def unflagged(results: list[dict], passed=()) -> list[dict]:
    """The plays that came to their end and in which nothing was found, or only what is no bug (`passed`:
    the rules the user dismissed)."""
    return [r for r in results if all(f["rule"] in passed for f in r["flags"]) and r.get("stats") is not None and r.get("ticks")]


def pick(results: list[dict], n: int = PICK, seed: int = 0, passed=()) -> list[dict]:
    """The plays to show: of those nothing flagged, the n/2 that stand out most in any one number
    (in standard deviations among these plays), then others at random up to n."""
    pool = unflagged(results, passed)
    if len(pool) <= n:
        return pool
    z = {r["id"]: 0.0 for r in pool}
    for k in sorted({k for r in pool for k in r["stats"]}):
        vals = [r["stats"].get(k, 0) for r in pool]
        mu, sd = statistics.fmean(vals), statistics.pstdev(vals)
        if sd:
            for r, v in zip(pool, vals):
                z[r["id"]] = max(z[r["id"]], abs(v - mu) / sd)
    out = sorted(pool, key=lambda r: (-z[r["id"]], r["id"]))[:n // 2]
    took = {r["id"] for r in out}
    rest = [r for r in pool if r["id"] not in took]
    return out + random.Random(seed).sample(rest, min(n - len(out), len(rest)))


def as_report(game, level: str, text: str, play: dict) -> dict:
    """The play as a report (so that it replays, and a candidate can be made of it)."""
    scene = game.parse_scene(text, level)
    w = RM.new_world(game, scene, play["seed"])
    snap0, setup = w.snapshot(), list(w.events)
    run = H._Run(w).to(play["ticks"], H._by_tick(play["played"]))
    return H._report(game, scene, play["seed"], snap0, play["played"], run.hashes, play["ticks"], setup=setup)


def question(game, spec: str, report: dict) -> str:
    without = R.crowd(game)
    res = R.replay(report, game=game, without=without)
    ns = notes(game)
    return PROMPT.format(
        game=game.name, about=game.config.get("about", ""), spec=spec,
        notes=("Clarifications of the specification (these behaviours are correct, never report them):\n"
               + "\n".join(f"- {n}" for n in ns) + "\n") if ns else "",
        level=T.level_text(game, report),
        trace=T.trace(game, {**report, "source": "hunt"}, res.frames, without))


def _verdict_in(text: str) -> dict:
    """The last JSON object in a text that has a "verdict" (a model that thinks again writes two)."""
    found, at = {}, text.find("{")
    while at >= 0:
        end = at + 1
        try:
            d, after = json.JSONDecoder().raw_decode(text, at)
            if "verdict" in d:
                found, end = d, after
        except ValueError:
            pass
        at = text.find("{", end)
    return found


def read_answer(text: str) -> dict:
    """{"verdict": "bug" | "ok", "tick", "rule", "evidence", "read"}. "read" is false for an answer that
    is neither: no verdict in it, or a "bug" that says nothing of itself. Its verdict is "ok" (a play is
    a candidate only on a clear "bug")."""
    d = _verdict_in(text)
    said, tick = str(d.get("verdict", "")).strip().lower(), d.get("tick")
    # (half a surrogate pair, which JSON can hold, cannot be written to a file)
    rule, evidence = (str(d.get(k) or "").strip().encode("utf-8", "replace").decode("utf-8") for k in ("rule", "evidence"))
    bug = said == "bug" and bool(rule or evidence)
    return {"verdict": "bug" if bug else "ok", "tick": tick if isinstance(tick, int) and not isinstance(tick, bool) else None,
            "rule": rule[:300], "evidence": evidence[:600], "read": bug or said == "ok"}


def read_plays(home: Path, game: str, build: str) -> set[str]:
    """The plays of this build a model read already (<home>/hunt_read.json): a hunt on the same build
    plays the same plays, and reading the same twenty again would spend the day's calls on nothing."""
    try:
        d = json.loads((home / "hunt_read.json").read_text(encoding="utf-8")).get(game) or {}
        return set(d.get("read") or []) if d.get("build") == build else set()
    except (OSError, ValueError, AttributeError, TypeError):
        return set()


def keep_read(home: Path, game: str, build: str, read: set[str]) -> None:
    p = home / "hunt_read.json"
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        d = {}
    if not isinstance(d, dict):
        d = {}
    d[game] = {"build": build, "read": sorted(read)}
    R.write_whole(p, json.dumps(d, ensure_ascii=False))


def _left_out(home: Path, game, texts: dict[str, str]) -> list[str]:
    """What the questions about plays on these levels have no room for."""
    spec = T.spec_left_out(home)
    cut = {name: T.level_left_out(game, text) for name, text in sorted(texts.items())}
    return ([f"specification: {spec}"] if spec else []) + [f"level {name}: the last {n} characters" for name, n in cut.items() if n]


def judge_hunt(home: Path, game, results: list[dict], texts: dict[str, str], ticks: int, build: str, seed: int = 0,
               say=lambda s: None, wanted: bool = False, stop=None) -> dict:
    """Ask about the picked plays and keep each "bug" as a candidate. {"asked", "bugs", "new": [...],
    "skipped": why nothing or not everything was asked, "failed": the same for the last line of the hunt,
    where the user has reason to think that it was, "unreadable": how many answers could not be read (those
    plays are asked about again), "not_shown": why, for each play that no question could be made of (another
    is asked about in its place), "left_out": what of the specification and the levels was too long to be
    shown}. Says nothing when it is simply off, unless `wanted` (the user asked for the judging by name).
    Plays read in an earlier hunt of this build are passed over. `stop()`: why no further play is asked about, if so."""
    out = {"asked": 0, "bugs": 0, "new": [], "skipped": None, "failed": None, "unreadable": 0, "not_shown": [], "left_out": []}
    hunt_id = f"{game.name}:{build}:{seed}:{time.time_ns()}"     # (one hunt, however soon after another)
    most = ai.settings(home)["limits"]["hunt_judge_per_ref"]

    def end(how: str, why: str, failed: str = "") -> None:
        out.update(skipped=why, failed=failed or None)
        say(L.t(f"  AI 판정 {how}: {failed or why}", f"  AI judging {how}: {failed or why}"))

    def limit(e: ai.AiLimit) -> str:
        """(As many as the user lets one hunt ask, and no more: that is no failure.)"""
        return L.t(f"한도에 닿음 ({e})", f"the limit is reached ({e})") if out["asked"] < most else ""

    def name(p: dict) -> str:
        return f"ai:{p['level']}#{p['id']}.{seed}"

    try:
        ai.check(home, "hunt_judge", hunt_id)
    except ai.AiLimit as e:
        end(L.t("안 함", "not done"), str(e), limit(e))
        return out
    except ai.AiOff as e:
        out["skipped"], gone = str(e), str(e) == ai.NO_CLAUDE   # (then it is on, and the user thinks that it reads)
        if wanted or gone:
            end(L.t("안 함", "not done"), str(e), L.t("`claude` 명령이 없습니다", "there is no `claude` command") if gone else str(e))
        return out
    spec = T.spec_text(home)
    if not spec.strip():
        out["skipped"] = "the game has no specification to judge by (<home>/docs/*.md)"
        if wanted:
            end(L.t("안 함", "not done"), out["skipped"], L.t("게임의 명세 문서가 없습니다 (<home>/docs/*.md)", "the game has no spec document (<home>/docs/*.md)"))
        return out
    store = H.Candidates(home)
    known = store.known(game.name, build)
    passed = {rule for rule, c in known.items() if c["status"] == "dismissed"}
    read = read_plays(home, game.name, build)
    fit = unflagged(results, passed)
    left = [p for p in fit if name(p) not in known and name(p) not in read]
    if not left:
        if fit:
            out["skipped"] = "every unflagged play of this build was read already or cannot be shown"
            say(L.t("  AI 판정: 이 빌드에서 걸리지 않은 판은 이미 다 읽었거나 보여 줄 수 없는 판입니다", "  AI judging: the rounds this build did not flag were all read already or cannot be shown"))
        else:
            by = ", ".join(sorted({f["rule"] for p in results for f in p["flags"]}))[:200]
            end(L.t("안 함", "not done"), f"every play of this hunt was flagged by {by}", L.t(f"모든 판이 걸림 ({by})", f"every round was flagged ({by})"))
        return out
    plays = pick(left, PICK, seed, passed)
    say(L.t(f"  AI 판정: 걸리지 않은 판 가운데 {len(plays)}판을 명세에 비추어 읽습니다", f"  AI judging: reading {len(plays)} of the rounds not flagged against the spec") + (L.t(f" (앞서 읽은 {len(read)}판은 빼고)", f" (leaving out the {len(read)} read before)") if read else ""))
    for p in plays:     # (one that cannot be shown puts another behind the last)
        if stop is not None and (why := stop()):
            end(L.t("멈춤", "stopped"), "stopped", why)
            break
        q, wrong = "", ""
        edited = H.changed(game, build)     # (asked first, too: the new rules would be built, only to find that they are new)
        if not edited:
            try:
                rep = as_report(game, p["level"], texts[p["level"]], p)
                q = question(game, spec, rep)
            except (RM.RemoteError, RM.BuildError, ValueError) as e:
                wrong = str(e)
            edited = H.changed(game, build)     # (then this was a play of other rules)
        if edited:
            end(L.t("멈춤", "stopped"), "the rules were changed since the hunt began", L.t("그사이 규칙이 바뀌었습니다", "the rules changed meanwhile"))
            break
        if wrong:
            out["not_shown"].append(wrong[:300])
            read.add(name(p))
            keep_read(home, game.name, build, read)
            if len(plays) < 2 * PICK:
                plays += pick([x for x in left if x not in plays], 1, seed, passed)
            continue
        try:
            r = ai.ask(home, "hunt_judge", q, system=SYSTEM, ref=hunt_id)
        except ai.AiLimit as e:
            end(L.t("멈춤", "stopped"), str(e), limit(e))
            break
        except (ai.AiOff, RuntimeError, ValueError) as e:
            end(L.t("멈춤", "stopped"), str(e), str(e)[:200])
            break
        out["asked"] += 1
        v = read_answer(r["text"])
        if not v["read"]:
            out["unreadable"] += 1
            continue
        if v["verdict"] == "bug":
            out["bugs"] += 1
            tick = v["tick"] if v["tick"] is not None and rep["keyframe_tick"] <= v["tick"] <= rep["trigger_tick"] else rep["trigger_tick"]
            flag = {"rule": name(p), "kind": "judged", "tick": tick,
                    "detail": f"{v['rule']} — {v['evidence']}" if v["rule"] else v["evidence"]}
            try:
                c = H._candidate(store, game, build, flag, 1, out["asked"], rep)
            except (OSError, ValueError) as e:
                say(L.t(f"  AI가 본 문제를 후보로 남기지 못함: {flag['detail'][:160]} ({e})", f"  a problem the AI saw could not be kept as a candidate: {flag['detail'][:160]} ({e})"))
                continue
            out["new"].append({"id": c["id"], "rule": name(p), "kind": "judged", "level": p["level"], "tick": tick, "detail": flag["detail"]})
            say(L.t(f"  {c['id']}  AI: {flag['detail'][:160]}  ({p['level']}, 틱 {tick})", f"  {c['id']}  AI: {flag['detail'][:160]}  ({p['level']}, tick {tick})"))
        read.add(name(p))
        keep_read(home, game.name, build, read)
    out["left_out"] = _left_out(home, game, {p["level"]: texts[p["level"]] for p in plays})
    if out["left_out"]:     # (a rule the model never saw is a rule nobody checked)
        say(L.t(f"  AI 판정: 너무 길어 모델에게 보여 주지 못하는 부분: {'; '.join(out['left_out'])}", f"  AI judging: too long to show the model: {'; '.join(out['left_out'])}"))
    if out["not_shown"] and not out["asked"] and not out["failed"]:
        out["skipped"], out["failed"] = "no play could be shown", L.t("보여 줄 수 있는 판이 없음", "no round could be shown")
    say(L.t(f"  AI 판정: {out['asked'] - out['unreadable']}판 읽음, 후보 {len(out['new'])}개", f"  AI judging: {out['asked'] - out['unreadable']} round(s) read, {len(out['new'])} candidate(s)"))
    return out
