"""The `dive` command: what a newcomer types first."""

import re
import subprocess
import sys
from types import SimpleNamespace

import pytest

from dive import cli, play, remote


def test_the_doctor_names_each_thing_a_build_needs_and_what_to_do_about_a_missing_one(monkeypatch, capsys):
    rows = cli.checks()
    assert [r[0] for r in rows][:2] == ["Python 3.12 or newer", "Rust (cargo)"]
    assert all(isinstance(ok, bool) and said for _, ok, said in rows)
    # a machine without Rust: the doctor says how to get it and stops there (nothing else can be checked)
    monkeypatch.setattr(cli.shutil, "which", lambda *a, **k: None)
    rows = cli.checks()
    assert rows[-1][0] == "Rust (cargo)" and not rows[-1][1] and "rustup" in rows[-1][2].lower()
    assert cli.doctor() == 1
    assert "1 thing(s) to fix" in capsys.readouterr().out


def test_a_rust_that_cannot_build_the_window_is_a_thing_to_fix(monkeypatch, capsys):
    """Too old for a crate of the window, or a rustup without a toolchain, whose second line says what to do.
    Nothing else can be checked then: the linker was blamed as well."""
    one, two = cli.RUST
    monkeypatch.setattr(cli.shutil, "which", lambda name, **k: f"/bin/{name}")
    for code, said, fix in ((0, f"cargo {one}.{two - 1}.1 (d73d2caf9 2024-12-31)", "`rustup update`"),
                            (0, f"cargo {one}.9.0 (a number, not a text)", "`rustup update`"),
                            (1, "error: rustup could not choose a version of cargo to run\nhelp: run 'rustup default stable'", "rustup default stable"),
                            (0, f"cargo {one}.{two}.0-beta.3 (0ca60e940 2026-04-30)", None),
                            (0, f"cargo {one}.{two + 4}.1 (0ca60e940 2026-09-30)", None),
                            (0, f"cargo {one + 1}.0.0 (0ca60e940 2030-01-01)", None)):
        monkeypatch.setattr(cli, "_run", lambda cmd, **k: (code, said) if cmd[1:] == ["--version"] else (0, ""))
        rows = cli.checks()
        if fix is None:
            assert ("Rust (cargo)", True, said) in rows, (said, rows)
            continue
        assert rows[-1][:2] == ("Rust (cargo)", False) and fix in rows[-1][2], (said, rows)
        assert cli.doctor() == 1, said
        told = capsys.readouterr().out
        assert "1 thing(s) to fix" in told and f"\n        {rows[-1][2].splitlines()[-1]}\n" in told, told
    for page in ("README.md", "README.ko.md"):
        row = next(x for x in (cli.ROOT / page).read_text(encoding="utf-8").splitlines() if x.startswith("|") and "`cargo`" in x)
        assert f"{one}.{two}" in row, f"{page} names another Rust than the doctor asks for: {row}"


def test_the_pages_that_ask_for_a_report_name_the_file_that_f12_writes():
    """(They asked for a folder that nothing makes: whoever sends in their first bug has nothing to attach.)"""
    window = (cli.ROOT / "native/dive_play/src/window.rs").read_text(encoding="utf-8")
    filed = window[window.index("fn file_report("):]
    folder, file = (re.search(way, filed)[1] for way in (r'home\.join\("(\w+)"\)', r'dir\.join\(format!\("(.+?)"\)\)'))
    for page, rid in ((".github/ISSUE_TEMPLATE/bug.md", "r012"), ("CONTRIBUTING.md", "<id>")):
        asked, made = (cli.ROOT / page).read_text(encoding="utf-8"), f"`{folder}/{file.replace('{rid}', rid)}`"
        assert made in asked and "play_feedback" not in asked, f"{page} does not ask for {made}"


def test_a_missing_display_is_said_but_is_not_a_fault(monkeypatch, capsys):
    monkeypatch.setattr(cli, "checks", lambda: [("Rust (cargo)", True, "cargo 1"), ("a display for the game's window", False, "none here")])
    assert cli.doctor() == 0
    out = capsys.readouterr().out
    assert "NO  a display" in out and "Ready." in out


def test_the_line_that_installs_what_linux_lacks_fits_the_package_manager(monkeypatch):
    monkeypatch.setattr(cli.shutil, "which", lambda name, **k: "/usr/bin/dnf" if name == "dnf" else None)
    assert cli._linux_install(cli.LINUX_LIBS) == "sudo dnf install -y alsa-lib-devel systemd-devel"
    monkeypatch.setattr(cli.shutil, "which", lambda name, **k: None)
    assert "libasound2-dev" in cli._linux_install(cli.LINUX_LIBS)


def test_the_command_lists_the_games_and_explains_itself(capsys, monkeypatch):
    assert cli.main(["games"]) == 0
    assert "tilerun" in capsys.readouterr().out.split()
    assert cli.main([]) == 0 and "dive doctor" in capsys.readouterr().out
    # (what it does not know it names, where a script looks for errors)
    assert cli.main(["hunt", "tilerun"]) == 2
    said = capsys.readouterr()
    assert "no command 'hunt'" in said.err and not said.out
    # (each goes by the name that was typed. The installed command is a zip file on Windows: Python 3.14 called it "python.exe dive new")
    monkeypatch.setattr(sys.modules["__main__"], "__spec__", SimpleNamespace(name="__main__"))
    for what in ("new", "play", "export"):
        with pytest.raises(SystemExit):
            cli.main([what, "--help"])
        assert (usage := capsys.readouterr().out).startswith(f"usage: dive {what} "), usage
    with pytest.raises(SystemExit):     # (the other one that is installed)
        play.main(["--help"])
    assert (usage := capsys.readouterr().out).startswith("usage: dive-play "), usage


def test_a_build_somebody_waits_for_shows_its_progress_and_still_keeps_what_was_said(capfd):
    code, said = remote._shown([sys.executable, "-c", "import sys; print('Compiling a', file=sys.stderr); sys.exit(3)"], None, None, 30)
    assert code == 3 and "Compiling a" in said
    assert "Compiling a" in capfd.readouterr().err


def test_the_command_is_installed_under_its_name():
    r = subprocess.run([sys.executable, "-m", "dive.cli", "help"], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0 and "dive new" in r.stdout
