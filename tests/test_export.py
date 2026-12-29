"""Exporting a game as one executable (dive/export.py, docs/dev/exporting.md): what goes into the
pack, what is refused before the build, and the exported game itself: it runs from an empty
folder with nothing beside it, keeps what the player makes in the folder it is told, and files a
report the gateway replays."""

from __future__ import annotations

import json
import os
import shutil
import struct
import subprocess
import sys
import time
import tomllib
import zlib
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_swarm import ROOT, _pixels  # noqa: E402

sys.path.insert(0, str(ROOT))
from dive import cli, export, load_game, notices  # noqa: E402

needs_rust = pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                                reason="needs the Rust toolchain")
needs_window = pytest.mark.skipif(os.name != "nt" and not os.environ.get("DISPLAY"), reason="needs a display")


def unpack(blob: bytes) -> dict[str, bytes]:
    assert blob.startswith(export.MAGIC)
    raw, at, out = zlib.decompress(blob[len(export.MAGIC):]), 0, {}
    while at < len(raw):
        (n,) = struct.unpack_from("<I", raw, at)
        name = raw[at + 4:at + 4 + n].decode()
        (m,) = struct.unpack_from("<Q", raw, at + 4 + n)
        out[name] = raw[at + 12 + n:at + 12 + n + m]
        at += 12 + n + m
    return out


@pytest.fixture
def tree(tmp_path):
    """A copy of Swarm's folder under a root of its own, with what a real game folder gathers.
    (The copies here leave out a tune.json the maker's own window wrote on this PC.)"""
    d = tmp_path / "games" / "swarm"
    shutil.copytree(ROOT / "games" / "swarm", d, ignore=shutil.ignore_patterns("__pycache__", "tune.json"))
    (d / "direction.md").write_text("어둡게", encoding="utf-8")
    (d / "direction").mkdir()
    (d / "direction" / "ref.png").write_bytes(b"png")
    (d / "docs").mkdir()
    (d / "docs" / "notes.txt").write_text("x", encoding="utf-8")
    (d / "sprites").mkdir()
    (d / "sprites" / "ship.png").write_bytes(b"png")
    (d / "sprites" / "ship.pixels").write_text("..", encoding="utf-8")
    (d / ".cache.json").write_text("{}", encoding="utf-8")
    (d / "tune.json").write_text('{"dark": 30}', encoding="utf-8")
    return tmp_path


def look_of(tree: Path) -> dict:
    return json.loads((tree / "games" / "swarm" / "look.json").read_text(encoding="utf-8"))


def set_look(tree: Path, look: dict) -> None:
    (tree / "games" / "swarm" / "look.json").write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")


def test_the_pack_holds_the_games_data_and_nothing_of_the_makers(tree):
    game = load_game("swarm")
    files, manifest = export.gather(game, tree, root=tree)
    assert set(files) == {"look.json", "tune.json", "levels/arena_1.json", "sprites/ship.png", "export.json"}
    assert manifest == {"game": "swarm", "id": "swarm", "name": look_of(tree).get("title") or "swarm", "level": "levels/arena_1.json",
                        "build_id": manifest["build_id"]} and len(manifest["build_id"]) == 12
    assert json.loads(files["export.json"]) == manifest
    # the pack is the files, whole, and the same bytes for the same files
    blob = export.pack(files)
    assert unpack(blob) == files and export.pack(dict(reversed(list(files.items())))) == blob


def test_a_crate_that_cannot_be_exported_yet_is_told_what_it_lacks(tmp_path):
    """One without a window of its own (Hop3d) was answered with an Errno. The two lines that an older crate needs
    would not do there: with `export = ["play"]` and no `play` cargo reads no manifest of the workspace any more."""
    game, crate = load_game("swarm"), tmp_path / "native" / "games" / "swarm"
    (crate / "src").mkdir(parents=True)
    window, both = '[features]\nplay = ["dep:dive_play"]\n', '[features]\nplay = ["dep:dive_play"]\nexport = ["play"]\n'
    for features, play_rs, lacks in (("", None, "no game window of its own"), (both, None, "no game window of its own"),
                                     (window, "fn main() {}\n", 'Add `export = ["play"]`'), (both, "fn main() {}\n", "`dive_play::play!"),
                                     (both, "dive_play::play!(swarm::Swarm);\n", None)):
        (crate / "Cargo.toml").write_text('[package]\nname = "swarm"\n' + features, encoding="utf-8")
        if play_rs:
            (crate / "src" / "play.rs").write_text(play_rs, encoding="utf-8")
        try:
            export._crate_can_export(game, tmp_path)
            said = None
        except export.ExportError as e:
            said = str(e)
        assert (lacks in said and "native/games/swarm cannot be exported yet" in said) if lacks else said is None, (features, play_rs, said)


def test_what_is_wrong_is_said_before_the_build(tree):
    game = load_game("swarm")
    lv = tree / "games" / "swarm" / "levels"
    shutil.copy(lv / "arena_1.json", lv / "arena_2.json")
    with pytest.raises(export.ExportError, match="which level does a player start in.*arena_1, arena_2"):
        export.gather(game, tree, root=tree)
    assert export.gather(game, tree, "arena_2", root=tree)[1]["level"] == "levels/arena_2.json"
    look = look_of(tree)
    set_look(tree, dict(look, export={"level": "arena_1", "name": "Swarm: Night", "id": "swarm-night"}))
    _, m = export.gather(game, tree, root=tree)
    assert (m["level"], m["name"], m["id"]) == ("levels/arena_1.json", "Swarm: Night", "swarm-night")
    assert export.file_name(m["name"], "swarm") == "Swarm Night" and export.file_name("???", "swarm") == "swarm"
    with pytest.raises(export.ExportError, match="no level 'cave'"):
        export.gather(game, tree, "cave", root=tree)
    # a level kept in the home folder's levels (as Tilerun's is) goes in too
    (tree / "levels").mkdir()
    shutil.copy(lv / "arena_1.json", tree / "levels" / "cave.json")
    files, m = export.gather(game, tree, "cave", root=tree)
    assert m["level"] == "levels/cave.json" and "levels/cave.json" in files
    # where a name is in both, the home folder's is the one played while making, so it is the one packed
    (tree / "levels" / "arena_2.json").write_text((lv / "arena_2.json").read_text(encoding="utf-8") + "\n", encoding="utf-8")
    files, _ = export.gather(game, tree, "arena_2", root=tree)
    assert files["levels/arena_2.json"] == (tree / "levels" / "arena_2.json").read_bytes() != (lv / "arena_2.json").read_bytes()
    # a level is asked for by its name: a path would put any file of this machine into the game
    for path in (str(lv / "arena_1.json"), "../arena_1", "arena_1.json"):
        with pytest.raises(export.ExportError, match="a level's name"):
            export.gather(game, tree, path, root=tree)
    # the levels a menu goes to are packed with the start level, and a missing one is said
    menus = {"pause": {"items": [{"text": "Cave", "do": "level:cave"}, {"text": "Save", "do": {"command": {"type": "save", "file": "slot1"}}}]}}
    set_look(tree, dict(look, export={"level": "arena_1"}, menus=menus))
    files, _ = export.gather(game, tree, root=tree)
    assert "levels/cave.json" in files, "and a command's field called 'file' is not a file of the game"
    menus["pause"]["items"][0]["do"] = "level:moon"
    set_look(tree, dict(look, export={"level": "arena_1"}, menus=menus))
    with pytest.raises(export.ExportError, match="a menu goes to level 'moon'"):
        export.gather(game, tree, root=tree)
    set_look(tree, dict(look, export={"level": "arena_1"}))
    # names the export itself writes into the pack
    (tree / "games" / "swarm" / "NOTICES.txt").write_text("credits", encoding="utf-8")
    with pytest.raises(export.ExportError, match="NOTICES.txt.*NOTICES.md"):
        export.gather(game, tree, root=tree)
    (tree / "games" / "swarm" / "NOTICES.txt").unlink()
    for bad in ({"id": ""}, {"id": 7}, {"name": ["x"]}, "swarm"):
        set_look(tree, dict(look, export=bad))
        with pytest.raises(export.ExportError, match="export"):
            export.gather(game, tree, root=tree)
    with pytest.raises(export.ExportError, match="no game"):
        export.export("no_such_game", home=tree)

    set_look(tree, dict(look, export={"id": "my game", "level": "arena_1"}))
    with pytest.raises(export.ExportError, match="export.id 'my game'"):
        export.gather(game, tree, root=tree)
    kinds = dict(look["kinds"])
    first = next(iter(kinds))
    kinds[first] = dict(kinds[first], sprite={"image": "sprites/gone.png"})
    set_look(tree, dict(look, kinds=kinds, font="fonts/a.ttf", export={"level": "arena_1", "icon": "icon.png"}))
    with pytest.raises(export.ExportError) as e:
        export.gather(game, tree, root=tree)
    assert all(s in str(e.value) for s in ("sprites/gone.png", f"kinds.{first}.sprite.image", "fonts/a.ttf (font)", "icon.png (export.icon)"))
    (tree / "games" / "swarm" / "look.json").write_text("{", encoding="utf-8")
    with pytest.raises(export.ExportError, match="look.json"):
        export.gather(game, tree, root=tree)


def test_a_games_levels_go_in_whatever_they_end_in_and_whatever_language_they_are_named_in(tree, monkeypatch):
    game = load_game("swarm")
    monkeypatch.setitem(game.config, "level_ext", ".story")
    monkeypatch.setitem(game.config, "level_dirs", ("chapters",))
    d = tree / "games" / "swarm"
    (d / "levels" / "1장.story").write_text("옛날에", encoding="utf-8")
    (d / "outline.story").write_text("the maker's own", encoding="utf-8")   # (no level: not in levels/)
    files, m = export.gather(game, tree, root=tree)
    assert m["level"] == "levels/1장.story" and files["levels/1장.story"].decode("utf-8") == "옛날에"
    assert set(files) == {"look.json", "tune.json", "levels/arena_1.json", "levels/1장.story", "sprites/ship.png", "export.json"}
    (d / "levels" / "level 2.story").write_text("끝", encoding="utf-8")
    with pytest.raises(export.ExportError, match="which level does a player start in.*Levels: 1장, level 2$"):
        export.gather(game, tree, root=tree)
    look = look_of(tree)
    menus = {"title": {"items": [{"text": "2", "do": "level:level 2"}, {"text": "?", "do": "level:3장"}]}}
    set_look(tree, dict(look, export={"level": "1장"}, menus=menus))
    with pytest.raises(export.ExportError) as e:
        export.gather(game, tree, root=tree)
    assert f"a menu goes to level '3장', which is not in {tree / 'chapters'} or games/swarm/levels" in str(e.value)
    (tree / "chapters").mkdir()
    (tree / "chapters" / "3장.story").write_text("셋", encoding="utf-8")
    assert {"levels/1장.story", "levels/level 2.story", "levels/3장.story"} <= set(export.gather(game, tree, root=tree)[0])


def test_the_name_of_a_level():
    for name in ("1장", "第一章", "Глава 1", "บทที่ 1", "कहानी", "level 1", "v1.2-b", "Boss (hard)", "it's over", "a..b", "1장...시작", "x" * 100):
        assert export.level_name(name), name
    for name in ("", "a/b", "a\\b", "../a", "..", ".a", "..a", "a.", "a..", " a", "a ", "C:a", "a*", "a?", 'a"', "a<b", "a>b", "a|b", "a\nb", "a\0", "x" * 101, 7):
        assert not export.level_name(name), name


def test_a_name_that_differs_from_the_files_in_case_only_is_an_error_that_shows_both(tree):
    """Windows opens it all the same, so the maker sees nothing wrong; the names in the pack are exact."""
    game, look = load_game("swarm"), look_of(tree)
    first = next(iter(look["kinds"]))
    set_look(tree, dict(look, kinds={first: dict(look["kinds"][first], sprite={"image": "Sprites/ship.png"})}, font="gone.ttf"))
    with pytest.raises(export.ExportError) as e:
        export.gather(game, tree, root=tree)
    assert f"Sprites/ship.png (kinds.{first}.sprite.image; the file is named sprites/ship.png, " in str(e.value) and "gone.ttf (font)" in str(e.value)
    for more in ({"export": {"level": "Arena_1"}}, {"menus": {"m": {"items": [{"text": "1", "do": "level:Arena_1"}]}}}):
        set_look(tree, dict(look, **more))
        with pytest.raises(export.ExportError, match="level 'Arena_1'.*the file is named levels/arena_1.json"):
            export.gather(game, tree, root=tree)


def test_only_the_makers_own_folders_at_the_top_stay_out(tree):
    d = tree / "games" / "swarm"
    for f in ("sprites/direction/left.png", "cards/docs/rules.txt", "cards/__pycache__/x.json", "cards/.old/y.json"):
        (d / f).parent.mkdir(parents=True)
        (d / f).write_bytes(b"x")
    files, _ = export.gather(load_game("swarm"), tree, root=tree)
    assert set(files) == {"look.json", "tune.json", "levels/arena_1.json", "sprites/ship.png", "sprites/direction/left.png",
                          "cards/docs/rules.txt", "export.json"}


def test_a_tune_json_that_does_not_read_is_no_export_without_its_values(tree):
    """The values a person set by hand: the exported game would run without them and not say so."""
    game, f = load_game("swarm"), tree / "games" / "swarm" / "tune.json"
    for broken in (b'{"dark": 30,}', b"<<<<<<< HEAD\n{}\n", b"[30]", bytes(40)):
        f.write_bytes(broken)
        with pytest.raises(export.ExportError, match="^tune.json: "):
            export.gather(game, tree, root=tree)
    f.write_bytes(b'\xef\xbb\xbf{"dark": 30}')     # (the mark some editors put before the text is no fault)
    assert "tune.json" in export.gather(game, tree, root=tree)[0]


@pytest.fixture
def quick(tmp_path, monkeypatch):
    """Exports without cargo: a small file is what it builds, and nothing is run. Gives the packages it was asked for."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    for name in ("swarm", "delve"):     # (their rules are at work before the stand-in comes)
        load_game(name)
    built, asked = tmp_path / "built", []
    built.write_bytes(b"MZ, a game")
    monkeypatch.setenv("DIVE_CARGO_TARGET", str(tmp_path / "target"))
    monkeypatch.setattr(export.remote, "_cargo_build", lambda pkg, *a, **k: asked.append(pkg) or built)
    monkeypatch.setattr(export, "check", lambda exe: {"platform": "this one", "tick": 600, "hash": "0" * 16})
    monkeypatch.setattr(notices, "text", lambda *a: "notices")
    return asked


def test_a_name_changed_in_its_capitals_only_keeps_its_executable(tree, quick):
    """(for Windows Mygame.exe and MyGame.exe are one file)"""
    for name in ("Mygame", "MyGame", "My Game"):
        set_look(tree, dict(look_of(tree), export={"name": name}))
        r = export.export("swarm", home=tree, data_root=tree)
        exe = Path(r["path"])
        assert exe.stem == name and exe.read_bytes() == b"MZ, a game"
        assert {f.name for f in exe.parent.iterdir()} == {exe.name, "export.json", "NOTICES.txt"}, "the one of the last name is gone"


def test_a_second_game_with_the_same_id_leaves_the_first_ones_export_alone(tree, quick):
    """(its look.json was begun from a copy of the first one's)"""
    set_look(tree, dict(look_of(tree), export={"id": "mine"}))
    first = export.export("swarm", home=tree, data_root=tree)
    d = tree / "games" / "delve"
    shutil.copytree(ROOT / "games" / "delve", d, ignore=shutil.ignore_patterns("__pycache__", "tune.json"))
    look = json.loads((d / "look.json").read_text(encoding="utf-8"))
    (d / "look.json").write_text(json.dumps(dict(look, export={"id": "mine", "level": "delve_1"})), encoding="utf-8")
    with pytest.raises(export.ExportError, match="export.id 'mine': the game 'swarm' has the same one"):
        export.export("delve", home=tree, data_root=tree)
    assert quick == [load_game("swarm").config["rust"]["package"]] and Path(first["path"]).is_file()


def test_a_place_the_game_cannot_be_written_to_is_told_before_the_build(tree, quick):
    (tree / "file").write_text("x", encoding="utf-8")
    look = look_of(tree)
    for out, name in ((tree / "file", "Swarm"), (tree / "out", "S" * 300)):
        set_look(tree, dict(look, export={"name": name}))
        with pytest.raises(export.ExportError, match="the game cannot be written to"):
            export.export("swarm", out=out, home=tree, data_root=tree)
    assert quick == []


def test_a_build_that_fails_leaves_nothing_where_the_game_would_go(tree, quick, monkeypatch):
    """(the folder is tried before the build, and is what a maker gives to players)"""
    def fails(*a, **k):
        raise export.remote.BuildError("Rust build failed")
    monkeypatch.setattr(export.remote, "_cargo_build", fails)
    with pytest.raises(export.ExportError, match="Rust build failed"):
        export.export("swarm", home=tree, data_root=tree)
    assert [f for f in (tree / "dist").rglob("*") if f.is_file()] == []


def test_an_executable_that_cannot_be_written_leaves_the_last_export_as_it_was(tree, quick, monkeypatch):
    exe = Path(export.export("swarm", home=tree, data_root=tree)["path"])
    last = {f.name: f.read_bytes() for f in exe.parent.iterdir()}

    def full(*a, **k):
        raise OSError(28, "No space left on device")

    def runs(*a, **k):
        raise PermissionError(13, "Access is denied")

    copies = [(shutil, "copy"), (shutil, "copyfile"), (shutil, "copyfileobj")]
    for places, fails, running in ((copies, full, False), ([(os, "replace")], runs, True)):
        with monkeypatch.context() as m:
            for module, name in places:
                m.setattr(module, name, fails)
            with pytest.raises(export.ExportError) as e:
                export.export("swarm", home=tree, data_root=tree)
        assert ("is the game running?" in str(e.value)) == running and str(exe) in str(e.value)
        assert {f.name: f.read_bytes() for f in exe.parent.iterdir()} == last


@pytest.mark.parametrize("home, said", [
    ("C:/Users/kim", b"needs a value\0intC:/Users/kim/.cargo/x.rs"),   # (rustc sets texts side by side, with nothing between them)
    ("/root", b"some/root/x.rs\0/root/.cargo/x.rs")])                  # (an administrator's: one short word, which is in others too)
def test_the_home_folder_is_counted_wherever_a_path_begins_with_it(tmp_path, monkeypatch, home, said):
    (tmp_path / "game").write_bytes(said)
    monkeypatch.setattr(export.Path, "home", lambda: Path(home))
    assert export.local_paths(tmp_path / "game") == 1


def test_what_the_system_refuses_is_told_without_a_traceback():
    code = ("import sys\nfrom dive import export\n"
            "def full(*a, **k):\n    raise OSError(28, 'No space left on device')\n"
            "export.export = full\nsys.argv = ['export', 'swarm']\nexport.main()")
    r = subprocess.run([sys.executable, "-c", code], cwd=ROOT, capture_output=True, text=True)
    assert r.returncode == 1 and r.stderr.startswith("error: ") and "No space left" in r.stderr and "Traceback" not in r.stderr, r.stderr[-800:]


def test_a_name_the_console_cannot_write_does_not_fail_an_export_that_is_made():
    code = ("import sys\nfrom dive import export\n"
            "export.export = lambda *a, **k: {'path': 'dist/x.exe', 'exe_bytes': 1000000, 'files': [], 'level': 'levels/1장.txt'}\n"
            "sys.argv = ['export', 'swarm']\nexport.main()")
    r = subprocess.run([sys.executable, "-c", code], cwd=ROOT, capture_output=True, text=True, env=dict(os.environ, PYTHONIOENCODING="ascii"))
    assert r.returncode == 0 and r"starts in levels/1\uc7a5.txt" in r.stdout, r.stderr[-800:]


@needs_rust
def test_a_new_game_that_was_never_built_is_in_no_other_games_way(tmp_path):
    """It is in native/Cargo.toml and not yet in Cargo.lock: the notices of another game's export stopped at that."""
    native = tmp_path / "native"
    shutil.copytree(ROOT / "native", native, ignore=shutil.ignore_patterns("target*"))
    shutil.copytree(native / "games" / "swarm", native / "games" / "reef")
    for f in (native / "games" / "reef").rglob("*"):
        if f.is_file():
            f.write_text(f.read_text(encoding="utf-8").replace("swarm", "reef"), encoding="utf-8")
    top = native / "Cargo.toml"
    top.write_text(top.read_text(encoding="utf-8").replace('"games/swarm"', '"games/swarm", "games/reef"'), encoding="utf-8")
    assert "reef" not in (native / "Cargo.lock").read_text(encoding="utf-8")
    theirs, new = ({c["name"] for c in notices.crates(g, tmp_path)} for g in ("swarm", "reef"))
    assert "eframe" in theirs and theirs == new


@needs_rust
def test_the_notices_name_every_crate_and_carry_their_licence_texts(tree):
    (tree / "games" / "swarm" / "NOTICES.md").write_text("Music: made for this game by its author.", encoding="utf-8")
    game = load_game("swarm")
    crates = notices.crates("swarm")
    names = {c["name"] for c in crates}
    assert {"eframe", "egui", "wgpu", "cpal", "symphonia", "serde_json"} <= names and len(crates) > 100
    assert not names & {"swarm", "dive_core", "dive_play"}, "the workspace's own crates are not third parties"
    t = notices.text(game, data_root=tree)
    assert t.index("Music: made for this game") < t.index("Dive Engine") < t.index("== Rust crates") < t.index("== Licence texts ==")
    for c in crates:
        assert f"  {c['name']} {c['version']}  [" in t
    # the texts themselves, once each however many crates share one; egui's fonts keep their own
    assert t.count("Apache License") >= 1 and "Permission is hereby granted, free of charge" in t
    assert "SIL OPEN FONT LICENSE" in t.upper() and "UBUNTU FONT LICENCE" in t.upper()
    assert "Mozilla Public License 2.0" in t and "symphonia" in t.split("Mozilla Public License 2.0")[1].split("\n\n")[0]
    assert len(t) < 2_000_000
    # credits in another encoding would go to the players with holes in them
    (tree / "games" / "swarm" / "NOTICES.md").write_bytes("음악: 홍길동".encode("cp949"))
    with pytest.raises(notices.NoticeError, match=r"games/swarm/NOTICES.md: not UTF-8 text \(byte 1\): save the file as UTF-8"):
        notices.text(game, data_root=tree)
    (tree / "games" / "swarm" / "NOTICES.md").write_bytes("음악: 홍길동".encode("utf-8-sig"))
    assert "\n음악: 홍길동\n" in notices.text(game, data_root=tree)


@needs_rust
def test_the_oldest_rust_the_doctor_takes_builds_every_crate_of_the_window():
    """A crate that is brought up to date may ask for a newer Rust."""
    asked = {f"{c['name']} {c['version']}": tomllib.loads((c["dir"] / "Cargo.toml").read_text(encoding="utf-8"))["package"].get("rust-version")
             for c in notices.crates("swarm") if c["dir"]}
    assert any(c.startswith("egui ") for c in asked)
    new = {c: v for c, v in asked.items() if v and tuple(map(int, v.split(".")[:2])) > cli.RUST}
    assert not new, f"cli.RUST and the row of both READMEs go up with {new}"


@pytest.fixture(scope="module")
def exported(tmp_path_factory):
    """Swarm, exported once for the tests below from a copy of its folder that turns on what only
    an exported game has (with the window build's own profile, so the crates built for the other
    window tests are used again)."""
    out = tmp_path_factory.mktemp("dist")
    data = tmp_path_factory.mktemp("data")
    d = data / "games" / "swarm"
    shutil.copytree(ROOT / "games" / "swarm", d, ignore=shutil.ignore_patterns("__pycache__", "tune.json"))
    look = json.loads((d / "look.json").read_text(encoding="utf-8"))
    look.update(export={"name": "Swarm: Night", "id": "swarm-night", "reports": True},
                texts={"report_ask": "What happened?"},
                menus={"pause": {"title": "Paused", "items": [{"text": "Go on", "do": "resume"}, {"text": "Sound", "do": "volume"},
                                                              {"text": "Full screen", "do": "fullscreen"}]}},
                pause_menu="pause")
    (d / "look.json").write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
    (d / "NOTICES.md").write_text("Everything you see and hear was made for this game.", encoding="utf-8")
    before = os.environ.get("DIVE_EXPORT_PROFILE")
    os.environ["DIVE_EXPORT_PROFILE"] = "agent"
    try:
        r = export.export("swarm", out=out, home=out, data_root=data)
    finally:
        os.environ.pop("DIVE_EXPORT_PROFILE") if before is None else os.environ.update(DIVE_EXPORT_PROFILE=before)
    return {**r, "look": look}


def run(exe: Path, *args: str, cwd: Path, timeout: int = 300) -> subprocess.CompletedProcess:
    return subprocess.run([str(exe), *args], cwd=cwd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)


def last_json(r: subprocess.CompletedProcess) -> dict:
    assert r.stdout.strip(), r.stderr[-2000:]
    return json.loads(r.stdout.strip().splitlines()[-1])


@needs_rust
def test_the_exported_game_is_one_file_that_runs_anywhere(exported, tmp_path):
    exe = Path(exported["path"])
    assert exe.is_file() and exe.parent.name == "swarm-night" and exe.stem == "Swarm Night"
    rec = json.loads((exe.parent / "export.json").read_text(encoding="utf-8"))
    assert rec["exe"] == exe.name and rec["exe_bytes"] == exe.stat().st_size and rec["level"] == "levels/arena_1.json"
    assert rec["check"]["tick"] == export.CHECK_TICKS and len(rec["check"]["hash"]) == 16
    assert {f[0] for f in rec["files"]} == {"look.json", "levels/arena_1.json", "export.json", "NOTICES.txt"}
    notice = (exe.parent / "NOTICES.txt").read_text(encoding="utf-8")
    assert notice.startswith("swarm: third-party notices") and "made for this game" in notice
    # alone in an empty folder, started from another one: nothing of the repository is beside it
    alone = tmp_path / "elsewhere"
    alone.mkdir()
    lone = Path(shutil.copy(exe, alone / exe.name))
    cwd = tmp_path / "cwd"
    cwd.mkdir()
    v = last_json(run(lone, "--check", "300", cwd=cwd))
    assert v["ok"] and v["tick"] == 300 and v["game"] == "swarm" and v["build_id"] == rec["build_id"] and v["files"] == 4, v
    assert last_json(run(lone, "--check", "300", cwd=cwd))["hash"] == v["hash"]
    assert last_json(run(lone, "--check", cwd=cwd))["hash"] == rec["check"]["hash"]
    assert run(lone, "--notices", cwd=cwd).stdout.replace("\r\n", "\n") == notice
    assert list(cwd.iterdir()) == [] and [p.name for p in alone.iterdir()] == [exe.name], "it wrote nothing where it stood"

    # a recording made without a window replays on the developer's side with every hash equal: the
    # exported rules are the rules
    ins = tmp_path / "in.json"
    ins.write_text(json.dumps([{"tick": 5, "cmd": {"type": "aim", "ax": 1, "ay": 0}}]), encoding="utf-8")
    rep = tmp_path / "r777.json"
    r = run(lone, "--headless", "--inputs", str(ins), "--ticks", "400", "--report", str(rep), "--comment", "from a player", cwd=cwd)
    assert r.returncode == 0, r.stderr
    report = json.loads(rep.read_text(encoding="utf-8"))
    assert report["build_id"] == rec["build_id"] and report["user_comment"] == "from a player"
    from dive import recorder
    res = recorder.replay(report, record_frames=False)
    assert res.same_build and res.hashes_checked >= 5 and res.divergence_tick is None, (res.same_build, res.hashes_checked, res.divergence_tick)

    # the commands of the developer tools are not in a player's game
    ins.write_text(json.dumps([{"tick": 5, "cmd": {"type": "dev_spawn", "kind": "drone", "n": 3}}]), encoding="utf-8")
    gone = tmp_path / "r778.json"
    r = run(lone, "--headless", "--inputs", str(ins), "--ticks", "30", "--report", str(gone), cwd=cwd)
    assert r.returncode != 0 and "developer tools" in r.stderr and not gone.exists(), r.stderr[-800:]


@needs_rust
@needs_window
def test_a_players_settings_and_report_stay_in_their_own_folder(exported, tmp_path):
    exe = Path(shutil.copy(exported["path"], tmp_path / "game.exe"))
    home, ins = tmp_path / "home", tmp_path / "in.json"
    ins.write_text("[]", encoding="utf-8")

    def play(name: str, msgs: list[dict], *more: str, ticks: int = 60) -> tuple[bytes, subprocess.CompletedProcess]:
        ctl, shot = tmp_path / f"{name}.jsonl", tmp_path / f"{name}.png"
        ctl.write_text("\n".join(json.dumps(m) for m in msgs), encoding="utf-8")
        r = run(exe, "--home", str(home), "--inputs", str(ins), "--ticks", str(ticks), "--screenshot", str(shot), "--control", str(ctl), *more, cwd=tmp_path)
        assert r.returncode == 0, r.stderr[-2000:]
        assert not (tmp_path / f"{name}_tools.png").exists(), "no developer tools in a player's game"
        w, h, px = _pixels(shot)
        assert w >= 320 and h >= 180
        return bytes(px), r

    plain, _ = play("plain", [])
    assert len(set(zip(plain[0::4], plain[1::4], plain[2::4]))) > 8, "the game is drawn"
    assert not home.exists(), "nothing is written before the player makes something"
    # the pause menu shows the volume; a change stays for the next time the game is opened
    loud, _ = play("loud", [], "--menu", "pause")
    play("set", [{"t": "do_setting", "key": "volume", "value": 40}])
    assert json.loads((home / "settings" / "swarm.json").read_text(encoding="utf-8")) == {"volume": 40}
    quiet, _ = play("quiet", [], "--menu", "pause")
    assert quiet != loud and loud != plain

    # F12 some seconds in, a line typed into the box, Enter: the file is in the player's folder
    # (the text goes through the text box, as a player's keys do)
    filed, r = play("report", [{"t": "do_report", "at": 200, "text": "the drones went through the wall"}], ticks=260)
    reps = list((home / "bug_reports").glob("*.json"))
    assert len(reps) == 1 and reps[0].stem.startswith("p"), "a name of its own: the developer gathers many players' files"
    report = json.loads(reps[0].read_text(encoding="utf-8"))
    assert report["user_comment"] == "the drones went through the wall" and report["game"] == "swarm"
    assert report["build_id"] == exported["build_id"] and report["id"] == reps[0].stem
    assert filed != plain, "the box that says where the file is"
    from dive import recorder
    res = recorder.replay(report, record_frames=False)
    assert res.same_build and res.hashes_checked >= 3 and res.divergence_tick is None, (res.hashes_checked, res.divergence_tick)

    # a game that does not ask for reports: F12 does nothing and leaves nothing
    look = dict(exported["look"], export={"name": "Swarm"})
    lf = tmp_path / "other" / "look.json"
    lf.parent.mkdir()
    lf.write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
    home2 = tmp_path / "home2"
    ctl = tmp_path / "no.jsonl"
    ctl.write_text(json.dumps({"t": "do_report", "text": "x"}), encoding="utf-8")
    r = run(exe, "--home", str(home2), "--look", str(lf), "--inputs", str(ins), "--ticks", "60", "--screenshot", str(tmp_path / "no.png"),
            "--control", str(ctl), cwd=tmp_path)
    assert r.returncode == 0, r.stderr[-2000:]
    assert not (home2 / "bug_reports").exists()
    assert _pixels(tmp_path / "no.png")[2] == _pixels(tmp_path / "plain.png")[2], "and no box"


def test_an_export_for_the_gateway_runs_behind_and_tells_its_end_once(tmp_path, monkeypatch):
    """export_game must not hold a tool call for the minutes a build takes."""
    import threading
    gate, calls = threading.Event(), []

    def fake(name, level=None, home=None, log=lambda s: None, **_):
        calls.append((name, level))
        log("building")
        gate.wait(30)
        if level == "nope":
            raise export.ExportError("no level 'nope'")
        return {"path": "x/Game.exe", "level": "levels/a.json"}

    now = ["a"]
    monkeypatch.setattr(export, "export", fake)
    monkeypatch.setattr(export, "fingerprint", lambda *a: ("files", now[0]))
    assert export.job("swarm", None, tmp_path, 0.3)["state"] == "building"
    assert "note" in export.job("swarm", "other", tmp_path, 0.1), "another level asked while one is under way: said, not dropped"
    assert export.job("swarm", None, tmp_path, 0.1)["state"] == "building" and len(calls) == 1, "the second call joins the first"
    gate.set()
    assert export.job("swarm", None, tmp_path, 10) == {"state": "done", "path": "x/Game.exe", "level": "levels/a.json"}
    # told once: the next call is a new export
    assert export.job("swarm", "nope", tmp_path, 10) == {"state": "failed", "error": "no level 'nope'"} and len(calls) == 2
    # a finished export nobody asked about is not "done" once the game has changed: a new one is made
    gate.clear()
    assert export.job("swarm", None, tmp_path, 0.1)["state"] == "building"
    gate.set()
    for _ in range(100):
        if export._jobs["swarm"]["done"].is_set():
            break
        time.sleep(0.05)
    now[0] = "b"
    n = len(calls)
    assert export.job("swarm", None, tmp_path, 10)["state"] == "done" and len(calls) == n + 1

