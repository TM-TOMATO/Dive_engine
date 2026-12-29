"""Rust world backend (M2 C2).

A game whose config has "rust": {"package": <cargo package>, "dir": <crate dir under the repo>}
can run its simulation in Rust: the crate's binary runs as one `serve` process per game (JSON
lines, native/dive_core/src/serve.rs) and RemoteWorld mirrors the Python World API on top of it,
so the recorder, replay, assertions and the MCP gateway work unchanged. The Rust code is the
source of the rules (decision 2026-12-15), so the declarations the tools show (commands, prefabs,
config text) come from it too (`describe`, apply_declarations); the Python game module keeps the
assertion/observation modules and a frozen Python copy of the rules used only for parity checks.

Backend choice: Rust for every game that has a crate (and whose code tree has it); DIVE_BACKEND=python
runs the frozen Python rules instead. The crate is rebuilt (cargo, profile "agent") whenever its
Rust sources change; a build error, or a missing Rust toolchain, raises BuildError with a message
written for the AI that drives the gateway.
"""

from __future__ import annotations

import atexit
import copy
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROFILE = "agent"

if sys.platform == "win32":
    # About a program that is damaged or lacks a DLL, Windows shows a box and waits until somebody presses its OK:
    # nobody does where an AI or CI started it. Now it is an error at once, here and in all that is started here.
    import ctypes
    ctypes.windll.kernel32.SetErrorMode(ctypes.windll.kernel32.GetErrorMode() | 1)      # SEM_FAILCRITICALERRORS


class BuildError(RuntimeError):
    pass


def time_limit(req: dict) -> float:
    """Seconds one request may take: $DIVE_RULES_TIMEOUT_S (default 10) plus what a run of many
    ticks needs at the slowest speed worth waiting for (200 ticks a second)."""
    try:
        base = float(os.environ.get("DIVE_RULES_TIMEOUT_S", "") or 10.0)
    except ValueError:
        base = 10.0
    ticks = req.get("ticks")
    day = 86_400.0  # (at most: "inf" is not a time a timer can count to)
    more = max(ticks, 0) / 200.0 if isinstance(ticks, (int, float)) and ticks == ticks else 0.0
    return min(base if base > 0 else 10.0, day) + min(more, day)


class RemoteError(RuntimeError):
    pass


GONE = "game process exited"    # what is said of a process that ended without a word
NOT_RUNNING = "game process is not running (rebuilt or crashed); create the world again"


class Crashed(RemoteError):
    """The rules stopped with an error, or did not come to an end: the world is gone. `tick`: the one they
    failed in, when it is known (a process that ended tells nothing)."""

    def __init__(self, why: str, tick: int | None = None):
        super().__init__(why)
        self.tick = tick


def backend(game) -> str:
    """"rust" when DIVE_BACKEND=rust and this code tree has the game's Rust crate. A copy of the
    Python code alone (the eval harness's bug variants) runs the Python rules it carries.
    A game made with dive.rust_game has no Python rules: always "rust"."""
    rust = game.config.get("rust")
    if rust and rust.get("only"):  # no Python rules to fall back on (dive.rust_game)
        return "rust"
    if rust and os.environ.get("DIVE_BACKEND", "rust") == "rust" and (ROOT / rust["dir"]).is_dir():
        return "rust"
    return "python"


# ------------------------------------------------------------------ build
def _native(root: Path) -> Path:
    return root / "native"


# folders at the root of a crate whose files are not in its binary
_NOT_BUILT = {"target", "tests", "benches", "examples"}
_PATH_DEP = re.compile(r'\bpath\s*=\s*"([^"]+)"')
# include_str!("..."), #[path = "..."] before a module: from the crate's folder? (concat!), #s of a raw string, the path
_INCLUDED = re.compile(r'(?:\binclude(?:_str|_bytes)?!\s*\(\s*(concat!\s*\(\s*env!\s*\(\s*"CARGO_MANIFEST_DIR"\s*\)\s*,\s*)?|#\[\s*path\s*=\s*)'
                       r'r?(#*)"(.+?)"\2')
_MODULE = re.compile(r'\bmod\s+(?:r#)?(\w+)\s*;')


def _crate_files(crate: Path) -> list[Path]:
    """Every file of a crate that can end up in its binary: its sources, and whatever else lies there
    (a story in a text file that include_str! takes in, what a build script reads)."""
    out = []
    for d, dirs, names in os.walk(crate):
        # (further in, src/target/ is a module like any other)
        beside = _NOT_BUILT if "Cargo.toml" in names else ()
        dirs[:] = sorted(n for n in dirs if n not in beside and not n.startswith("."))
        out += [Path(d) / n for n in names if not n.startswith(".")]
    return sorted(out)


def rust_sources(game, root: Path = ROOT) -> list[Path]:
    """Every file the game's binary is built from: the manifests, the core, the game's crate, the crates
    it names by path or as the workspace's, and files elsewhere that its sources include."""
    nat = _native(root)
    core, crate = nat / "dive_core", root / game.config["rust"]["dir"]
    files = [nat / "Cargo.toml", core / "Cargo.toml", crate / "Cargo.toml", *sorted((core / "src").rglob("*.rs"))]
    todo, seen = [crate], {core.resolve(), (nat / "dive_play").resolve()}   # (the window is no part of the rules)
    while todo:
        c = todo.pop()
        if c.resolve() in seen or not c.is_dir():
            continue
        seen.add(c.resolve())
        mine = _crate_files(c)
        files += [f for f in mine if f != crate / "Cargo.toml"]
        of_folder = len(mine)
        for n, f in enumerate(mine):
            if f.name == "Cargo.toml":
                todo += [d for d in _crates_named_in(f, nat) if d.is_relative_to(root)]
            elif f.suffix == ".rs":
                named = [f"{c}{p}" if of_crate else f.parent / p for of_crate, _, p in _named_in(f, _INCLUDED.findall)]
                if n >= of_folder:      # (a module elsewhere may include files, and have modules beside or below it, too)
                    named += [d / m for name in _named_in(f, _MODULE.findall) for d in (f.parent, f.with_suffix("")) for m in (f"{name}.rs", f"{name}/mod.rs")]
                for g in (Path(os.path.normpath(p)) for p in named):
                    if g.is_file() and g.is_relative_to(root) and g not in files:
                        files.append(g)
                        mine.append(g)
    return files


def _crates_named_in(manifest: Path, native: Path) -> list[Path]:
    """The folders of the crates a manifest names by path, or as the workspace's (native/Cargo.toml has the path)."""
    shared = _named_in(native / "Cargo.toml", _dependencies)
    of_workspace = [shared.get(n, {}).get("path") for n, d in _named_in(manifest, _dependencies).items() if d.get("workspace")]
    named = [manifest.parent / p for p in _named_in(manifest, _PATH_DEP.findall)] + [native / p for p in of_workspace if p]
    return [Path(os.path.normpath(p)) for p in named]


def _dependencies(manifest: str) -> dict[str, dict]:
    """What a manifest says of its dependencies, or the workspace's of those its crates share, where it is more
    than a version."""
    try:
        toml = tomllib.loads(manifest)
        tables = [t.get(k, {}) for t in (toml, *toml.get("target", {}).values()) for k in ("dependencies", "build-dependencies")]
        return {n: d for t in (*tables, toml.get("workspace", {}).get("dependencies", {})) for n, d in t.items() if isinstance(d, dict)}
    except (tomllib.TOMLDecodeError, AttributeError):   # (being written: the build says what is wrong)
        return {}


_NAMED: dict[tuple, tuple] = {}


def _named_in(f: Path, find):
    """What `find` finds in the text of a file, read again only when it changed (this runs at every tool call)."""
    st = f.stat()
    hit = _NAMED.get((str(f), find))
    if hit is None or hit[:2] != (st.st_mtime_ns, st.st_size):
        hit = _NAMED[str(f), find] = (st.st_mtime_ns, st.st_size, find(f.read_text(encoding="utf-8", errors="replace")))
    return hit[2]


_DIGESTS: dict[str, tuple[int, int, bytes]] = {}


def file_digest(f: Path) -> bytes:
    """sha256 of a source file with CRLF normalized, re-read only when its mtime or size changed
    (the gateway checks for code changes on every tool call)."""
    st = f.stat()
    key = str(f)
    hit = _DIGESTS.get(key)
    if hit is not None and hit[0] == st.st_mtime_ns and hit[1] == st.st_size:
        return hit[2]
    d = hashlib.sha256(f.read_bytes().replace(b"\r\n", b"\n")).digest()
    _DIGESTS[key] = (st.st_mtime_ns, st.st_size, d)
    return d


def _no_members(manifest: str) -> str:
    """The workspace's manifest without its list of crates: which other games there are is no part of a game."""
    return re.sub(r"(?m)^members\s*=\s*\[[^\]]*\]", "", manifest)


def source_hash(game, root: Path = ROOT) -> str:
    h = hashlib.sha256()
    for f in rust_sources(game, root):
        h.update(str(f.relative_to(root)).replace("\\", "/").encode())
        h.update(_named_in(f, _no_members).encode() if f == _native(root) / "Cargo.toml" else file_digest(f))
    return h.hexdigest()[:12]


def _target(root: Path) -> Path:
    # a copy of the code outside the repo (pre-change replays) keeps its own target dir under the
    # repo's, so its dependencies build once and stay cached
    # resolved here: cargo runs in native/, so a relative path would name another directory there
    return Path(os.environ.get("DIVE_CARGO_TARGET") or (_native(root) / "target")).resolve()


def build(game, root: Path = ROOT, src_hash: str | None = None, play: bool = False) -> Path:
    """cargo build of the game's package; returns the binary. Raises BuildError.
    The source hash goes into the binary (DIVE_SRC_HASH): cargo decides freshness by file times,
    which copies of older code can fool; the hash cannot."""
    pkg = game.config["rust"]["package"]
    extra = ["--features", "play", "--bin", f"{pkg}-play"] if play else []  # the game window (dive_play, M3)
    return _cargo_build(pkg, extra, pkg + ("-play" if play else ""), root, src_hash or source_hash(game, root))


# what Rust needs on Windows beside itself (the README names it too)
CPP_TOOLS = 'Visual Studio Build Tools with "Desktop development with C++" (a large download)'


def _cargo(root: Path, args: list[str], env: dict, timeout: float = 900) -> tuple[int, str]:
    """Run cargo in native/: (exit code, what it said). Past the time limit, or at Ctrl-C, all that it started
    ends with it, and what it says goes to a file: rustc would go on alone and hold a pipe open."""
    env = dict(os.environ, CARGO_TARGET_DIR=str(_target(root)), **env)
    env["PATH"] = str(Path.home() / ".cargo" / "bin") + os.pathsep + env.get("PATH", "")
    cargo = shutil.which("cargo", path=env["PATH"])
    if cargo is None:
        raise BuildError(
            "Rust toolchain not found: this game's rules are Rust code and must be compiled. Tell the user "
            "and, with their OK, install it: Windows `winget install Rustlang.Rustup` (or rustup-init.exe "
            f"from https://rustup.rs) and {CPP_TOOLS}, "
            "macOS/Linux `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`; "
            "then retry (cargo is looked up on PATH and in ~/.cargo/bin). The first build fetches crates "
            "and takes about a minute.")
    if os.environ.get("DIVE_BUILD_SHOW") == "1" and args[:1] == ["build"]:
        # somebody waits at a terminal (dive play, dive export): cargo's own progress is shown, so that
        # the first build, which takes minutes, is not taken for a program that hangs
        return _shown([cargo, *(a for a in args if a != "--quiet")], _native(root), env, timeout)
    with tempfile.TemporaryFile() as said:
        p = subprocess.Popen([cargo, *args], cwd=_native(root), env=env, stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL, stderr=said, start_new_session=os.name != "nt")
        try:
            p.wait(timeout)
        except BaseException as e:
            from . import ai    # (not above: what it imports itself needs this module)
            ai._end_tree(p)
            if isinstance(e, subprocess.TimeoutExpired):
                raise _too_long(timeout) from None
            raise
        said.seek(0)
        return p.returncode, said.read().decode("utf-8", errors="replace")


def _too_long(timeout: float) -> BuildError:
    return BuildError(f"the build did not finish in {timeout / 60:.0f} minutes and was stopped. What is "
                      "built so far is kept: the next try goes on from there")


def _cargo_clean(pkg: str, root: Path, profile: str = PROFILE) -> None:
    """Let cargo forget what it built of a package. (With the program alone deleted it calls the rest fresh
    and puts the same file there again.)"""
    _cargo(root, ["clean", "--quiet", "--profile", profile, "-p", pkg], {})


def _cargo_build(pkg: str, extra: list[str], bin_name: str, root: Path, src_hash: str | None,
                 profile: str = PROFILE, env_extra: dict | None = None, timeout: int = 900) -> Path:
    env = {**(env_extra or {}), **({"DIVE_SRC_HASH": src_hash} if src_hash else {})}
    exe = _target(root) / profile / (bin_name + (".exe" if sys.platform == "win32" else ""))
    for again in (False, True):
        if again:   # (a power cut left it full of zeros or cut short, and cargo does not look inside)
            _cargo_clean(pkg, root, profile)
        code, said = _cargo(root, ["build", "--quiet", "--profile", profile, "-p", pkg, *extra, "--message-format", "short"], env, timeout)
        if code != 0:
            lines = [ln for ln in said.splitlines() if ln.strip() and not ln.startswith("warning")]
            raise BuildError("Rust build failed:\n" + "\n".join(lines[-60:] + _what_to_do(said, root)))
        if is_program(exe):
            return exe
    raise BuildError(f"build produced no binary {exe}")


def _what_to_do(said: str, root: Path) -> list[str]:
    """A line more where cargo's own words do not say what to do."""
    member = re.search(r"failed to load manifest for workspace member `(.+?)`", said)
    if member and not Path(member[1], "Cargo.toml").exists():
        name = Path(os.path.relpath(member[1], _native(root))).as_posix()
        return [f'The folder native/{name} was deleted, and native/Cargo.toml still names it: take "{name}" out of its `members`.']
    if "linker `link.exe` not found" in said:
        return [f"What is missing is {CPP_TOOLS}: tell the user and, with their OK, install it."]
    return []


def is_program(f: Path) -> bool:
    """Whether a file begins as a program of Windows, Linux or macOS does, and is as long as it says there. One that was
    not on the disk yet when the PC lost its power is there afterwards under its name, full of zeros or cut short."""
    try:
        with open(f, "rb") as p:
            head, size = p.read(1 << 16), os.fstat(p.fileno()).st_size
    except OSError:
        return False
    try:
        if head.startswith(b"MZ"):
            pe = struct.unpack_from("<I", head, 60)[0]
            parts, more = struct.unpack_from("<H12xH", head, pe + 6)
            ends = [sum(struct.unpack_from("<II", head, pe + 24 + more + 40 * i + 16)) for i in range(parts)]
            return head.startswith(b"PE\0\0", pe) and size >= max(ends, default=0)
        if head.startswith(b"\x7fELF\x02\x01"):
            at, each, parts = struct.unpack_from("<Q10xHH", head, 40)
            return size >= at + each * parts
    except struct.error:    # (cut short in its head)
        return False
    return head.startswith((b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"))


def aside(dst: Path) -> Path:
    """Where a program is written before it takes its name."""
    return dst.with_name(f"{dst.name}.{os.getpid()}-{threading.get_ident()}.tmp")


def copy_program(src: Path, dst: Path, wait_s: float = 0.0) -> None:
    """Copy a program in one piece: aside, onto the disk, then under its name. `wait_s`: how long at most until
    the one that has the name is let go of."""
    tmp, end = aside(dst), time.monotonic() + wait_s
    try:
        with open(src, "rb") as f, open(tmp, "wb") as to:
            shutil.copyfileobj(f, to)
            to.flush()
            os.fsync(to.fileno())
        shutil.copymode(src, tmp)
        while True:
            try:
                return os.replace(tmp, dst)
            except PermissionError:
                if time.monotonic() >= end:
                    raise
                time.sleep(0.05)
    except OSError:
        tmp.unlink(missing_ok=True)
        raise


def _shown(cmd: list[str], cwd: Path, env: dict, timeout: int) -> tuple[int, str]:
    """Run a build whose progress goes to this process's stderr as it comes; (exit code, what it said). Past the
    time limit, or at Ctrl-C, all that it started ends with it (rustc would go on alone and hold the pipe open)."""
    from . import ai    # (not above: what it imports itself needs this module)
    said: list[str] = []
    late = threading.Event()

    def stop():
        late.set()
        ai._end_tree(p)
    with subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
                          encoding="utf-8", errors="replace", start_new_session=os.name != "nt") as p:
        timer = threading.Timer(timeout, stop)
        timer.start()
        try:
            for line in p.stderr:
                said.append(line)
                try:
                    sys.stderr.write(line)
                    sys.stderr.flush()
                except (OSError, ValueError):
                    pass
        except BaseException:
            ai._end_tree(p)
            raise
        finally:
            timer.cancel()
        code = p.wait()
    if code != 0 and late.is_set():
        raise _too_long(timeout)
    return code, "".join(said)


# ------------------------------------------------------------------ process
KEEP_BINARIES = 24
HELD_S = 10.0   # a program that has just ended is held for a moment more (Windows: by its end, by a virus scanner)

class GameProcess:
    """The game's `serve` process; rebuilt and restarted when its sources change."""

    def __init__(self, game, root: Path = ROOT):
        self.game, self.root = game, root
        self.proc: subprocess.Popen | None = None
        self.built: str | None = None
        self.mended: str | None = None  # the sources whose program did not run and was built anew: once is enough
        self.decl: dict = {}
        self.many: tuple[str, ...] = ()     # the kinds there are very many of (Game::MANY)
        self.outside: tuple[str, ...] = ()  # the commands the window sends by itself (Game::OUTSIDE)
        self.lock = threading.Lock()
        self.gone: list[str] = []   # worlds that nobody has any more, still to be dropped
        self.generation = 0  # bumped on every restart: worlds of older generations are gone
        self.answered = 0    # how long the last answer was, in letters

    def current(self) -> bool:
        return self.built == source_hash(self.game, self.root)

    def ensure(self) -> None:
        h = source_hash(self.game, self.root)
        if self.proc is not None and self.proc.poll() is None and self.built == h:
            return
        for attempt in (1, 2):
            run_exe = self._binary(h, rebuild=attempt > 1)
            self.close()
            self.generation += 1
            try:
                self.proc = subprocess.Popen([str(run_exe), "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                             stderr=subprocess.DEVNULL, text=True, encoding="utf-8", bufsize=1)
                desc = self.request({"op": "describe"})
            except (OSError, RemoteError) as e:     # (what it says of itself is wrong: asked again, and told again, at the next call)
                self.close()
                self.built = None
                if str(e) == NOT_RUNNING:   # (it ended before it was asked anything, not while: the same thing)
                    e = Crashed(GONE)
                # it does not start, or ends at once: a part of it was not on the disk yet when the PC lost its power
                if (isinstance(e, OSError) or str(e) == GONE) and attempt == 1 and self.mended != h:
                    self.mended = h
                    _cargo_clean(self.game.config["rust"]["package"], self.root)
                    continue
                if isinstance(e, OSError):
                    raise BuildError(f"the program built of the rules does not start: {run_exe}: {e}") from None
                raise e from None
            got, self.decl, self.many = desc.get("built_for"), desc.get("decl") or {}, tuple(desc.get("many") or ())
            self.outside = tuple(o["command"] for o in desc.get("outside") or ())
            self.built = h
            if got == h:
                return
            # another code tree sharing the cargo target dir rebuilt in between: build again
            self.close()
            self.built = None
        raise BuildError(f"the built binary is for sources {got}, not the current {h}")

    def _binary(self, h: str, rebuild: bool) -> Path:
        """The binary for sources `h`, as a copy named after them: Windows cannot rebuild an
        executable that is running, and a copy whose name holds the hash needs no rebuild (several
        code trees with the same sources, e.g. eval sandboxes, share one cargo target dir)."""
        pkg = self.game.config["rust"]["package"]
        suffix = ".exe" if sys.platform == "win32" else ""
        run_exe = _target(self.root) / PROFILE / f"{pkg}-{h}{suffix}"
        if is_program(run_exe) and not rebuild:
            return run_exe
        exe = build(self.game, self.root, h)
        try:
            copy_program(exe, run_exe, HELD_S if rebuild else 0.0)
        except PermissionError:     # (Windows: the play window or the gateway built the same sources meanwhile, and runs it)
            if not run_exe.exists():
                raise
            self.mended = None      # (or it is still the one that did not run: the next call tries once more)
        # keep the most recent copies only (a copy still running cannot be deleted on Windows)
        old = sorted(run_exe.parent.glob(f"{pkg}-*{suffix}"), key=lambda f: f.stat().st_mtime)[:-KEEP_BINARIES]
        for f in old:
            try:
                f.unlink()
            except OSError:
                pass
        return run_exe

    def request(self, req: dict) -> dict:
        while self.gone:
            try:
                self._ask({"op": "drop", "wid": self.gone.pop()})
            except (RemoteError, IndexError):   # (they went with the process, or another thread was quicker)
                pass
        return self._ask(req)

    def _ask(self, req: dict) -> dict:
        with self.lock:
            if self.proc is None or self.proc.poll() is not None:
                raise RemoteError(NOT_RUNNING)
            # rules with a loop that does not end would hold this call, and every later one, for good:
            # past the limit the process is stopped, which ends the read
            proc, late, answered, guard = self.proc, [], [], threading.Lock()

            def stop():
                with guard:  # (not after the answer came: a timer past its wait cannot be cancelled)
                    if not answered:
                        late.append(True)
                        proc.kill()

            timer = threading.Timer(time_limit(req), stop)
            timer.start()
            try:
                proc.stdin.write(json.dumps(req) + "\n")
                proc.stdin.flush()
                line = proc.stdout.readline()
            except OSError:
                line = ""
            finally:
                with guard:
                    answered.append(True)
                timer.cancel()
            if late or not line:
                try:
                    proc.wait(timeout=5)  # (so the next request finds it ended, not ending)
                except subprocess.TimeoutExpired:
                    pass
        if late:
            raise Crashed(f"the rules did not answer within {time_limit(req):.0f} s (a loop that does not end, or a level "
                          "that makes them do far too much?) and the game process was stopped; its worlds are gone: "
                          "fix the cause, then create the world again")
        if not line:
            raise Crashed(GONE)
        resp = json.loads(line)
        self.answered = len(line)
        if not resp.get("ok"):
            why = resp.get("error", "error")
            raise Crashed(why, resp.get("tick")) if resp.get("world_dropped") else RemoteError(why)
        return resp

    def close(self) -> None:
        if self.proc is not None and self.proc.poll() is None:
            try:
                self.proc.stdin.close()
                self.proc.wait(timeout=5)
            except (OSError, subprocess.TimeoutExpired):
                self.proc.kill()
        self.proc = None


_PROCS: dict[tuple[str, str], GameProcess] = {}


def process(game, root: Path = ROOT) -> GameProcess:
    key = (game.name, str(root))
    p = _PROCS.get(key)
    if p is None:
        p = _PROCS[key] = GameProcess(game, root)
    p.ensure()
    if getattr(game, "_decl_for", None) != p.built:
        apply_declarations(game, p.decl)
        game.many, game.outside = p.many, p.outside
        game._decl_for = p.built
    return p


# ------------------------------------------------------------------ declarations
_KINDS = {"int": int, "float": float, "bool": bool, "str": str}


def _field_kind(command: str, name: str, spec):
    """What a command's field takes, from its declaration (dive_core world.rs, Game::describe)."""
    from .schema import Enum, Range
    if isinstance(spec, str) and spec in _KINDS:
        return _KINDS[spec]
    if isinstance(spec, dict) and len(spec) == 1:
        (what, of), = spec.items()
        if what == "enum" and isinstance(of, list) and of:
            return Enum(*of)
        if what in ("int", "float") and isinstance(of, list) and len(of) == 2 and all(type(n) in (int, float) for n in of) and of[0] <= of[1]:
            return Range(_KINDS[what], *of)
    raise RemoteError(f"the game declares the command {command!r} with a field {name!r} of an unknown kind {json.dumps(spec)}: it is "
                      '"int", "float", "bool", "str", {"enum": [values]}, {"int": [least, most]} or {"float": [least, most]}')


def _brief_source(spec):
    if isinstance(spec, str):
        return spec
    if isinstance(spec, list):
        return lambda e, fs=tuple(spec): [e[f] for f in fs]
    if "scale" in spec:
        return lambda e, n=spec["scale"], r=spec.get("round", 1), fs=tuple(spec["fields"]): [round(e[f] / n, r) for f in fs]
    return lambda e, r=spec.get("round", 1), fs=tuple(spec["fields"]): [round(e[f], r) for f in fs]


def _rust_rules(*_args):
    raise RuntimeError("this game's rules run in Rust (dive/remote.py); the Python World cannot step it")


def apply_declarations(game, decl: dict) -> None:
    """Make the game's declarations the ones its Rust code describes (`Game::describe`): config,
    commands, prefabs (kinds, tags, map characters, fields, summaries) and globals. The rules are
    Rust's, so what the tools say about them comes from Rust too, including anything the AI adds."""
    if not decl:
        return
    from .schema import Command, Prefab
    cfg = dict(decl.get("config", {}))
    if "tiles" in cfg:
        cfg["tiles"] = {c: k for c, k in cfg["tiles"]}
    game.config.update(cfg)
    # the frozen Python rules (handlers, place functions) stay attached where they exist, so the
    # Python reference can still run for parity checks (DIVE_BACKEND=python)
    if "commands" in decl:
        old_cmds = game.commands
        game.commands = {c["type"]: Command(c["type"], {n: _field_kind(c["type"], n, k) for n, k in c["fields"]},
                                            old_cmds[c["type"]].handler if c["type"] in old_cmds else _rust_rules,
                                            c.get("doc", ""), bool(c.get("dev"))) for c in decl["commands"]}
    if "prefabs" in decl:
        old = game.prefabs
        game.prefabs = {}
        for p in decl["prefabs"]:
            o = old.get(p["kind"])
            game.prefabs[p["kind"]] = Prefab(
                p["kind"], dict(p.get("fields", {})), frozenset(p.get("tags", ())), p.get("glyph"),
                o.order if o else 1, o.count if o else None, o.meta if o else None, o.place if o else None,
                {label: _brief_source(src) for label, src in p.get("brief", [])}, p.get("map_char") or p.get("glyph"))
        game._tag_cache.clear()
    if "globals" in decl:
        game.globals = dict(decl["globals"])


@atexit.register
def _close_all() -> None:
    for p in _PROCS.values():
        p.close()


# ------------------------------------------------------------------ world
class _Rng:
    def __init__(self, state: int):
        self.state = state


_N = [0]


class RemoteWorld:
    """World API (dive/world.py) over a Rust world. Reads come from a mirror of the last snapshot;
    every change goes through the game process."""

    def __init__(self, game, scene, proc: GameProcess, op: dict):
        self.game, self.scene, self.proc = game, scene, proc
        _N[0] += 1
        self.wid = f"w{_N[0]}"
        self.generation = proc.generation
        self.events: list[dict] = []
        self.left_out: list[tuple[int, str]] = []
        r = proc.request({**op, "wid": self.wid, "level": scene.text, "name": scene.name})
        self._apply(r["snapshot"], r.get("hash"))
        self.events += r.get("events") or op.get("events") or []    # (of the level's making: told with the first tick)

    def _apply(self, snap: dict, state_hash: str | None = None) -> None:
        self._snap = snap
        self._hash = state_hash  # computed by Rust over the same canonical JSON
        self.tick, self.seed, self.next_id = snap["tick"], snap["seed"], snap["next_id"]
        self.rng = _Rng(snap["rng"])
        # like the Python World, the same dicts stay current across steps: code that holds an
        # entity (or w.g) between steps sees it change
        g = {k: v for k, v in snap.items() if k not in ("tick", "seed", "rng", "next_id", "entities")}
        old = getattr(self, "entities", {})
        if hasattr(self, "g"):
            self.g.clear()
            self.g.update(g)
        else:
            self.g = g
        ents = {}
        for i, e in enumerate(snap["entities"]):
            mine = old.get(e["id"])
            if mine is not None:
                mine.clear()
                mine.update(e)
                snap["entities"][i] = e = mine
            ents[e["id"]] = e
        self.entities = ents

    def _req(self, req: dict) -> dict:
        if self.proc.generation != self.generation:
            raise RemoteError("the game was rebuilt since this world was made; create it again")
        return self.proc.request({**req, "wid": self.wid})

    # ------------------------------------------------------------- reads
    def query(self, kind: str | None = None, tag: str | None = None, alive: bool | None = None) -> list[dict]:
        kinds = self.game.kinds_with(tag) if tag else None
        return [e for i, e in sorted(self.entities.items())
                if (kind is None or e["kind"] == kind) and (kinds is None or e["kind"] in kinds)
                and (alive is None or e["alive"] == alive)]

    def controllable(self) -> list[int]:
        return [e["id"] for e in self.query(tag="controllable")]

    def snapshot(self) -> dict:
        return copy.deepcopy(self._snap)

    def state_hash(self) -> str:
        if self._hash is not None:
            return self._hash
        blob = json.dumps(self._snap, sort_keys=True, separators=(",", ":"))
        return hashlib.sha256(blob.encode()).hexdigest()[:16]

    # ----------------------------------------------------------- changes
    def validate_command(self, cmd: dict) -> None:
        from .world import CommandError
        try:
            self._req({"op": "validate", "cmd": cmd})
        except Crashed:     # (the check itself ended the rules: no word on the command)
            raise
        except RemoteError as e:
            raise CommandError(str(e)) from None

    def run(self, ticks: int, inputs: dict[int, list[dict]] | None = None, *, hash_every: int = 0,
            keyframe_every: int = 0, until: dict | None = None, frames: bool = False, skip_refused: bool = False,
            frames_without: tuple[str, ...] = ()) -> dict:
        """`skip_refused`: a command the rules refuse at its tick is left out, and named in
        "skipped" ([[tick, cmd, why, its place among the tick's commands]]); without it that is an error
        and the run stops there. (One that the commands before it in the same tick made impossible is
        left out and named either way; `left_out` has the ones of the first tick.)
        `frames_without`: kinds of entities left out of the frames."""
        pairs = [[t, c] for t in sorted(inputs or {}) for c in inputs[t]]
        start = self.tick
        r = self._req({"op": "run", "ticks": ticks, "inputs": pairs, "hash_every": hash_every, "frames_without": list(frames_without),
                       "keyframe_every": keyframe_every, "until": until, "frames": frames, "skip_refused": skip_refused})
        self._apply(r["snapshot"], r.get("hash"))
        self.left_out = [(n, why) for t, _, why, n in r.get("skipped", []) if t == start]
        last = [e for e in r["events"] if e["tick"] == self.tick - 1]
        self.events = last
        if r.get("refused"):
            # the ticks before the refused command ran, and this world is where they left it
            ran = r["ticks_run"]
            raise RemoteError(r["refused"] + (f" (the {ran} tick{'s' if ran > 1 else ''} before it ran; "
                                              f"the world is at tick {self.tick})" if ran else ""))
        return r

    def step(self, commands: list[dict] | None = None) -> list[dict]:
        self.run(1, {self.tick: list(commands or [])})
        return self.events

    def __del__(self):
        # (the next request drops it. The garbage collector comes when it likes, also while this very thread
        # waits for an answer: to ask here would wait for that one for good)
        try:
            if self.proc.generation == self.generation:
                self.proc.gone.append(self.wid)
        except AttributeError:  # (it was never made)
            pass


def frame_of_snapshot(snap: dict, events: list[dict], tick: int) -> dict:
    """recorder.frame_of for a snapshot (what the assertion evaluator reads)."""
    held, rest = held_input(snap)
    rest.pop("left_out", None)      # (how many of the kinds that the frame was asked without)
    return {
        "tick": tick,
        "ents": {e["id"]: e for e in snap["entities"]},
        "input": held,
        "events": events,
        "world": rest,
    }


def held_input(snap: dict) -> tuple[dict, dict]:
    """The state apart from the entities as judgements read it: what is held ("input.<key>", when the
    game keeps its commands in a global of that name), and the rest ("world.<key>"). An `input` of
    another shape is the game's own business (a list of moves, a line of text): part of the rest."""
    held = snap.get("input")
    own = ("entities", "rng", "input") if isinstance(held, dict) else ("entities", "rng")
    return dict(held) if isinstance(held, dict) else {}, {k: v for k, v in snap.items() if k not in own}


# ------------------------------------------------------------------ factories
def parse_scene(game, text: str, name: str = "level"):
    """The level as the game's Rust code reads it: a tilemap2d.Scene (rows, spawns, meta) or, for
    JSON levels, a scene3d.Scene (entities, meta)."""
    try:
        r = process(game).request({"op": "scene", "level": text, "name": name})
    except RemoteError as e:
        raise ValueError(str(e)) from None
    if r.get("format") == "json":
        from .modules.scene3d import Scene as JsonScene
        return JsonScene(name=r["name"], entities=r["entities"], meta=r["meta"], text=text)
    from .modules.tilemap2d import Scene
    return Scene(name=r["name"], rows=r["rows"], spawns=[tuple(s) for s in r["spawns"]], meta=r["meta"],
                 text=text, edge_x=r["edge_x"], edge_y=r["edge_y"])


def new_world(game, scene, seed: int = 0):
    if backend(game) == "rust":
        return RemoteWorld(game, scene, process(game), {"op": "create", "seed": seed})
    from .world import World
    return World(game, scene, seed)


def restore_world(game, scene, snap: dict, setup_events: list[dict] | None = None):
    """The world of a whole state. `setup_events`: what the making of its level emitted, for a state of
    tick 0, which does not hold it; the first tick then tells it as it did."""
    told = [dict(e) for e in setup_events or ()] if snap["tick"] == 0 else []
    if backend(game) == "rust":
        return RemoteWorld(game, scene, process(game), {"op": "restore", "snapshot": snap, **({"events": told} if told else {})})
    from .world import World
    w = World.from_snapshot(game, scene, snap)
    w.events = told
    return w
