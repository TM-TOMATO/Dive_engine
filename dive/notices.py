"""The notices of what is inside an exported game (M5-4).

An exported executable holds the engine, a few hundred Rust crates and egui's own fonts. Nearly
all their licences ask that the copyright notice and the licence text go along with a copy. This
gathers them: which crates the game's window binary is really built from (`cargo tree`, for this
OS), and the licence files in each crate's package (in cargo's registry, where the build put it).

The game's own pictures, sounds and fonts are the maker's to credit: games/<game>/NOTICES.md, when
there is one, goes first."""

import hashlib
import os
import re
import shutil
import subprocess
from pathlib import Path

from dive import remote

# a crate package's licence and notice files (also one folder down: egui's fonts keep theirs there)
LICENCE_FILE = re.compile(r"(licen[sc]e|copying|notice|unlicense|copyright|ofl|ufl)", re.I)
TEXT_EXT = {"", ".txt", ".md", ".mit", ".apache", ".apache2", ".bsd", ".zlib", ".isc", ".mpl"}
LICENCE_NAME = re.compile(r"(licen[sc]e|copying|notice|unlicense|copyright)", re.I)  # (what the name starts with)
NOT_TEXT = {".rs", ".py", ".toml", ".json", ".html", ".js", ".css", ".png", ".svg", ".yml", ".yaml", ".sh", ".c", ".h", ".lock"}
MOST = 200_000  # (bytes: a licence text, not something else with "license" in its name)


class NoticeError(RuntimeError):
    pass


def _cargo(args: list[str], root: Path) -> str:
    env = dict(os.environ)
    env["PATH"] = str(Path.home() / ".cargo" / "bin") + os.pathsep + env.get("PATH", "")
    cargo = shutil.which("cargo", path=env["PATH"])
    if cargo is None:
        raise NoticeError("cargo not found")
    try:
        r = subprocess.run([cargo, *args], cwd=root / "native", env=env, capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=300)
    except subprocess.TimeoutExpired:
        raise NoticeError(f"cargo {args[0]} did not finish") from None
    if r.returncode != 0:
        raise NoticeError(f"cargo {args[0]}: {r.stderr.strip()[-400:]}")
    return r.stdout


def crates(pkg: str, root: Path = remote.ROOT) -> list[dict]:
    """The crates from crates.io that `<pkg>-play --features export` is built from on this OS:
    [{"name", "version", "license", "repository", "dir"}], by name. The workspace's own crates
    (the engine, the game) are not in it. "dir" is the package's folder in cargo's registry (the
    build put it there), or None."""
    # (cargo tree alone: `cargo metadata` would fetch the crates of every other OS as well. Not --locked: a new game that was
    # never built is not in Cargo.lock yet, and the build that follows adds it all the same)
    tree = _cargo(["tree", "-p", pkg, "--features", "export", "-e", "normal", "--prefix", "none",
                   "--format", "{p}\t{l}\t{r}"], root)
    cargo_home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    sources = [d for d in (cargo_home / "registry" / "src").glob("*") if d.is_dir()]
    out = {}
    for line in tree.splitlines():
        p, _, rest = line.strip().partition("\t")
        m = re.fullmatch(r"(\S+) v(\S+)( \(proc-macro\))?( \(\*\))?", p)  # (a path after it: one of the workspace's own)
        if not m:
            continue
        name, version = m.group(1), m.group(2)
        lic, _, repo = rest.partition("\t")
        folder = next((d / f"{name}-{version}" for d in sources if (d / f"{name}-{version}").is_dir()), None)
        out[(name, version)] = {"name": name, "version": version, "license": lic.strip(), "repository": repo.replace("(*)", "").strip(), "dir": folder}
    return [out[k] for k in sorted(out)]


def licence_files(folder: Path | None) -> list[Path]:
    if folder is None:
        return []
    found = []
    for f in sorted(list(folder.iterdir()) + [g for d in folder.iterdir() if d.is_dir() and d.name in ("fonts", "licenses", "LICENSES", "license")
                                              for g in d.iterdir()]):
        if not f.is_file() or f.stat().st_size > MOST:
            continue
        # (LICENSE-MIT, license-apache-2.0, COPYING.md: by its name; a text, not a source file)
        named = LICENCE_NAME.match(f.name) and f.suffix.lower() not in NOT_TEXT
        if named or (LICENCE_FILE.search(f.stem) and f.suffix.lower() in TEXT_EXT):
            found.append(f)
        elif f.suffix.lower() == ".txt" and f.parent.name == "fonts":
            found.append(f)  # (egui's fonts: Hack-Regular.txt and the like are their licences)
    return found


def _norm(text: str) -> str:
    return re.sub(r"\s+", " ", text).strip()


def text(game, root: Path = remote.ROOT, data_root: Path | None = None) -> str:
    """The whole notice, as plain text. data_root: where games/<game>/NOTICES.md is looked for
    (default: root)."""
    pkg = game.config["rust"]["package"]
    out = [f"{game.name}: third-party notices", ""]
    own = (data_root or root) / "games" / game.name / "NOTICES.md"
    if own.is_file():
        try:
            out += [own.read_text(encoding="utf-8-sig").strip(), ""]
        except UnicodeDecodeError as e:     # (credits with holes in them would go to the players, and nobody would be told)
            raise NoticeError(f"games/{game.name}/NOTICES.md: not UTF-8 text (byte {e.start + 1}): save the file as UTF-8") from None
    out += ["This game is made with Dive Engine, which is licensed under either the MIT license or the",
            "Apache License, Version 2.0, at your option (both texts are below). The engine asks nothing of a",
            "game made with it. The game's executable contains the engine and the software below.", "",
            "It also contains the Rust standard library (Copyright (c) The Rust Project Contributors), under",
            "the same two licences: https://www.rust-lang.org/policies/licenses", ""]
    engine = [(n, (root / n).read_text(encoding="utf-8").strip()) for n in ("LICENSE-MIT", "LICENSE-APACHE") if (root / n).is_file()]
    texts: dict[str, tuple[str, list[str]]] = {}  # digest of the text -> (text, who uses it)
    none = []
    lines = []
    crates_ = crates(pkg, root)
    for c in crates_:
        who = f"{c['name']} {c['version']}"
        lines.append(f"  {who}  [{c['license'] or 'see its files'}]" + (f"  {c['repository']}" if c["repository"] else ""))
        files = licence_files(c["dir"])
        if not files:
            none.append(who)
        for f in files:
            t = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            key = hashlib.sha256(_norm(t).encode()).hexdigest()
            texts.setdefault(key, (t, []))[1].append(who if f.parent == c["dir"] else f"{who} ({f.name})")
    out += [f"== Rust crates ({len(lines)}) ==", "", "name, version, [licence], where its source is", ""] + lines + [""]
    if none:
        out += ["These packages carry no licence file of their own. The licence named above applies to each; its",
                "standard text is at https://spdx.org/licenses/ under that name, and the package's own notices are",
                "at the address above:", "  " + ", ".join(none), ""]
    mpl = [f"{c['name']} {c['version']}" for c in crates_ if "MPL" in c["license"]]
    if mpl:
        out += ["Under the Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/), unchanged; the source code of",
                "each is at the address given for it above:", "  " + ", ".join(mpl), ""]
    out += ["== Licence texts ==", ""]
    for name, t in engine:
        key = hashlib.sha256(_norm(t).encode()).hexdigest()
        texts.setdefault(key, (t, []))[1].insert(0, f"Dive Engine ({name})")
    for t, users in sorted(texts.values(), key=lambda v: (-len(v[1]), v[1][0])):
        out += ["-" * 78, "For: " + ", ".join(users), "-" * 78, "", t, ""]
    return "\n".join(out) + "\n"
