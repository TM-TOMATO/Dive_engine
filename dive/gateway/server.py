"""MCP gateway (mcp SDK 2.x MCPServer) for any Dive Engine game.

Run:  uv run dive-mcp                 (stdio; with $DIVE_GAME one game for the whole connection, without it
                                       every game under games/: list_games, use_game, and a play window's
                                       request picks its game by itself)
Data: $DIVE_HOME (or $TILERUN_HOME, default: current dir) / bug_reports, regression, levels, rooms

The tools, their command help and the observation format come from the game's declarations
(games/<name>/game.py), so an AI sees the same interface for every game. The MCP server is named
after the game, e.g. tools appear as mcp__tilerun__step_simulation.

Code is hot-reloaded: every tool call checks the build id (kernel + modules + game sources) and, if
the sources changed (e.g. the agent edited games/tilerun/game.py), reloads them first. Live worlds
are dropped on reload because they were built by the old code.
"""

from __future__ import annotations

import contextlib
import functools
import importlib
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from collections import Counter
from itertools import accumulate
from pathlib import Path
from typing import Any

from mcp.server.mcpserver import Context, Image, MCPServer

import dive
from dive import assertion_lint as AL
from dive import assertions as A
from dive import lang as L
from dive import recorder as R
from dive import remote as RM
from dive import schema as S
from dive import world as W

HOME = Path(os.environ.get("DIVE_HOME") or os.environ.get("TILERUN_HOME", ".")).resolve()
REPORTS = HOME / "bug_reports"
REGRESSION = HOME / "regression"
ROOT = Path(dive.__file__).resolve().parent.parent
_games = S.games

VARIANT = os.environ.get("DIVE_INSTRUCTIONS") or os.environ.get("TILERUN_INSTRUCTIONS", "e")
# Play feedback (dive/feedback.py): the play window's prompt reaches the agent of the user's chat.
# Off where the instructions variant is set explicitly (evaluation runs keep their tool set and text)
# and for the agent the launcher itself runs (DIVE_FEEDBACK=0).
FEEDBACK = os.environ.get("DIVE_FEEDBACK",
                          "0" if (os.environ.get("DIVE_INSTRUCTIONS") or os.environ.get("TILERUN_INSTRUCTIONS")) else "1") == "1"
# Keeping a game its maker's own (dive/making.py, docs/dev/own_look.md): with the play feedback, and
# for the agent the launcher runs (DIVE_MAKING=1). Off in evaluation runs like the feedback tools.
MAKING = os.environ.get("DIVE_MAKING", "1" if FEEDBACK else "0") == "1"
# An evaluation run goes on hearing what it always did: whatever the tools learned to say since is for the others.
EVALUATION = not (FEEDBACK or MAKING)
# The game the tools work on. With $DIVE_GAME it is that one for the whole connection (PINNED);
# without it, it is the game in use, changed with use_game or by a play window's request.
PINNED = bool(os.environ.get("DIVE_GAME"))
# One connection for every game: no game was named, and this is not an evaluation run.
HUB = FEEDBACK and not PINNED


def _load(name: str) -> S.Game:
    """A game that was not in use yet. What was read of one that does not load is forgotten: mended, it is read anew."""
    try:
        return S.load_game(name)
    except Exception:
        for m in [m for m in sys.modules if f"{m}.".startswith(f"games.{name}.")]:
            del sys.modules[m]
        raise


def _first_game() -> tuple[str, S.Game]:
    """The game to begin with. A slip in one must not keep a connection for every game from starting: then it
    is the first that loads (use_game says what is wrong with the other)."""
    first = os.environ.get("DIVE_GAME") or ("tilerun" if "tilerun" in _games() or not _games() else _games()[0])
    for name in dict.fromkeys([first, *_games()]) if HUB else ():
        try:
            return name, _load(name)
        except Exception as e:  # noqa: BLE001 - whatever is wrong with that game
            print(f"{name} does not load: {type(e).__name__}: {e}", file=sys.stderr)
    return first, S.load_game(first)


GAME, _game = _first_game()
_state: dict[str, Any] = {"game": _game, "worlds": {}, "snapshots": {}, "n": 0, "build": R.build_id(_game)}
_others: dict[str, dict] = {}   # the worlds and snapshots of the games not in use now


def G() -> S.Game:
    return _state["game"]


def _level_dirs() -> list[Path]:
    """$DIVE_HOME's level folders first, then the game's own (games/<name>/levels), as dive.play."""
    return [HOME / d for d in G().config.get("level_dirs", ("levels", "rooms"))] + [RM.ROOT / "games" / G().name / "levels"]


def _level_ext() -> str:
    return G().config.get("level_ext", ".txt")


def _code_map() -> str:
    rust = G().config.get("rust")
    if rust and RM.backend(G()) == "rust":
        if FEEDBACK:
            return (f"{rust['dir']}/src/ (its rules) or native/dive_core/src/ (the engine's core), in Rust, rebuilt at the next tool call; "
                    f"games/{GAME}/: look.json, levels/, direction.md, invariants.json and the declarations the tools use")
        return (f"{rust['dir']}/src/ (the game rules, Rust) or native/dive_core/src/ (engine core, Rust: "
                "physics, tile scene, world, snapshots); edits are rebuilt automatically on the next tool call. "
                f"games/{GAME}/ holds only the declarations the tools use (commands, entity summaries) and "
                "dive/ the recorder and assertion language (Python)")
    return G().config.get("code_map") or (
        f"games/{GAME}/ (game.py rules, consts.py tuning) or dive/ (modules/ physics, tilemap and movers, "
        "recorder.py recording/replay)")


# ------------------------------------------------------------- instructions
def _instructions(variant: str) -> str:
    about = G().config.get("about", f"Headless deterministic game core ({GAME}).")
    ins = {
        # A: original wording (Phase 1 baseline)
        "a": (f"{about} Typical bug workflow: list_bug_reports -> replay_bug_report (check reproduced) -> "
              "evaluate_assertion until you have one that FAILS on the current code -> edit the game code "
              "-> evaluate_assertion again (PASS) -> run_regression_suite -> promote_to_regression -> "
              "set_report_status."),
        # B: states what the tools can and cannot see
        "b": (f"{about}\n"
              "There is no shell: these tools are how you run anything (run_regression_suite runs the "
              "regression tests, replay_bug_report / step_simulation run the game).\n"
              "Bug workflow: list_bug_reports -> replay_bug_report (check `reproduced`) -> "
              "evaluate_assertion until one FAILS on the current code -> fix the root cause, which can be "
              f"anywhere under {_code_map()} -> evaluate_assertion again (PASS) -> run_regression_suite -> "
              "promote_to_regression -> set_report_status.\n"
              "What a report can and cannot show:\n"
              "* It replays from its oldest kept keyframe. State created earlier (level load, an event "
              "before the keyframe) is already baked into that keyframe, so a correct fix can still FAIL on "
              "the old report. Verify such fixes on a fresh recording: create_world, reproduce with "
              "dispatch_action/step_simulation, dump_bug_report, then evaluate on the new report.\n"
              "* A symptom may start after the report ends: pass extra_ticks to replay/evaluate.\n"
              "* An assertion is only as good as its predicate: if it PASSES while the trace shows the "
              "symptom, distrust the predicate (or the evaluator) and assert on raw fields instead.\n"
              "* Keep assertions general (no room-specific coordinates) so they hold in every level."),
    }
    ins["c"] = ins["b"] + (
        "\nAcceptance assertions (new features):\n"
        "* State the RULE, not your playthrough: no exact counts of how often something happened in "
        "your recording, no exact ticks of your inputs. The assertion must hold in any play.\n"
        "* check_assertion_robustness(report_id, assertion) replays your report with perturbed inputs "
        "(timing jitter, the input sequence played twice, no input at all). A rule-based assertion "
        "PASSES on every perturbed run; a FAIL there means it describes your particular recording.\n"
        "* Assertion language v2 (docs/dev/assertion_dsl_v2.md): arithmetic {\"op\": \"+\", "
        "\"args\": [a, b]}, {\"fn\": \"abs\"|\"min\"|\"max\", ...}, the level tile under any point "
        "{\"tile_at\": [x, y]}, any non-entity snapshot state {\"path\": \"world.<key>...\"}, and "
        "named helpers via \"define\" / {\"use\": name}. Compose these; do not edit dive/assertions.py "
        "(it is the engine's, shared by every game).")
    ins["d"] = ins["c"] + (
        "\n* Assert only on OBSERVABLES the spec defines: positions, velocities, input, and entity "
        "fields, entity kinds, events and tiles that the game spec or the feature request names. Do not "
        "use names you invented inside your implementation (your own timers, flags, helper entities): a "
        "different correct implementation would not have them, so the assertion would not test the "
        "feature. check_assertion_robustness lists such names.")
    ins["e"] = ins["d"] + (
        "\n* check_assertion_robustness also replays your report on the code AS IT WAS when this "
        "session started (before your edits). An acceptance assertion must FAIL there: if it passes "
        "without your change, it does not test the change (typically a never/after whose condition "
        "never occurs).\n"
        "* It also shifts every tick constant in your assertion by one tick (ticks_since/streak bounds, "
        "after.within). If that flips the result, the assertion depends on an exact tick boundary that "
        "another correct implementation may place one tick differently: leave a margin unless the spec "
        "states that exact tick.")
    if getattr(G(), "decl_error", None):  # e.g. no Rust toolchain: the AI must fix that first
        return ins[variant] + "\n* SETUP NEEDED before any tool works: " + G().decl_error
    return ins[variant]


def _product_instructions() -> str:
    """What a chat with the user is told. Under 4,000 characters, and what each day needs in the first 2,000: Claude Code
    gives its model the first 4,096 and leaves out the rest. More stands in what the tools say of themselves, in their
    answers and in the documents."""
    g = "<game>" if HUB else GAME
    about = " ".join(str(G().config.get("about") or "").split())
    about = about if len(about) <= ABOUT_CHARS else about[:ABOUT_CHARS - 4] + " ..."
    games = ("This connection serves every game of the repository (games/<game>/). list_games shows them. use_game picks the one the tools work "
             "on and tells its commands, entity kinds and where its code is; a request from a play window picks its game by itself. World and "
             "snapshot ids belong to the game they were made in.") if HUB else \
        f"This connection serves one game, {GAME}. {about}"
    code = "" if HUB else f"\n* The code: {_code_map()}."
    # (no Rust toolchain, or rules that do not build: what is said of it can be long)
    setup = "\nSETUP NEEDED before any tool works: core_status says what." if getattr(G(), "decl_error", None) else ""
    return f"""Dive Engine makes 2D games. A game's rules (Rust) run without a window and give the same result every time, so a play is recorded as its commands and replayed exactly.{setup}
{games}
A new game: `uv run python devtools/new_game.py <name>` (--plain: one without a map), then docs/dev/making_a_game.md.

The play window (open_play_window): the user plays there and types requests to you. When it is opened, ask them ONCE, in their language, whether you should take its requests now: this chat is then busy waiting, and they can interrupt it at any time. If they decline, do not ask again. If they agree:
* wait_for_player_request, then do what it asks. Its report is that moment of play: get_bug_report says what they pointed at, replay_bug_report what happened.
* reply_to_player, in their language: when you begin, what you find, what you change; at the end done=true with a short summary, which you say in the chat too. Then wait again.
* "cancelled" in a reply: leave that request and wait for the next.
* Stop when window_open is false or they interrupt you.
* Your edits show in the open window by themselves.
* The files are in {ROOT.as_posix()}. If you cannot change them, end the request with the reason and ask the user to start you there.
Do not commit: the user decides what to keep.
Shared work log (others may work on the same game): recent_work before you start, log_work after a change that no window request asked for.

What changes where (the documents are in docs/dev/):{code}
* games/{g}/look.json: all that the window shows, menus, texts, keys, sounds (look_json.md). In its tools.tune: matters of taste (a speed, an amount), which the user sets while playing. In its tools.tabs: the maker's tools (spawn enemies, skip a wave), their commands named in Game::DEV_COMMANDS (making_a_game.md).
* Hooks in the rules, for what data cannot do: Game::draw (draw_hook.md), Game::input (input_hook.md), Game::sound (sound_hook.md), a tool's own screen (tool_screen.md).
The look is the user's (own_look.md): get_direction before you change how the game looks, sounds, reads or is laid out. When they have not said how it should be, offer_choices instead of deciding alone; what was decided goes into games/{g}/direction.md.
After a change of the look, a menu, a level or the draw code, before you say that it is done: look_at_game gives the picture of the open window. When none is open: `uv run dive-play <level> --game {g} --no-live --no-tools --ticks 90 --screenshot <file.png>`.

A bug:
* list_bug_reports, replay_bug_report, then evaluate_assertion until one FAILS. Fix the cause. When it PASSES: run_regression_suite, promote_to_regression, set_report_status.
* A report begins at its first kept state: what went wrong before needs a new recording (create_world, dispatch_action, step_simulation, dump_bug_report). What comes after its end: extra_ticks.
* A long recording: summarize_recording. Bugs nobody reported: hunt_bugs plays by itself and checks games/{g}/invariants.json (hunting.md). A new rule gets its line there.
An assertion (docs/dev/assertion_dsl.md, docs/dev/assertion_dsl_v2.md) states the rule and not the one play: no counts, ticks or places of your recording. check_assertion_robustness tells."""


ABOUT_CHARS = 316       # of what a game says of itself, in the instructions of a connection for that game (swarm's is the longest, and whole)


# For the agent the launcher runs: its request, and how to answer it, are in its prompt (dive/agent.py).
MAKING_INSTRUCTIONS = f"""
Keeping the game the user's own (docs/dev/own_look.md): an AI left to decide picks the most usual
answer every time, and the game looks like every other. So:
* Call get_direction before you make or change how {GAME} looks, sounds, reads or is laid out, and
  keep to what it gives. When there is no direction yet, do not invent the look alone: ask the user,
  or offer choices; then write games/{GAME}/direction.md with what was decided.
* Where a choice of look or layout is open, offer_choices with three clearly different versions
  (data files only: look.json, levels). The play window shows them side by side and the user picks;
  the pick is written into the game for you. Go on from the pick.
* look.json "style" is what the look is held to (palette, line widths, text sizes). After you
  change the look or the draw code, check_style lists what strays (the open window finds it).
  look_at_game gives you the picture of the open window: look at a change of what it shows before
  you say that it is done.
* Values that are a matter of taste (speeds, strengths, amounts, on/off) go in look.json tools.tune:
  the user gets a control for each in the developer tools and sets them while playing.
* A tool the user wants for making this game (spawn ten enemies, skip the wave, cannot die, a table
  of what is alive) is a tab in look.json tools.tabs built from parts (docs/dev/look_json.md). Its
  buttons send commands of the rules: name those in Game::DEV_COMMANDS so that an exported game
  refuses them and the bug hunt leaves them out. Commands marked as the maker's own are not for
  playing the game. What parts cannot show (a map, a graph, a grid to paint on) the game draws
  itself in a {{"part": "screen"}}: Game::tool_draw and Game::tool_input (docs/dev/tool_screen.md).
* When the user wants the game as a file to give to others: export_game (one executable with the
  game's files inside; docs/dev/exporting.md). Only when asked: a first export builds for minutes."""
mcp = MCPServer("dive" if HUB else GAME, instructions=_product_instructions() if FEEDBACK else
                _instructions(VARIANT) + (MAKING_INSTRUCTIONS if MAKING else ""))


# ----------------------------------------------------------------- helpers
class DoesNotLoad(Exception):
    """The code changed and cannot be loaded. Every call says so until it can: the tools would go on with the old code."""


def _why(e: Exception) -> str:
    """An error as an answer tells it: its kind, its text and where it happened, the last line of the engine's or a
    game's own code (and of the game's, when the engine found the fault further down)."""
    lines = [(f.filename, f.lineno) for f in traceback.extract_tb(e.__traceback__)]
    if isinstance(e, SyntaxError):      # (the file that cannot be read has no line in the trace)
        lines.append((e.filename or "", e.lineno))
    own = [f"{p.relative_to(ROOT).as_posix()}:{n}" for f, n in lines
           if (p := Path(f).resolve()).is_relative_to(ROOT) and p.relative_to(ROOT).parts[:1] in (("dive",), ("games",))]
    at = dict.fromkeys(own[-1:] + [p for p in own if p.startswith("games/")][-1:])
    return f"{type(e).__name__}: {e.msg if isinstance(e, SyntaxError) else e}" + (f" at {', from '.join(at)}" if at else "")


def _tool(description: str | None = None, lists: bool = False):
    """Offer a function to the client as a tool. What nobody foresaw is told with its cause: the SDK says only that
    the tool failed. And an object goes out as text: of an object the SDK writes every number of a list on a line of
    its own, and a board would be four times as long. (An evaluation run gets text from the tools with long `lists`.)"""
    def offer(fn):
        @functools.wraps(fn)
        def told(*args, **kw):
            try:
                out = fn(*args, **kw)
            except Exception as e:  # noqa: BLE001 - whatever it is
                if EVALUATION:
                    raise
                traceback.print_exc()
                code = {DoesNotLoad: "GAME_DOES_NOT_LOAD", RM.BuildError: "BUILD_FAILED"}.get(type(e))
                out = _err(code, str(e)) if code else _err("TOOL_FAILED", _why(e))
            return json.dumps(out, ensure_ascii=False, default=str) if isinstance(out, dict) and (lists or not EVALUATION) else out
        mcp.tool(description=description)(told)
        return fn
    return offer


def _reload_order() -> list[str]:
    kernel = ["dive.rng", "dive.schema", "dive.lint", "dive.world"]
    modules = sorted(m for m in sys.modules if m.startswith("dive.modules."))
    rest = ["dive.recorder", "dive.assertion_lint", "dive.assertions", "dive.modules", "dive"]
    game_mods = sorted(m for m in sys.modules if m.startswith(f"games.{GAME}."))
    game_mods.sort(key=lambda m: (not m.endswith(".consts"), m))
    return kernel + modules + rest + game_mods + [f"games.{GAME}"]


_reloading = threading.Lock()
_unsaid: list[str | None] = [None]      # the notice of a reload, until an answer has told it


def _fresh() -> str | None:
    """Reload kernel, modules and game if their sources changed. Returns a notice or None."""
    with _reloading:    # (calls sent together run in threads of their own: the first one reloads for all)
        try:
            notice = _reload()
        except Exception as e:
            if EVALUATION:
                raise
            _state["build"] = None      # (half of it is in memory now: an edit that is taken back is read again, too)
            raise DoesNotLoad(f"the code changed, and {GAME} does not load any more: {_why(e)}") from e
    if notice and not EVALUATION:
        _unsaid[0] = notice
    return notice


def _reload() -> str | None:
    current = R.build_id(G())
    if current == _state["build"]:
        return None
    for name in _reload_order():
        if name in sys.modules:
            importlib.reload(sys.modules[name])
    dropped = len(_state["worlds"])
    try:
        game = S.load_game(GAME)
    except ValueError as e:  # determinism lint rejected the edited game
        if not EVALUATION:
            raise
        _state.update(build=current, worlds={}, snapshots={})
        return f"code changed but the game does not load: {e}"
    _state.update(game=game, build=R.build_id(game), worlds={}, snapshots={})
    msg = f"core code changed -> reloaded (build {_state['build']}); {dropped} live world(s) discarded"
    if RM.backend(game) == "rust":  # the simulation is the Rust build: rebuild it now
        try:
            RM.process(game)
        except RM.BuildError as e:
            return f"code changed but the game does not build: {e}"
        except RM.RemoteError as e:
            if EVALUATION:
                raise
            return f"code changed but the game does not start: {e}"
    return msg


_signed = [0.0]


def _sign() -> None:
    """Tell an open play window that this client is alive (it just called a tool): a client that
    took a request and then shows nothing may be waiting for its user's approval."""
    if FEEDBACK and time.time() - _signed[0] > 1.0:
        _signed[0] = time.time()
        try:
            box = _inbox()
            if (box.dir / "window.json").exists():
                box.sign()
        except Exception:  # noqa: BLE001 - (only a sign: what is wrong with dive/feedback.py is told by the tools that need it)
            pass


# What the window's AI tab says a chat is doing, from the tool it just called: shown whichever
# client the chat is and whether or not it sends progress of its own (reply_to_player says more).
STEPS = {
    "list_bug_reports": L.t("리포트 목록을 봄", "looked at the list of reports"), "get_bug_report": L.t("리포트를 읽음", "read a report"), "replay_bug_report": L.t("리포트를 다시 돌려 봄", "played a report again"),
    "summarize_recording": L.t("기록 전체를 훑어봄", "skimmed the whole recording"), "get_player_attachments": L.t("첨부한 화면과 파일을 봄", "looked at the attached screen and files"),
    "create_world": L.t("게임을 따로 띄워 시험함", "started the game apart to test it"), "step_simulation": L.t("게임을 돌려 봄", "ran the game"), "dispatch_action": L.t("게임에 명령을 넣어 봄", "gave the game a command"),
    "load_snapshot": L.t("저장한 순간으로 돌아가 봄", "went back to a saved moment"), "evaluate_assertion": L.t("판정식으로 확인함", "checked with an assertion"),
    "check_assertion_robustness": L.t("판정식이 엉뚱한 데서 걸리지 않는지 확인함", "checked that the assertion does not fire where it should not"), "promote_to_regression": L.t("회귀 테스트로 남김", "kept it as a regression test"),
    "run_regression_suite": L.t("회귀 테스트를 돌림", "ran the regression tests"), "set_report_status": L.t("리포트 상태를 바꿈", "changed a report's status"), "core_status": L.t("바뀐 코드를 다시 읽힘", "had the changed code read again"),
    "get_direction": L.t("게임의 방향을 읽음", "read the game's direction"), "check_style": L.t("스타일을 확인함", "checked the style"), "offer_choices": L.t("고를 것을 창에 내놓음", "put choices in the window"),
    "look_at_game": L.t("게임 창의 화면을 봄", "looked at the game window's screen"),
    "hunt_bugs": L.t("버그를 찾아 돌려 봄", "hunted for bugs"), "export_game": L.t("게임을 내보냄", "exported the game"),
}
_job = {"rid": None, "said": "", "game": None}    # the window request this chat took and has not ended


def _step(tool: str) -> None:
    """A line in the window for the request being worked on: what the tool just called does."""
    text = STEPS.get(tool)
    if not (FEEDBACK and text and _job["rid"]) or text == _job["said"]:
        return
    _job["said"] = text
    try:
        _inbox(_job.get("game")).reply(_job["rid"], "step", text)
    except (KeyError, OSError):
        _job["rid"] = None


_changed = [False]   # the game in use changed since the last answer: the next answer says which it is


def _notice() -> str | None:
    """What the last reload had to say, for the one answer that tells it (a refusal, too)."""
    notice, _unsaid[0] = _unsaid[0], None
    return notice


def _ok(data: dict, notice: str | None = None) -> dict:
    _sign()
    _step(sys._getframe(1).f_code.co_name)
    out = {"ok": True, **data}
    if _changed[0]:
        _changed[0] = False
        out["game_in_use"] = GAME
    if not EVALUATION:
        notice = _notice()      # (of calls sent together, the first to answer tells it)
    if notice:
        out["notice"] = notice
    return out


def _err(code: str, hint: str) -> dict:
    _sign()
    _step(sys._getframe(1).f_code.co_name)
    notice = _notice()
    # (a build that fails says the same in both)
    return {"ok": False, "error": code, "hint": hint, **({"notice": notice} if notice and hint not in notice else {})}


def _session(world_id: str):
    s = _state["worlds"].get(world_id)
    if s is None:
        raise LookupError(world_id)
    return s


def _no_world(world_id: str, more: str = "") -> str:
    """Why there is no such world. (Those made in another game wait for that game to be in use again.)"""
    of = next((game for game, s in _others.items() if world_id in s["worlds"]), None)
    return f"{world_id} is a world of {of}: use_game({of!r}) first" if of else f"{world_id} does not exist{more}"


def _levels() -> dict[str, Path]:
    """The levels there are, by name (the first folder that has one of a name gives it)."""
    out: dict[str, Path] = {}
    for d in _level_dirs():
        for p in d.glob("*" + _level_ext()) if d.exists() else ():
            out.setdefault(p.stem, p)
    return out


def _find_level(name: str) -> Path | None:
    return _levels().get(name)      # (a name of the list, so never a path out of the level folders)


def _ends(rows: list, most: int) -> tuple[list, int]:
    """The first and the last of too many rows, and how many are left out between them."""
    if len(rows) <= most:
        return rows, 0
    head = (most + 1) // 2
    return rows[:head] + rows[len(rows) - (most - head):], len(rows) - most


def _rules_failed(e: RM.RemoteError) -> dict:
    return _err("TOO_LARGE" if isinstance(e, R.TooLarge) else "RULES_FAILED", str(e))


def _report_path(report_id: str) -> Path:
    if not re.fullmatch(r"[A-Za-z0-9_\-]+", report_id):
        raise ValueError("bad report id")
    return REPORTS / f"{report_id}.json"


def _load_report(report_id: str) -> dict:
    rep = json.loads(_report_path(report_id).read_text(encoding="utf-8"))
    if HUB and rep.get("game", GAME) != GAME:
        # a home holds the reports of several games under one numbering: a report names its game,
        # and the tools go to it (the answer says so: "game_in_use")
        bad = _use(rep["game"])
        if bad:
            raise DoesNotLoad(bad)
        _fresh()
    return rep


def _save_report(rep: dict) -> None:
    REPORTS.mkdir(parents=True, exist_ok=True)
    R.write_whole(_report_path(rep["id"]), json.dumps(rep))


def _until_fn(until: dict | None):
    if not until:
        return None
    etype, where = until.get("event"), until.get("where", {})
    # (one that cannot come true would run to the end, and read as "it did not happen")
    if not EVALUATION and (set(until) - {"event", "where"} or not isinstance(etype, str) or not isinstance(where, dict)):
        raise ValueError('until takes "event" (the type of one, a text) and "where" (an object of the fields it must have), as in '
                         '{"event": "player_died", "where": {"cause": "spike"}}')

    def fn(events):
        return any(e["type"] == etype and all(e.get(k) == v for k, v in where.items()) for e in events)
    fn.spec = {"event": etype, "where": where}  # a Rust world checks it itself (one request)
    return fn


def _brief(e: dict) -> dict:
    return G().brief(e, place=not EVALUATION)


def _left_out(rep: dict, asked: dict | list) -> tuple[str, ...]:
    """The kinds a replay of this report leaves out of its frames: the crowd (Game::MANY), but for the ones
    that `asked` (an assertion, or entities as it names them) looks at."""
    crowd = R.crowd(G())
    return R.crowd(G(), A.kinds_needed(asked, crowd, G(), rep["keyframe_state"])) if crowd else ()


def _play_again(rep: dict, **how) -> R.ReplayResult:
    """R.replay with the game in use. Rules in Python fail with an error of any kind: it is told as one of Rust's is."""
    try:
        return R.replay(rep, game=G(), **how)
    except Exception as e:
        if isinstance(e, RM.RemoteError) or RM.backend(G()) == "rust":
            raise
        raise RM.RemoteError(f"{type(e).__name__}: {e}") from e


def _replay_for(rep: dict, assertion: dict, extra_ticks: int, play: int = 0) -> R.ReplayResult:
    """`play`: so many ticks are played after the moment in any case. Those beyond `extra_ticks` are not looked at."""
    window = (rep["keyframe_tick"], rep["trigger_tick"] + extra_ticks - 1) if play > extra_ticks else None
    return _play_again(rep, extra_ticks=max(play, extra_ticks), window=window, without=_left_out(rep, assertion))


def _replay_and_eval(rep: dict, assertion: dict, extra_ticks: int, play: int = 0) -> dict:
    res = _replay_for(rep, assertion, extra_ticks, play)
    out = A.evaluate(assertion, res.frames, res.world.scene, rep["trigger_tick"], G())
    out["replay"] = {"same_build": res.same_build, "divergence_tick": res.divergence_tick}
    if res.refused:     # (commands the rules did not take: the play went on without them)
        out["replay"] |= {"refused": f"{len(res.refused)} of {len(rep['input_history'])}", **_died_over_one(res)}
    return out


def _died_over_one(res: R.ReplayResult) -> dict:
    """A command that the rules died on while they only checked it is left out of the play too, but that is a crash."""
    from dive.hunt import PANIC
    died = next((f"tick {r['tick']}: {r['why']}" for r in res.refused if r["why"].startswith(PANIC)), None)
    return {"rules_failed": died} if died else {}


def _of_a_whole_play(result: dict) -> dict:
    """The result, when the rules lived through the play: dead over one of its commands, they have failed whatever
    the assertion says of the rest."""
    if "rules_failed" in result["replay"]:
        raise RM.RemoteError(result["replay"]["rules_failed"])
    return result


def _not_reached(rep: dict, extra_ticks: int) -> dict:
    """What an answer says that ends before the rules failed, when that is what the report is of."""
    need = R.ticks_to_failure(rep)
    return {"not_reached": f"the rules failed after this moment, and that was not played: ask with extra_ticks {need}"} if extra_ticks < need else {}


def _perturbed(rep: dict) -> list[tuple[str, dict]]:
    """Variants of a report's inputs for check_assertion_robustness."""
    k, trig = rep["keyframe_tick"], rep["trigger_tick"]
    hist = rep["input_history"]
    out = []
    for seed in (1, 2, 3):
        rnd, last, was, new = random.Random(seed), k - 1, None, []
        # every command moved by -6..+6 ticks, original order kept; those of different ticks stay on
        # different ones (the rules can refuse a command until the one before it has taken effect)
        for r in hist:
            t = max(last + (r["tick"] != was), k, r["tick"] + rnd.randint(-6, 6))
            new.append(dict(r, tick=t))
            last, was = t, r["tick"]
        out.append((f"jitter{seed}", dict(rep, input_history=new, trigger_tick=trig + 6)))
    span = trig - k
    twice = hist + [dict(r, tick=r["tick"] + span) for r in hist]
    out.append(("twice", dict(rep, input_history=twice, trigger_tick=trig + span)))
    out.append(("idle", dict(rep, input_history=[])))
    return [(n, dict(v, state_hashes=[])) for n, v in out]


def check_assertion_robustness(report_id: str, assertion: dict, extra_ticks: int = 0) -> dict:
    """Is this acceptance assertion a RULE or a description of one recording? Replays the report
    (keyframe + inputs) with the CURRENT code on perturbed inputs: jitter1..3 (each input moved by
    up to 6 ticks), twice (the whole input sequence played again right after), idle (no input).
    A rule should PASS on the original and on jitter/twice; a FAIL there usually means exact counts
    or ticks of your playthrough. PASS on idle is only a warning: maybe vacuous (nothing happened).
    A run that cannot be judged (too large to look at, or the rules fail in it) is left out and named
    ("pass": null)."""
    notice = _fresh()
    try:
        rep = _load_report(report_id)
    except (FileNotFoundError, ValueError):
        return _err("REPORT_NOT_FOUND", "see list_bug_reports")
    rows, empty = [], None
    try:
        for name, v in [("original", rep), *_perturbed(rep)]:
            try:
                r = _of_a_whole_play(_replay_and_eval(v, assertion, extra_ticks))
            except (RM.RemoteError, A.AssertionError_, KeyError, TypeError, ValueError) as e:
                if name == "original":
                    raise
                rows.append({"run": name, "pass": None, "left_out":
                             "TOO_LARGE: too much changes in it for a look at every tick" if isinstance(e, R.TooLarge) else
                             f"{'RULES_FAILED' if isinstance(e, RM.RemoteError) else 'BAD_ASSERTION'}: {e}"})
                continue
            rows.append({"run": name, "pass": r["pass"], "first_fail_tick": r.get("first_fail_tick"),
                         **({"cut_off": r["cut_off"]} if "cut_off" in r else {}),
                         **({"count": r["count"]} if "count" in r else {}),
                         **({"refused": r["replay"]["refused"]} if "refused" in r["replay"] else {})})
            if name == "original" and "warning" in r:
                empty = r["warning"]
    except RM.RemoteError as e:
        return _rules_failed(e)
    except (A.AssertionError_, KeyError, TypeError, ValueError) as e:
        return _err("BAD_ASSERTION", str(e))
    by = {r["run"]: r["pass"] for r in rows}
    left = [n for n, passed in by.items() if passed is None]
    seen = [n for n in by if n not in ("original", "idle", *left)]
    fails = [n for n in seen if not by[n]]
    every = f"those perturbed runs that were looked at ({', '.join(seen)})" if left else "every perturbed run"
    verdict = ("fails on the original recording" if not by["original"] else
               f"looks like a description of this recording: fails on {fails}" if fails else
               "possibly vacuous: also passes with no input at all" if by["idle"] else
               "not checked: no perturbed run could be looked at" if not seen else
               f"robust: passes on {every}" + (" and fails when nothing happens" if by["idle"] is False else ""))
    out = {"verdict": verdict, "runs": rows}
    if VARIANT == "e" and by["original"] and not fails:
        pre = _pre_change(rep, assertion, extra_ticks)
        out["pre_change"] = pre
        shifts = _tick_shift_failures(rep, assertion, extra_ticks)
        if shifts:
            out["tick_boundary"] = shifts
        if pre.get("pass") is True:
            out["verdict"] = ("does not test your change: it also PASSES on the code as it was before "
                              "your edits" + (" (you have not edited the code yet)"
                                              if pre.get("unchanged") else "")
                              + ". An acceptance assertion must FAIL there")
        elif shifts:
            out["verdict"] = ("depends on an exact tick boundary: " + "; ".join(s["change"] for s in shifts)
                              + " flips it to FAIL. Unless the spec states that exact tick, leave a margin")
        elif pre.get("pass") is False and seen:
            out["verdict"] = (f"robust: passes on {every} and FAILS on the code as it was "
                              "before your edits")
    if VARIANT in ("d", "e"):
        unknown = _unspecified_names(assertion)
        if unknown:
            out["verdict"] = ("uses names the spec does not define: " + ", ".join(unknown)
                              + " (another correct implementation may not have them; assert on "
                              "observable behaviour instead); runs: " + out["verdict"])
            out["unspecified_names"] = unknown
    idle = [r["run"] for r in rows if 2 * int(r.get("refused", "0 of 1").split()[0]) > int(r.get("refused", "0 of 1").split()[-1])]
    if idle:
        out["verdict"] += (f". Mind that the rules refused most of the commands in {', '.join(idle)}: "
                           "little happened there, so passing says little")
    for code, why in (("TOO_LARGE", "too much changes in them for a look at every tick"),
                      ("RULES_FAILED", "the rules themselves stop with an error on these commands, which is a bug of theirs"),
                      ("BAD_ASSERTION", "it cannot be judged there")):
        runs = [r["run"] for r in rows if r.get("left_out", "").startswith(code)]
        out["verdict"] += f". Left out, {why}: {', '.join(runs)}" if runs else ""
    if empty:
        out["warning"] = empty
    return _ok(out | _not_reached(rep, extra_ticks), notice)


# The names each game had when this connection first took it up (the spec'd game, before any edits
# of this session). A connection for every game takes up more than one.
_NAMES: dict[str, set[str]] = {}
_DECLARED: dict[str, dict] = {}     # and the state it began with, apart from the entities


def _take_up() -> None:
    """The game in use is one this session works on: remember it as it is now."""
    if GAME in _NAMES:
        return
    _DECLARED[GAME] = G().new_globals()
    _NAMES[GAME] = {"player", "world", "input", "$e"} | set(G().derived) | G().field_names() | {"tick", "seed", "next_id"}
    # (one made after this server started is not in the copy of the code from before the edits)
    if _ORIG_ROOT is not None and not (_ORIG_ROOT / "games" / GAME).exists():
        rust = (G().config.get("rust") or {}).get("dir")
        for d in [f"games/{GAME}", *([rust] if rust else [])]:
            if (ROOT / d).is_dir():
                shutil.copytree(ROOT / d, _ORIG_ROOT / d, ignore=_NOT_COPIED, dirs_exist_ok=True)
        manifest = _ORIG_ROOT / "native" / "Cargo.toml"
        member = rust and rust.removeprefix("native/")
        if member and manifest.exists() and f'"{member}"' not in (text := manifest.read_text(encoding="utf-8")):
            manifest.write_text(re.sub(r"(?m)^members\s*=\s*\[", lambda m: f'{m[0]}"{member}", ', text, count=1), encoding="utf-8")


def _spec_words() -> set[str]:
    text = " ".join(p.read_text(encoding="utf-8", errors="replace") for p in (HOME / "docs").glob("*.md")) \
        if (HOME / "docs").exists() else ""
    return set(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", text))


def _judged(ref: str, parts: list[str]) -> list[str]:
    """Which names of a path a specification has to know: the first one, and below a global the first one
    that is not in what the game declared there. (What an empty list will hold, or a value of an entity's,
    is declared nowhere.)"""
    at = _DECLARED.get(GAME, {}).get(parts[0]) if ref == "world" else None
    for p in parts[1:]:
        if isinstance(at, list) and at:
            at = at[0]      # (`p` is a place in it: its items are alike)
        elif isinstance(at, dict) and at:
            if p not in at:
                return [parts[0], p]
            at = at[p]
        else:
            break
    return parts[:1]


def _unspecified_names(assertion: dict) -> list[str]:
    defined = set((assertion.get("define") or {}))
    words = _spec_words()
    # (what events there are only a specification says: without one the game's own are no invention)
    spec = any((HOME / "docs").glob("*.md"))
    return sorted(n for n in AL.names_used(assertion, events=spec, judged=_judged)
                  if n not in _NAMES[GAME] and n not in words and n not in defined)


# ------------------------------------------- variant e: pre-change code and tick boundaries
_ORIG_ROOT: Path | None = None
_NOT_COPIED = shutil.ignore_patterns("__pycache__", "target")
if VARIANT == "e":  # kernel + game as they were when the session started, before any agent edit
    # (a gateway that was killed leaves its copy behind: those older than a day go now)
    for _old in Path(tempfile.gettempdir()).glob("dive_orig_*"):
        try:
            if time.time() - _old.stat().st_mtime > 86400:
                shutil.rmtree(_old, ignore_errors=True)
        except OSError:
            pass
    _ORIG_ROOT = Path(tempfile.mkdtemp(prefix="dive_orig_"))
    for d in ("dive", "games", "native"):
        if (ROOT / d).exists():
            shutil.copytree(ROOT / d, _ORIG_ROOT / d, ignore=_NOT_COPIED)
    import atexit
    atexit.register(shutil.rmtree, _ORIG_ROOT, True)
_take_up()

_PRE_SCRIPT = r"""
import copy, inspect, json, sys
from dive import assertions as A, recorder as R, load_game
from dive.modules.tilemap2d import header_lines
rep, assertion, extra, game_name, without = json.load(open(sys.argv[1], encoding="utf-8"))
game = load_game(game_name)
text = rep["level"]["text"]
note, eval_rows = None, None
try:
    game.parse_scene(text, rep["level"]["name"])
except ValueError:  # a tile added by the change: solid for the old physics, its own char for tile_at
    tiles = game.config.get("tiles", {})
    solid = next((c for c, k in tiles.items() if k == "solid"), "#")
    empty = next((c for c, k in tiles.items() if k == "empty"), ".")
    glyphs = {p.glyph for p in game.prefabs.values() if p.glyph}
    known = set(tiles) | glyphs
    every = [ln.rstrip("\r") for ln in text.split("\n")]
    n = header_lines(every)
    head, lines = every[:0 if n is None else n + 1], every[0 if n is None else n + 1:]
    rep["level"]["text"] = "\n".join(head + ["".join(c if c in known else solid for c in ln) if ln.strip() else ln for ln in lines])
    while lines and not lines[0].strip():
        lines.pop(0)
    while lines and not lines[-1].strip():
        lines.pop()
    width = max(len(ln) for ln in lines)
    eval_rows = ["".join(empty if c in glyphs else c for c in ln.ljust(width, empty)) for ln in lines]
    note = "tiles the old code does not know were solid (tile_at still reports their own char)"
rep["state_hashes"] = []
# (the crowd stays out of the frames as in the replays of today's code, if this code can do that)
less = {"without": tuple(without)} if without and "without" in inspect.signature(R.replay).parameters else {}
res = R.replay(rep, game=game, extra_ticks=extra, **less)
sc = res.world.scene
if eval_rows is not None:
    sc = copy.copy(sc)
    sc.rows = eval_rows
out = A.evaluate(assertion, res.frames, sc, rep["trigger_tick"], game)
print(json.dumps({"pass": out["pass"], "first_fail_tick": out.get("first_fail_tick"), "note": note}))
"""


PRE_SECONDS = 120        # after this long the replay on the code from before is ended, with all it started


def _pre_change(rep: dict, assertion: dict, extra_ticks: int) -> dict:
    """Replay the report's inputs on the session-start code and evaluate there (old evaluator too)."""
    from dive import ai
    if _ORIG_ROOT is None:
        return {"error": "pre-change code not captured"}
    with tempfile.TemporaryDirectory() as td:
        f = Path(td) / "job.json"
        f.write_text(json.dumps([rep, assertion, extra_ticks, GAME, _left_out(rep, assertion)]), encoding="utf-8")
        env = {k: v for k, v in os.environ.items() if k != "PYTHONPATH"}
        # the session-start Rust code builds into its own cached target dir (dependencies once)
        env["DIVE_CARGO_TARGET"] = str(ROOT / "native" / "target" / "orig")
        try:
            code, told, err = ai._run([sys.executable, "-X", "utf8", "-c", _PRE_SCRIPT, str(f)], "", str(_ORIG_ROOT), env, PRE_SECONDS)
        except subprocess.TimeoutExpired:
            return {"error": "pre-change replay timed out"}
    if code != 0:
        return {"error": "pre-change replay failed: " + err.strip().splitlines()[-1][:300]
                if err.strip() else "pre-change replay failed"}
    out = json.loads(told.strip().splitlines()[-1])
    out["unchanged"] = R.build_id(G()) == R.build_id(G(), _ORIG_ROOT)
    if out.get("note") is None:
        out.pop("note")
    return out


def _tick_shift_failures(rep: dict, assertion: dict, extra_ticks: int, limit: int = 12) -> list[dict]:
    res = _replay_for(dict(rep, state_hashes=[]), assertion, extra_ticks)
    sc = res.world.scene
    return AL.tick_shift_failures(
        assertion, lambda a: A.evaluate(a, res.frames, sc, rep["trigger_tick"], G())["pass"],
        (A.AssertionError_, KeyError, TypeError, ValueError), limit)


if VARIANT in ("c", "d", "e"):
    _tool()(check_assertion_robustness)


# ------------------------------------------------------- world & simulation
@_tool()
def list_levels() -> dict:
    """List level / test-room names usable with create_world."""
    return _ok({"levels": sorted(_levels())}, _fresh())


@_tool()
def create_world(level: str, seed: int = 0) -> dict:
    """Create a new world from a level name (see list_levels). Returns world_id."""
    notice = _fresh()
    path = _find_level(level)
    if path is None:
        return _err("LEVEL_NOT_FOUND", f"no level named {level!r}; call list_levels")
    try:
        scene = G().parse_scene(path.read_text(encoding="utf-8-sig"), path.stem)
        session = R.Session(G(), scene, seed)
    except RM.BuildError as e:
        return _err("BUILD_FAILED", str(e))
    except (ValueError, RM.RemoteError) as e:
        return _err("BAD_LEVEL", str(e))
    _state["n"] += 1
    wid = f"w{_state['n']}"
    _state["worlds"][wid] = session
    return _ok({"world_id": wid, "tick": 0}, notice)


def _not_there(w, cmd: dict) -> str:
    """What the rules say of a type they do not have, said of this command's. (A maker's command where
    those are off: an evaluation run hears what it always did.)"""
    name, other = cmd["type"], cmd["type"] + "~"
    try:
        w.validate_command({**cmd, "type": other})
    except W.CommandError as e:
        return str(e).replace(other, name)
    return f"unknown command type {json.dumps(name)}"


def _gave_out(world_id: str, s: R.Session, e: Exception) -> dict:
    """The rules failed (`s.failed`, now or before): what can still be done with this world."""
    return _err("RULES_FAILED", f"{s.failed or e}. This world cannot go on, but its play is kept up to tick {s.tick}: "
                f"dump_bug_report({world_id!r}, comment) makes a report of it that holds the commands the rules failed on")


@_tool(description="Queue a player command, applied at the next tick. Same format as human input.\n"
                   + ("The commands are those of the game in use: use_game lists them." if HUB else G().command_help(dev=MAKING)))
def dispatch_action(world_id: str, action_type: str, params: dict | None = None, entity_id: int | None = None) -> dict:
    notice = _fresh()
    try:
        s = _session(world_id)
        kind = (params or {}).get("type", action_type)      # (what is sent: `params` go over it)
        c = G().commands.get(kind) if isinstance(kind, str) else None
        whose, ids = {}, R.players(s.world)
        if entity_id is None and ids and "entity" not in (params or {}):    # the player's; a game may have none (a puzzle)
            entity_id = ids[0]
            if len(ids) > 1:
                whose = {"entity": ids[0], "other_players": ids[1:R.FOCUS]}
        cmd = {"type": action_type, **({} if entity_id is None else {"entity": entity_id}), **(params or {})}
        if c is not None and c.dev and not MAKING:
            return _err("BAD_COMMAND", _not_there(s.world, cmd))
        t = s.dispatch(cmd, src="ai")
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id, " (worlds are discarded on core reload)"))
    except RM.Crashed as e:     # (the check of the command ended the rules)
        return _gave_out(world_id, s, e)
    except W.CommandError as e:
        return _gave_out(world_id, s, e) if s.failed else _err("BAD_COMMAND", str(e))
    return _ok({"apply_tick": t, **whose}, notice)


@_tool()
def step_simulation(world_id: str, ticks: int, until: dict | None = None, max_events: int = 20) -> dict:
    """Advance `ticks` ticks (60 ticks = 1 s) at full speed.
    until: optional early stop, e.g. {"event": "landed"} or {"event": "player_died", "where": {"cause": "spike"}}.
    Returns counts per event type, the first `max_events` events and the player's state."""
    notice = _fresh()
    try:
        s = _session(world_id)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    if not 1 <= ticks <= 100_000:
        return _err("BAD_TICKS", "ticks must be in 1..100000")
    try:
        stop = _until_fn(until)
    except ValueError as e:
        return _err("BAD_UNTIL", str(e))
    evs: list[dict] = []
    try:
        ran, reason = s.step(ticks, until=stop, on_events=evs.extend)
    except Exception as e:
        if s.failed is not None:
            return _gave_out(world_id, s, e)
        if EVALUATION or not isinstance(e, RM.RemoteError):     # (no fault of the rules)
            raise
        # (its process was ended, by the rules of another world that hung or by a new build)
        return _err("WORLD_GONE", f"{e}. Its play is kept up to tick {s.tick}: dump_bug_report({world_id!r}, comment) makes a report of it")
    ctl = R.players(s.world, R.FOCUS)
    return _ok({
        "ticks_run": ran, "stop_reason": reason, "tick": s.tick,
        "event_counts": dict(Counter(e["type"] for e in evs)),
        "events": evs[:max_events], "events_truncated": len(evs) > max_events,
        "player": _brief(s.world.entities[ctl[0]]) if ctl else None, "state_hash": s.world.state_hash(),
        **({"other_players": [_brief(s.world.entities[i]) for i in ctl[1:]]} if len(ctl) > 1 else {}),
        # (queued commands that the ones before them in the same tick made impossible)
        **({"not_done": s.left_out[:20]} if s.left_out else {}),
    }, notice)


@_tool()
def save_snapshot(world_id: str) -> dict:
    """Save the world's current state for branching experiments."""
    notice = _fresh()
    try:
        s = _session(world_id)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    sid = f"s{len(_state['snapshots']) + 1}"
    # (before the first tick the making of the level has yet to be told: recorder.Session)
    _state["snapshots"][sid] = (s.scene, s.world.snapshot(), s.setup_events if s.tick == 0 else [], s.maker_from is not None)
    return _ok({"snapshot_id": sid, "tick": s.tick}, notice)


@_tool()
def load_snapshot(snapshot_id: str) -> dict:
    """Create a new world from a saved snapshot. Returns its world_id."""
    notice = _fresh()
    snap = _state["snapshots"].get(snapshot_id)
    if snap is None:
        return _err("SNAPSHOT_NOT_FOUND", "unknown snapshot (snapshots are discarded on core reload)")
    sc, st, told, by_maker = snap
    _state["n"] += 1
    wid = f"w{_state['n']}"
    _state["worlds"][wid] = s = R.Session(G(), sc, world=RM.restore_world(G(), sc, st, told))
    if by_maker:    # (what a command of the maker's own did is in this state: a report says so)
        s.maker_from = s.tick - 1
    return _ok({"world_id": wid, "tick": st["tick"]}, notice)


# ---------------------------------------------------------------- observing
@_tool()
def observe_surroundings(world_id: str, entity_id: int | None = None, radius: int = 6) -> dict:
    """ASCII terrain around an entity plus nearby entities (positions in tiles,
    velocities in px/tick). Use inspect_entity for exact sub-pixel values."""
    notice = _fresh()
    if G().observer is None:
        return _err("NO_OBSERVER", "this game has no spatial observation; use inspect_world (the state) or query_entities" if EVALUATION else
                    "this game has no spatial observation; query_entities gives the places of its entities, inspect_entity all fields of one"
                    + (", inspect_world the state that is no entity's" if FEEDBACK else ""))
    try:
        world = _session(world_id).world
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    if entity_id is None:
        entity_id = next(iter(R.players(world)), None)
        if entity_id is None:
            return _err("ENTITY_NOT_FOUND", "no entity is the player's at this moment: say which one to look around (query_entities lists them)")
    try:
        return _ok(G().observer(world, entity_id, max(1, min(radius, 16))), notice)
    except KeyError as e:
        return _err("ENTITY_NOT_FOUND", str(e.args[0]))
    except ValueError as e:
        return _err("NOT_ON_THE_MAP", str(e))


@_tool(description="List entities (optionally of one kind: "
                   + ("use_game lists the kinds of the game in use" if HUB else ", ".join(G().prefabs)) + ").")
def query_entities(world_id: str, kind: str | None = None, include_dead: bool = False,
                   limit: int = 20, cursor: int = 0) -> dict:
    notice = _fresh()
    try:
        ents = _session(world_id).world.query(kind=kind)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    if not EVALUATION and kind is not None and not ents and kind not in G().prefabs:
        return _err("NO_SUCH_KIND", f"no kind {kind!r}; there is {', '.join(G().prefabs) or 'none: this game has no entities'}")
    if not EVALUATION and limit < 1:
        return _err("BAD_LIMIT", "limit must be 1 or more")
    ents = [e for e in ents if include_dead or e["alive"]]
    page = ents[cursor:cursor + limit]
    nxt = cursor + limit if cursor + limit < len(ents) else None
    return _ok({"total": len(ents), "entities": [_brief(e) for e in page], "next_cursor": nxt}, notice)


@_tool()
def inspect_entity(world_id: str, entity_id: int) -> dict:
    """All raw fields of one entity (sub-pixel units)."""
    notice = _fresh()
    try:
        e = _session(world_id).world.entities.get(entity_id)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    if e is None:
        return _err("ENTITY_NOT_FOUND", f"entity {entity_id} does not exist")
    units = G().config.get("inspect_units") or "positions/velocities in " + G().config.get("units", "world units")
    return _ok({"units": units, **e}, notice)


@_tool()
def get_event_log(world_id: str, from_tick: int = 0, to_tick: int | None = None,
                  type: str | None = None, limit: int = 50) -> dict:
    """Recorded events in [from_tick, to_tick], optionally of one type."""
    notice = _fresh()
    try:
        s = _session(world_id)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    sel = [e for e in s.event_log if e["tick"] >= from_tick and (to_tick is None or e["tick"] <= to_tick)
           and (type is None or e["type"] == type)]
    # (the log holds so many events; what it had to let go is said)
    gone = {"complete_from": s.events_from, "note": f"the events before tick {s.events_from} are no longer kept"} \
        if s.events_from > from_tick and len(s.event_log) == s.event_log.maxlen else {}
    # (none of that type: did it not happen, or is it misspelt?)
    others = {"types_in_the_log": sorted({e["type"] for e in s.event_log})} if type is not None and not sel and not EVALUATION else {}
    return _ok({"total": len(sel), "events": sel[:limit], "truncated": len(sel) > limit, **gone, **others}, notice)


# --------------------------------------------------------------- bug reports
@_tool()
def list_bug_reports(status: str | None = None) -> dict:
    """Bug reports left by players (F12) or tools. status: open|reproduced|cannot_reproduce|resolved|not_a_bug."""
    notice = _fresh()
    out, damaged = [], []
    for p in sorted(REPORTS.glob("*.json")) if REPORTS.exists() else []:
        try:
            r = json.loads(p.read_text(encoding="utf-8"))
            if r.get("game", GAME) != GAME:     # a home can hold several games' reports
                continue
            if status and r["status"] != status:
                continue
            out.append({"id": r["id"], "status": r["status"], "comment": r["user_comment"],
                        "level": r["level"]["name"], "ticks": [r["keyframe_tick"], r["trigger_tick"]],
                        "same_build": r["build_id"] == _state["build"],
                        **({"rules_failed": True} if r.get("failed") or R.ticks_to_failure(r) else {})})
        except (OSError, ValueError, KeyError, TypeError, AttributeError):  # (the PC went off while it was written)
            damaged.append(p.name)
    return _ok({"reports": out, **({"game": GAME} if HUB else {}), **({"damaged": damaged} if damaged else {})}, notice)


def _similar(report_id: str) -> dict:
    """Other reports and hunt candidates that look like this one (dive/similar.py). With the
    feedback tools only: evaluation runs keep the answers they had."""
    if not FEEDBACK:
        return {}
    try:
        from dive import similar
        row = similar.for_home(HOME, _state["game"]).get(report_id)
    except Exception:  # noqa: BLE001 - a hint: the report itself is still answered
        return {}
    return {"similar": row, "similar_note": "look-alikes by the same broken invariants, wording, events and level: "
            "a hint that these may be one bug, not a finding. Do not close or merge a report on it."} if row else {}


LEVEL_CHARS = 20_000     # of a level's text in an answer
VALUE_CHARS = 2_000      # of one value of a command


def _cut(v):
    """A command's value as an answer shows it: of a long text or list the beginning, as JSON, and how long it is."""
    s = json.dumps(v, ensure_ascii=False, separators=(",", ":"))
    return v if len(s) <= VALUE_CHARS else f"{s[:VALUE_CHARS]}... ({len(v)} in all)"


def _short(d: dict) -> dict:
    """A command or an event with its long values cut."""
    return {k: _cut(v) for k, v in d.items()}


@_tool()
def get_bug_report(report_id: str, from_tick: int | None = None, to_tick: int | None = None, limit: int = 200) -> dict:
    """Report metadata, the level map and the recorded input timeline (no state dump). "similar",
    when there: other reports that may be about the same thing, with why (a hint only). "tidy", when
    there: the tick window where the problem shows and the problem said precisely, as a small model
    read it from the recording: start there, and check it against the replay. "failed", when there: the
    rules themselves stopped with an error right after this moment, and how many extra_ticks show it.
    "menu_inputs", when there: what was pressed in a menu over the game ("on": the item it stood on,
    "chose": the one it chose). The rules never got these, and a replay does not play them.
    from_tick, to_tick, limit: which of the recorded inputs (of more than `limit` the first and last)."""
    notice = _fresh()
    try:
        r = _load_report(report_id)
    except (FileNotFoundError, ValueError):
        return _err("REPORT_NOT_FOUND", "see list_bug_reports")
    inputs = [i for i in r["input_history"] if (from_tick is None or i["tick"] >= from_tick) and (to_tick is None or i["tick"] <= to_tick)]
    whole, cut = _ends(inputs, max(2, limit))
    one = from_tick is not None and from_tick == to_tick
    inputs = whole if one else [dict(i, cmd=_short(i["cmd"])) for i in whole]
    menus = [i for i in r.get("menu_inputs", []) if (from_tick is None or i["tick"] >= from_tick) and (to_tick is None or i["tick"] <= to_tick)]
    level = r["level"]["text"]
    return _ok({k: r[k] for k in ("id", "status", "user_comment", "seed", "keyframe_tick",
                                  "trigger_tick", "focus_entities", "build_id", "notes")}
               | ({"failed": r["failed"]} if r.get("failed") else {})
               | ({"pointed": r["pointed"]} if r.get("pointed") else {})  # what the user clicked on in the window
               # (dive/tidy.py: where the problem shows and what it is, read from the recording by a small model)
               | ({"tidy": r["tidy"]} if r.get("tidy") else {})
               | ({"menu_inputs": _ends(menus, max(2, limit))[0]} if menus else {})
               | _similar(report_id)
               | {"level_map": level[:LEVEL_CHARS], "inputs": inputs,
                  "same_build": r["build_id"] == _state["build"]}
               | ({"inputs_left_out": f"{cut} between the first and the last ones: ask with from_tick and to_tick"} if cut else {})
               | ({"inputs_cut": "a long value is given whole when from_tick and to_tick are its one tick"} if inputs != whole else {})
               | ({"level_map_cut": f"the first {LEVEL_CHARS} of {len(level)} characters"} if len(level) > LEVEL_CHARS else {}), notice)


def _next_report_id() -> str:
    """A number for a new report, after the highest there is, like the window (a deleted report's is not given
    again). It is taken by making its file: a report made at the same moment gets another."""
    REPORTS.mkdir(parents=True, exist_ok=True)
    n = max((int(p.stem[1:]) for p in REPORTS.glob("r*.json") if p.stem[1:].isdigit()), default=0) + 1
    while True:
        try:
            (REPORTS / f"r{n:03d}.json").touch(exist_ok=False)
            return f"r{n:03d}"
        except FileExistsError:
            n += 1


@_tool()
def dump_bug_report(world_id: str, comment: str) -> dict:
    """Write a bug report from a live world (same as a player pressing F12)."""
    notice = _fresh()
    try:
        s = _session(world_id)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    rep = s.make_report(comment, "")
    rid = rep["id"] = _next_report_id()
    try:
        _save_report(rep)
    except BaseException:
        _report_path(rid).unlink(missing_ok=True)       # (the empty one that held its number)
        raise
    return _ok({"report_id": rid, "trigger_tick": rep["trigger_tick"]}, notice)


def _players_in(frames: list[dict]) -> list[int]:
    """Who the player was in these frames (more than one id: gone and made again)."""
    ctl = G().kinds_with("controllable")
    return list(dict.fromkeys(min(ids) for f in frames if (ids := [i for i, e in f["ents"].items() if e["kind"] in ctl])))[:4]


TRACE_CHARS = 6000       # of the state that is no entity's, beside the entities of a trace nobody chose the fields of
TRACE_MOST = 30_000      # of all of a trace when nobody chose its entities and fields


def _chars(v) -> int:
    """How long a value is in an answer. (A letter that is not Latin is one there, and no \\uac00.)"""
    return len(json.dumps(v, ensure_ascii=False, default=str))


def _what_changes(frames: list[dict], entities: list[int], rows: int, most: int = 8) -> tuple[list[str], list[str]]:
    """What to trace when the game does not say ("trace_fields"): the fields of these entities that
    change in these frames, and what changes of the state that is no entity's (a board, a score). And which
    of that is left out: what is more than so many names, and beside entities what would be too much to read
    in so many rows (a field of sand)."""
    seen: dict[str, object] = {}
    own: list[str] = []
    of_world: dict[str, list[int]] = {}     # name -> how long its value is, each time it changed
    for f in frames:
        for i, e in ((i, e) for i in entities if (e := f["ents"].get(i))):
            for k, v in e.items():
                if k not in ("id", "kind") and k not in own and seen.setdefault(f"{i}.{k}", v) != v:
                    own.append(k)
        for k, v in f["world"].items():
            name = f"world.{k}"
            was, seen[name] = seen.get(name, v), v
            if k not in ("tick", "seed", "next_id") and was is not v and was != v and len(of_world.setdefault(name, [])) < rows:
                of_world[name].append(_chars(v))
    told, room = [], TRACE_CHARS
    for name, chars in of_world.items():
        if len(told) < most and (sum(chars) <= room or not entities):
            told.append(name)
            room -= sum(chars)
    told = own[:most] + told
    return told, [k for k in (*own, *of_world) if k not in told]


def _fit(trace: list[dict], rows: list[dict], most: int) -> dict:
    """What stands in for a trace that is too long for an answer (TRACE_MOST): the first and the last of
    `rows`, as many as go into one. {}: it is not too long."""
    if sum(_chars(r) for r in trace) <= TRACE_MOST:
        return {}
    # (a row gives of the state that is no entity's what changed in it: the one after the gap, what changed in that
    # too. Room is kept for it; then the rows as _ends takes them, the first, the last, the second, the last but one ...)
    later = {k: v for r in rows[1:] for k, v in r.get("world", {}).items()}
    chars = accumulate((_chars(rows[-(n + 1) // 2 if n % 2 else n // 2]) for n in range(min(most, len(rows)))), initial=_chars(later))
    some, cut = _ends(rows, max(2, sum(c <= TRACE_MOST for c in chars) - 1))
    if not cut:
        return {}
    at = (len(some) + 1) // 2
    missed = {k: v for r in rows[at:at + cut] for k, v in r.get("world", {}).items()}
    if missed and at < len(some):
        some[at] = {**some[at], "world": {**missed, **some[at].get("world", {})}}
    return {"trace": some, "trace_truncated": True,
            "rows_left_out": f"{cut} from tick {rows[at]['t']} to {rows[at + cut - 1]['t']}: too long an answer. Ask with fields (one place of "
                             "a list: world.board.12), or for a few ticks"}


@_tool(lists=True)
def replay_bug_report(report_id: str, entities: list[int] | None = None,
                      fields: list[str] | None = None, from_tick: int | None = None,
                      to_tick: int | None = None, every: int = 1, extra_ticks: int = 0,
                      max_rows: int = 120) -> dict:
    """Re-run a report headlessly with the CURRENT code.
    Reports whether recorded state hashes still match (same build + match = faithful reproduction;
    after you change code a mismatch is expected). Returns a trace of the requested
    entities/fields (default: player x,y,vx,vy,grounded) for ticks [from_tick, to_tick] (default: the
    last second, and what the last command did when that came earlier; when it begins at a command, its
    first row is the state before that), sampled every `every` ticks, plus the events in that window (of
    more than 100 the first and the last). Keep windows small to save tokens.
    A field "world.<key>" is state that is no entity's (a score, a board): given when it changes; one
    place of a list is "world.board.12"."""
    notice = _fresh()
    try:
        rep = _load_report(report_id)
    except (FileNotFoundError, ValueError):
        return _err("REPORT_NOT_FOUND", "see list_bug_reports")
    trigger, begin = rep["trigger_tick"], rep["keyframe_tick"]
    second = max(begin, trigger - 60)
    lo = from_tick if from_tick is not None else second
    hi = to_tick if to_tick is not None else trigger + extra_ticks
    # nobody did anything in the last second: what was done last belongs to the picture, and what changed since
    given = {r["tick"] for r in rep["input_history"] if r["tick"] < trigger and R.by_player(G(), r["cmd"])}
    since_last = from_tick is None and to_tick is None and max(given, default=lo) < lo
    lo = max(given) if since_last else lo
    # (a frame is the state after its tick: what a command of the first one did is seen from the state before)
    before = from_tick is None and to_tick is None and lo in given
    try:
        res = _play_again(rep, extra_ticks=extra_ticks, window=(max(begin, lo - 1) if before else lo, hi),
                          without=_left_out(rep, [f"e:{i}" for i in entities or ()]))
    except RM.RemoteError as e:
        return _rules_failed(e)
    window = res.frames
    if before and lo == begin:
        window = [RM.frame_of_snapshot(rep["keyframe_state"], [], begin - 1), *window]
    chosen = bool(entities or fields)
    if not entities:
        entities = list(rep.get("focus_entities") or _players_in(window))
        # (and who played in this time and is gone at its end: it may have come back under another id)
        ctl = G().kinds_with("controllable")
        gone = dict.fromkeys(i for f in window for i, e in f["ents"].items()
                             if e["kind"] in ctl and A._lives(e) and not A._lives(window[-1]["ents"].get(i)))
        entities += [i for i in gone if i not in entities][:4]
    fields, too_long = fields or G().config.get("trace_fields"), []
    if not fields:
        fields, too_long = _what_changes(window, entities, max_rows)

    def nobodys(k: str) -> bool:
        """State that is no entity's: what is held is too, unless one of these has an `input` of its own."""
        return k.startswith("world.") or k.split(".")[0] == "input" and not any("input" in f["ents"].get(i, {}) for f in window for i in entities)

    def values(f: dict, k: str) -> list:
        if nobodys(k):
            return [A.walk({**f["world"], "input": f["input"]}, k.removeprefix("world."))]
        return [A.walk(f["ents"].get(i, {}), k) for i in entities]
    # (a first and a last row go into an answer in any case: the longest names are left out until these two do)
    long = {} if chosen else {k: sum(_chars(v) for f in window[:1] + window[1:][-1:] for v in values(f, k)) for k in fields}
    while sum(long.values()) > TRACE_MOST:
        too_long.append(max(long, key=long.get))
        del long[too_long[-1]]
    fields = [k for k in fields if k not in too_long]
    of_world = [(k, k.removeprefix("world.")) for k in fields if nobodys(k)]
    own = [k for k in fields if not nobodys(k)]
    rows, evs, said, found = [], [], {}, set()

    def at(state: dict, field: str, name: str):
        v = A.walk(state, field)
        found.update([] if v is A.NOTHING else [name])
        return None if v is A.NOTHING else v

    for f in window:
        evs.extend(f["events"] if f["tick"] >= lo else [])
        if f["tick"] < lo or (f["tick"] - lo) % max(1, every) == 0:
            row = {"t": f["tick"]}
            for eid in entities if own else ():
                e = f["ents"].get(eid)
                row[str(eid)] = None if e is None else {k: at(e, k, k) for k in own}
            state = {**f["world"], "input": f["input"]} if f["input"] else f["world"]
            now = {place: at(state, place, k) for k, place in of_world}
            changed = {k: v for k, v in now.items() if k not in said or said[k] != v}
            if changed:
                row["world"] = changed
                said.update(changed)
            rows.append(row)
    some, cut_events = _ends(evs, 100)
    short = [_short(e) for e in some] if len(some) > 1 else some
    events = {"events": short, **({"events_left_out": cut_events} if cut_events else {}),
              **({"events_cut": "a long value is given by its beginning: a window with one event has it whole"} if short != some else {})}
    shown = {**({"note": f"the first row is the state before the command of tick {lo}"} if before else {}),
             "trace": rows[:max_rows], "trace_truncated": len(rows) > max_rows, **events}
    if since_last:
        kept = [r for n, r in enumerate(rows) if n in (0, len(rows) - 1) or {**r, "t": 0} != {**rows[n - 1], "t": 0}]
        early = min(sum(r["t"] < second for r in kept), max(0, len(kept) - 2))
        # (the last second as ever, and before it the beginning of what came after the command)
        tail = kept[max(early, len(kept) - max(1, max_rows - 2)):]
        head = kept[:len(kept) - len(tail)]
        first = head[:max(1, min(30, max_rows - len(tail)))]
        shown = {"window": [lo, hi], "note": f"no command came in the last second: the trace begins at the last one (tick {lo}), with the "
                                             "state before it; rows equal to the one before are left out", "trace": first + tail,
                 "trace_truncated": len(head) > len(first),
                 **({"rows_left_out": f"{len(head) - len(first)} from tick {head[len(first)]['t']} to {head[-1]['t']}: ask with from_tick and to_tick"}
                    if len(head) > len(first) else {}), **events}
    if not chosen:
        shown.update(_fit(shown["trace"], kept if since_last else rows, max_rows))
    died = _died_over_one(res)
    compared = res.hashes_checked > 0 or res.divergence_tick is not None or bool(died)
    return _ok({
        "same_build": res.same_build,
        "hashes_checked": res.hashes_checked,
        "divergence_tick": res.divergence_tick,
        "reproduced": (res.same_build and res.divergence_tick is None) if compared or not res.same_build else None,
        **({} if compared or not res.same_build else {"reproduced_note": "the report holds no state hash to compare with (it is shorter than a second, "
                                                      "of an older engine): nothing is known to differ, and nothing was checked"}),
        # (recorded commands the current rules do not take: the play went on without them)
        **({"refused": [dict(r, cmd=_short(r["cmd"])) for r in res.refused[:20]]} if res.refused else {}),
        **({"refused_total": len(res.refused)} if len(res.refused) > 20 else {}),
        **died,
        # a game with floats in its rules replays exactly only on the platform the report was made on
        **({"other_platform": rep["platform"]} if rep.get("platform") not in (None, R.platform_name()) else {}),
        **_not_reached(rep, extra_ticks),
        "units": G().config.get("units", "world units"),
        # (asked for, and in no row: misspelt, or nobody was there to have it)
        **({"no_value": nowhere} if rows and (nowhere := [k for k in fields if k not in found]) else {}),
        **({"fields_left_out": f"{', '.join(too_long)}: not shown, being too long or more than eight names. Ask for it with "
                               "fields, for a few ticks or for one place of a list (world.board.12)"} if too_long else {}),
        **shown,
    }, notice)


@_tool(lists=True)
def evaluate_assertion(report_id: str, assertion: dict, extra_ticks: int = 0) -> dict:
    """Replay a report with the current code and evaluate a judgement (assertion DSL, see
    docs/dev/assertion_dsl.md). Write the assertion so it FAILS on the buggy code and
    passes once fixed. Example: {"kind":"never","range":{"from":"keyframe","to":"end"},
    "pred":{"overlaps_solid":"player"}}"""
    notice = _fresh()
    try:
        rep = _load_report(report_id)
    except (FileNotFoundError, ValueError):
        return _err("REPORT_NOT_FOUND", "see list_bug_reports")
    try:
        return _ok(_replay_and_eval(rep, assertion, extra_ticks) | _not_reached(rep, extra_ticks), notice)
    except RM.RemoteError as e:
        return _rules_failed(e)
    except (A.AssertionError_, KeyError, TypeError, ValueError) as e:
        return _err("BAD_ASSERTION", str(e))


@_tool()
def set_report_status(report_id: str, status: str, note: str) -> dict:
    """Mark a report reproduced | cannot_reproduce | resolved | not_a_bug, with a short note."""
    notice = _fresh()
    if status not in ("open", "reproduced", "cannot_reproduce", "resolved", "not_a_bug"):
        return _err("BAD_STATUS", "use open|reproduced|cannot_reproduce|resolved|not_a_bug")
    try:
        rep = _load_report(report_id)
    except (FileNotFoundError, ValueError):
        return _err("REPORT_NOT_FOUND", "see list_bug_reports")
    rep["status"] = status
    rep["notes"].append({"status": status, "note": note, "build_id": _state["build"]})
    _save_report(rep)
    return _ok({"report_id": report_id, "status": status}, notice)


def _test_of_another(test: Path, rep: dict) -> str | None:
    """Whose test this file holds, when it is not one made from this very report (that one may be replaced:
    a corrected assertion). A home can hold several games' tests, and give a report's number again."""
    if not test.exists():
        return None
    try:
        old = json.loads(test.read_text(encoding="utf-8"))["report"]
        game, number = old.get("game", "tilerun"), old["id"]
    except (ValueError, KeyError, TypeError, AttributeError):
        return "an unknown report"
    same = game == rep.get("game", "tilerun") and all(old.get(k) == rep.get(k) for k in ("id", "trigger_tick", "input_history"))
    return None if same else f"the game {game}, report {number}"


def _judge_test(rep: dict, assertion: dict, extra_ticks: int) -> dict:
    """A regression test judged. One of a failure of the rules is played up to there, also when fewer ticks are to
    be looked at; and rules that die while they check one of its commands fail it too."""
    need = R.ticks_to_failure(rep)
    return _of_a_whole_play(_replay_and_eval(rep, assertion, extra_ticks or need, need))


def _untested(result: dict) -> dict:
    """What a test does not test: how many of its commands the rules refuse, which names have no value, and which
    events do not happen."""
    return {"refused": int(result["replay"].get("refused", "0").split()[0]), **{k: result.get(k, []) for k in ("no_value", "no_event")}}


def _weaker(test: dict, result: dict) -> str:
    """Why a test that passes says less than when it was kept ("": it does not). In one from before that was
    written down nothing was refused, and every name had a value; of the events nothing is known."""
    was, now = test.get("at_first") or {"refused": 0, "no_value": []}, _untested(result)
    gone = [n for k in ("no_value", "no_event") for n in now[k] if n not in was.get(k, now[k])]
    why = []
    if now["refused"] > was["refused"]:
        why.append(f"the rules now refuse {result['replay']['refused']} recorded commands ({was['refused']} when it was kept)")
    if gone:
        why.append(f"nothing in its recording is called {', '.join(gone)} any more")
    return "; ".join(why)


@_tool()
def promote_to_regression(report_id: str, assertion: dict, name: str, extra_ticks: int = 0) -> dict:
    """Store report + assertion as a regression test. The assertion must pass on the current code. A name
    that holds the test of another report is refused (NAME_TAKEN)."""
    notice = _fresh()
    try:
        rep = _load_report(report_id)
    except (FileNotFoundError, ValueError) as e:
        return _err("REPORT_NOT_FOUND", str(e))
    try:
        result = _judge_test(rep, assertion, extra_ticks)
    except RM.RemoteError as e:
        return _rules_failed(e)
    except (A.AssertionError_, KeyError, TypeError, ValueError) as e:
        return _err("BAD_ASSERTION", str(e))
    if not result["pass"]:
        return _err("ASSERTION_FAILS", f"assertion fails on current code at tick {result.get('first_fail_tick')}"
                    + (f": {result['cut_off']}" if "cut_off" in result else ""))
    if not re.fullmatch(r"[A-Za-z0-9_\-]+", name):
        return _err("BAD_NAME", "use letters, digits, _ and -")
    REGRESSION.mkdir(parents=True, exist_ok=True)
    taken = _test_of_another(REGRESSION / f"{name}.json", rep)
    if taken:
        return _err("NAME_TAKEN", f"there is a test {name!r} already, of {taken}: choose another name")
    extra = extra_ticks or R.ticks_to_failure(rep)
    R.write_whole(REGRESSION / f"{name}.json", json.dumps({"name": name, "report": rep, "assertion": assertion, "extra_ticks": extra,
                                                           "at_first": _untested(result)}))
    return _ok({"test": name, **({"extra_ticks": extra} if extra > extra_ticks else {}),
                **({"refused": result["replay"]["refused"]} if "refused" in result["replay"] else {}),
                **({"warning": result["warning"]} if "warning" in result else {})}, notice)


@_tool()
def run_regression_suite() -> dict:
    """Run every stored regression test against the current code. "doubtful", when there: tests that pass
    and no longer test what they were kept for."""
    notice = _fresh()
    passed, failed, doubtful, others = [], [], [], 0
    for p in sorted(REGRESSION.glob("*.json")) if REGRESSION.exists() else []:
        name = p.stem
        try:
            t = json.loads(p.read_text(encoding="utf-8"))
            if t["report"].get("game", "tilerun") != GAME:      # a home can hold several games' tests
                others += 1
                continue
            name = t.get("name", name)
            r = _judge_test(t["report"], t["assertion"], t.get("extra_ticks", 0))
        except Exception as e:  # noqa: BLE001 - report, don't crash the suite
            failed.append({"test": name, "error": f"{type(e).__name__}: {e}"})
            continue
        if not r["pass"]:
            failed.append({"test": name, "first_fail_tick": r.get("first_fail_tick")})
        elif why := _weaker(t, r):
            doubtful.append({"test": name, "why": why, "do": "make the report anew with the rules of today, promote it under another name "
                                                             f"and delete regression/{p.name}"})
        else:
            passed.append(name)
    return _ok({"passed": passed, "failed": failed, **({"doubtful": doubtful} if doubtful else {}),
                **({"tests_of_other_games": others} if others else {})}, notice)


@_tool()
def core_status() -> dict:
    """Current core build id and live worlds. Code edits are picked up automatically."""
    notice = _fresh()
    out = {"build_id": _state["build"], "worlds": sorted(_state["worlds"]), "backend": RM.backend(G())}
    if getattr(G(), "decl_error", None):
        out["setup_needed"] = G().decl_error
    return _ok(out, notice)


# ------------------------------------------------------------ play feedback
def _inbox(game: str | None = None):
    from dive.feedback import Inbox
    return Inbox(HOME, game or GAME)


# ------------------------------------------------- one connection, every game (HUB)
def _as_read(s: dict) -> bool:
    """Is this game, with what it uses of the engine, on the disk as it was read?"""
    try:
        return R.build_id(s["game"]) == s["build"]
    except OSError:     # (its files are gone)
        return False


def _use(name: str) -> str | None:
    """Make `name` the game the tools work on. Returns what stands in the way, if anything."""
    global GAME
    if name == GAME:
        return None
    if PINNED:
        return (f"this connection is set to one game (DIVE_GAME={GAME}); to work on every game with one "
                "connection, register the gateway without DIVE_GAME")
    if name not in _games():
        return f"no game {name!r}; the games are: {', '.join(_games())}"
    try:
        game = _load(name)
    except Exception as e:  # noqa: BLE001 - whatever its own files do
        return f"{name} does not load: {_why(e)}"
    # (the worlds made in a game wait for it; ids stay distinct across games)
    _others[GAME] = {k: _state[k] for k in ("game", "worlds", "snapshots", "build")}
    s = _others.pop(name, None)
    if s is None:   # (new here, and loaded with the engine in memory: when that is not the one on the disk any more, _fresh reads both anew)
        s = {"game": game, "worlds": {}, "snapshots": {}, "build": R.build_id(game) if all(map(_as_read, _others.values())) else None}
    _state.update(s)
    GAME = name
    _changed[0] = True
    _take_up()
    return None


def _change_to(name: str) -> str | None:
    """_use, with the game as it is on the disk now. When something stands in the way (returned), the former game stays in use."""
    was = GAME
    bad = _use(name)
    if not bad:
        try:
            _fresh()        # (first: what is told of it must be the game as it is now)
        except DoesNotLoad as e:
            bad = str(e)
            _use(was)
    return bad


def _about_game() -> dict:
    """What a chat needs to know of the game in use (in place of what the tools' descriptions
    say when the connection is for one game)."""
    return {"game": GAME, "about": G().config.get("about", ""), "commands": G().command_help(dev=MAKING), "entity_kinds": list(G().prefabs),
            "code": _code_map(), "setup_needed": getattr(G(), "decl_error", None)}


def list_games() -> dict:
    """The games of this repository, which one the tools work on now ("in_use") and which have a
    play window open. use_game picks another."""
    from dive.feedback import open_games
    live = open_games(HOME)
    return _ok({"games": [{"name": g, "in_use": g == GAME, "window_open": g in live} for g in _games()], "in_use": GAME})


def use_game(name: str) -> dict:
    """Work on another game of this repository: every tool then means that game (its levels, worlds,
    reports, look.json, play window). Returns its commands (the action_type and params of
    dispatch_action), its entity kinds and where its code is. Worlds and snapshots made in the game
    left are kept for when you come back to it."""
    if bad := _change_to(name):
        return _err("NO_SUCH_GAME" if name not in _games() else "GAME_NOT_USED", bad)
    return _ok(_about_game())


_opened: dict[str, subprocess.Popen] = {}   # what was started here to open a game's window


def _window_log(game: str) -> Path:
    return HOME / "play_feedback" / game / "window.log"


def _coming(names: list[str] | None) -> bool:
    """Is a play window (of these games; None: of any) on its way? It is built first, for minutes at the first time."""
    games = names or {*(p.parent.name for p in (HOME / "play_feedback").glob("*/window.json")), *_opened}
    return any(_inbox(g).coming() or (g in _opened and _opened[g].poll() is None) for g in games)


def _failed(names: list[str] | None) -> str | None:
    """The last words of a window opened here that did not come, or that ended with an error; told once."""
    for g in names or list(_opened):
        if g in _opened and _opened[g].poll() is not None and _opened.pop(g).returncode:
            return "\n".join(_window_log(g).read_text(encoding="utf-8", errors="replace").splitlines()[-12:])
    return None


def open_play_window(level: str | None = None, game: str | None = None) -> dict:
    """Open the play window (the game's window and the developer window) for the user, without blocking: it answers
    "opening", and the window comes by itself (the first build can take a few minutes). Then ask the user whether to
    take its feedback (see instructions).
    game: another game than the one in use (it becomes the game in use)."""
    from dive import play
    if game:
        bad = _use(game)
        if bad:
            return _err("GAME_NOT_USED", bad)
    if _inbox().window():
        return _ok({"opened": False, "already_open": True})
    if level and play.find_level(G(), level, HOME) is None and not (ROOT / level).is_file():
        return _err("LEVEL_NOT_FOUND", f"no level named {level!r}; call list_levels")
    log = _window_log(GAME)
    if not _coming([GAME]):
        words = _failed([GAME])
        if words is not None:
            return _err("OPEN_FAILED", f"the window did not come, or ended with an error. The end of its log:\n{words}\n"
                        "Mend what it says, then call this again")
        log.parent.mkdir(parents=True, exist_ok=True)
        # (no console: with DETACHED_PROCESS Python and the window, both console programs, get an empty black one)
        flags = (subprocess.CREATE_NO_WINDOW | subprocess.CREATE_NEW_PROCESS_GROUP) if os.name == "nt" else 0
        env = {k: v for k, v in os.environ.items() if k not in ("DIVE_INSTRUCTIONS", "DIVE_FEEDBACK")}
        env["DIVE_HOME"] = str(HOME)
        # the MCP pipe is this process's stdin/stdout: the window must not inherit them
        with log.open("w", encoding="utf-8") as err:
            _opened[GAME] = subprocess.Popen([sys.executable, "-X", "utf8", "-m", "dive.play", *([level] if level else []), "--game", GAME],
                                             cwd=ROOT, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                             stderr=err, creationflags=flags, start_new_session=os.name != "nt")
    return _ok({"opening": True, "log": str(log),
                "next": "ask the user whether to stay and handle the window's feedback; wait_for_player_request waits for the window too"})


def get_player_attachments(report_id: str) -> list:
    """What came with a request from the play window, to look at: the game window at that moment and
    the pictures and text files the user attached (wait_for_player_request lists them in "attached")."""
    from dive.feedback import attached
    out: list = []
    for what, p in attached(HOME, report_id):
        out += [f"{what}: {p}", p.read_text(encoding="utf-8", errors="replace") if what == "file" else Image(path=p)]
    return out or ["nothing is attached to this report"]


WAIT_S = int(os.environ.get("DIVE_WAIT_S") or 0)     # the longest one wait may take (0: by the client)
SHORT_WAIT = {"codex": 45}      # clients that end a tool call after a minute unless configured otherwise


def _longest_wait(ctx) -> int:
    """How long one wait may take for the client that is connected: a client that cuts a tool
    call off after a minute would see every wait fail, and its user a request never taken."""
    if WAIT_S:
        return WAIT_S
    try:
        name = (ctx.session.client_params.client_info.name or "").lower()
    except Exception:  # noqa: BLE001 - no client told: the usual limit
        return 600
    return next((s for k, s in SHORT_WAIT.items() if k in name), 600)


def _client(ctx) -> str:
    """The connected client as the window names it."""
    try:
        info = ctx.session.client_params.client_info
        name = (info.title or info.name or "").strip()
    except Exception:  # noqa: BLE001
        name = ""
    low = name.lower()
    return "Codex" if "codex" in low else "Claude Code" if "claude" in low else name or L.t("대화창 에이전트", "the chat's agent")


def _still_asked() -> None:
    """End this call when its client has given it up (Esc, a time limit of its own, a chat that ended). Its
    thread would wait on: the window would take the chat for connected, and the next request go to nobody."""
    from anyio import from_thread
    try:
        from_thread.check_cancelled()
    except RuntimeError:    # (called by a test, not by a client)
        pass


def _wait_any(names: list[str] | None, timeout_s: float, who: str) -> tuple[str | None, dict]:
    """The oldest pending request of the open windows among `names` (None: every game with a
    window open), waited for up to timeout_s: (its game, what Inbox.wait answers; with "opening" while
    the window is only on its way)."""
    from dive.feedback import open_games
    end = time.time() + timeout_s
    while True:
        _still_asked()
        live = [g for g in (open_games(HOME) if names is None else names) if _inbox(g).window()]
        if not live and not _coming(names):
            return None, {"window_open": False}
        for g in live:
            _inbox(g).beat(who)
        pending = [(q["time"], g) for g in live for q in [_inbox(g).peek()] if q]
        if pending:
            g = min(pending)[1]
            q = _inbox(g).take()
            if q:
                return g, {"window_open": True, "request": q}
        if time.time() >= end:
            return None, {"window_open": True, "request": None, **({} if live else {"opening": True})}
        time.sleep(0.5)


def _rules(game: S.Game) -> str | None:
    """What the game's rules are now, to see whether they change (None: no Rust, or a file is being written)."""
    try:
        return RM.source_hash(game) if RM.backend(game) == "rust" else None
    except OSError:
        return None


def wait_for_player_request(timeout_s: int = 240, game: str | None = None, ctx: Context = None) -> dict:
    """Wait for the next request the user types into the play window's prompt (only after the user
    agreed that you take the window's feedback). Returns {"request": {id, text, report_id, attached}} - the report
    is the bug report of that moment, replay it with replay_bug_report - or {"request": null} after
    timeout_s with nothing (call again; the wait may be cut shorter for clients that limit a tool
    call), or {"window_open": false} once the window is closed (stop, and tell the user that the
    window was closed and you no longer wait). "opening": the window is still being built, call again;
    "failed": it did not come, or ended with an error (the end of its log). The result may also carry "compare": {"reports":
    [{id, text}], "judge": [ids]} - bug reports the user wrote: for each id in "judge" say which of
    the other reports mean the same thing in other words, with link_similar_reports, then go on
    (work on the request if there is one, else wait again). If this call itself fails with a timeout, your
    client limits how long a tool may run: call it again with timeout_s=45.
    With one connection for every game, the wait covers every open play window (game=...: that game's
    only); the result names the "game" of the request, which becomes the game in use ("now_on" then
    tells its commands, entity kinds and where its code is)."""
    from dive import similar
    from dive.feedback import attached
    if game and game != GAME and (PINNED or game not in _games()):
        return _err("GAME_NOT_USED", _use(game) or "")
    was, again = GAME, None
    if _job["rid"]:
        # the chat waits for the next request and never ended the last: the window would show
        # it as worked on for ever, and take no other
        left, _job["rid"] = _job["rid"], None
        box = _inbox(_job.get("game"))
        q = box.request(left)
        if q and q.get("state") == "taken":
            if _job.get("replied"):
                box.reply(left, "done", L.t("끝났습니다 (대화창이 요약을 남기지 않았습니다. 무엇이 바뀌었는지는 대화창과 변경 목록에서 확인하세요)", "Done (the chat left no summary. See the chat and the list of changes for what changed)"))
            elif _job.get("again") or not box.window():
                box.reply(left, "error", L.t("대화창이 이 요청을 받고도 답하지 않았습니다. 대화창을 확인하고 다시 보내 주세요", "The chat took this request and did not answer. Check the chat and send it again"))
            else:   # not a word on it (the answer that brought it may never have reached the chat), or its end was refused
                again = q
    # (in short waits, so that reports to compare are handed over as they come)
    from dive.feedback import open_games
    end, who, seen, compare = time.time() + max(5, min(int(timeout_s), _longest_wait(ctx))), _client(ctx), None, None
    names = [game] if game else None if HUB else [GAME]
    of, r = (_job["game"], {"window_open": True, "request": again}) if again else (None, {})     # (of: the game of what is handed over)
    failed = None
    while not again:
        of, r = _wait_any(names, max(0.0, min(2.0, end - time.time())), who)
        now = similar.state(HOME)
        if r.get("window_open") and not r.get("request") and now != seen:
            seen = now
            for g in (open_games(HOME) if names is None else names):
                try:
                    compare = similar.to_compare(HOME, g)
                except Exception:  # noqa: BLE001 - a hint for the user's list: never in the way of a request
                    compare = None
                if compare:
                    of = g
                    break
        failed = None if r.get("request") else _failed(names)
        if not r.get("window_open") or r.get("request") or compare or failed is not None or time.time() >= end:
            break
    if r.get("request"):    # (before anything that may fail: what nothing is said on is handed out again)
        _job.update(rid=r["request"]["id"], said="", game=of, replied=False, again=bool(again))
        if not again:
            _job.update(rules=None, told=[])
    if of:
        bad = _change_to(of) if of != was else None
        if bad:     # (the game of an open window that does not load: said, and the request is ended)
            if r.get("request"):
                _job["rid"] = None
                _inbox(of).reply(r["request"]["id"], "error", L.t(f"대화창이 이 게임을 열지 못했습니다: {bad}", f"The chat could not open this game: {bad}")[:300])
            return _err("GAME_NOT_USED", bad)
        r["game"] = of
        if of != was:
            r["now_on"] = _about_game()
    if compare:
        r["compare"] = compare
    if failed is not None:
        r["failed"] = failed
    if r.get("opening"):
        r["next"] = "the window is still being built (minutes at the first time): call wait_for_player_request again"
    if r.get("request"):
        if not again:
            _job["rules"] = _rules(G())
        q = r["request"]
        r["request"] = {"id": q["id"], "text": q["text"], "report_id": q["report"],
                        "attached": [{"what": w, "file": str(p)} for w, p in attached(HOME, q["report"])]}
        r["recent_work"] = _inbox().recent(5)
        r["next"] = (("you were given this request before and have not ended it: work on it now. " if again else "")
                     + "the user watches the play window: say there that you started (reply_to_player), again at each "
                     "finding and change, and end with reply_to_player(done=true); then say in the chat too what you did")
    return _ok(r)


def link_similar_reports(links: list[dict]) -> dict:
    """Answer a "compare" from wait_for_player_request: which bug reports mean the same thing.
    links: one item for every id in "judge": {"report_id": id, "same_as": [ids of the reports that
    say the same thing in other words; empty when none does], "why": a few words in the user's
    language on what they share}. Judge by what the words mean (the same complaint or the same
    bug), not by shared words; do not replay anything for this. The play window then shows the
    reports as look-alikes, so the user sees one thing reported twice."""
    from dive import similar
    got = similar.say(HOME, GAME, links, by=L.t("대화창 AI", "the chat's AI"))
    if got["unknown"] and not got["kept"]:
        return _err("NO_SUCH_REPORT", f"not reports of this game: {got['unknown']}; use the ids from \"compare\"")
    return _ok(got)


def recent_work(limit: int = 10) -> dict:
    """The shared work log of this game, oldest first: what was asked and done, by whichever agent
    (this chat, another chat such as Codex or Claude Code, or the window's own auto-run). Read it
    before working on the game so you know what others changed."""
    return _ok({"entries": _inbox().recent(max(1, min(int(limit), 100)))})


def log_work(summary: str, request: str = "") -> dict:
    """Add a line to the shared work log after you change this game outside a window request
    (window requests are logged by themselves). summary: what you changed, in the user's language;
    request: what the user asked, if anything."""
    if not summary.strip():
        return _err("EMPTY", "give a short summary of what you changed")
    return _ok({"entry": _inbox().log(L.t("대화창 에이전트", "the chat's agent"), request, "done", summary)})


def _not_shown() -> tuple[str, str] | None:
    """What the open window does not take of the work on the request in hand, in the words of the compiler and of
    the window. None: nothing, or it has been told for this request (somebody else may be at that file)."""
    from dive import play
    name, found, built = _job["game"], {}, 0.0
    game, box = G() if name == GAME else _others[name]["game"], _inbox(name)
    if (now := _rules(game)) and now != _job["rules"]:
        try:
            play.serve_binary(game)
        except RM.BuildError as e:
            found["BUILD_FAILED"] = f"the rules do not build, so the window goes on with the old ones. {e}"
        built = time.time()
    try:    # (the window reads a new look.json within a moment, but not while its launcher builds the rules)
        time.sleep(max(0.0, min(2.0, max(built, play.look_file(game).stat().st_mtime) + 2.0 - time.time())))
    except OSError:
        pass
    if words := box.refused():
        found["LOOK_REFUSED"] = f"the window does not take look.json and shows the old look. {words}"
    # (told once: line numbers move while somebody edits)
    new = {code: words for code, words in found.items() if re.sub(r"\d+", "", words) not in _job["told"]}
    _job["told"] += [re.sub(r"\d+", "", words) for words in new.values()]
    return (next(iter(new)), "\n".join(new.values())) if new else None


def reply_to_player(request_id: str, message: str, done: bool = False) -> dict:
    """Show a short message in the play window's AI tab for a request: progress while you work, and
    the final summary with done=true. Write in the user's language. {"cancelled": true} means the user
    pressed stop in the window: stop working on that request. An error with done=true (BUILD_FAILED,
    LOOK_REFUSED): the window does not show what you did, and the request stays open."""
    # (the request's own game, whichever game is in use by now)
    mine = _job["rid"] == request_id
    box = _inbox(_job.get("game") if mine else None)
    if mine and done and (box.request(request_id) or {}).get("state") == "taken" and (trouble := _not_shown()):
        _job["replied"] = False     # (it is open again: a chat that only waits now has not ended it)
        return _err(trouble[0], trouble[1] + "\nThe request is still open and your message was not shown. Mend this and "
                    "call reply_to_player(done=true) again; if it is not yours to mend, say so in the message")
    out = None
    # (one that was handed out before this connection was started can be any game's)
    for box in [box, *(map(_inbox, _games()) if HUB and not mine else ())]:
        with contextlib.suppress(KeyError):
            out = box.reply(request_id, "done" if done else "text", message)
            break
    if out is None:
        return _err("NO_SUCH_REQUEST", "use the id from wait_for_player_request")
    if mine:
        _job["replied"] = True
    if done:
        if mine:
            _job["rid"] = None
        # (the summary went to the window; a user who looks at the chat sees nothing unless it is said there too)
        out["next"] = ("now say in the chat, in a line or two in the user's language, what you did and what to "
                       "check; then call wait_for_player_request again")
    if out["cancelled"]:
        out["next"] = "the user stopped this request: leave it as it is now and call wait_for_player_request again"
    return _ok(out)


# ------------------------------------------------- the game stays its maker's own
def get_direction() -> dict:
    """The game's direction as decided with the user (games/<game>/direction.md), the style its look is
    held to (look.json "style") and what the user may set by taste (look.json tools.tune). Read it
    before you make or change how the game looks, sounds, reads or is laid out."""
    from dive import making
    try:
        look = json.loads((making.game_dir(GAME) / "look.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        look = {}
    refs = sorted(p.name for p in (making.game_dir(GAME) / "direction").glob("*") if p.is_file()) \
        if (making.game_dir(GAME) / "direction").is_dir() else []
    (d, whole), mine, refused = making.read_direction(GAME), making.tuned(GAME), _inbox().refused()
    tune = (look.get("tools") or {}).get("tune") or []
    by_hand = [t for t in tune if isinstance(t, dict) and t.get("key") in mine]
    for t in by_hand:
        t["set_by_the_user"] = mine[t["key"]]
    told = f"games/{GAME}/tune.json holds what the user set by hand in the developer tools. The window starts every play with these " \
           "values instead of those of look.json and the rules: while one is set, a changed default is not seen. Asked to make them the " \
           "defaults, take them out of tune.json, then write them into the rules and look.json"
    return _ok({"direction": d or None, "file": f"games/{GAME}/direction.md", "reference_pictures": refs,
                **({} if whole else {"not_whole": "direction.md is not UTF-8, so some letters are lost: save it as UTF-8"}),
                **({"refused": refused} if refused else {}),    # (look.json, by the open window)
                "style": look.get("style") or None, "tune": tune, **({"set_by_the_user": told} if by_hand else {}),
                "next": None if d else "no direction yet: ask the user or offer_choices before inventing the look, "
                                       "then write the file with what was decided"})


def offer_choices(title: str, choices: list[dict], timeout_s: int = 240, ctx: Context = None) -> dict:
    """Let the user pick among two to four clearly different versions (three is usual) instead of
    settling it yourself. choices: [{"label": short name, "note": one line on what is different,
    "files": {path inside games/<game>/: the file's whole new text}}] - data files only (look.json,
    levels/..., direction.md), not code. The open play window shows a picture of the game under each
    and waits for a click. The picture is of the level being played, or of the level the choice gives
    when that is another; the start menu is open in it when look.json changes menus, start_menu or
    texts (other menus and the key screen do not show: say such a difference in the note). Returns {"chosen": 1.., "label"} once picked (its files are then already
    in the game; go on from them), {"chosen": null} when the user wanted none (ask what they want),
    or {"pending": true, "choice_id"} after timeout_s, or sooner for clients that limit a tool call (call
    wait_for_choice; also when this call itself fails with a timeout)."""
    from dive import making
    if not _inbox().window():
        return _err("NO_WINDOW", "the play window is still being built: offer the choices again once it is open" if _coming([GAME])
                    else "the play window is not open: open it (open_play_window) so the user can see the choices")
    c = making.Choices(HOME, GAME, G().config)
    try:
        cid = c.offer(title, choices)
    except making.ChoiceError as e:
        return _err("BAD_CHOICES", str(e))
    return wait_for_choice(cid, timeout_s, ctx)


def wait_for_choice(choice_id: str = "", timeout_s: int = 240, ctx: Context = None) -> dict:
    """Wait for the user's pick of an offer_choices that was still pending. Without a choice_id: of the
    last one offered in this game, picked by now or not."""
    from dive import making
    c = making.Choices(HOME, GAME)
    choice_id = choice_id or c.newest()
    if not c.get(choice_id):
        return _err("NO_SUCH_CHOICE", "use the choice_id offer_choices returned")

    def alive() -> bool:
        _still_asked()
        return bool(_inbox().window())
    return _ok(c.wait(choice_id, max(5, min(int(timeout_s), _longest_wait(ctx))), alive))


def check_style() -> dict:
    """What is off the game's style (look.json "style": palette, line_widths, text_sizes), as the open
    play window last saw it: colours in look.json, and colours, line widths and text sizes the draw
    code used while the game ran. Empty when nothing strays, or when no window has looked yet."""
    from dive import making
    refused = _inbox().refused()
    return _ok({"strays": making.strays(HOME, GAME), "window_open": bool(_inbox().window()), **({"refused": refused} if refused else {}),
                "note": "the draw code is checked as it draws: what has not been on screen yet has not been checked"})


NO_PICTURE = {
    "NO_WINDOW": "the play window of {} is not open: ask the user to open it, or call open_play_window when they want that",
    "BUILDING": "the window, or the changed rules, are still being built: call again in a moment",
    "NOT_DRAWN": "the window did not draw, it is probably minimised (on some Linux desktops: wholly covered): ask the "
                 "user to bring it up, do not try again by yourself",
}


def look_at_game() -> list:
    """The picture of the game window that is open now, after what it shows: the level, the tick, and only
    when it is so "paused", "menu" (open over the game), "live_tick" (the user looks back: the tick is an
    earlier one), "rules_failed", "build_error" (the changed rules do not build: the old ones play), "refused"
    (why the window could not take look.json, the level or the new rules: what was there before shows). Look
    after a change of look.json, a menu, a level or the draw code, before you say that it is done: the change
    shows in the open window by itself, and this call waits until it does. It takes the game's window only,
    nothing else of the user's screen."""
    box, game = _inbox(), GAME      # (another call may take up another game while this one waits)
    seen = box.picture()
    if "png" not in seen:
        why = "BUILDING" if seen["error"] == "NO_WINDOW" and _coming([game]) else seen["error"]
        return [_err(why, NO_PICTURE[why].format(game))]
    shows = seen["shows"]
    # (the launcher keeps the window's words on look.json; those on the level and on the rules come with the picture)
    refused = "\n".join(filter(None, [box.refused(), shows.pop("refused", None)]))
    return [_ok({"game": game, **shows, **({"refused": refused} if refused else {})}), Image(data=seen["png"], format="png")]


def export_game(level: str | None = None, wait_s: int = 45) -> dict:
    """Export the game as one executable for players, its data files inside: dist/<id>/<Name> under
    the home folder, for the OS this runs on. The first export builds every crate (several minutes),
    so after wait_s this returns {"state": "building", "step"}: call it again to go on waiting.
    {"state": "done", "path", "exe_bytes", "files", "level", "build_id"} when it is made and its own
    check passed; {"state": "failed", "error"} says what to fix. look.json "export" holds what only the
    exported game uses: name, id, level (the level a player starts in), icon, fullscreen, reports
    (players may file F12 reports). level here (a level's name) overrides export.level. A finished
    export is told once; after a change to the game the next call makes a new one.
    docs/dev/exporting.md."""
    from dive import export
    return _ok(export.job(GAME, level, HOME, max(0, min(int(wait_s), 600))))


HUNT_SECONDS = 840      # after this long a hunt ends by itself, with what it found
HUNT_ENDED = 900        # after this long one that did not is ended, with all it started


def hunt_bugs(episodes: int = 300, level: str | None = None) -> dict:
    """Play the game many times with random commands and check every play: a crash in the rules,
    rules that stop answering, the same commands ending differently when played again or after a
    save and load, and the game's own rules that must always hold (games/<game>/invariants.json:
    {"invariants": [{"name", "why", "assertion"}]} with always/never assertions over a whole play;
    write them from the game's spec, they are what makes the hunt find more than crashes).
    Takes about a second per 5-10 plays and stops by itself after 14 minutes ("time_up"). Returns
    {"new": [{"id", "rule", "kind", "level", "tick", "episodes_hit", "detail"}], "known": [found again: the
    same, with "status": a "candidate" still waits and can be promoted, a "dismissed" one is no bug to the
    user], "by_rule", ...}, and what these plays say nothing about: "unplayed_levels" (not one play there:
    ask for that level), "rules_changed" (edited meanwhile: all this is about the rules before),
    "left_out_commands" (never given: any value goes), "never_taken" ([{"command", "why"}]: given and
    refused every time, or one that names an entity when nobody who takes commands was there at the
    start of any 300 ticks), "unread_levels", "blind_rules" (rules that read a name no play had a value for),
    "invariant_errors" (rules that could not be evaluated, plays too large for it), "not_replayable"
    (found, but with no recording to make a candidate of). What it finds are candidates, not bug reports:
    a candidate may be a wrong invariant rather than a bug. To look into one, promote_candidate(id)
    makes it a bug report you can replay; tell the user what you found and let them decide what is a
    bug. docs/dev/hunting.md."""
    from dive import ai, hunt
    notice = _fresh()
    store = hunt.Candidates(HOME)
    before = {p.name for p in store.dir.glob("h*.json")}
    # --no-judge: the engine's own model does not read plays for an agent that can read them itself
    # (summarize_recording), and the tool's time stays what its description says
    cmd = [sys.executable, "-X", "utf8", "-m", "dive.hunt", GAME, "--home", str(HOME), "--json", "--no-judge",
           "--seconds", str(HUNT_SECONDS), "--episodes", str(max(1, min(int(episodes), 2000)))] + (["--level", level] if level else [])
    try:
        code, out, err = ai._run(cmd, "", str(ROOT), dict(os.environ, PYTHONPATH=str(ROOT)), HUNT_ENDED)
    except subprocess.TimeoutExpired:
        new = [{"id": c["id"], "level": c["level"]["name"], **c["candidate"]} for c in store.all()
               if f"{c['id']}.json" not in before and c["game"] == GAME]
        return {**_err("HUNT_TOO_LONG", "the hunt did not end by itself and was stopped; \"new\" is what it had kept by then. "
                       "Ask for fewer episodes, or for one level"), "new": new}
    if code != 0:
        return _err("HUNT_FAILED", (err or out).strip()[-600:])
    return _ok(json.loads(out.strip().splitlines()[-1]), notice)


def promote_candidate(candidate_id: str) -> dict:
    """Make a candidate of hunt_bugs a bug report (status open): replay_bug_report and the other
    report tools work on it. Returns {"report_id"}."""
    from dive import hunt
    try:
        return _ok({"report_id": hunt.Candidates(HOME).promote(candidate_id)})
    except hunt.HuntError as e:
        return _err("NO_SUCH_CANDIDATE", str(e))


def inspect_world(world_id: str, keys: list[str] | None = None) -> dict:
    """The state of a world that is no entity's: what the game keeps for itself (a board, a hand of
    cards, the wave, the score), as assertions name it ("world.<key>"). `keys`: only these, whole;
    without it everything, a long list or object only as its beginning."""
    notice = _fresh()
    try:
        s = _session(world_id)
    except LookupError:
        return _err("WORLD_NOT_FOUND", _no_world(world_id))
    from dive import tidy
    state = {k: v for k, v in s.world.snapshot().items() if k not in ("entities", "rng")}
    unknown = [k for k in keys or [] if k not in state]
    if unknown:
        return _err("NO_SUCH_STATE", f"no {', '.join(unknown)}; there is {', '.join(sorted(state))}")
    return _ok({"state": {k: state[k] for k in keys} if keys else
                {k: tidy._short(v) if isinstance(v, (dict, list)) and len(json.dumps(v)) > 400 else v for k, v in state.items()}}, notice)


def summarize_recording(report_id: str) -> dict:
    """A report's whole recording in one short text, replayed with the current code: the commands
    given, every event, and the state every few ticks (what the player steers and what the report is
    about in full, the others in brief, the rest of the state when it changes), with the level's rows
    numbered; what is cut for length is said where it is cut. It is what the engine's own small model is
    shown when it tidies a report or judges a play of the hunt (docs/dev/engine_ai.md), so you can
    do that reading yourself: find where the problem shows, then look closer with
    replay_bug_report on that window. About 10,000 tokens for a long recording."""
    from dive import tidy
    notice = _fresh()
    try:
        rep = _load_report(report_id)
    except (FileNotFoundError, ValueError):
        return _err("REPORT_NOT_FOUND", "see list_bug_reports")
    try:
        res = R.replay(rep, game=G(), without=(without := R.crowd(G())))
    except Exception as e:  # noqa: BLE001 - a recording the current rules cannot play
        return _err("REPLAY_FAILED", str(e)[:300])
    text = tidy.trace(G(), rep, res.frames, without) + (f"\n{rep['failed']}" if rep.get("failed") else "")
    return _ok({"report_id": rep["id"], "user_comment": rep.get("user_comment", ""), "level": tidy.level_text(G(), rep),
                "recording": text, "follows_recording": res.divergence_tick is None}, notice)


if MAKING:
    for _f in (get_direction, offer_choices, wait_for_choice, check_style, look_at_game, export_game):
        _tool()(_f)

if HUB:
    for _f in (list_games, use_game):
        _tool()(_f)

if FEEDBACK:
    for _f in (open_play_window, wait_for_player_request, get_player_attachments, reply_to_player, link_similar_reports, recent_work, log_work,
               hunt_bugs, promote_candidate, summarize_recording, inspect_world):
        _tool()(_f)


def main() -> None:
    mcp.run()


if __name__ == "__main__":
    main()
