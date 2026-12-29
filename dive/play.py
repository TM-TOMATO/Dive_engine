"""Play a Dive game in the development window (dive_play, M3), with changes shown as they happen.

  uv run dive-play [level] [--game NAME] [--seed N] [--no-tools] [--no-live] [--agent-model M | --no-agent]

The game is --game, else $DIVE_GAME, else "tilerun". The level is looked up like the MCP gateway
does: $DIVE_HOME (default: current dir) / levels and rooms, then games/<game>/levels. With no level
named: `<game>_1`, else look.json export.level, else the first of the game's own levels. Without
--seed every play has a new random seed, a restart and another level too (the report holds it). F12 in
the window writes $DIVE_HOME/bug_reports/rNNN.json, the same report the gateway lists and replays.
The game window shows only the game, as the exported game has it; the developer tools (tick,
pause/step/speed, the timeline, entities, events, saved reports, notices, and the bug report prompt)
are a window of their own, the user's to place and size. It is a process of its own too, started
by the game's window (the same program with --devtool): this launcher talks to the game's window
only, which passes on what is the tools'. Closing the developer window leaves the game playing.
--no-tools: the game alone, as a player gets it.

Live (principle: feedback shows at once): the window runs the rules in the game's `serve` process
and this launcher watches the files while it is open.
  * a picture, font or sound file under games/<game>/ changes: the window reloads its look with them;
    text pixel art (*.pixels, dive.pixels) is converted to its .png first
  * Rust sources of the game (or dive_core) change: rebuild, then the window swaps in the new rules
    at the same moment (the state is handed over; if the new rules cannot read it, the commands
    since the level start are replayed). A failed build keeps the old rules and shows the error.
  * look.json changes: the window re-reads it (colours, HUD, keys) and the game goes on.
  * a level file of the game changes, or a new one comes: {"t": "level", "name"}. The window starts over
    when that is the level it plays. A menu or a save may open another level than the one it was
    opened with, so it says which it plays: {"t": "playing", "level", "path"}.
--no-live: no watching.

A picture of the game's window as it is now, for an AI that works on the game (the gateway's look_at_game,
dive/feedback.py): once the window has been told all that was changed on the disk it is asked,
{"t": "picture", "id", "path"}; some frames later it saves the picture there and says what it shows,
{"t": "picture", "id", "level", "tick", ...}. No window is opened, moved or brought to the front for it.

The prompt (AI): what the user types in the developer window goes, with the bug report of that moment, to
  * the agent of the user's own chat when one takes the window's feedback (dive/feedback.py: it
    waits through the MCP gateway; the gateway tells it to ask the user first), else
  * the request waits for one to connect (nothing is run by itself). With --fallback claude an
    agent this launcher runs takes it instead (dive/agent.py: Claude Code on the subscription;
    --agent-model haiku|sonnet|opus, default sonnet).
Steps and answers show in the developer window's AI tab, the edits by the hot reload above. --no-agent: the
prompt only files reports. The window asks on its stdout: {"t": "agent", "text", "report"},
{"t": "agent_stop"} and {"t": "pick", "kind": image|file} (a file dialog, answered by {"t": "picked",
"files"}); what goes with a prompt it saves beside the report (feedback.attached); it is told {"t": "link", "who", "fallback"} and {"t": "agent", "kind", "text"}.
When it has read look.json again it says how that went, {"t": "look", "error": its words | null}: the chat's
reply_to_player asks for it (feedback.Inbox.refused).

Review (dive/review.py): the files a request changed wait as a change, listed in the developer window
under "AI가 바꾼 것" ({"t": "changes", "items"}); the window asks {"t": "change", "id", "do": accept|revert}. {"t": "tuned"}
says that the window has written tune.json: what the user set there is no part of a request's change.
Nor is a level painted in the tools: {"t": "by_hand", "what": level|level_undo, "name", "path"}, a line of
the work log too, as a tuned value is ({"what": "tune", "name", "value"}).

The automatic hunt (dive/hunt.py): the window asks {"t": "hunt", "do": start|stop}; it is told how
it goes ({"t": "hunt", "state": running|done|failed, "text"}); a candidate is decided with
{"t": "candidate", "id", "do": promote|dismiss}; {"t": "reports"} says the lists changed.

The engine's own AI calls (dive/ai.py, off until the user turns them on): the window is told
{"t": "ai", "enabled", "claude", "calls", "limit", "tokens", "agent_runs", "agent_tokens"} and asks
{"t": "ai", "do": on|off}. With them on, a report filed while the window is open is tidied by
itself (dive/tidy.py: where the problem shows, and it said precisely); for an older one the window
asks {"t": "tidy", "id"}.

Look-alikes (dive/similar.py): the window is told which reports and candidates may be about the
same thing ({"t": "similar", "of": {id: [{"id", "why"}]}}), again when a report is added.
"""

from __future__ import annotations

import argparse
import functools
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

from . import agent, feedback, making, pixels, recorder, remote, review, schema
from . import lang as L

POLL_S = 0.4
SETTLE_S = 0.3  # editors write in bursts: build once the files have been quiet this long


def level_ext(game) -> str:
    return game.config.get("level_ext", ".txt")


def level_dirs(game, home: Path) -> list[Path]:
    """The folders a level is looked for in, in order: the home's, then the game's own."""
    return [home / d for d in game.config.get("level_dirs", ("levels", "rooms"))] + [making.game_dir(game.name) / "levels"]


def find_level(game, name: str, home: Path) -> Path | None:
    p = Path(name)
    if p.suffix and p.is_file():
        return p
    return played_file(game, f"{name}{level_ext(game)}", home)


def played_file(game, file: str, home: Path) -> Path | None:
    """The level file of this name that is played: the first there is."""
    return next((d / file for d in level_dirs(game, home) if (d / file).is_file()), None)


def look_file(game) -> Path:
    return remote.ROOT / "games" / game.name / "look.json"


def read_look(p: Path) -> dict:
    """What a look.json holds; nothing while it cannot be read (the window says what is wrong with it)."""
    try:
        look = json.loads(p.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return {}
    return look if isinstance(look, dict) else {}


def own_levels(game) -> list[str]:
    """The names of the levels in the game's own folder, in order."""
    return sorted(p.stem for p in (remote.ROOT / "games" / game.name / "levels").glob(f"*{level_ext(game)}") if p.is_file())


def first_level(game, home: Path, look: Path | None = None) -> Path | None:
    """The level the window opens when none is named: `<game>_1` where there is one, else the level
    a player starts in (export.level of `look`, or of the game's look.json), else the first of the game's own levels."""
    names = [f"{game.name}_1"]
    start = export.get("level") if isinstance(export := read_look(look or look_file(game)).get("export"), dict) else None
    if isinstance(start, str) and start:
        names.append(start)
    names += own_levels(game)
    return next((p for p in (find_level(game, n, home) for n in names) if p is not None), None)


def serve_binary(game) -> Path:
    """The game's serve binary for its current sources, as a copy named after them (the window
    runs the copy, so cargo can rebuild the original while the game is open). Raises BuildError."""
    if not game.config.get("rust"):
        raise SystemExit(f"{game.name} has no Rust crate: the window needs one")
    return remote.GameProcess(game)._binary(remote.source_hash(game), rebuild=False)


def window_binary() -> Path:
    """The development window (dive_play's dive-window binary: any game, rules in a serve process)."""
    return remote._cargo_build("dive_play", ["--bin", "dive-window"], "dive-window", remote.ROOT, None)


def command(game, level: Path, home: Path, seed: int | None = None, tools: bool = True) -> list[str]:
    """Build the window and the game's rules; return the command line that runs them. No seed: the
    window picks one (a new one for every play by hand, 0 for a scripted run)."""
    cmd = [str(window_binary()), str(level), "--serve", str(serve_binary(game)),
           "--home", str(home), "--look", str(look_file(game)), "--build-id", recorder.build_id(game)]
    if seed is not None:
        cmd += ["--seed", str(seed)]
    if not tools:
        cmd.append("--no-tools")
    return cmd


class Watcher:
    """Watches the game's files while the window is open and tells the window (its stdin)."""

    # what look.json names in the game folder: pictures, the game's font, recorded sounds
    ASSETS = {".png", ".aseprite", ".ase", ".ttf", ".otf", ".wav", ".ogg", ".mp3", ".flac"}

    def __init__(self, game, level: Path, proc: subprocess.Popen, home: Path | None = None, look: Path | None = None):
        # `level`: the one being played, its path as the window has it (serve_window keeps it so).
        # `home`: with it every level of the game is watched, without it that one alone.
        # `look`: the look.json played with, where it is not the game's own
        self.game, self.level, self.proc, self.home = game, level, proc, home
        self.look = look or look_file(game)
        self.lock = threading.Lock()  # the agent's thread writes too
        self.src = remote.source_hash(game)
        self.look_time = self._mtime(self.look)
        self.levels = self._levels(level)
        self.art = self._art()
        self.images = self._images()
        self.has_direction: bool | None = None  # (told at the first check)
        self.whole_direction = True
        self.sent, self.changed = 0, 0.0     # when a file of the game last changed (someone works on it)
        self.on_change = None   # told what the watcher saw change ("look", "level", "building", ...)

    def _art(self) -> dict:
        """Text pixel art (dive.pixels) beside look.json."""
        d = self.look.parent
        return {p: self._mtime(p) for p in sorted(d.rglob("*.pixels"))} if d.is_dir() else {}

    def _images(self) -> dict:
        """Picture, font and sound files beside look.json: a change reloads the look."""
        d = self.look.parent
        # (one walk for all the kinds: this is done every time, and a game may have hundreds of files)
        return {p: self._mtime(p) for p in d.rglob("*") if p.suffix.lower() in self.ASSETS} if d.is_dir() else {}

    def _levels(self, level: Path) -> dict:
        """Every level file of the game, and `level` wherever it is. That one comes first, so that it
        keeps the name the window knows it by (Windows opens "one" when "ONE" was asked for)."""
        files = [p for d in level_dirs(self.game, self.home) for p in d.glob(f"*{level_ext(self.game)}")] if self.home else []
        return {p: self._mtime(p) for p in (level, *files)}

    @staticmethod
    def _mtime(p: Path) -> int:
        try:
            return p.stat().st_mtime_ns
        except OSError:
            return 0

    def send(self, msg: dict) -> bool:
        try:
            with self.lock:
                self.proc.stdin.write(json.dumps(msg) + "\n")
                self.proc.stdin.flush()
                self.sent += 1
        except (OSError, ValueError):
            return False  # the window is gone
        what = msg.get("t")
        if what == "level" and msg.get("name", self.level.stem) != self.level.stem:
            what = "other_level"    # (the window goes on with the one it plays)
        if self.on_change and what in Router.SEEN:
            self.on_change(what)
        return True

    def check(self) -> None:
        sent, first = self.sent, self.has_direction is None
        try:
            self._check()
        finally:
            if self.sent != sent and not first:
                self.changed = time.time()

    def _check_levels(self) -> None:
        """Say each level whose file changed or is new, by its name. One is left out: a file with the
        name of the level being played that is another file (in the game's own folder, while the
        home's is played). The window would start over for a change that does not show in it."""
        level = self.level      # (serve_window's thread sets it)
        files = self._levels(level)
        # (a file not seen before is new, except the level the window has just opened from elsewhere)
        changed = [p for p, m in files.items() if m and m != self.levels.get(p, m if p == level else 0)]
        self.levels = files
        for name in dict.fromkeys(p.stem for p in changed if p == level or p.stem != level.stem):
            self.send({"t": "level", "name": name})

    def _check(self) -> None:
        m = self._mtime(self.look)
        if m != self.look_time:
            self.look_time = m
            self.send({"t": "look"})
        self._check_levels()
        text, whole = making.read_direction(self.game.name)
        if bool(text) != self.has_direction:
            self.has_direction = bool(text)
            self.send({"t": "direction", "has": self.has_direction})
        if whole != self.whole_direction:
            self.whole_direction = whole
            if not whole:
                self.send({"t": "notice", "text": L.t(f"games/{self.game.name}/direction.md를 다 읽지 못했습니다. UTF-8로 저장해 주세요", f"games/{self.game.name}/direction.md could not be read whole. Please save it as UTF-8")})
        art = self._art()
        if art != self.art:
            for p in [p for p, m in art.items() if self.art.get(p) != m]:
                try:
                    pixels.convert(p)
                except (OSError, pixels.PixelsError) as e:
                    self.send({"t": "notice", "text": L.t(f"그림 오류: {e}", f"Image error: {e}")})
            self.art = art
        imgs = self._images()
        if imgs != self.images:
            self.images = imgs
            self.send({"t": "look"})
        try:
            h = remote.source_hash(self.game)
        except OSError:
            return  # a file is being replaced; look again next time
        if h == self.src:
            return
        time.sleep(SETTLE_S)
        if remote.source_hash(self.game) != h:
            return  # still being written
        self.src = h
        self.send({"t": "building"})
        try:
            exe = serve_binary(self.game)
        except remote.BuildError as e:
            self.send({"t": "build_failed", "error": str(e)})
            return
        self.send({"t": "swap", "exe": str(exe), "build_id": recorder.build_id(self.game)})

    def run(self) -> None:
        box = feedback.Inbox(self.home, self.game.name) if self.home else None
        while self.proc.poll() is None:
            # (before the files are looked at: what was changed ahead of a call is told ahead of its picture)
            asked = box.pictures_asked() if box else []
            try:
                self.check()
            except Exception as e:  # keep watching; the window shows what went wrong
                self.send({"t": "build_failed", "error": f"{type(e).__name__}: {e}"})
            if asked and self._plays_the_sources():
                for call in asked:
                    if box.picture_sent(call):
                        self.send({"t": "picture", "id": call.name, "path": str(call / "game.png")})
            time.sleep(POLL_S)

    def _plays_the_sources(self) -> bool:
        """Has the window been given the rules on the disk (or why they do not build)? Not while they are being
        written: the check waits until they are whole, and a picture waits for that check."""
        try:
            return remote.source_hash(self.game) == self.src
        except Exception:   # (a file is being replaced. This thread goes on, whatever is in it)
            return False


# the options of the window that a value follows (native/dive_play/src/lib.rs)
WINDOW_VALUES = ("--build-id", "--clock", "--comment", "--control", "--home", "--inputs", "--look-at", "--menu", "--point", "--replay",
                 "--report", "--screenshot", "--serve", "--sound", "--swap-at", "--swap-exe", "--ticks", "--window")
# ... and those that stand alone
WINDOW_FLAGS = ("--devtool", "--float", "--headless", "--mute", "--skip-menu", "--swap-replay")

# ... said at the end of --help: those that somebody who makes a game has a use for (docs/dev/look_json.md, "Trying it out")
WINDOW_HELP = """these go to the window as they are:
  --menu NAME           open with this menu of look.json (keys: the key settings); --skip-menu: without the start menu
  --window WxH          how large the window is at first
  --mute                without sound
  --clock "2026-12-31 23:59"   the time at which a game that asks for the clock starts

a picture of a moment, without playing (docs/dev/look_json.md, "A picture without playing"):
  dive play LEVEL --game NAME --no-live --no-tools --ticks 90 --screenshot out.png
  --ticks N             the moment: N ticks after the start (60 are one second)
  --screenshot FILE     save the game's window there and close it (with the developer tools: theirs beside it, as
                        ..._tools.png)
  --inputs FILE         the commands to give until then: [{"tick": 30, "cmd": {"type": "jump", "pressed": true}}]
                        (these alone, and the time of --clock if it is given: no value of tune.json, no menu that
                        opens by itself; under --menu the game runs on)
  --replay FILE         a moment of this bug report instead (--look-at TICK: another than its first)
  exit code 2 and no picture: a command of --inputs was refused, the rules stopped, there is no such tick or menu, or
                        the file cannot be written (the reason is on stderr)
"""


class _Along(argparse.Action):
    """Goes to the window as it is, with its value if it has one (which is not the level's name)."""
    def __call__(self, parser, a, value, option=None):
        a.along = [*a.along, option, *([] if self.nargs == 0 else [value])]


def main(argv: list[str] | None = None, prog: str = "dive-play") -> int:
    ap = argparse.ArgumentParser(prog, description="Play a Dive game (F12: bug report; edits show at once)", epilog=WINDOW_HELP,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("level", nargs="?")
    ap.add_argument("--game", default=os.environ.get("DIVE_GAME", "tilerun"))
    ap.add_argument("--seed", type=int, help="play with this random seed (default: a new one for every play)")
    ap.add_argument("--look", metavar="FILE", help="play with this look.json instead of the game's own, to try something out: its "
                                                   "edits show at once, and its pictures and tune.json are those beside it")
    ap.add_argument("--no-tools", action="store_true", help="the game window alone, without the developer tools")
    ap.add_argument("--no-live", action="store_true", help="do not watch the files for changes")
    ap.add_argument("--agent-model", default=os.environ.get("DIVE_AGENT_MODEL", "sonnet"),
                    help="the model the prompt box talks to: haiku, sonnet or opus")
    ap.add_argument("--no-agent", action="store_true", help="the prompt box only files bug reports")
    ap.add_argument("--fallback", choices=("claude", "none"), default=os.environ.get("DIVE_AGENT_FALLBACK", "none"),
                    help="when no chat takes the window's feedback: none (default) keeps the request until one "
                         "connects; claude runs Claude Code here by itself")
    # the window's own go to it as they are: --menu NAME, --clock TIME, --skip-menu, --mute, ...
    ap.add_argument(*WINDOW_VALUES, dest="along", default=[], action=_Along, help=argparse.SUPPRESS)
    ap.add_argument(*WINDOW_FLAGS, dest="along", default=[], nargs=0, action=_Along, help=argparse.SUPPRESS)
    a = ap.parse_args(argv)     # (a word too many or misspelt is refused here, not by the window after a build of minutes)
    window_args = a.along
    # (looked for before the game is loaded, which builds its rules; that there is no such game is said there)
    look = Path(a.look).resolve() if a.look else remote.ROOT / "games" / a.game / "look.json"
    if (a.look or a.game in schema.games()) and not look.is_file():
        why = "--look: a look.json to play with" if a.look else f"it says what the window shows: {a.game} has no window yet"
        print(f"no file {look} ({why})", file=sys.stderr)
        return 2
    if sys.stderr.isatty():
        os.environ.setdefault("DIVE_BUILD_SHOW", "1")   # (cargo's progress, for whoever waits: to load the game builds its rules)
    try:
        game = schema.load_game(a.game)
    except schema.LoadError as e:
        print(e, file=sys.stderr)
        return 2
    if not a.look:
        look = look_file(game)  # (the one that `command` opens the window with is the one to watch)
    home = Path(os.environ.get("DIVE_HOME") or os.environ.get("TILERUN_HOME", ".")).resolve()
    level = find_level(game, a.level, home) if a.level else first_level(game, home, look)
    if level is None:
        if a.level in schema.games():
            print(f"{a.level} is a game, not a level: `dive play --game {a.level}`", file=sys.stderr)
            return 2
        what = f"no level {a.level!r}" if a.level else "no level"
        have = ", ".join(own_levels(game)) or "none"
        looked = ", ".join(str(d) for d in level_dirs(game, home)[:-1])
        print(f"{what} in {looked + ' or ' if looked else ''}games/{a.game}/levels (the game's own levels: {have})", file=sys.stderr)
        return 2
    if a.look:
        window_args = ["--look", str(look), *window_args]
    inbox = feedback.Inbox(home, game.name)
    if not a.no_live:
        if there := inbox.window() or inbox.coming():
            print(f"{game.name} is open already (level {there['level']}): go on in that window, or close it first. "
                  "--no-live opens another one, which shows no edits and has no link to the chat.", file=sys.stderr)
            return 2
        inbox.opening(level.stem)   # (a chat that asked for the window waits for it, however long the build takes)
    print(f"building the window and {a.game} (the first build takes a few minutes) ...", file=sys.stderr)
    os.environ["DIVE_LANG"] = L.code()   # (the windows speak the language the launcher does)
    for e in pixels.convert_all(look.parent):  # text pixel art -> its .png
        print(f"picture error: {e}", file=sys.stderr)
    try:
        cmd = command(game, level, home, a.seed, tools=not a.no_tools) + window_args
    except remote.BuildError as e:
        print(e, file=sys.stderr)
        inbox.close_window()
        return 2
    if a.no_live:
        return _ended(subprocess.call(cmd))
    extra = ["--live"] + ([] if a.no_agent else ["--agent"])
    proc = subprocess.Popen(cmd + extra, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8",
                            errors="replace")
    watcher = Watcher(game, level.absolute(), proc, home, look)
    threading.Thread(target=watcher.run, daemon=True).start()
    inbox.open_window(level.stem)
    router = Router(inbox, agent.Agent(game, home, watcher.send, a.agent_model, level), watcher.send,
                    a.fallback == "claude", lambda: proc.poll() is None, review.Changes(home, game.name, config=game.config))
    router.show_changes()  # what earlier sessions left to decide
    making.keep_strays(home, game.name, [])
    offers = Offers(making.Choices(home, game.name, game.config), game, level.resolve(), home, watcher.send, lambda: proc.poll() is None, router)
    threading.Thread(target=offers.loop, daemon=True).start()
    router.changed = lambda: watcher.changed
    watcher.on_change = router.saw
    threading.Thread(target=router.link_loop, daemon=True).start()
    from . import ai as engine_ai
    watcher.send(engine_ai.for_window(home))
    tidier = Tidier(game, home, watcher.send)
    threading.Thread(target=tidier.loop, args=(lambda: proc.poll() is None,), daemon=True).start()
    threading.Thread(target=similar_loop, args=(game, home, watcher.send, lambda: proc.poll() is None), daemon=True).start()
    hunts = Hunts(game, home, watcher.send)
    try:
        serve_window(proc, router, offers, home, game.name, hunts, tidier, watcher)
    finally:
        hunts.stopping.set()    # (a hunt under way ends with the window, not a minute after it)
        router.close()
        inbox.close_window()
    return _ended(proc.wait())


def _ended(code: int) -> int:
    """Says it when the window was ended by an error of Windows (which shows no box about it: dive.remote)."""
    if code >= 0xC0000000:
        print(f"the window ended with the Windows error 0x{code:08X}. If it does not open at all, its program may be damaged: "
              "`cargo clean --profile agent -p dive_play` in the folder native/, and it is built anew at the next try.", file=sys.stderr)
    return code


def _in_turn(f):
    """For a Router: one at a time. A request begins and ends, a change is decided on and a value is set on
    threads of their own, and all of them look at the same files."""
    @functools.wraps(f)
    def alone(self, *a, **k):
        with self.turn:
            return f(self, *a, **k)
    return alone


class Router:
    """Sends a prompt to the user's chat agent when one listens (feedback inbox), else to the agent
    this launcher runs, else nowhere (the report alone)."""

    CLOSED = L.t("창을 닫아 끝까지 가지 않음", "The window was closed before the end")

    def __init__(self, inbox: feedback.Inbox, ai: agent.Agent, send, fallback: bool, alive,
                 changes: review.Changes | None = None):
        self.inbox, self.ai, self.send, self.fallback, self.alive = inbox, ai, send, fallback, alive
        # the review queue: the game's files when the request started, compared when it ends
        self.changes, self.before = changes, None
        self.stopped = None     # those of a chat's request that was stopped, until the chat has heard of it
        self.turn = threading.RLock()
        self.current: str | None = None  # the inbox request being worked on
        self.follower: threading.Thread | None = None
        self.closed = False
        # the fallback's messages pass here too, so its work goes in the shared log
        self.ai_job: dict | None = None
        self.ai_emit = ai.emit
        ai.emit = self._from_ai
        # signs that the chat agent works: its last reply, and when the game's files last changed
        self.heard, self.changed = 0.0, lambda: 0.0
        self.choosing = lambda: False   # choices of its stand open in the window (Offers)
        self.saw_last: tuple = ("", "", 0.0)

    @_in_turn
    def _from_ai(self, m: dict) -> None:
        job = self.ai_job
        if job is not None and m.get("t") == "agent":
            if m.get("kind") in ("text", "done") and m.get("text"):
                job["last"] = m["text"]
            if m.get("kind") in ("done", "error"):
                self.ai_job = None
                status = "done" if m["kind"] == "done" else ("cancelled" if job.get("stopped") else "error")
                by = L.t(f"자동 실행 ({self.ai.model})", f"automatic run ({self.ai.model})")
                result = job.get("last", "") if status == "done" else self.CLOSED if self.closed else m.get("text", "")
                self.inbox.log(by, job["text"], status, result, job["report"])
                self.ai_emit(m)
                if getattr(self.ai, "home", None):   # what the run used, beside the engine's own calls
                    from . import ai as engine_ai
                    self.send(engine_ai.for_window(self.ai.home))
                self.record(by, job["text"], job["report"], result)
                return
        self.ai_emit(m)

    # ---- the review queue (dive/review.py)
    def look(self, last: review.Look | None = None) -> review.Look | None:
        try:
            return self.changes.begin(last) if self.changes else None
        except OSError:
            return None

    @_in_turn
    def look_again(self, rid: str) -> None:
        """Nobody works on the request yet: what has changed since it was asked is no part of it."""
        look = self.look(self.before)
        if look is not None and (self.inbox.request(rid) or {}).get("state") == "pending":     # (not taken while we looked)
            self.before = look

    def _not_its(self, names) -> None:
        """These files are as they are by the user, or by another change of the list: no request under way did it."""
        for look in (self.before, self.stopped):
            if look is not None:
                self.changes.renew(look, names)

    @_in_turn
    def tuned(self) -> None:
        """The window has written the values the user set (and put a file that did not read aside, tune.json.bad)."""
        if self.changes:
            own = self.changes.repo / "games" / self.changes.game
            self._not_its([f"games/{self.changes.game}/{n}" for n in ("tune.json", *(p.name for p in own.glob("tune.json.bad*")))])

    @_in_turn
    def record(self, by: str, text: str, report: str, result: str) -> None:
        """A request ended: what it changed waits in the review queue."""
        before, self.before = self.before, None
        self.compare(before, by, text, report, result)

    @_in_turn
    def compare(self, before: review.Look | None, by: str, text: str, report: str, result: str) -> None:
        """What changed since `before` becomes a change of the review queue."""
        if not self.changes or before is None:
            return
        try:
            c = self.changes.end(before, text, report, by, result)
        except OSError as e:
            self.send({"t": "notice", "text": L.t(f"변경을 기록하지 못했습니다: {e}", f"The change could not be recorded: {e}")})
            return
        if c:
            self._not_its([f["path"] for f in c["files"]])
            self.show_changes(new=c["id"])
            if not self.over():
                threading.Thread(target=self.second_look, args=(c,), daemon=True).start()

    def second_look(self, c: dict) -> None:
        """With the engine's AI calls on, a model that did not make the change reads it against the
        specification (dive/caution.py); what it says is shown beside the change. It decides nothing."""
        from . import ai as engine_ai
        from . import caution
        home = self.changes.home
        try:
            out = caution.look(home, c, self.changes.diff_text(c["id"]))
        except engine_ai.AiOff:
            return
        except engine_ai.AiLimit as e:
            self.send({"t": "notice", "text": L.t(f"{c['id']}을 AI가 다시 읽지 않음: 한도에 닿았습니다 ({e})", f"{c['id']} was not read again by the AI: the limit is reached ({e})")})
            return
        except (RuntimeError, OSError, ValueError) as e:
            self.send({"t": "notice", "text": L.t(f"{c['id']}을 AI가 다시 읽지 못함: {e}", f"{c['id']} could not be read again by the AI: {e}")})
            self.send(engine_ai.for_window(home))
            return
        with self.turn:
            if self.changes.caution(c["id"], out):
                self.show_changes()
        self.send(engine_ai.for_window(home))

    def show_changes(self, new: str | None = None) -> None:
        if self.changes:
            self.send({**self.changes.for_window(), **({"new": new} if new else {})})

    def working(self) -> bool:
        """Is an AI at a request now? One that still waits for a chat has nobody at it."""
        state = (self.inbox.request(self.current) or {}).get("state") if self.current else "pending"
        return self.ai.busy() or self.ai_job is not None or state != "pending"

    @_in_turn
    def decide(self, cid: str, what: str) -> None:
        """The window's accept or revert of one change."""
        if not self.changes:
            return
        if self.working():
            self.send({"t": "notice", "text": L.t("AI가 작업하는 중에는 받거나 되돌릴 수 없습니다", "Nothing can be kept or undone while the AI is working")})
            return
        try:
            c = self.changes.revert(cid) if what == "revert" else self.changes.accept(cid)
            self._not_its([f["path"] for f in c["files"]])
            if what == "revert":
                self.inbox.log(L.t("사용자", "the maker"), L.t(f"{cid} 되돌림: {c['request']}", f"{cid} undone: {c['request']}"), "reverted", "", c.get("report", ""))
                stays = L.t(" (그 뒤에 손으로 맞춘 값은 그대로)", " (values set by hand since then stay)") if c.get("by_hand") else ""
                self.send({"t": "notice", "text": L.t(f"{cid} 되돌림: 파일 {len(c['files'])}개를 요청 전으로{stays}", f"{cid} undone: {len(c['files'])} file(s) back as before the request{stays}")})
            else:
                self.send({"t": "notice", "text": L.t(f"{cid} 받음", f"{cid} kept")})
        except (review.ReviewError, OSError) as e:
            self.send({"t": "notice", "text": str(e)})
        self.show_changes()

    def emit(self, kind: str, text: str) -> None:
        self.send({"t": "agent", "kind": kind, "text": text})

    BY_HAND_S = 60.0    # a value dragged, a map painted: one line for what is done in this time

    @_in_turn
    def by_hand(self, m: dict) -> None:
        """The maker changed something in the tools that stays in the game (a tuned value, the level's
        file): a line in the shared work log, so that whoever works on the game next knows of it. The
        level's file is no part of what a request under way changes (for the values: tuned)."""
        what, name = str(m.get("what", "")), str(m.get("name", ""))[:80]
        if self.changes and m.get("path"):
            self._not_its(self.changes.names(m["path"]))
        said = {"tune": L.t(f"조정값 {name} = {json.dumps(m.get('value'), ensure_ascii=False)[:80]}", f"tune value {name} = {json.dumps(m.get('value'), ensure_ascii=False)[:80]}"),
                "level": L.t(f"레벨 {name}을 도구에서 고침", f"level {name} changed in the tools"), "level_undo": L.t(f"레벨 {name}의 수정을 되돌림", f"the edit of level {name} taken back")}.get(what)
        if said is None:
            return
        now, last = time.time(), getattr(self, "hand_last", ("", "", 0.0))
        self.hand_last = (what, name, now)
        try:
            if (what, name) == last[:2] and now - last[2] < self.BY_HAND_S and what != "level_undo":
                self.inbox.relog(L.t("사용자", "the maker"), said)     # (the same thing again: the line says how it is now)
            else:
                self.inbox.log(L.t("사용자", "the maker"), "", "by_hand", said)
        except OSError:
            pass

    # what the watcher sees change while a chat works on a request, said in the window's AI tab:
    # progress that shows whichever client the chat is, whether or not it reports any itself
    SEEN = {"look": L.t("look.json이 바뀜: 창에 바로 반영", "look.json changed: the window follows at once"), "level": L.t("레벨이 바뀜: 처음부터 다시 시작", "The level changed: started over"),
            "other_level": L.t("다른 레벨의 파일이 바뀜: 하던 레벨은 그대로", "Another level's file changed: the level being played stays"),
            "building": L.t("규칙 코드가 바뀜: 빌드 중", "The rules' code changed: building"), "swap": L.t("새 규칙으로 바꿈: 하던 게임 그대로 이어짐", "Switched to the new rules: the game goes on as it was"),
            "build_failed": L.t("빌드 실패: 대화창이 고치는 중일 수 있습니다", "Build failed: the chat may be fixing it")}

    def saw(self, what: str) -> None:
        rid = self.current
        q = self.inbox.request(rid) if rid else None
        if not q or q.get("state") != "taken":
            return
        now = time.time()
        if (what, rid) == self.saw_last[:2] and now - self.saw_last[2] < 5.0:
            return      # the same file saved again at once
        self.saw_last = (what, rid, now)
        self.emit("step", self.SEEN[what])

    @_in_turn
    def start(self, text: str, report: str) -> None:
        if self.current or self.ai.busy():
            self.emit("error", L.t("앞 요청을 아직 처리하는 중입니다", "The earlier request is still being handled"))
            return
        who = self.inbox.listener()
        self.before = self.look()
        if who:
            rid = self.current = self.inbox.put(text, report)
            self.emit("step", L.t(f"대화창으로 보냄 ({who}, 리포트 {report})", f"Sent to the chat ({who}, report {report})"))
            self._follow(rid, False)
        elif self.fallback:
            self.stopped = None     # (from here on this AI changes the files, not the chat that was stopped)
            self.ai_job = {"text": text, "report": report}
            self.ai.start(text, report, history=self.inbox.recent(5))
        else:   # nobody listens: the request waits for a chat to connect (nothing is run by itself)
            rid = self.current = self.inbox.put(text, report)
            self.emit("step", L.t(f"대화창을 기다립니다 (리포트 {report}): 대화창에서 '게임 피드백 받아줘'라고 하면 "
                                  "이 요청이 그리로 갑니다. ■를 누르면 기다리지 않습니다",
                                  f"Waiting for the chat (report {report}): say 'take the game's feedback' in the chat "
                                  "and this request goes there. ■ stops waiting"))
            self._follow(rid, True)

    def _follow(self, rid: str, queued: bool) -> None:
        self.follower = threading.Thread(target=self.follow, args=(rid, queued), daemon=True)
        self.follower.start()

    QUIET_S = 180.0     # a chat that took a request and says nothing this long: the user is told
    LOOK_S = 1.0        # how often the game's files are looked at while a request waits for a chat

    def follow(self, rid: str, queued: bool = False) -> None:
        """Pass a chat agent's replies on to the window until the request ends. `queued`: no chat
        was connected when it was asked; it waits for one."""
        seen, t0, warned, heard, quiet, looked = 0, time.time(), queued, None, False, time.time()
        q0 = self.inbox.request(rid) or {}
        who, last, before = self.inbox.listener() or L.t("대화창", "the chat"), "", None

        def log(status: str, result: str, took: bool = True) -> None:
            self.inbox.log(who, q0.get("text", ""), status, result, q0.get("report", ""))
            if took:
                self.record(who, q0.get("text", ""), q0.get("report", ""), result)

        try:
            while True:
                closed = self.over()
                if closed:
                    self.inbox.cancel(rid)
                q = self.inbox.request(rid) or {}
                closed = closed or q.get("state") == "cancelled" and self.over()    # (it closed between the two)
                if heard is None and q.get("taken") is not None:
                    # a chat took it (one that connected meanwhile, for a queued request); seen
                    # before its replies are passed on, however fast it answered
                    heard, who = q["taken"], self.inbox.listener() or who
                    if queued:
                        self.emit("step", L.t(f"대화창이 받았습니다 ({who})", f"The chat took it ({who})"))
                for m in self.inbox.replies(rid, seen):
                    seen += 1
                    heard, quiet = time.time(), False
                    self.heard = heard
                    self.emit(m["kind"], m["text"])
                    if m["kind"] != "step":     # (steps are the engine's own lines, not the chat's words)
                        last = m["text"] or last
                    if m["kind"] in ("done", "error"):
                        log("done" if m["kind"] == "done" else "error", last)
                        return
                if closed or q.get("state") == "cancelled":
                    took = q.get("taken") is not None
                    if closed:
                        if took:
                            log("cancelled", self.CLOSED)
                        return
                    self.emit("error", L.t("멈춤: 대화창에 멈추라고 알렸습니다 (그때까지의 수정은 남아 있습니다)", "Stopped: the chat was told to stop (what it changed so far stays)") if took
                              else L.t("기다리지 않습니다: 리포트는 저장되어 있습니다", "Not waiting: the report is saved"))
                    with self.turn:
                        if took:    # (recording the change brings this look up to date: it is then of the moment of the stop)
                            before = self.stopped = self.before
                        log("cancelled", last, took)
                        self.before = None
                    break
                if q.get("state") == "taken" and heard is not None and not quiet and time.time() - heard > self.QUIET_S:
                    quiet = True
                    self.emit("step", L.t("대화창에서 3분째 소식이 없습니다. 대화창을 확인해 주세요 (■로 멈출 수 있습니다)", "No word from the chat for 3 minutes. Please check the chat (■ stops it)"))
                if q.get("state") == "pending" and not warned and time.time() - t0 > 30:
                    warned = True
                    self.emit("step", L.t("대화창이 아직 받지 않았어요. 대화창이 다른 일을 하는 중일 수 있습니다", "The chat has not taken it yet. It may be busy with something else"))
                if q.get("state") == "pending" and time.time() - looked > self.LOOK_S:
                    self.look_again(rid)
                    looked = time.time()
                time.sleep(0.3)
        finally:
            self.current = None
        if before is not None and self._heard_of_the_stop(rid, seen, before):
            self.compare(before, who, L.t(f"멈춘 뒤에 바뀐 것 (손으로 고친 것도 들어 있을 수 있습니다): {q0.get('text', '')}", f"Changed after the stop (changes by hand may be among them): {q0.get('text', '')}"),
                         q0.get("report", ""), last)

    def _heard_of_the_stop(self, rid: str, seen: int, before: review.Look) -> bool:
        """Wait for the next word of a chat whose request was stopped: a reply, or that it waits for requests
        again. Only then does it know. What changed until then is a change of its own: in no list, it would stand
        in the way of the undo; in the stopped one, the undo would take what the user has made by hand since.
        False: no word in time, or somebody else is at work."""
        beat, stepped, end = self.inbox.waited(), False, time.time() + self.QUIET_S
        while self.stopped is before and not self.over() and time.time() < end:
            time.sleep(0.3)
            now, new = self.inbox.waited(), self.inbox.replies(rid, seen)
            seen += len(new)
            if any(m["kind"] != "step" for m in new) or (now > beat and not new and not stepped):
                break
            beat, stepped = now, bool(new)      # (a step of its work is a sign of life too, a moment after its line)
        else:
            return False
        with self.turn:
            if self.stopped is not before:
                return False
            self.stopped = None
        return True

    def over(self) -> bool:
        return self.closed or not self.alive()

    def close(self) -> None:
        """The window has closed: what an AI is at ends with it and is recorded, so that the next window can undo it."""
        self.closed = True
        self.stop()
        if self.follower:
            self.follower.join(10)

    def stop(self) -> bool:
        """False: nothing was under way."""
        if self.current:
            self.inbox.cancel(self.current)
            return True
        job = self.ai_job
        if job is not None:
            job["stopped"] = True
        self.ai.stop()
        return job is not None

    HINT_S = 45.0       # a chat that took a request and shows nothing this long may wait for its user
    NOTE_S = 180.0      # how long a client's own "I ask for approval" stands with no other sign

    def attention(self) -> dict | None:
        """What the window tells the user about the chat: it asks for approval there (the
        client's own hook said so: dive.feedback approval), or it may be asking (it took a
        request and has shown nothing since: no reply, no tool call, no change to the game)."""
        now = time.time()
        if self.choosing():     # (it waits for the user's pick, which is made here and not in the chat)
            self.heard = now
        life = max(self.inbox.life(), self.heard, self.changed())
        note = self.inbox.attention()
        if note and life < note.get("time", 0) > now - self.NOTE_S:
            return {"sure": True, "text": note.get("text") or ""}
        q = self.inbox.request(self.current) if self.current else None
        if q and q.get("state") == "taken" and now - max(life, q.get("taken") or now) > self.HINT_S:
            return {"sure": False, "text": ""}
        return None

    def link_loop(self) -> None:
        last, told = None, None
        while self.alive():
            now = (self.inbox.listener(), self.fallback)
            if now != last:
                last = now
                self.send({"t": "link", "who": now[0], "fallback": "claude" if self.fallback else None})
            att = self.attention()
            if att != told:
                told = att
                self.send({"t": "attention", **(att or {"text": None})})
            time.sleep(1.0)


# the system's file dialog, in a process of its own (it blocks, and wants a main thread)
PICK = """
import json, sys, tkinter
from tkinter import filedialog
sys.stdout.reconfigure(encoding="utf-8")
root = tkinter.Tk()
root.withdraw()
root.attributes("-topmost", True)
pictures = (sys.argv[2], "*.png *.jpg *.jpeg *.webp *.gif")
kinds = [pictures] if sys.argv[1] == "image" else [(sys.argv[3], "*.*"), pictures]
print(json.dumps(list(filedialog.askopenfilenames(parent=root, title=sys.argv[4], filetypes=kinds))))
"""


def pick_files(kind: str, send) -> None:
    """Ask the user for files to attach, and tell the window which."""
    words = [L.t("그림", "Pictures"), L.t("모든 파일", "All files"), L.t("프롬프트에 붙일 파일", "Files to attach to the prompt")]
    r = subprocess.run([sys.executable, "-X", "utf8", "-c", PICK, kind, *words], capture_output=True, text=True, encoding="utf-8")
    try:
        files = json.loads(r.stdout)
    except json.JSONDecodeError:
        send({"t": "notice", "text": L.t("파일 선택 창을 열지 못했습니다. 파일을 창에 끌어다 놓으세요", "The file dialog could not be opened. Drop the file on the window")})
        return
    if files:
        send({"t": "picked", "files": files})


class Offers:
    """An AI's choices (dive/making.py) on their way to the window: a picture of each, then the
    user's pick into the game."""

    def __init__(self, choices: making.Choices, game, level: Path, home: Path, send, alive, router: Router | None = None):
        # `level`: the one being played (serve_window keeps it so)
        self.choices, self.game, self.level, self.home = choices, game, level, home
        self.send, self.alive, self.router = send, alive, router
        self.shown: str | None = None
        if router:
            router.choosing = lambda: self.shown is not None
        # an offer nobody answered while its window was open is over: its files are of that time,
        # and picking it now would put them over newer work
        while (old := choices.waiting()) is not None:
            choices.answer(old["id"], None, "the window was closed before the user picked")
        choices.tidy()

    def _level_shown(self, playing: Path, folder: Path, files: dict) -> Path:
        """The level file of a choice's picture: the level being played, or the one the choice gives
        when that is another. A level of the game's folder is taken from the choice's copy of it."""
        game, level = making.game_dir(self.game.name), playing.resolve()
        gives = [p for p in (game / f for f in files)
                 if p.parent in level_dirs(self.game, self.home) and p.name.endswith(level_ext(self.game))]
        if gives and level not in gives:
            level = gives[0]
        return folder / level.relative_to(game) if level.is_relative_to(game) else level

    def _menu_shown(self, folder: Path) -> list[str]:
        """The start menu open in the picture when the choice changes the menus or the window's words:
        a scripted window does not open it by itself."""
        now, then = (read_look(d / "look.json") for d in (making.game_dir(self.game.name), folder))
        changes = any(now.get(k) != then.get(k) for k in ("menus", "start_menu", "texts"))
        return ["--menu", str(then["start_menu"])] if changes and then.get("start_menu") else []

    def picture(self, cid: str, n: int, playing: Path | None = None) -> Path | None:
        """The game as choice `n` would leave it, a second and a half into the level it is about."""
        folder = self.choices.folder(cid, n)
        level = self._level_shown(playing or self.level, folder, self.choices.get(cid)["items"][n]["files"])
        out, inputs = folder.parent / f"{n + 1}.png", folder.parent / "inputs.json"
        inputs.write_text("[]", encoding="utf-8")
        cmd = [str(window_binary()), str(level), "--serve", str(serve_binary(self.game)),
               "--home", str(folder.parent), "--look", str(folder / "look.json"), "--build-id", recorder.build_id(self.game),
               "--no-tools", "--inputs", str(inputs), "--ticks", "90", "--screenshot", str(out), *self._menu_shown(folder)]
        try:
            subprocess.run(cmd, capture_output=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            return None
        return out if out.is_file() else None

    def show(self, offer: dict) -> None:
        self.send({"t": "notice", "text": L.t(f"AI가 안 {len(offer['items'])}개를 냈습니다. 그림을 만드는 중…", f"The AI made {len(offer['items'])} proposals. Making their pictures…")})
        items, playing = [], self.level     # (one level for them all: the user may go on to another meanwhile)
        for n, it in enumerate(offer["items"]):
            try:
                pic = self.picture(offer["id"], n, playing)
            except (OSError, remote.BuildError):
                pic = None
            items.append({"label": it["label"], "note": it["note"], "picture": str(pic) if pic else None})
        self.send({"t": "choices", "id": offer["id"], "title": offer["title"], "items": items})

    def loop(self) -> None:
        while self.alive():
            offer = self.choices.waiting()
            if offer and offer["id"] != self.shown:
                self.shown = offer["id"]
                self.show(offer)
            elif not offer and self.shown and self.choices.answer_of(self.shown) is not None:
                self.shown = None
            time.sleep(POLL_S)

    def _played(self, p: Path) -> Path | None:
        """For a level of the game's folder: the file of that name that is played, which is the home's
        where it has one (the pick would change nothing else), unless this very one is on the screen (opened
        by its path). Its change can be undone like any other."""
        own = making.game_dir(self.game.name).resolve() / "levels"
        if p == self.level.resolve() or p.parent != own or not p.name.endswith(level_ext(self.game)):
            return None
        return played_file(self.game, p.name, self.home)

    def chosen(self, cid: str, n) -> None:
        if not self.choices.get(cid) or self.choices.answer_of(cid) is not None:
            return
        # the pick is a change like any other: it waits in the review queue (as part of the request
        # an AI is at, or by itself when none is)
        r = self.router
        alone = r is not None and isinstance(n, int) and not r.working()
        before = r.look() if alone else None
        try:
            if isinstance(n, int):
                self.choices.apply(cid, n, self._played)  # the watcher shows it at once
            a = self.choices.answer(cid, n if isinstance(n, int) else None)
        except (OSError, IndexError) as e:
            self.send({"t": "notice", "text": L.t(f"고른 안을 적용하지 못했습니다: {e}", f"The proposal you picked could not be applied: {e}")})
            return
        finally:
            self.choices.tidy(cid)
        if alone:
            r.compare(before, L.t("고르기", "choice"), f"{self.choices.get(cid)['title']}: {a['label']}", "", "")
        self.send({"t": "notice", "text": L.t(f"{a['chosen']}번 \"{a['label']}\" 적용", f"No. {a['chosen']} \"{a['label']}\" applied") if a["chosen"] else L.t("고르지 않음: 원하는 것을 프롬프트에 적어 주세요", "None picked: say what you want in the prompt")})


class Hunts:
    """The automatic hunt for the window (dive/hunt.py): one at a time, in its own thread; the
    window is told how it goes and when its candidates changed."""
    EPISODES = 400      # about a minute; `python -m dive.hunt` plays as many as asked

    def __init__(self, game, home: Path, send):
        self.game, self.home, self.send = game, home, send
        self.thread: threading.Thread | None = None
        self.stopping = threading.Event()

    def _say(self, text: str, state: str = "running") -> None:
        self.send({"t": "hunt", "state": state, "text": text.strip()})

    def _run(self) -> None:
        from . import hunt
        try:
            r = hunt.hunt(self.game.name, self.home, self.EPISODES, say=self._say, stop=self.stopping.is_set)
            judged = r.get("judged") or {}
            n = len(r["new"]) + len(judged.get("new", []))
            found = L.t(f"새 후보 {n}개", f"{n} new candidate(s)") if n or r.get("not_replayable") else L.t("새로 찾은 것 없음", "nothing new found")
            read = judged.get("asked", 0) - judged.get("unreadable", 0)
            read = L.t(f", AI가 {read}판 읽음", f", the AI read {read}") if read and not judged.get("failed") else ""     # (then `unsaid` says how many)
            # (this text is all that stays in the window: what was not tried out or not kept is taken for checked when it is not said)
            self._say(". ".join([L.t(f"{r['episodes']}판{' (멈춤)' if r['stopped'] else ''}{read}, {found}", f"{r['episodes']} rounds{' (stopped)' if r['stopped'] else ''}{read}, {found}"), *hunt.unsaid(r)]), "done")
            if judged.get("asked"):
                from . import ai as engine_ai
                self.send(engine_ai.for_window(self.home))
        except Exception as e:  # noqa: BLE001 - said in the window, whatever it was
            self._say(L.t(f"하지 못했습니다: {e}", f"It could not be done: {e}"), "failed")
        self.send({"t": "reports"})

    def do(self, what: str) -> None:
        if what == "stop":
            self.stopping.set()
        elif self.thread is None or not self.thread.is_alive():
            self.stopping.clear()
            self.thread = threading.Thread(target=self._run, daemon=True)
            self.thread.start()

    def decide(self, cid: str, what: str) -> None:
        from . import hunt
        store = hunt.Candidates(self.home)
        try:
            if what == "promote":
                self.send({"t": "notice", "text": L.t(f"{cid} → 리포트 {store.promote(cid)}", f"{cid} → report {store.promote(cid)}")})
            elif what == "dismiss":
                store.dismiss(cid)
                self.send({"t": "notice", "text": L.t(f"{cid} 버림: 같은 것은 다시 올리지 않습니다", f"{cid} dropped: the same one is not brought up again")})
        except (hunt.HuntError, OSError, ValueError) as e:
            self.send({"t": "notice", "text": str(e)})
        self.send({"t": "reports"})


def similar_loop(game, home: Path, send, alive) -> None:
    """Tell the window which reports look alike (dive/similar.py), again whenever a report or a
    candidate is added or decided. {"t": "similar", "of": {id: [{"id", "why"}]}}."""
    from . import similar
    seen = None
    while alive():
        now = similar.state(home)
        if now != seen:
            seen = now
            try:
                of = similar.for_home(home, game)
            except Exception:  # noqa: BLE001 - a hint: the window keeps the ones it has
                time.sleep(2.0)
                continue
            send({"t": "similar", "of": {k: [{"id": x["id"], "why": x["why"]} for x in v] for k, v in of.items()}})
        time.sleep(2.0)


class Tidier:
    """Reports tidied by Haiku (dive/tidy.py) for the window: with the engine's AI calls on, a
    report filed while this window is open and they are on is tidied by itself; an older one (filed
    before the window opened, or while the calls were off) when the window asks.
    One at a time; what may not be asked (off, a limit) is said once and left."""

    def __init__(self, game, home: Path, send, old: set[str] | None = None):
        from . import ai as engine_ai
        from . import tidy
        self.game, self.home, self.send = game, home, send
        self.old = set(tidy.report_ids(home)) if old is None else set(old)     # reports not to tidy unasked
        self.on = engine_ai.settings(home)["enabled"]
        self.tried: set[str] = set()
        self.lock = threading.Lock()
        self.said_limit = False

    def one(self, rid: str, asked: bool = False) -> bool:
        from . import ai as engine_ai
        from . import tidy
        with self.lock:
            self.tried.add(rid)
            try:
                t = tidy.tidy(self.home, self.game, rid)
            except engine_ai.AiOff:
                if asked:
                    on = engine_ai.settings(self.home)["enabled"]
                    self.send({"t": "notice", "text": L.t("정리 안 함: `claude` 명령이 없습니다", "Not tidied: there is no `claude` command") if on else L.t("AI 도움이 꺼져 있습니다", "AI help is off")})
                return False
            except engine_ai.AiLimit as e:
                if asked or not self.said_limit:
                    self.send({"t": "notice", "text": L.t(f"{rid} 정리 안 함: 한도에 닿았습니다 ({e})", f"{rid} not tidied: the limit is reached ({e})")})
                self.said_limit = True
                return False
            except (tidy.TidyError, RuntimeError, OSError, ValueError) as e:
                self.send({"t": "notice", "text": L.t(f"{rid} 정리 실패: {e}", f"{rid} could not be tidied: {e}")})
                self.send(engine_ai.for_window(self.home))
                return False
            self.send({"t": "notice", "text": L.t(f"{rid} 정리됨: 틱 {t['start']}–{t['end']}", f"{rid} tidied: ticks {t['start']}–{t['end']}")})
            self.send({"t": "reports"})
            self.send(engine_ai.for_window(self.home))
            return True

    def ask(self, rid: str) -> None:
        threading.Thread(target=self.one, args=(rid, True), daemon=True).start()

    def step(self) -> None:
        """Tidy the oldest new report not tried yet, if the user has the AI calls on."""
        from . import ai as engine_ai
        from . import tidy
        if not engine_ai.settings(self.home)["enabled"]:
            self.on = False
            return
        if not self.on:     # turned on just now: what was filed meanwhile is not asked about in one go
            self.on = True
            self.old |= tidy.report_ids(self.home)
        for rid in tidy.waiting(self.home, self.game.name, self.old):
            if rid not in self.tried:
                self.one(rid)
                return

    def loop(self, alive) -> None:
        while alive():
            try:
                self.step()
            except Exception:  # noqa: BLE001 - a helper: the window goes on without it
                pass
            time.sleep(3.0)


def serve_window(proc: subprocess.Popen, ai: Router, offers: Offers | None = None, home: Path | None = None, game: str = "",
                 hunts: Hunts | None = None, tidier: Tidier | None = None, watcher: Watcher | None = None) -> None:
    """Requests from the window (its stdout) until it closes."""
    for line in proc.stdout:
        try:
            m = json.loads(line)
        except json.JSONDecodeError:
            continue
        if not isinstance(m, dict):     # (a number that something has printed is JSON too)
            continue
        try:
            _serve(m, ai, offers, home, game, hunts, tidier, watcher)
        except Exception as e:  # noqa: BLE001 - said in the window, which would go on with nobody behind it
            why = L.t(f"실행기가 하지 못했습니다: {type(e).__name__}: {e}", f"The launcher could not do it: {type(e).__name__}: {e}")
            if m.get("t") == "agent":   # (the window waits for its end)
                ai.ai.emit({"t": "agent", "kind": "error", "text": why})
            else:
                ai.send({"t": "notice", "text": why})


def _serve(m: dict, ai: Router, offers: Offers | None, home: Path | None, game: str, hunts: Hunts | None,
           tidier: Tidier | None, watcher: Watcher | None) -> None:
    """One request of the window."""
    if m.get("t") == "agent":
        ai.start(m.get("text", ""), m.get("report", ""))
    elif m.get("t") == "agent_stop":
        if not ai.stop():   # (the window took it for working: it takes prompts again)
            ai.emit("error", L.t("멈출 AI 작업이 없습니다", "There is no AI work to stop"))
    elif m.get("t") == "pick":
        threading.Thread(target=pick_files, args=(str(m.get("kind", "file")), ai.send), daemon=True).start()
    elif m.get("t") == "choose" and offers:
        offers.chosen(str(m.get("id", "")), m.get("n"))
    elif m.get("t") == "style" and home:
        making.keep_strays(home, game, m.get("strays") or [])
    elif m.get("t") == "picture" and home:
        feedback.Inbox(home, game).picture_said(m)
    elif m.get("t") == "look":
        ai.inbox.refuse(m.get("error"))
    elif m.get("t") == "tuned":
        ai.tuned()
    elif m.get("t") == "change":
        ai.decide(str(m.get("id", "")), str(m.get("do", "")))
    elif m.get("t") == "ai" and home:   # the engine's own AI calls, on or off (dive/ai.py)
        from . import ai as engine_ai
        try:
            engine_ai.set_enabled(home, m.get("do") == "on")
        except OSError as e:
            ai.send({"t": "notice", "text": L.t(f"AI 도움 설정을 저장하지 못했습니다: {e}", f"The AI help setting could not be saved: {e}")})
        ai.send(engine_ai.for_window(home))
    elif m.get("t") == "tidy" and tidier:
        tidier.ask(str(m.get("id", "")))
    elif m.get("t") == "hunt" and hunts:
        hunts.do(str(m.get("do", "start")))
    elif m.get("t") == "candidate" and hunts:
        hunts.decide(str(m.get("id", "")), str(m.get("do", "")))
    elif m.get("t") == "by_hand":   # what its maker set or painted in the tools and kept: beside the AI's work
        ai.by_hand(m)
    elif m.get("t") == "playing" and m.get("path"):     # at the start, and when a menu or a save opened another
        for part in (offers, watcher):
            if part:
                part.level = Path(str(m["path"])).absolute()


if __name__ == "__main__":
    sys.exit(main())
