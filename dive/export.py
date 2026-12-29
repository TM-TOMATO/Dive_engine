"""Export a game as one executable for players (M5, docs/dev/exporting.md).

    uv run python -m dive.export <game> [--level NAME] [--out DIR]

The game's data files (look.json, levels, pictures, sounds, fonts) are packed and built into the
game's window binary (the crate's `export` feature, native/dive_play/src/pack.rs). What comes out
is `<out>/<id>/<Name>[.exe]`, and beside it `export.json`: what went in, and the build id and
commit a player's F12 report from this executable replays on. Default <out>: $DIVE_HOME/dist.

The executable is for the OS this runs on: a Linux one is exported on Linux."""

import argparse
import hashlib
import json
import os
import re
import struct
import subprocess
import sys
import threading
import unicodedata
import zlib
from pathlib import Path

from dive import lang as L
from dive import recorder, remote, schema

MAGIC = b"DIVEPACK1\n"
PROFILE = "export"
# what a game is made of for a player, with its levels whatever they end in; anything else in the
# game folder stays out
DATA = {".json", ".txt", ".png", ".ase", ".aseprite", ".wav", ".ogg", ".mp3", ".flac", ".ttf", ".otf"}
MAKERS = {"docs", "direction"}  # (at the top of the game folder: sprites/direction/ is the game's own)
ID = re.compile(r"[A-Za-z0-9_-]{1,64}")
BUILD_S = 3600  # (a first export builds every crate in a release profile: long on a small machine)
CHECK_TICKS = 600  # ten seconds of the start level, nobody playing
PLAY_TICKS = 1200


class ExportError(RuntimeError):
    pass


def game_dir(game, root: Path = remote.ROOT) -> Path:
    return root / "games" / game.name


def data_files(folder: Path, level_ext: str = ".txt") -> dict[str, Path]:
    """The data files of a game folder, by their path in it ("/" between folders)."""
    out = {}
    inside = folder.resolve()
    for f in sorted(folder.rglob("*")):
        rel = f.relative_to(folder)
        # (only in levels/: in a game whose levels end in .md, direction.md is still not one)
        level = rel.parts[0].lower() == "levels" and f.name.lower().endswith(level_ext.lower())
        if not f.is_file() or not (level or f.suffix.lower() in DATA):
            continue
        if rel.parts[0] in MAKERS or any(p.startswith(".") or p == "__pycache__" for p in rel.parts):
            continue
        if not f.resolve().is_relative_to(inside):
            continue  # (a link to a file elsewhere: not this game's)
        out[rel.as_posix()] = f
    return out


def named_files(look: dict) -> list[tuple[str, str]]:
    """(file, where look.json names it): pictures, sound files, the font, the icon."""
    out = []

    def walk(v, where):
        if isinstance(v, dict):
            for k, x in v.items():
                if k in ("image", "file") and isinstance(x, str):
                    out.append((x, f"{where}.{k}" if where else k))
                else:
                    walk(x, f"{where}.{k}" if where else k)
        elif isinstance(v, list):
            for i, x in enumerate(v):
                walk(x, f"{where}[{i}]")

    # (only where the window reads a file name: a menu's command may have a field called "file")
    walk({k: look.get(k) for k in ("tiles", "kinds", "sounds", "music")}, "")
    if isinstance(look.get("font"), str):
        out.append((look["font"], "font"))
    if isinstance((look.get("export") or {}).get("icon"), str):
        out.append((look["export"]["icon"], "export.icon"))
    return out


def menu_levels(look: dict) -> list[str]:
    """The levels a menu item goes to ("do": "level:NAME")."""
    out = []
    for menu in (look.get("menus") or {}).values() if isinstance(look.get("menus"), dict) else []:
        for item in (menu.get("items") or []) if isinstance(menu, dict) else []:
            do = item.get("do") if isinstance(item, dict) else None
            if isinstance(do, str) and do.startswith("level:") and do[6:] not in out:
                out.append(do[6:])
    return out


def level_name(name) -> bool:
    """May a level be called this? As the window has it (plain_name in native/dive_play/src/look.rs):
    what a file can be called on every system, with spaces and dots only inside the name."""
    return (isinstance(name, str) and 0 < len(name) <= 100 and name == name.strip(" .")
            and not any(c in '/\\:*?"<>|' or unicodedata.category(c) == "Cc" for c in name))


def other_case(path: str, files) -> str:
    """What to add to "this file is not there" when one is that differs in upper and lower case
    only: Windows opens it all the same, the names in a pack are exact."""
    f = next((f for f in files if f.lower() == path.lower()), None)
    return f"; the file is named {f}, and in an exported game upper and lower case count" if f else ""


def find_level(game, name: str, files: dict[str, Path], home: Path) -> tuple[str, Path] | None:
    """(path in the pack, file) of a level by its name, looked for where the play window looks:
    the home folder's level folders first, then the game's own."""
    ext = game.config.get("level_ext", ".txt")
    if not level_name(name):
        raise ExportError(f"level {name!r}: a level's name, not a path (none of / \\ : * ? \" < > |, no space or dot at its ends, at most 100 characters)")
    for d in game.config.get("level_dirs", ("levels", "rooms")):
        f = home / d / f"{name}{ext}"
        if f.is_file():
            return f"levels/{name}{ext}", f
    own = f"levels/{name}{ext}"
    if own in files:
        return own, files[own]
    if ext and name.endswith(ext):
        raise ExportError(f"level {name!r}: a level's name, not a file ({name[:-len(ext)]!r})")
    return None


def looked_in(game, name: str, files: dict[str, Path], home: Path) -> str:
    """The folders a level was not found in, for a message."""
    dirs = ", ".join(str(home / d) for d in game.config.get("level_dirs", ("levels", "rooms")))
    return f"{dirs} or games/{game.name}/levels" + other_case(f"levels/{name}{game.config.get('level_ext', '.txt')}", files)


def start_level(game, look: dict, files: dict[str, Path], home: Path, level: str | None) -> tuple[str, Path]:
    """(path in the pack, file) of the level a player starts in."""
    ext = game.config.get("level_ext", ".txt")
    name = level or (look.get("export") or {}).get("level")
    if name is None:
        own = [p[len("levels/"):len(p) - len(ext)] for p in sorted(files)
               if p.lower().startswith("levels/") and p.endswith(ext) and p.count("/") == 1]
        if len(own) != 1:
            have = ", ".join(own) or f"none in games/{game.name}/levels"
            raise ExportError(f"which level does a player start in? Set look.json export.level (or --level). Levels: {have}")
        name = own[0]
    found = find_level(game, name, files, home)
    if found is None:
        raise ExportError(f"no level {name!r} in {looked_in(game, name, files, home)}")
    return found


def pack(files: dict[str, bytes]) -> bytes:
    """The pack pack.rs reads: MAGIC + zlib(for each file: u32 path length, path, u64 length, bytes)."""
    raw = bytearray()
    for path in sorted(files):
        name = path.encode("utf-8")
        raw += struct.pack("<I", len(name)) + name + struct.pack("<Q", len(files[path])) + files[path]
    return MAGIC + zlib.compress(bytes(raw), 9)


def file_name(name: str, fallback: str) -> str:
    """A name any file system takes."""
    s = re.sub(r'[\\/:*?"<>|\x00-\x1f]', "", name).strip(" .")
    return s or fallback


def commit(root: Path) -> dict:
    """The commit the export was made from, and whether the files differed from it."""
    try:
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=root, capture_output=True, text=True, timeout=20)
        dirty = subprocess.run(["git", "status", "--porcelain"], cwd=root, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return {}
    if head.returncode != 0:
        return {}
    return {"commit": head.stdout.strip(), "uncommitted_changes": bool(dirty.stdout.strip())}


def _crate_can_export(game, root: Path) -> None:
    """A crate made before M5 has no `export` feature: say what to add, before cargo says less."""
    import tomllib
    crate = root / game.config["rust"]["dir"]
    try:
        feats = tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8")).get("features") or {}
        play_rs = (crate / "src" / "play.rs").read_text(encoding="utf-8") if (crate / "src" / "play.rs").is_file() else ""
    except (OSError, ValueError) as e:
        raise ExportError(f"{crate}: {e}") from None
    if "play" not in feats or not play_rs:      # (the two lines below alone would leave a manifest that cargo cannot read)
        raise ExportError(
            f"{crate.relative_to(root).as_posix()} cannot be exported yet: it has no game window of its own. Do as in native/games/swarm: "
            "in Cargo.toml the dependency `dive_play`, the features `play` and `export` and both [[bin]] parts, and src/play.rs")
    if "export" not in feats or "play!" not in play_rs:
        raise ExportError(
            f"{crate.relative_to(root).as_posix()} cannot be exported yet (a crate made before exporting existed). "
            'Add `export = ["play"]` to [features] in its Cargo.toml, and make src/play.rs these two lines: '
            '`#![cfg_attr(all(feature = "export", windows), windows_subsystem = "windows")]` and '
            "`dive_play::play!(<crate>::<GameType>);` (native/games/swarm shows both)")


def _object(f: Path) -> dict:
    """A file of the game's that holds a JSON object."""
    try:
        v = json.loads(f.read_text(encoding="utf-8-sig"))   # (some editors put a mark before the text)
    except ValueError as e:
        raise ExportError(f"{f.name}: {e}") from None
    if not isinstance(v, dict):
        raise ExportError(f"{f.name}: an object in braces, not {v!r:.40}")
    return v


def gather(game, home: Path, level: str | None = None, root: Path = remote.ROOT, code_root: Path = remote.ROOT) -> tuple[dict[str, bytes], dict]:
    """The pack's files and the manifest (export.json in the pack). Raises ExportError with what
    to fix: everything that can be wrong is found here, before the build."""
    if not game.config.get("rust"):
        raise ExportError(f"{game.name} has no Rust crate: only a game with Rust rules can be exported")
    if remote.backend(game) != "rust":
        # (the build id would leave the Rust sources out, and every report of a player would replay as "another build")
        raise ExportError("DIVE_BACKEND=python is set: an exported game runs the Rust rules. Unset it and export again")
    _crate_can_export(game, code_root)
    folder = game_dir(game, root)
    look_file = folder / "look.json"
    if not look_file.is_file():
        raise ExportError(f"games/{game.name}/look.json is missing: the game window needs it")
    look = L.spoken(_object(look_file))   # (a name in two languages: the one being spoken)
    exp = look.get("export") or {}
    if not isinstance(exp, dict):
        raise ExportError('look.json: "export" is an object ({"name": ..., "id": ...})')
    for k in ("id", "name", "level", "icon"):
        if k in exp and not (isinstance(exp[k], str) and exp[k]):
            raise ExportError(f"look.json export.{k}: a text, not {exp[k]!r}")
    paths = data_files(folder, game.config.get("level_ext", ".txt"))
    if "tune.json" in paths:    # (the exported game would run without what a person set by hand, and not say so)
        _object(paths["tune.json"])
    for taken in ("export.json", "NOTICES.txt"):
        if taken in paths:
            # (the export writes both into the pack: the maker's would vanish without a word)
            raise ExportError(f"games/{game.name}/{taken}: the export makes a file of this name. "
                              + ("Credits go in NOTICES.md: they are put first in the notices" if taken == "NOTICES.txt" else "Give it another name"))
    lv_name, lv_file = start_level(game, look, paths, home, level)
    paths[lv_name] = lv_file
    for name in menu_levels(look):
        found = find_level(game, name, paths, home)
        if found is None:
            raise ExportError(f"look.json: a menu goes to level {name!r}, which is not in {looked_in(game, name, paths, home)}")
        paths[found[0]] = found[1]
    gid = exp.get("id") or game.name
    if not ID.fullmatch(gid):
        raise ExportError(f"look.json export.id {gid!r}: letters, digits, '-' and '_' only (it names the player's data folder)")
    named = [(name, where, Path(name).as_posix().lstrip("./")) for name, where in named_files(look)]
    missing = [f"{name} ({where}{other_case(path, paths)})" for name, where, path in named if path not in paths]
    if missing:
        raise ExportError("look.json names files that are not in the game folder (or are not data files): " + ", ".join(missing))
    name = exp.get("name") or look.get("title") or game.name
    if not isinstance(name, str):
        raise ExportError(f"look.json title: a text, not {name!r}")
    manifest = {"game": game.name, "id": gid, "name": name, "level": lv_name, "build_id": recorder.build_id(game)}
    files = {p: f.read_bytes() for p, f in paths.items()}
    files["export.json"] = json.dumps(manifest, ensure_ascii=False, sort_keys=True).encode("utf-8")
    return files, manifest


def _load(game_name: str):
    if not isinstance(game_name, str) or not re.fullmatch(r"[A-Za-z0-9_]+", game_name):
        raise ExportError(f"no game {game_name!r}")
    try:
        return schema.load_game(game_name)
    except schema.LoadError as e:     # (by its module: a gateway may have read that anew)
        raise ExportError(str(e)) from None
    except ImportError as e:    # (something the game imports)
        raise ExportError(f"{game_name} does not load: {e}") from None


def _no_local_paths(root: Path, target: Path) -> dict[str, str]:
    """rustc writes the full path of every source file into the binary (where a panic was). Those
    paths have this machine's account name in them, and the binary goes to players: each folder
    they start with is given a plain name instead."""
    home = Path.home()
    cargo_home = Path(os.environ.get("CARGO_HOME") or home / ".cargo")
    rustup_home = Path(os.environ.get("RUSTUP_HOME") or home / ".rustup")
    # (the last that fits is the one rustc takes: the widest first)
    maps = [(home, "home"), (rustup_home, "rustup"), (cargo_home, "cargo"), (target, "target"), (root, "dive")]
    flags = os.environ.get("CARGO_ENCODED_RUSTFLAGS", "").split("\x1f") if os.environ.get("CARGO_ENCODED_RUSTFLAGS") else os.environ.get("RUSTFLAGS", "").split()
    flags += [f"--remap-path-prefix={p}={to}" for p, to in maps]
    return {"CARGO_ENCODED_RUSTFLAGS": "\x1f".join(f for f in flags if f)}


def local_paths(exe: Path) -> int:
    """How often this machine's home folder is written in the file as the start of a path (0 is what
    a player should get). (As the start: an administrator's home on Linux is one short word,
    and those letters are also inside other words of a program. A longer one counts whatever stands
    before it: rustc sets the texts of a program side by side, with nothing between them.)"""
    data = exe.read_bytes()
    home = str(Path.home())
    start = rb"(?<![\w/.\\-])" if len(Path(home).parts) < 3 else b""
    n = 0
    for h in {home, home.replace("\\", "/")}:
        n += len(re.findall(start + re.escape(h.encode("utf-8")) + rb"[/\\]", data))
        n += sum(data.count((h + sep).encode("utf-16-le")) for sep in "/\\")
    return n


class OneAtATime:
    """One at a time on this machine. (Two exports of a package would share the pack file and cargo's
    output, and one could get the other's files.) wait=False: OSError while another is at work."""

    def __init__(self, file: Path, wait: bool = True):
        self.file, self.wait = file, wait

    def __enter__(self):
        self.f = open(self.file, "a+b")
        try:
            self._lock()
        except OSError:
            self.f.close()
            raise
        return self

    def _lock(self) -> None:
        if sys.platform == "win32":
            import msvcrt
            import time
            while True:  # (msvcrt's own waiting lock gives up after ten seconds)
                try:
                    self.f.seek(0)
                    return msvcrt.locking(self.f.fileno(), msvcrt.LK_NBLCK, 1)
                except OSError:
                    if not self.wait:
                        raise
                    time.sleep(0.5)
        import fcntl
        fcntl.flock(self.f, fcntl.LOCK_EX if self.wait else fcntl.LOCK_EX | fcntl.LOCK_NB)

    def __exit__(self, *exc):
        self.f.close()  # (closing lets the lock go, as the end of the process would)


def _made_before(dest: Path) -> dict:
    """The record of the export that lies in the folder ({}: none)."""
    try:
        r = json.loads((dest / "export.json").read_text(encoding="utf-8"))
        return r if isinstance(r, dict) else {}
    except (OSError, ValueError):
        return {}


def _make_room(exe: Path, manifest: dict) -> None:
    """The folder the executable goes to is not another game's, is there, and can be written in. (Looked at before
    the build, which takes minutes.)"""
    before = _made_before(exe.parent).get("game")
    if before not in (None, manifest["game"]):
        raise ExportError(f"look.json export.id {manifest['id']!r}: the game {before!r} has the same one, and its export is in {exe.parent}. "
                          "The two would share that folder and what their players keep: give one of them another id "
                          f"(if {before!r} is what this game was called before, delete that folder)")
    empty = remote.aside(exe)
    try:
        exe.parent.mkdir(parents=True, exist_ok=True)
        empty.write_bytes(b"")
        empty.unlink()
    except OSError as e:
        raise ExportError(f"the game cannot be written to {exe.parent}: {e}") from None


def export(game_name: str, level: str | None = None, out: Path | None = None, home: Path | None = None,
           root: Path = remote.ROOT, log=lambda s: None, data_root: Path | None = None, play: Path | None = None) -> dict:
    """Export the game; returns the record also written as export.json beside the executable.
    data_root (tests): the game folder is taken from under it instead of the repository.
    play: a file of inputs the executable is played with as well (see `played`)."""
    game = _load(game_name)
    home = (home or Path(os.environ.get("DIVE_HOME", "."))).resolve()
    files, manifest = gather(game, home, level, data_root or root, root)
    dest = (out or home / "dist").resolve() / manifest["id"]
    exe = dest / (file_name(manifest["name"], game.name) + (".exe" if sys.platform == "win32" else ""))
    _make_room(exe, manifest)
    from dive import notices
    pkg = game.config["rust"]["package"]
    log(f"packing {len(files)} files")
    try:
        files["NOTICES.txt"] = notices.text(game, root, data_root or root).encode("utf-8")
    except notices.NoticeError as e:
        raise ExportError(f"notices: {e}") from None
    blob = pack(files)
    target = remote._target(root)
    pack_file = target / "packs" / f"{pkg}.pack"
    pack_file.parent.mkdir(parents=True, exist_ok=True)
    profile = os.environ.get("DIVE_EXPORT_PROFILE") or PROFILE  # (tests: the window's profile, built already)
    env = {"DIVE_PACK": str(pack_file)}
    if profile == PROFILE:
        env.update(_no_local_paths(root, target))
    with OneAtATime(pack_file.with_suffix(".lock")):
        # (written only when it differs: cargo rebuilds the binary when the file is newer)
        if not pack_file.is_file() or pack_file.read_bytes() != blob:
            pack_file.write_bytes(blob)
        log("building (a first export builds every crate, which takes several minutes; later ones are quick)")
        try:
            built = remote._cargo_build(pkg, ["--features", "export", "--bin", f"{pkg}-play"], f"{pkg}-play", root,
                                        remote.source_hash(game, root), profile=profile, env_extra=env, timeout=BUILD_S)
        except remote.BuildError as e:
            raise ExportError(str(e)) from None
        # checked before it takes the place of the last export: a failed one leaves that as it was
        log("checking the executable")
        checked = check(built)
        run = played(built, play) if play else None
        try:
            remote.copy_program(built, exe)
        except OSError as e:
            running = " (is the game running? close it and export again)" if isinstance(e, PermissionError) else ""
            raise ExportError(f"{exe}: {e}{running}") from None
    try:
        # (the name changed since the last export: its executable is not this record's. For Windows Mygame.exe
        # and MyGame.exe are one file)
        old = dest / _made_before(dest).get("exe", exe.name)
        if old.parent == dest and not os.path.samefile(old, exe):
            old.unlink()
    except (OSError, TypeError):
        pass
    data = exe.read_bytes()
    record = {**manifest, **commit(root), "platform": checked.get("platform"), "exe": exe.name,
              "exe_bytes": len(data), "exe_sha256": hashlib.sha256(data).hexdigest(),
              "pack_bytes": len(blob), "check": {k: checked[k] for k in ("tick", "hash") if k in checked},
              "local_paths": local_paths(exe), **({"played": run} if run else {}),
              "files": [[p, len(b)] for p, b in sorted(files.items())]}
    (dest / "export.json").write_text(json.dumps(record, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    (dest / "NOTICES.txt").write_bytes(files["NOTICES.txt"])
    if record["local_paths"]:
        log(f"note: the executable names this machine's home folder {record['local_paths']} times (source file paths)")
    return {**record, "path": str(exe), "folder": str(dest)}


def check(exe: Path, ticks: int = CHECK_TICKS) -> dict:
    """Run the executable's own check (no window): its files are read, look.json is read, the
    start level is played for some ticks. Raises ExportError with what it said."""
    try:
        r = subprocess.run([str(exe), "--check", str(ticks)], capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=180)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise ExportError(f"the exported game did not run: {e}") from None
    line = (r.stdout.strip().splitlines() or [""])[-1]
    try:
        v = json.loads(line)
    except ValueError:
        raise ExportError(f"the exported game failed its check: {(r.stderr or r.stdout).strip()[-600:] or 'no output'}") from None
    if not v.get("ok"):
        raise ExportError(f"the exported game failed its check: {v.get('error')}")
    return v


def played(exe: Path, inputs: Path, ticks: int = PLAY_TICKS) -> dict:
    """Play the executable without a window on a file of inputs ([{"tick", "cmd"}]) and return
    what the recording comes to: {"inputs", "ticks", "hashes" (how many), "digest" (of every state
    hash)}. The same game and inputs give the same digest on another OS when the game's rules are
    integer ones (release criterion G6); CI compares them."""
    import tempfile
    with tempfile.TemporaryDirectory() as tmp:
        rep = Path(tmp) / "played.json"
        try:
            r = subprocess.run([str(exe), "--headless", "--inputs", str(inputs), "--ticks", str(ticks), "--report", str(rep), "--home", tmp],
                               capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
            report = json.loads(rep.read_text(encoding="utf-8"))
        except (OSError, ValueError, subprocess.TimeoutExpired) as e:
            raise ExportError(f"the exported game did not play {inputs}: {e}") from None
        if r.returncode != 0:
            raise ExportError(f"the exported game did not play {inputs}: {r.stderr.strip()[-400:]}")
    hashes = report.get("state_hashes") or []
    return {"inputs": hashlib.sha256(inputs.read_bytes().replace(b"\r\n", b"\n")).hexdigest()[:16], "ticks": ticks, "hashes": len(hashes),
            "digest": hashlib.sha256(json.dumps(hashes, separators=(",", ":")).encode()).hexdigest()[:16]}


# ------------------------------------------------------------------ one export at a time, for the gateway
_jobs: dict[str, dict] = {}
_jobs_lock = threading.Lock()


def fingerprint(game_name: str, level: str | None, home: Path) -> tuple[str, str]:
    """What an export started now would be made of: ("files", their digest), or ("error", why not)."""
    try:
        files, _ = gather(_load(game_name), Path(home).resolve(), level)
    except ExportError as e:
        return "error", str(e)
    h = hashlib.sha256()
    for p in sorted(files):
        h.update(p.encode("utf-8") + b"\0" + hashlib.sha256(files[p]).digest())
    return "files", h.hexdigest()


def job(game_name: str, level: str | None, home: Path, wait_s: float) -> dict:
    """Start the export in the background, or join the one under way, and wait up to `wait_s`
    for it: a build takes minutes and a tool call should not. {"state": "building" | "done" |
    "failed", ...}. A finished one is told once, and only while it is still what an export would
    make: after a change to the game (or with another level asked) the call starts a new one."""
    with _jobs_lock:
        j = _jobs.get(game_name)
        if j is not None and j["done"].is_set() and (j["level"] != level or j["print"] != fingerprint(game_name, level, home)):
            j = None  # (finished some time ago and nobody asked; the game is not what it was)
        if j is None:
            j = _jobs[game_name] = {"done": threading.Event(), "steps": [], "result": None, "error": None, "level": level, "print": None}

            def run(j=j):
                try:
                    j["print"] = fingerprint(game_name, level, home)
                    j["result"] = export(game_name, level, home=home, log=j["steps"].append)
                except ExportError as e:
                    j["error"] = str(e)
                except Exception as e:  # noqa: BLE001  (a thread: the caller must hear of it)
                    j["error"] = f"{type(e).__name__}: {e}"
                finally:
                    j["done"].set()

            threading.Thread(target=run, daemon=True).start()
    if not j["done"].wait(max(0.0, wait_s)):
        out = {"state": "building", "step": (j["steps"] or ["starting"])[-1]}
        if j["level"] != level:
            out["note"] = f"an export with level {j['level']!r} is under way; ask again when it has ended"
        return out
    with _jobs_lock:
        if _jobs.get(game_name) is j:
            del _jobs[game_name]
    if j["error"]:
        return {"state": "failed", "error": j["error"]}
    return {"state": "done", **j["result"]}


def main(prog: str | None = None) -> None:
    ap = argparse.ArgumentParser(prog, description="Export a game as one executable for players.")
    ap.add_argument("game")
    ap.add_argument("--level", help="the level a player starts in (default: look.json export.level, or the only level)")
    ap.add_argument("--out", type=Path, help="where the game's folder goes (default: $DIVE_HOME/dist)")
    ap.add_argument("--play", type=Path, metavar="INPUTS", help="also play the executable on this file of inputs, no window; "
                    "export.json gets what the recording comes to (for comparing two systems)")
    a = ap.parse_args()
    # (a level or a game named in a language this console cannot write: the export is made all the same)
    sys.stdout.reconfigure(errors="backslashreplace")
    if sys.stderr.isatty():
        os.environ.setdefault("DIVE_BUILD_SHOW", "1")   # (cargo's progress, for whoever waits)
    try:
        r = export(a.game, a.level, a.out, log=lambda s: print(s, flush=True), play=a.play)
    except (ExportError, OSError) as e:     # (a disk that is full by now says so itself)
        print(f"error: {e}", file=sys.stderr)
        raise SystemExit(1) from None
    mb = r["exe_bytes"] / 1e6
    print(f"{r['path']}  ({mb:.1f} MB, {len(r['files'])} files inside, starts in {r['level']})")
    if r.get("uncommitted_changes"):
        print("note: there were uncommitted changes. A player's report replays on exactly these sources: commit them.")


if __name__ == "__main__":
    main()
