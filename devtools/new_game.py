"""Start a new Dive game whose rules live in Rust (the default since M2).

  uv run python devtools/new_game.py <name> [--plain] [--root DIR]

Writes
  native/games/<name>/        Cargo crate: src/lib.rs (the rules: a small top-down tile game to
                              edit), src/main.rs (trace|bench|serve), src/play.rs (the window), Cargo.toml
  games/<name>/__init__.py    three lines: the tool modules (map, physics DSL); declarations come
                              from Rust's Game::describe
  games/<name>/look.json      how the window draws it and which keys send which commands
  games/<name>/levels/<name>_1.txt
and adds the crate to native/Cargo.toml's workspace. With --plain the game to edit is one without a
map (cards, a puzzle, a story, numbers): its state is in the globals and its levels are .json files.
Play it with `uv run dive-play --game <name>`; the first run builds the crate.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = Path(__file__).resolve().parent / "templates" / "rust_game"
PLAIN = TEMPLATE.with_name("rust_game_plain")

# What cannot be a crate's name: Rust's own words (also those it keeps for later), the crates that come
# with Rust, the folders cargo makes beside a program, and what Windows keeps for devices.
WORDS = set("""as async await break const continue crate dyn else enum extern false fn for if impl in let loop match
    mod move mut pub ref return self static struct super trait true type unsafe use where while
    abstract become box do final macro override priv try typeof unsized virtual yield""".split())
WITH_RUST = {"std", "core", "alloc", "test", "proc_macro"}
FOLDERS = {"build", "deps", "examples", "incremental", "target"}
DEVICES = {"con", "prn", "aux", "nul", *(f"{d}{n}" for d in ("com", "lpt") for n in range(1, 10))}
# what every Rust file can say without a `use`
PRELUDE = {"Self", "Option", "Some", "None", "Result", "Ok", "Err", "String", "Vec"}

CARGO = """[package]
name = "__NAME__"
version = "0.1.0"
edition = "2021"
publish = false

[dependencies]
dive_core = { path = "../../dive_core" }
serde_json = { workspace = true }
dive_play = { path = "../../dive_play", optional = true }

[features]
# the game window (dive_play); the gateway's builds leave it out
play = ["dep:dive_play"]
# the game for players, its files inside the executable (dive/export.py)
export = ["play"]

[[bin]]
name = "__NAME__"
path = "src/main.rs"

[[bin]]
name = "__NAME__-play"
path = "src/play.rs"
required-features = ["play"]
"""

PLAY = """//! __NAME__-play: the game window (dive_play), built with `--features play`; with `--features export`
//! the game for players, its files inside (dive/export.py).
#![cfg_attr(all(feature = "export", windows), windows_subsystem = "windows")] // no console window

dive_play::play!(__NAME__::__TYPE__);
"""

LOOK = """{
  "title": "__TYPE__",
  "tile_px": 16,
  "scale": 2,
  "background": "#181a22",
  "tiles": {"#": {"color": "#4e5468"}, ".": {"color": "#23262f"}},
  "kinds": {"player": {"color": "#5aaaff"}, "coin": {"color": "#fad23c"}, "exit": {"color": "#ffc828"}},
  "hud": ["coins"],
  "tools": {
    "tune": [
      {"label": "속도", "key": "speed", "value": 320, "min": 64, "max": 800, "step": 16, "note": "플레이어가 걷는 빠르기"}
    ],
    "tabs": [
      {"name": "상태", "parts": [{"part": "watch"}]},
      {"name": "맵", "parts": [
        {"part": "row", "parts": [
          {"part": "select", "label": "붓", "name": "brush", "choices": ["벽", "바닥", "코인", "출구", "플레이어"]},
          {"part": "switch", "label": "옮기기", "name": "move", "note": "켜면 칠하는 대신, 클릭한 칸으로 플레이어를 옮깁니다 (이번 플레이만)"}
        ]},
        {"part": "screen", "name": "map", "size": [320, 180]},
        {"part": "row", "parts": [
          {"part": "button", "label": "되돌리기", "command": {"tool": "undo"}, "note": "도구로 한 마지막 레벨 수정을 되돌립니다"},
          {"part": "text", "text": "칠한 것은 마우스를 떼면 레벨 파일에 저장됩니다", "dim": true}
        ]}
      ]},
      {"name": "엔티티", "parts": [{"part": "entities"}]},
      {"name": "이벤트", "parts": [{"part": "events"}]},
      {"name": "조정", "parts": [{"part": "tune"}]}
    ]
  },
  "input": {
    "axes": [
      {"command": "move", "field": "dx", "neg": ["Left", "A"], "pos": ["Right", "D"], "labels": ["왼쪽", "오른쪽"]},
      {"command": "move", "field": "dy", "neg": ["Up", "W"], "pos": ["Down", "S"], "labels": ["위쪽", "아래쪽"]}
    ],
    "buttons": []
  }
}
"""

MAIN = """//! __NAME__ trace|bench|serve (dive_core::cli).

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if !dive_core::cli::run::<__NAME__::__TYPE__>(&a) {
        dive_core::cli::fail("usage: __NAME__ trace <level> <seed> <ticks> <inputs.json> | bench <level> <ticks> | serve");
    }
}
"""

SHIM = '''"""__NAME__: a Dive game whose rules live in Rust (native/games/__NAME__/src/lib.rs).
This file only picks the tool modules (map view, observation, assertion DSL)."""

from dive import rust_game
from dive.modules import physics_tile2d, tilemap2d

game = rust_game("__NAME__", modules=[tilemap2d, physics_tile2d])
'''

PLAIN_SHIM = '''"""__NAME__: a Dive game whose rules live in Rust (native/games/__NAME__/src/lib.rs).
This file only says that its levels are JSON files; the game has no map."""

from dive import rust_game
from dive.modules import scene3d

game = rust_game("__NAME__", modules=[scene3d], level_ext=".json")
'''

LEVEL = """##########
#P..c....#
#.##.###.#
#..c...#E#
##########
"""


def type_name(name: str) -> str:
    return "".join(p.capitalize() for p in name.split("_"))


def would_not_compile(name: str, lib: str) -> str | None:
    """Why the rules `lib` cannot be those of a game of this name; None when they can."""
    if name in WORDS:
        return "it is a word of the Rust language"
    if name in WITH_RUST:
        return "a crate that comes with Rust has this name"
    if name in FOLDERS:
        return "cargo makes a folder of this name for what it builds"
    if name in DEVICES:
        return "Windows keeps this name for a device"
    # the game's type stands among what the rules import and what they define (read from them, so
    # that this stays right when they change)
    seen = {w for names in re.findall(r"^use ([^;]+);", lib, re.M) for w in re.findall(r"\w+", names)}
    seen |= set(re.findall(r"^(?:pub )?(?:const|enum|fn|static|struct|trait|type) (\w+)", lib, re.M))
    if (typ := type_name(name)) in seen | PRELUDE:
        return f"its type would be called {typ}, which means something else in the rules"
    return None


def crates(native: Path, members: list[str]) -> set[str]:
    """The names cargo knows already: the workspace's packages and all they are built with. (Two of
    one name, and `cargo build -p` asks which one is meant.)"""
    found = [native / m / "Cargo.toml" for m in members]
    names = {tomllib.loads(f.read_text(encoding="utf-8"))["package"]["name"] for f in found if f.is_file()}
    lock = native / "Cargo.lock"
    locked = tomllib.loads(lock.read_text(encoding="utf-8")).get("package", []) if lock.is_file() else []
    # (one without a "source" is, or was, a package of the workspace)
    return names | {p["name"] for p in locked if "source" in p}


# The starter's own words are written in Korean in the templates; a game started in English gets these
# instead (the longest first, so that a word inside a sentence is not changed alone).
ENGLISH = [
    ("켜면 칠하는 대신, 클릭한 칸으로 플레이어를 옮깁니다 (이번 플레이만)", "On: a click moves the player to that cell instead of painting (this play only)"),
    ("칸 {}, {} · 왼쪽: {} 칠하기 · 오른쪽: 지우기 (레벨 파일에 저장)", "cell {}, {} · left: paint {} · right: erase (saved to the level file)"),
    ("칠한 것은 마우스를 떼면 레벨 파일에 저장됩니다", "What you paint is saved to the level file when you let go of the mouse"),
    ("도구로 한 마지막 레벨 수정을 되돌립니다", "Takes back the last level edit made with the tools"),
    ("클릭: 플레이어를 여기로 (이번 플레이만)", "click: the player goes here (this play only)"),
    ("플레이어가 걷는 빠르기", "how fast the player walks"),
    ("모두 찾았다", "All found"), ("{tries}번 만에", "in {tries} tries"), ("첫째 판", "First board"), ("둘째 판", "Second board"),
    ("플레이어", "Player"), ("되돌리기", "Undo"), ("옮기기", "Move"), ("엔티티", "Entities"), ("이벤트", "Events"),
    ("왼쪽", "Left"), ("오른쪽", "Right"), ("위쪽", "Up"), ("아래쪽", "Down"), ("뒤집기", "Turn over"),
    ("상태", "State"), ("조정", "Tune"), ("속도", "Speed"), ("바닥", "Floor"), ("코인", "Coin"), ("출구", "Exit"),
    ("맵", "Map"), ("붓", "Brush"), ("벽", "Wall"),
]


def korean() -> bool:
    """Is the engine speaking Korean here? (dive/lang.py: DIVE_LANG, else the system's language)"""
    sys.path.insert(0, str(ROOT))
    try:
        from dive import lang
        return lang.korean()
    finally:
        sys.path.remove(str(ROOT))


def in_language(text: str, lang: str) -> str:
    if lang == "ko":
        return text
    for ko, en in sorted(ENGLISH, key=lambda p: -len(p[0])):
        text = text.replace(ko, en)
    return text


def unseen(root: Path, name: str) -> bool:
    """Does git leave the folders of a game of this name out (.gitignore)?"""
    try:
        r = subprocess.run(["git", "check-ignore", f"games/{name}/look.json", f"native/games/{name}/src/lib.rs"],
                           cwd=root, capture_output=True)
    except OSError:     # no git here
        return False
    return r.returncode == 0    # (one of them at the least)


def refused(name: str, why: str) -> ValueError:
    return ValueError(f"a game cannot be named {name}: {why}. Another name would do, such as {name.rstrip('_')}_game")


def create(name: str, root: Path = ROOT, plain: bool = False, lang: str | None = None) -> list[Path]:
    lang = lang or ("ko" if korean() else "en")
    # everything that can be wrong is found before the first file is written
    if not re.fullmatch(r"[a-z][a-z0-9_]*", name):
        raise ValueError("name: lowercase letters, digits and _, starting with a letter")
    lib = ((PLAIN if plain else TEMPLATE) / "lib.rs").read_text(encoding="utf-8")
    if why := would_not_compile(name, lib):
        raise refused(name, why)
    crate, pkg = root / "native" / "games" / name, root / "games" / name
    man = root / "native" / "Cargo.toml"
    text = man.read_text(encoding="utf-8")
    m = re.search(r"members = \[([^\]]*)\]", text)
    if m is None:
        raise ValueError(f"{man}: no workspace members list")
    member = f'"games/{name}"'
    if there := [str(d) for d in (crate, pkg) if d.exists()]:
        raise FileExistsError(f"{there[0]} already exists" + ("" if member in m.group(1) else
            f", but {man} does not list {member}. If an earlier run stopped half way, delete {' and '.join(there)} and run this again"))
    if name in crates(man.parent, re.findall(r'"([^"]+)"', m.group(1))):
        raise refused(name, "a crate it is built with or beside has this name")
    # (where git leaves out a game of any name, as in a copy it does not see, it is not the name's fault)
    if unseen(root, name) and not unseen(root, f"{name}_game"):
        raise refused(name, "git leaves out folders of this name (.gitignore), so the game would never be in the repository")
    files = {crate / "Cargo.toml": CARGO, crate / "src" / "main.rs": MAIN, crate / "src" / "lib.rs": lib,
             crate / "src" / "play.rs": PLAY}
    if plain:
        files |= {pkg / "__init__.py": PLAIN_SHIM, pkg / "look.json": (PLAIN / "look.json").read_text(encoding="utf-8")}
        files |= {pkg / "levels" / f"{name}_{f.name}": f.read_text(encoding="utf-8")
                  for f in sorted((PLAIN / "levels").iterdir())}
    else:
        files |= {pkg / "__init__.py": SHIM, pkg / "look.json": LOOK, pkg / "levels" / f"{name}_1.txt": LEVEL}
    aside = man.with_name("Cargo.toml.tmp")     # (half a manifest, or one of zeros after a power cut, would stop every game)
    try:
        for f, content in files.items():
            f.parent.mkdir(parents=True, exist_ok=True)
            # (line ends as git gives them out on every PC, .gitattributes: with others the same rules are another build)
            f.write_text(in_language(content, lang).replace("__NAME__", name).replace("__TYPE__", type_name(name)), encoding="utf-8",
                         newline="\n")
        if member not in m.group(1):
            members = m.group(1).rstrip().rstrip(",")
            with open(aside, "w", encoding="utf-8", newline="\n") as to:
                to.write(text[:m.start(1)] + f"{members}, {member}" + text[m.end(1):])
                to.flush()
                os.fsync(to.fileno())
            os.replace(aside, man)
    except BaseException:       # (Ctrl-C too: half a game can neither be played nor be made again)
        for d in (crate, pkg):
            shutil.rmtree(d, ignore_errors=True)
        aside.unlink(missing_ok=True)
        raise
    return [*files, man]


def main(prog: str | None = None) -> int:
    ap = argparse.ArgumentParser(prog, description=__doc__.splitlines()[0])
    ap.add_argument("name")
    ap.add_argument("--plain", action="store_true", help="start from a game without a map: cards, a puzzle, a story, numbers")
    ap.add_argument("--lang", choices=("en", "ko"), help="the language of the starter's own words: its tabs, its menus "
                    "(default: DIVE_LANG, else the system's language)")
    ap.add_argument("--root", type=Path, default=ROOT, help="repository root (default: this one)")
    a = ap.parse_args()
    try:
        for f in create(a.name, a.root, a.plain, a.lang):
            print(f.relative_to(a.root.resolve()) if f.is_relative_to(a.root.resolve()) else f)
    except (ValueError, FileExistsError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    except OSError as e:
        where = e.filename2 or e.filename
        print(f"error: {f'{where}: ' if where else ''}{e.strerror}. No game was made; run this again once that is mended", file=sys.stderr)
        return 2
    print(f"next: uv run dive play --game {a.name}   (the first run builds the crate)")
    print("      F12 stops the game; say what is wrong and press Enter, and the play up to then is kept with it as a bug report.")
    print("      An agent connected to the gateway picks the game with use_game.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
