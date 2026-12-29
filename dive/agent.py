"""The prompt box -> an AI agent (M3-1d). The development window sends what the user typed, with
the bug report it filed at that moment; this runs Claude Code headless on the user's subscription
(`claude -p`, no API key: ANTHROPIC_API_KEY is removed) and streams its steps back to the window.
Its edits show in the open window by the launcher's hot reload (dive/play.py), not by anything here.

What the agent may do:
  * the game's MCP gateway (replay the report, assertions, worlds) with DIVE_HOME as the window's;
  * read the repository except runtime/ (reports, recordings, work logs) and .env files;
  * edit only the game's own files: games/<game>/ (look.json, levels), native/games/<game>/, and the
    folder of the level being played when that is in the repository (levels/) and not private;
  * no shell, no git. Changes stay in the working tree for the user to keep or undo.
DIVE_AGENT_CMD (a JSON list) replaces the claude command line (tests use a fake agent).
"""

from __future__ import annotations

import base64
import contextlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Callable, Iterator

from . import ai, feedback, making, remote
from . import lang as L

ROOT = remote.ROOT
MODELS = {"haiku": "claude-haiku-5-5", "sonnet": "claude-sonnet-5-5", "opus": "claude-opus-5-5"}
# (never empty: the command line names them after --disallowedTools)
PRIVATE = ("runtime/**", ".env*")

PROMPT = """You are the AI developer of the game "{game}" in this repository (Dive Engine).
The user is playing it right now in the development window and typed this request:

<request>
{text}
</request>

{direction}{history}At that moment the window saved bug report {report} (the last seconds of play, replayable with
the MCP tools: get_bug_report / replay_bug_report). Use it when the request is about something that
happened in play. When the user pointed at something in the window, get_bug_report gives it as
"pointed": the entity (id, kind) or the place (x, y in entity units, the map tile) and the tick.
When it gives "failed", the rules stopped with an error right after that moment: that is the first thing to look at.
{pictures}
A game's own code can also make sound that follows the state (docs/dev/sound_hook.md), and look.json
sounds can be recorded files in the game folder ("file").
Rules may use f64 (dive_core::fmath) and may get outside values such as the real clock, but only as a
declared command (docs/dev/outside_values.md): never read the clock or the OS in the rules.

Where things are:
- rules (Rust, the source of truth): native/games/{game}/src/
- look, data only: games/{game}/look.json (how each kind is drawn, HUD, messages, event effects,
  developer tool lines, keys; the format is docs/dev/look_json.md)
- what look.json cannot draw (lines, polygons, rotated pictures, free text): the game's draw hook,
  Game::draw in the rules crate (docs/dev/draw_hook.md); it only reads the world
- the mouse, or keys look.json's input table cannot express: the game's input hook, Game::input
  (docs/dev/input_hook.md); it returns commands
- levels: games/{game}/levels/ and the levels/ folder of the play home
- docs: docs/dev/look_json.md, docs/dev/making_a_game.md
- keeping the game the user's own (docs/dev/own_look.md): the direction above; offer_choices /
  wait_for_choice (MCP) to let the user pick among versions; look.json "style" (the colours, line
  widths and text sizes the look is held to; check_style lists what strays); look_at_game (the
  picture of the open window: look at a change of what it shows before you finish); values the user may
  set freely by taste (speeds, strengths, amounts) go in look.json tools.tune so that they get a
  control in the developer tools, with a "tune" command in the rules that takes them. What the user
  set there is in games/{game}/tune.json: the window starts every play with these values instead of
  those of look.json and the rules, so while one is set a changed default is not seen; asked to make
  them the defaults, take them out of tune.json, then write them into the rules and look.json
- tools of the game's own for its maker (spawn enemies, skip a wave, a table of what is alive):
  tabs in look.json tools.tabs, built from parts (docs/dev/look_json.md, "tools.tabs"); what a
  button sends is a command of the rules named in Game::DEV_COMMANDS, which an exported game
  refuses (docs/dev/making_a_game.md); a tool that parts cannot make (a map, a graph, a grid to
  paint on) is a {{"part": "screen"}} the rules draw and read the mouse of: Game::tool_draw,
  Game::tool_input (docs/dev/tool_screen.md)

The window reloads your edits by itself while the user plays: look.json at once, Rust code after
a rebuild of a few seconds (the game continues from the same moment on the new rules). So make
the change directly in the files; do not ask the user to restart. Edit only games/{game}/ and
native/games/{game}/{levels}. Check a rules change with the MCP tools (for example replay the report) when
that is useful. There is no shell: no Bash, no cargo, no git (the window builds the Rust code
itself and shows build errors to the user; the MCP tools rebuild it for you too). Keep changes small
and focused on the request. The user reads every line you write as it comes, so write all your
messages in the language the user wrote the request in.

Finish with two or three short sentences in that language for the user: what you changed and what
they should see now. If you could not do it, say why in that language.
"""


def level_folder(level: Path | None) -> str | None:
    """The folder of the level being played, as the agent may edit it: inside the repository and not
    one of the private folders. None: not editable."""
    try:
        rel = level.resolve().parent.relative_to(ROOT).as_posix() if level else ""
    except (OSError, ValueError):
        return None
    private = {p.split("/")[0] for p in PRIVATE}
    return rel if rel and rel != "." and rel.split("/")[0] not in private else None


def claude_command(model: str, mcp_config: Path, game: str, levels: str | None = None) -> list[str]:
    if os.environ.get("DIVE_AGENT_CMD"):
        return json.loads(os.environ["DIVE_AGENT_CMD"])
    claude = shutil.which("claude")
    if not claude:
        raise RuntimeError(L.t("Claude Code(claude)가 이 PC에 없습니다. 설치하고 로그인하거나, 쓰는 대화창을 연결한 뒤 그 대화창에서 '게임 피드백 받아줘'라고 하세요 (연결하는 법: README)",
                               "Claude Code (claude) is not on this PC. Install it and sign in, or connect the chat you use and "
                               "say 'take the game's feedback' there (how to connect: README)"))
    edit = [f"{t}({p}/**)" for t in ("Edit", "Write") for p in (f"games/{game}", f"native/games/{game}", *([levels] if levels else []))]
    deny = [f"Read({p})" for p in PRIVATE] + [f"Edit({p})" for p in PRIVATE]
    return [claude, "-p", "--model", MODELS.get(model, model), "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
            "--mcp-config", str(mcp_config), "--strict-mcp-config", "--setting-sources", "project",
            "--permission-mode", "dontAsk", "--allowedTools", "Read", "Glob", "Grep", *edit, f"mcp__{game}",
            "--disallowedTools", *deny, "--no-session-persistence"]


def message(text: str, attached: list[tuple[str, Path]]) -> str:
    """The prompt as one stream-json user message, with what is attached in it: the agent may not
    read the play home, so it goes with the text and not as paths."""
    content: list[dict] = [{"type": "text", "text": text}]
    for what, p in attached:
        if what == "file":
            content.append({"type": "text", "text": f"Attached by the user ({p.name}), a text file:\n"
                                                    + p.read_text(encoding="utf-8", errors="replace")})
            continue
        content += [{"type": "text", "text": "The game window at that moment:" if what == "screen" else f"Attached by the user ({p.name}):"},
                    {"type": "image", "source": {"type": "base64", "media_type": feedback.PICTURES[p.suffix.lower()],
                                                 "data": base64.b64encode(p.read_bytes()).decode("ascii")}}]
    return json.dumps({"type": "user", "message": {"role": "user", "content": content}}) + "\n"


def history_text(entries: list[dict]) -> str:
    """The shared work log's last entries for the prompt (whichever agent did them)."""
    if not entries:
        return ""
    lines = [f"- {e.get('at', '')} [{e.get('by', '')}, {e.get('status', '')}] asked: {e.get('request', '')!r}"
             + (f" -> {e.get('result', '')!r}" if e.get("result") else "") for e in entries]
    return ("Earlier work on this game (the shared work log, oldest first; the user may refer to it):\n"
            + "\n".join(lines) + "\n\n")


def step_text(block: dict) -> str | None:
    """A short line for the window about one tool call."""
    name, inp = block.get("name", ""), block.get("input") or {}
    if name in ("Edit", "Write"):
        return L.t(f"수정: {Path(inp.get('file_path', '?')).name}", f"edit: {Path(inp.get('file_path', '?')).name}")
    if name == "Read":
        return L.t(f"읽기: {Path(inp.get('file_path', '?')).name}", f"read: {Path(inp.get('file_path', '?')).name}")
    if name in ("Grep", "Glob"):
        return L.t(f"찾기: {inp.get('pattern', '')}", f"search: {inp.get('pattern', '')}")[:80]
    if name == "Bash":
        return L.t("셸 명령 시도 (허용되지 않음)", "tried a shell command (not allowed)")
    if name.startswith("mcp__"):
        return L.t("게임 도구: ", "game tool: ") + name.split("__")[-1]
    return name or None


def said(ev: dict) -> list[tuple[str, str]]:
    """What an event of the stream tells the user: (step | text, the words)."""
    out = []
    for c in ev.get("message", {}).get("content", []) if ev.get("type") == "assistant" else []:
        if c.get("type") == "tool_use" and (s := step_text(c)):
            out.append(("step", s))
        elif c.get("type") == "text" and c.get("text", "").strip():
            out.append(("text", c["text"].strip()))
    return out


def lines_until_end(proc: subprocess.Popen, out: Path) -> Iterator[str]:
    """The lines a program writes into this file, as they come, until the program itself has ended (one it
    started may live on and hold the file)."""
    rest, ended = b"", False
    with out.open("rb") as f:
        while not ended:
            ended = proc.poll() is not None     # (before the look at the file, which then has all it wrote)
            *whole, rest = (rest + f.read()).split(b"\n")
            for line in [*whole, rest] if ended else whole:
                yield line.decode("utf-8", "replace")
            if not ended:
                time.sleep(0.05)


class Agent:
    """One request at a time; `emit` gets {"t": "agent", "kind": step|text|done|error, "text"}."""

    def __init__(self, game, home: Path, emit: Callable[[dict], None], model: str = "sonnet", level: Path | None = None):
        self.game, self.home, self.emit, self.model = game, home, emit, model
        self.levels = level_folder(level)   # (the map the user plays is theirs to have changed)
        self.proc: subprocess.Popen | None = None
        self.reader: threading.Thread | None = None
        self.stopped = False

    def busy(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    def _mcp_config(self) -> Path:
        cfg = {"mcpServers": {self.game.name: {
            "command": sys.executable, "args": ["-m", "dive.gateway.server"],
            "env": {"DIVE_HOME": str(self.home), "DIVE_GAME": self.game.name, "PYTHONPATH": str(ROOT),
                    "DIVE_FEEDBACK": "0", "DIVE_MAKING": "1",
                    **({"DIVE_CARGO_TARGET": os.environ["DIVE_CARGO_TARGET"]} if os.environ.get("DIVE_CARGO_TARGET") else {})}}}}
        p = ROOT / "runtime" / "agent" / f"{self.game.name}_mcp.json"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(cfg), encoding="utf-8")
        return p

    def start(self, text: str, report: str, history: list[dict] | None = None) -> None:
        if self.busy():
            self.emit({"t": "agent", "kind": "error", "text": L.t("AI가 아직 앞 요청을 처리하는 중입니다", "The AI is still handling the earlier request")})
            return
        self.stopped = False
        try:
            cmd = claude_command(self.model, self._mcp_config(), self.game.name, self.levels)
        except RuntimeError as e:
            self.emit({"t": "agent", "kind": "error", "text": str(e)})
            return
        env = {k: v for k, v in os.environ.items()
               if k not in ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX")}
        env["CLAUDE_CODE_DISABLE_CLAUDE_MDS"] = "1"  # the user's own CLAUDE.md is not part of the request
        # through files and not pipes, as in dive/ai.py: an AI that does not read, or that fills the pipe of its
        # errors, would hold up the window's loop or never end
        io = Path(tempfile.mkdtemp(prefix="dive_agent_"))
        try:
            files = feedback.attached(self.home, report)
            about = ("What comes after this text: the game window at that moment and what the user attached, each\n"
                     "with a line saying which. You cannot copy an attached picture into the game.\n") if files else ""
            prompt = PROMPT.format(game=self.game.name, text=text, report=report, pictures=about,
                                   levels=f" and the level files in {self.levels}/" if self.levels else "",
                                   history=history_text(history or []),
                                   direction=making.brief(self.game.name) + making.strays_text(making.strays(self.home, self.game.name)) + "\n")
            # (the prompt goes on stdin: claude.cmd on Windows cuts multi-line arguments)
            (io / "in").write_bytes(message(prompt, files).encode("utf-8"))
            with open(io / "in", "rb") as i, open(io / "out", "wb") as o, open(io / "err", "wb") as e:
                self.proc = subprocess.Popen(cmd, cwd=ROOT, env=env, stdin=i, stdout=o, stderr=e, start_new_session=os.name != "nt")
        except OSError as e:  # the command is not there: say so, keep the window's loop
            shutil.rmtree(io, ignore_errors=True)
            self.proc = None
            self.emit({"t": "agent", "kind": "error", "text": L.t(f"AI를 시작하지 못했습니다: {e}", f"The AI could not be started: {e}")})
            return
        self.emit({"t": "agent", "kind": "step", "text": L.t(f"AI에게 보냄 ({self.model}, 리포트 {report}", f"Sent to the AI ({self.model}, report {report}") + (L.t(f", 첨부 {len(files)}개)", f", {len(files)} attached)") if files else ")")})
        self.reader = threading.Thread(target=self._read, args=(self.proc, io), daemon=True)
        self.reader.start()

    def _read(self, proc: subprocess.Popen, io: Path) -> None:
        result, last_text = None, ""
        for line in lines_until_end(proc, io / "out"):
            try:
                ev = json.loads(line)
                words = said(ev)
                result = ev if ev.get("type") == "result" else result
            except (ValueError, AttributeError, TypeError):
                continue    # (no event, or not of the form known here: the end is told all the same)
            for kind, text in words:
                last_text = text if kind == "text" else last_text
                self.emit({"t": "agent", "kind": kind, "text": text[:1200]})
        if result:      # what the run used, beside the engine's own calls (dive/ai.py)
            with contextlib.suppress(OSError, ValueError, AttributeError, TypeError):
                tin, tout = ai.tokens_of(result.get("usage"))
                ai.record(self.home, "agent", self.model, None, tin, tout, (result.get("duration_ms") or 0) / 1000,
                          not result.get("is_error"))
        err = (io / "err").read_text(encoding="utf-8", errors="replace").strip()
        shutil.rmtree(io, ignore_errors=True)
        final = str((result or {}).get("result") or "").strip()
        if self.stopped:
            self.emit({"t": "agent", "kind": "error", "text": L.t("멈춤: 그때까지의 수정은 남아 있습니다", "Stopped: what it changed so far stays")})
        elif result and not result.get("is_error"):
            # the final answer is usually the last text already shown
            self.emit({"t": "agent", "kind": "done", "text": "" if final == last_text else final})
        else:
            self.emit({"t": "agent", "kind": "error", "text": L.t("AI 실행 실패: ", "The AI run failed: ") + (final or err[-600:] or L.t(f"종료 코드 {proc.returncode}", f"exit code {proc.returncode}"))})

    def stop(self) -> None:
        """End the run, if there is one, and wait until its end has been told (and what it changed recorded)."""
        if self.busy():
            self.stopped = True
            ai._end_tree(self.proc)     # (claude.cmd runs node under it)
        if self.reader:
            self.reader.join(5)
