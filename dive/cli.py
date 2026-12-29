"""dive: one command for what a maker does with the engine.

  uv run dive doctor            is everything there to build and run a game? what to install if not
  uv run dive new <name>        a new game to start from (--plain: one without a map)
  uv run dive play [level] --game <name>     the game's window and the developer tools
  uv run dive export <name>     the game as one executable for players
  uv run dive games             the games of this repository

`play` and `export` take what `dive-play` and `python -m dive.export` take.
"""

from __future__ import annotations

import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# the oldest Rust that builds the window: the newest `rust-version` among the crates in it (the READMEs name it too)
RUST = (1, 96)
# what a Linux build of the window links against: (pkg-config name, why, the package on Debian/Ubuntu, on Fedora, on Arch)
LINUX_LIBS = [("alsa", "sound", "libasound2-dev", "alsa-lib-devel", "alsa-lib"),
              ("libudev", "gamepads", "libudev-dev", "systemd-devel", "systemd-libs")]


def _cargo_path() -> str:
    return str(Path.home() / ".cargo" / "bin") + os.pathsep + os.environ.get("PATH", "")


def _run(cmd: list[str], **more) -> tuple[int, str]:
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=120, **more)
    except (OSError, subprocess.TimeoutExpired) as e:
        return 1, str(e)
    return r.returncode, (r.stdout + r.stderr).strip()


def _linux_install(packages: list[tuple]) -> str:
    """The line that installs these with the package manager this system has."""
    for tool, col, line in (("apt-get", 2, "sudo apt-get install -y"), ("dnf", 3, "sudo dnf install -y"), ("pacman", 4, "sudo pacman -S --needed")):
        if shutil.which(tool):
            return f"{line} {' '.join(dict.fromkeys(p[col] for p in packages))}"
    return "install with your package manager: " + ", ".join(p[2] for p in packages) + " (Debian's names)"


def checks() -> list[tuple[str, bool, str]]:
    """(what, is it there, what to do if not or what was found). Nothing is installed or changed."""
    out: list[tuple[str, bool, str]] = []
    v = sys.version_info
    out.append(("Python 3.12 or newer", v >= (3, 12), f"found {v.major}.{v.minor}; `uv sync` picks a newer one" if v < (3, 12) else f"{v.major}.{v.minor}"))
    path = _cargo_path()
    cargo = shutil.which("cargo", path=path)
    rust_fix = ("Windows: `winget install Rustlang.Rustup`, then open a new terminal. "
                "macOS/Linux: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`")
    if cargo is None:
        out.append(("Rust (cargo)", False, "game rules and the window are Rust and are built on this machine. " + rust_fix))
        return out
    code, said = _run([cargo, "--version"])
    if code != 0:   # (rustup without a toolchain: its second line says what to do, and rustc could link nothing either)
        out.append(("Rust (cargo)", False, said or rust_fix))
        return out
    v = re.match(r"cargo (\d+)\.(\d+)", said)
    if v and (int(v[1]), int(v[2])) < RUST:
        out.append(("Rust (cargo)", False, f"found {said.splitlines()[0]}; the game's window needs {RUST[0]}.{RUST[1]} or newer: `rustup update` "
                    "(a Rust from the system's package manager: take the one from https://rustup.rs instead)"))
        return out
    out.append(("Rust (cargo)", True, said.splitlines()[0] if said else "ok"))
    # can it link a program? (Windows without the C++ build tools and Linux without cc cannot)
    with tempfile.TemporaryDirectory() as d:
        src = Path(d) / "hello.rs"
        src.write_text("fn main() {}\n", encoding="utf-8")
        rustc = shutil.which("rustc", path=path) or "rustc"
        code, said = _run([rustc, "--edition", "2021", "-o", str(Path(d) / "hello"), str(src)], cwd=d, env=dict(os.environ, PATH=path))
    if code == 0:
        out.append(("a linker for Rust programs", True, "ok"))
    elif sys.platform == "win32":
        out.append(("a linker for Rust programs", False, "install the C++ build tools: `winget install Microsoft.VisualStudio.2022.BuildTools "
                    "--override \"--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --passive\"`, then open a new terminal"))
    else:
        fix = "`xcode-select --install`" if sys.platform == "darwin" else "`sudo apt-get install -y build-essential` (or your system's C compiler)"
        out.append(("a linker for Rust programs", False, fix))
    if sys.platform.startswith("linux"):
        pkg = shutil.which("pkg-config")
        missing = [lib for lib in LINUX_LIBS if not pkg or _run([pkg, "--exists", lib[0]])[0] != 0]
        if not pkg:
            missing = [("pkg-config", "finding libraries", "pkg-config", "pkgconf-pkg-config", "pkgconf"), *LINUX_LIBS]
        what = "libraries for " + " and ".join(lib[1] for lib in LINUX_LIBS)
        out.append((what, not missing, _linux_install(missing) if missing else "ok"))
        has_screen = bool(os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY"))
        out.append(("a display for the game's window", has_screen,
                    "ok" if has_screen else "none here (a server or a container): the tools for an AI and `dive export` still work; "
                    "the window needs a desktop, or `xvfb-run` with Mesa's software drivers for tests"))
    if sys.platform == "darwin":
        out.append(("macOS", False, "not supported yet: the window and the export are checked on Windows and Linux only"))
    return out


def doctor() -> int:
    print(f"Dive Engine on {platform.system()} {platform.machine()}  ({ROOT})")
    rows = checks()
    for what, ok, said in rows:
        print(f"  {'ok ' if ok else 'NO '} {what}" + ("" if said == "ok" else "\n" + textwrap.indent(said, " " * 8)))
    bad = [r for r in rows if not r[1] and not r[0].startswith("a display")]
    if bad:
        print(f"\n{len(bad)} thing(s) to fix above, then run `uv run dive doctor` again.")
        return 1
    print("\nReady. Next:\n  uv run dive new mygame        a new game to start from\n  uv run dive play --game mygame   its window "
          "(the first build takes a few minutes and shows its progress)")
    return 0


def games() -> list[str]:
    return sorted(p.parent.name for p in (ROOT / "games").glob("*/__init__.py"))


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    what, rest = (argv[0], argv[1:]) if argv else ("help", [])
    if what == "doctor":
        return doctor()
    if what == "games":
        print("\n".join(games()))
        return 0
    if what == "new":
        sys.path.insert(0, str(ROOT / "devtools"))
        import new_game
        sys.argv = ["dive new", *rest]
        return new_game.main("dive new")
    if what == "play":
        from . import play
        return play.main(rest, "dive play")
    if what == "export":
        from . import export
        sys.argv = ["dive export", *rest]
        export.main("dive export")
        return 0
    if what in ("help", "-h", "--help"):
        print(__doc__.strip())
        return 0
    print(f"dive: no command {what!r}. There are: doctor, new, play, export, games (`dive help` says what each does)", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
