"""The game window (native/dive_play, M3): a bug report filed in the window replays in the MCP
gateway with every state hash equal, on the Rust rules and on the frozen Python reference. The
window's recording code runs here without a window (--headless): the same Session as F12."""

from __future__ import annotations

import io
import json
import os
import random
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

from dive import feedback, hunt, load_game, making, play, recorder, remote, review

ROOT = Path(__file__).resolve().parents[1]

pytestmark = pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                                reason="needs the Rust toolchain")

CASES = {
    "tilerun": (ROOT / "tests" / "data" / "levels" / "ride.txt", lambda r: [{"type": "move", "dir": r.choice((-1, 0, 1, 1))}],
                lambda r, held: [{"type": "jump", "pressed": held}]),
    "delve": (ROOT / "games" / "delve" / "levels" / "delve_1.txt",
              lambda r: [{"type": "move", "dx": r.choice((-1, 0, 1)), "dy": r.choice((-1, 0, 1))}],
              lambda r, held: [{"type": "attack", "pressed": held}]),
}


def inputs(game: str, seed: int, ticks: int) -> list[dict]:
    r = random.Random(seed)
    _, move, button = CASES[game]
    out, held = [], False
    for t in range(ticks):
        if r.random() < 1 / 15:
            out += [{"tick": t, "cmd": c} for c in move(r)]
        if r.random() < 1 / 12:
            held = not held
            out += [{"tick": t, "cmd": c} for c in button(r, held)]
    return out


def headless(prefix: list[str], level: Path, ins: Path, out: Path, seed: int, g, *extra: str) -> dict:
    r = subprocess.run([*prefix, "--headless", str(level), "--inputs", str(ins), "--ticks", "2400", "--seed", str(seed),
                        "--report", str(out), "--comment", "test", "--build-id", recorder.build_id(g), *extra],
                       capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr
    return json.loads(out.read_text(encoding="utf-8"))


@pytest.mark.parametrize("game", ["tilerun", "delve"])
def test_window_report_replays_in_the_gateway(game, tmp_path, monkeypatch):
    """Both windows (the development one, rules in a serve process, and a game's own <game>-play,
    rules in-process) record reports the gateway replays with every hash equal."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")  # the window runs the Rust rules: its build id says so
    g = load_game(game)
    level = CASES[game][0]
    dev = [str(play.window_binary()), "--serve", str(play.serve_binary(g))]
    own = [str(remote.build(g, play=True))]
    for seed in (0, 1):
        ins = tmp_path / f"in{seed}.json"
        ins.write_text(json.dumps(inputs(game, seed, 2400)), encoding="utf-8")
        reps = [headless(prefix, level, ins, tmp_path / f"r{seed}{i}.json", seed, g) for i, prefix in enumerate((dev, own))]
        assert reps[0]["state_hashes"] == reps[1]["state_hashes"]  # same rules, same game, either way
        rep = reps[0]
        assert rep["game"] == game and rep["source"] == "human" and rep["user_comment"] == "test"
        assert rep["trigger_tick"] == 2400 and rep["keyframe_tick"] == 300  # 7 keyframes kept: 300..2100
        assert rep["input_history"] and rep["focus_entities"] == [1]
        for backend in ("rust", "python"):
            monkeypatch.setenv("DIVE_BACKEND", backend)
            res = recorder.replay(rep, game=load_game(game), record_frames=False)
            assert res.hashes_checked == len(rep["state_hashes"]) > 0
            assert res.divergence_tick is None, (backend, seed)
            assert res.end_tick == 2400
        monkeypatch.setenv("DIVE_BACKEND", "rust")
        assert recorder.replay(rep, game=load_game(game), record_frames=False).same_build


@pytest.mark.parametrize("game", ["tilerun", "delve"])
def test_live_swap_keeps_the_game_going(game, tmp_path, monkeypatch):
    """The live window swaps in rebuilt rules mid-game. With the same rules the game must go on
    exactly as without the swap, both when the state is handed over and when it is rebuilt by
    replaying the commands; and a report filed after the swap starts at the swap and replays."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game(game)
    level = CASES[game][0]
    serve = str(play.serve_binary(g))
    dev = [str(play.window_binary()), "--serve", serve]
    ins = tmp_path / "in.json"
    ins.write_text(json.dumps(inputs(game, 3, 2400)), encoding="utf-8")
    plain = headless(dev, level, ins, tmp_path / "plain.json", 0, g)
    for how in ([], ["--swap-replay"]):
        rep = headless(dev, level, ins, tmp_path / f"swap{len(how)}.json", 0, g, "--swap-at", "1234", "--swap-exe", serve, *how)
        assert rep["keyframe_tick"] == 1234, how
        later = [h for h in plain["state_hashes"] if h[0] > 1234]
        assert rep["state_hashes"] == later, how
        res = recorder.replay(rep, game=load_game(game), record_frames=False)
        assert res.divergence_tick is None and res.hashes_checked == len(later) > 0, how


def test_with_no_level_named_the_window_opens_the_games_first_level(tmp_path, monkeypatch, capsys):
    """`dive-play --game swarm` with no level: Swarm has no `swarm_1`, so its own first level opens;
    a `<game>_1` in the home's level folder still comes first; a level named and not found is an
    error that says which levels the game has."""
    swarm, delve, tilerun = load_game("swarm"), load_game("delve"), load_game("tilerun")
    own = ROOT / "games" / "swarm" / "levels" / "arena_1.json"
    assert play.own_levels(swarm) == ["arena_1"] and play.first_level(swarm, tmp_path) == own
    assert play.first_level(delve, tmp_path) == ROOT / "games" / "delve" / "levels" / "delve_1.txt"
    assert play.first_level(tilerun, tmp_path) is None  # Tilerun's levels are the home's
    assert play.first_level(tilerun, ROOT) == ROOT / "levels" / "tilerun_1.txt"
    (tmp_path / "levels").mkdir()
    mine = tmp_path / "levels" / "swarm_1.json"
    shutil.copy(own, mine)
    assert play.first_level(swarm, tmp_path) == mine
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    assert play.main(["nowhere", "--game", "swarm"]) == 2
    err = capsys.readouterr().err
    assert f"no level 'nowhere' in {tmp_path / 'levels'}, {tmp_path / 'rooms'} or games/swarm/levels" in err and "arena_1" in err
    assert play.main(["--game", "tilerun"]) == 2 and "no level in" in capsys.readouterr().err
    with monkeypatch.context() as m:    # (a game with a folder of its own for them)
        m.setitem(swarm.config, "level_dirs", ("charts",))
        assert play.main(["song9", "--game", "swarm"]) == 2
        assert f"no level 'song9' in {tmp_path / 'charts'} or games/swarm/levels (" in capsys.readouterr().err
    # the value of an option meant for the window is not the level
    ran = []
    monkeypatch.setattr(play, "command", lambda game, level, home, seed, tools=True: ["window", str(level)])
    monkeypatch.setattr(play.subprocess, "call", lambda cmd: ran.append(cmd) or 0)
    assert play.main(["--game", "swarm", "--no-live", "--ticks", "5", "--mute"]) == 0
    assert ran.pop() == ["window", str(mine), "--ticks", "5", "--mute"]
    assert play.main(["--game", "swarm", "--no-live", "--mute", "arena_1"]) == 0
    assert ran.pop() == ["window", str(own), "--mute"]
    window = (ROOT / "native/dive_play/src/lib.rs").read_text(encoding="utf-8")
    asked = set(re.findall(r'val\("(--[a-z-]+)"\)', window))
    assert asked == {*play.WINDOW_VALUES, "--look", "--seed"}, "the window's options with a value are not those the launcher knows"
    alone = set(re.findall(r'"(--[a-z-]+)" => out\.\w+ = (?:true|false),', window))
    assert alone == {*play.WINDOW_FLAGS, "--no-tools", "--live", "--agent"}, "the window's options without a value are not those the launcher knows"
    # another look.json than the game's own, with the level that one starts in and the pictures beside it. (It was
    # taken for the level: "scene needs exactly 1 player")
    other, two = tmp_path / "look.json", mine.rename(mine.with_name("two.json"))
    assert play.main(["--game", "swarm", "--no-live", "--look", str(other)]) == 2 and f"no file {other}" in capsys.readouterr().err
    other.write_text('{"export": {"level": "two"}}', encoding="utf-8")
    (tmp_path / "dot.pixels").write_text("palette\nk #1b1f2a\nframe\nk\n", encoding="utf-8")
    assert play.main(["--look", str(other), "--game", "swarm", "--no-live"]) == 0 and (tmp_path / "dot.png").is_file()
    assert ran.pop() == ["window", str(two), "--look", str(other)]

    class Watched(Exception):
        """as far as this goes"""

    def watcher(*given):
        raise Watched(*given)

    monkeypatch.setattr(play, "Watcher", watcher)
    monkeypatch.setattr(play.subprocess, "Popen", lambda cmd, **_: Window())
    with pytest.raises(Watched) as w:
        play.main(["--look", str(other), "--game", "swarm"])
    assert (w.value.args[1], w.value.args[-1]) == (two, other)
    # without --look it is the one `command` opens the window with, a copy of a test's too (test_look_at_game: the
    # window showed the copy, and the game's own was watched)
    monkeypatch.setattr(play, "look_file", lambda game: other)
    feedback.Inbox(tmp_path, "swarm").close_window()
    with pytest.raises(Watched) as w:
        play.main(["--game", "swarm"])
    assert w.value.args[-1] == other


def test_a_word_that_does_not_fit_is_answered_before_the_window_is_built(tmp_path, monkeypatch, capsys):
    """The window said so itself, after a build of some minutes: a surplus word had taken the level's place there. And
    a game's name in the level's place (as in `dive new NAME`, `dive export NAME`) was answered with the folders of Tilerun.
    (Only for the last are rules needed, and built: those of the game whose level it might have been.)"""
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    monkeypatch.delenv("DIVE_GAME", raising=False)
    monkeypatch.setattr(play, "command", lambda *a, **k: pytest.fail("the window is built for it"))
    loaded = []
    monkeypatch.setattr(play.schema, "load_game", lambda name: loaded.append(name) or load_game(name))
    for words, said in ((["arena_1", "extra", "--game", "swarm"], "unrecognized arguments: extra"),
                        (["arena_1", "--sed", "5", "--game", "swarm"], "unrecognized arguments: --sed 5"),
                        (["--game", "hop3d"], "hop3d has no window yet"),
                        (["swarm"], "swarm is a game, not a level: `dive play --game swarm`")):
        try:
            code = play.main([*words, "--no-live"])
        except SystemExit as e:     # (the way of argparse)
            code = e.code
        err = capsys.readouterr().err
        assert code == 2 and said in err, (words, err)
    assert loaded == ["tilerun"]


def test_at_a_terminal_the_first_build_shows_its_progress_from_its_beginning(monkeypatch):
    """The rules are built first, when the game is loaded: for a minute of a newcomer's first `dive play` nothing was said."""
    monkeypatch.setenv("DIVE_BUILD_SHOW", "0")
    monkeypatch.delenv("DIVE_BUILD_SHOW")   # (both: what `main` sets then ends with this test)
    shown = []

    def loads(name):
        shown.append(os.environ.get("DIVE_BUILD_SHOW"))
        raise play.schema.LoadError("(as far as this goes)")
    monkeypatch.setattr(play.schema, "load_game", loads)
    for terminal in (False, True):
        monkeypatch.setattr(play.sys.stderr, "isatty", lambda: terminal)
        assert play.main(["--game", "swarm"]) == 2
    assert shown == [None, "1"]


# ---- the launcher beside an open window (what it tells the window, and what the window tells it)
class Window:
    """Stands in for the window: `says` are the lines on its stdout, `told()` what it was sent since."""

    def __init__(self, *says: dict):
        self.stdin, self.stdout = io.StringIO(), [json.dumps(m) + "\n" for m in says]

    def poll(self):
        return None

    def told(self) -> list[dict]:
        out = [json.loads(line) for line in self.stdin.getvalue().splitlines()]
        self.stdin.seek(0)
        self.stdin.truncate()
        return out


def save(p: Path, text: str = "x") -> Path:
    """Write a file, its time a second later than before (some file systems count coarsely)."""
    p.parent.mkdir(parents=True, exist_ok=True)
    t = (p.stat().st_mtime_ns if p.is_file() else time.time_ns()) + 10**9
    p.write_text(text, encoding="utf-8")
    os.utime(p, ns=(t, t))
    return p


@pytest.fixture
def reef(tmp_path, monkeypatch):
    """A game with several levels, of another file type and in another folder than the usual, in a
    repository of its own. Nothing of it is built."""
    monkeypatch.setattr(remote, "ROOT", tmp_path / "repo")
    monkeypatch.setattr(remote, "source_hash", lambda g: "same")
    own = tmp_path / "repo" / "games" / "reef"
    save(own / "look.json", "{}")
    return SimpleNamespace(game=SimpleNamespace(name="reef", config={"level_ext": ".json", "level_dirs": ("stages",)}),
                           own=own, home=tmp_path / "home", one=save(own / "levels" / "one.json", '"one"'),
                           two=save(own / "levels" / "two.json", '"two"'))


def watched(reef, level: Path, win: Window) -> play.Watcher:
    w = play.Watcher(reef.game, level, win, reef.home)
    w.check()
    assert [m["t"] for m in win.told()] == ["direction"], "(the first look says only that)"
    return w


def test_the_look_json_played_with_is_the_one_that_is_watched(reef, tmp_path):
    """(`dive-play --look FILE`: a trial beside the game's own)"""
    other = save(tmp_path / "trial" / "look.json", '{"export": {"level": "two"}}')
    assert (play.first_level(reef.game, reef.home), play.first_level(reef.game, reef.home, other)) == (reef.one, reef.two)
    w = play.Watcher(reef.game, reef.one, win := Window(), reef.home, other)
    w.check()
    win.told()
    save(reef.own / "look.json")
    save(reef.own / "a.png")
    w.check()
    assert win.told() == []
    for f in (other, other.parent / "a.png"):
        save(f)
        w.check()
        assert win.told() == [{"t": "look"}]


def test_every_level_file_of_the_game_is_watched_and_told_by_its_name(reef):
    """A menu or a save opens other levels than the one the window was opened with. The window is
    told which level's file was saved, and starts over when it plays that one."""
    w = watched(reef, reef.one, win := Window())
    level = lambda *names: [{"t": "level", "name": n} for n in names]  # noqa: E731

    def told() -> list[dict]:
        w.check()
        return win.told()

    save(reef.two)
    assert told() == level("two") and told() == []
    save(reef.one)
    assert told() == level("one") and told() == []
    # a new level, in the game's folder and in the home's (which was not there before)
    save(reef.own / "levels" / "three.json")
    assert told() == level("three")
    four = save(reef.home / "stages" / "four.json")
    assert told() == level("four")
    save(four)
    assert told() == level("four")
    # what is no level of this game: another file type, a folder it does not name
    save(reef.own / "levels" / "notes.txt")
    save(reef.home / "levels" / "five.json")
    assert told() == []
    # a file that goes is nothing to start over with; one that comes back is
    # (some editors save by putting a new file in the old one's place)
    for p in (reef.two, reef.one):
        p.unlink()
        assert told() == []
        save(p)
        assert told() == level(p.stem)
    shutil.rmtree(reef.own / "levels")
    assert told() == []
    save(reef.one)
    save(reef.two)
    assert sorted(m["name"] for m in told()) == ["one", "two"]


def test_a_direction_in_another_encoding_is_named_once_and_stops_nothing(reef):
    """People write direction.md by hand, and not every editor of Windows saves as UTF-8."""
    w = watched(reef, reef.one, win := Window())
    direction = reef.own / "direction.md"

    def told(data: bytes) -> list[dict]:
        direction.write_bytes(data)
        w.check()
        w.check()
        return win.told()
    first, notice = told("mood: 어둡게".encode("cp949"))
    assert first == {"t": "direction", "has": True}
    assert notice["t"] == "notice" and "games/reef/direction.md" in notice["text"] and "UTF-8" in notice["text"]
    assert making.direction("reef").startswith("mood: ")
    save(reef.own / "hero.png")
    w.check()
    assert win.told() == [{"t": "look"}], "a picture that is saved still shows"
    # (Notepad puts a mark before UTF-8)
    assert told(b"\xef\xbb\xbf" + "어둡게".encode()) == [] and making.direction("reef") == "어둡게"
    assert [m["t"] for m in told("\n어둡게".encode("utf-16"))] == ["notice"]


def test_hundreds_of_levels_cost_one_look_at_each(reef, monkeypatch):
    """The files are looked at two or three times a second for as long as the window is open."""
    for n in range(300):
        save(reef.own / "levels" / f"n{n}.json")
    w = watched(reef, reef.one, Window())
    looked, mtime = [], play.Watcher._mtime
    monkeypatch.setattr(play.Watcher, "_mtime", staticmethod(lambda p: looked.append(p) or mtime(p)))
    w.check()
    assert 302 <= len(looked) <= 310


def test_the_watching_goes_along_with_the_level_that_is_played(reef, tmp_path):
    """The window says which level it plays. That one's file is watched wherever it is; and only a
    change of that file is said to start the play over, not one of a file that has its name."""
    a, b = save(tmp_path / "drafts" / "a.json"), save(tmp_path / "drafts" / "b.json")   # (opened by their path)
    win = Window({"t": "playing", "level": "b", "path": str(b)})
    w = watched(reef, a, win)
    seen = []
    w.on_change = seen.append

    def told(p: Path) -> list[str]:
        save(p)
        w.check()
        return [m["name"] for m in win.told()]

    assert told(a) == ["a"] and told(b) == [] and seen == ["level"]
    play.serve_window(win, None, None, reef.home, "reef", None, None, w)    # (a menu opened b)
    w.check()
    assert win.told() == [], "the level that has just been opened is no news to the window"
    assert told(b) == ["b"] and told(a) == [] and seen == ["level", "level"]
    # another level's file: the chat's work shows in the AI tab, but not as a new start
    assert told(reef.two) == ["two"] and seen[-1] == "other_level"
    assert play.Router.SEEN["other_level"] != play.Router.SEEN["level"]
    # the home's copy of a level is played: the game's own file of that name is not what is seen
    mine = save(reef.home / "stages" / "one.json")
    w = watched(reef, mine, win)
    assert told(reef.one) == [] and told(mine) == ["one"]
    # asked for in letters of the other case (Windows): told by the name the window has
    asked = reef.own / "levels" / "TWO.json"
    if asked.is_file():
        w = watched(reef, asked, win)
        assert told(reef.two) == ["TWO"]


def test_a_picture_font_or_sound_that_is_replaced_reloads_the_look(reef):
    w = watched(reef, reef.one, win := Window())
    for name in ("sprites/hero.png", "sprites/hero.aseprite", "mine.ttf", "sfx/hit.wav", "music/theme.ogg", "music/end.mp3", "sfx/a.flac"):
        for what in ("new", "changed"):
            save(reef.own / name, what)
            w.check()
            assert win.told() == [{"t": "look"}], (name, what)
    save(reef.own / "sprites" / "notes.txt")
    w.check()
    assert win.told() == []


# the window's place in `main`: it notes which levels it is told of while files are saved and it
# goes on to a level outside the game's folders
STAND_IN = """
import json, os, sys, threading, time
from pathlib import Path
home, draft, told = Path(sys.argv[1]), Path(sys.argv[2]), []
threading.Thread(target=lambda: [told.append(json.loads(line)) for line in sys.stdin], daemon=True).start()
levels = lambda: [m["name"] for m in told if m["t"] == "level"]

def save(p, text):    # (in one step: a file half written would be told twice)
    p.with_suffix(".part").write_text(text)
    p.with_suffix(".part").replace(p)

def wait(what, meanwhile=lambda: None):
    end = time.time() + 30
    while not what() and time.time() < end:
        meanwhile()
        time.sleep(0.5)

wait(lambda: any(m["t"] == "direction" for m in told))
save(home / "levels" / "new.txt", "#")
wait(levels)
print(json.dumps({"t": "playing", "level": draft.stem, "path": str(draft)}), flush=True)
time.sleep(1.5)
before = levels()
# (saved again until it is told: a slow launcher may not have heard yet which level is played)
wait(lambda: levels() != before, lambda: save(draft, "##"))
(home / "told.json").write_text(json.dumps([before, levels()[:len(before) + 1]]))
os._exit(0)
"""


def test_the_launcher_itself_watches_the_levels_and_hears_which_is_played(tmp_path, monkeypatch):
    """`main` with a stand-in for the window's process: the parts are joined."""
    home = tmp_path / "home"
    save(home / "levels" / "one.txt")
    draft = tmp_path / "drafts" / "sketch.txt"
    draft.parent.mkdir()
    draft.write_text("#", encoding="utf-8")
    monkeypatch.setenv("DIVE_HOME", str(home))
    monkeypatch.setattr(play, "command", lambda game, level, home, seed, tools=True: [sys.executable, "-c", STAND_IN, str(home), str(draft)])
    assert play.main(["one", "--game", "tilerun", "--fallback", "none"]) == 0
    assert json.loads((home / "told.json").read_text(encoding="utf-8")) == [["new"], ["new", "sketch"]]


# in the window's place: a prompt is sent, a chat takes it and makes a level, and the user closes the window
CLOSED_MIDWAY = """
import json, os, sys, time
from pathlib import Path
from dive import feedback
home, end = Path(sys.argv[1]), time.time() + 30
print(json.dumps({"t": "agent", "text": "a level", "report": "r001"}), flush=True)
while not feedback.Inbox(home, "tilerun").take() and time.time() < end:
    time.sleep(0.05)
(home / "levels" / "new.txt").write_text("#")
os._exit(0)
"""


def test_a_window_that_is_closed_midway_leaves_the_change_in_the_list(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    save(tmp_path / "levels" / "one.txt")
    monkeypatch.setattr(play, "command", lambda *a, **k: [sys.executable, "-c", CLOSED_MIDWAY, str(tmp_path)])
    assert play.main(["one", "--game", "tilerun", "--fallback", "none"]) == 0
    assert [[f["path"] for f in c["files"]] for c in review.Changes(tmp_path, "tilerun").pending()] == [["home/levels/new.txt"]]


def test_a_window_that_an_error_of_windows_ended_is_told_of(tmp_path, monkeypatch, capsys):
    """(A damaged program, a DLL that is missing: there is no box about it, and no word was said either.)"""
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    save(tmp_path / "levels" / "one.txt")
    monkeypatch.setattr(play, "command", lambda *a, **k: ["window"])
    for code in (0, 3, 0xC0000135):
        monkeypatch.setattr(play.subprocess, "call", lambda cmd: code)
        assert play.main(["one", "--game", "tilerun", "--no-live"]) == code
        err = capsys.readouterr().err
        assert ("the Windows error 0xC0000135" in err) == ("the Windows error" in err) == (code > 3)
    if os.name == "nt":
        monkeypatch.setattr(play, "command", lambda *a, **k: [sys.executable, "-c", "import os; os._exit(0xC0000135 - 2 ** 32)"])
        assert play.main(["one", "--game", "tilerun", "--fallback", "none"]) == 0xC0000135
        assert "the Windows error 0xC0000135" in capsys.readouterr().err


def test_a_game_that_is_open_is_not_opened_a_second_time(tmp_path, monkeypatch, capsys):
    """Two windows of one game would have one inbox: the second ended the first one's prompt, and at its own
    end left it unreachable. While the first is still being built it is the same."""
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    box, built = feedback.Inbox(tmp_path, "swarm"), []
    monkeypatch.setattr(play, "command", lambda *a, **k: built.append(box.coming()) or ["window"])
    box.open_window("arena_1")
    rid = box.put("더 빠르게", "r001")
    for _ in range(2):
        assert play.main(["--game", "swarm"]) == 2 and "swarm is open already (level arena_1)" in capsys.readouterr().err
        box.opening("arena_1")
    assert built == [] and box.request(rid)["state"] == "pending"
    # alone, with no link to the chat, it may be opened beside the other
    monkeypatch.setattr(play.subprocess, "call", lambda cmd: 0)
    assert play.main(["--game", "swarm", "--no-live"]) == 0 and len(built) == 1
    box.close_window()

    # what is on its way is said before it is built, and taken back when it does not come
    def fails(*a, **k):
        built.append(box.coming())
        raise remote.BuildError("Rust build failed")
    monkeypatch.setattr(play, "command", fails)
    assert play.main(["--game", "swarm"]) == 2 and built[-1]["level"] == "arena_1" and not (box.dir / "window.json").exists()


def test_the_window_has_a_seed_only_when_the_user_gave_one(tmp_path, monkeypatch):
    """Without one the window takes a new one for every play, so a deck is not dealt the same each time."""
    monkeypatch.setenv("DIVE_HOME", str(tmp_path))
    monkeypatch.setattr(play, "window_binary", lambda: "window")
    monkeypatch.setattr(play, "serve_binary", lambda g: "rules")
    ran = []
    monkeypatch.setattr(play.subprocess, "call", lambda cmd: ran.append(cmd) or 0)

    def seeds(*args: str) -> list[str]:
        assert play.main(["--game", "swarm", "--no-live", *args]) == 0
        cmd = ran.pop()
        assert cmd[:4] == ["window", str(ROOT / "games" / "swarm" / "levels" / "arena_1.json"), "--serve", "rules"]
        return [cmd[i + 1] for i, x in enumerate(cmd) if x == "--seed"]

    assert seeds() == [] and seeds("--seed", "7") == ["7"]
    assert seeds("--seed", "0") == ["0"], "0 is a seed like any other when it is asked for"


@pytest.fixture
def pictured(reef, monkeypatch):
    """What the window is started with for the picture of a choice that gives these files:
    (the level's place, its text, the command)."""
    runs = []

    def run(cmd, **kw):
        runs.append((cmd, Path(cmd[1]).read_text(encoding="utf-8")))
        Path(cmd[cmd.index("--screenshot") + 1]).write_bytes(b"a picture")

    monkeypatch.setattr(play, "window_binary", lambda: "window")
    monkeypatch.setattr(play, "serve_binary", lambda g: "rules")
    monkeypatch.setattr(recorder, "build_id", lambda g: "b")
    monkeypatch.setattr(play.subprocess, "run", run)
    choices = making.Choices(reef.home, "reef")
    offers = play.Offers(choices, reef.game, reef.one, reef.home, lambda m: None, lambda: True)

    def of(files: dict) -> tuple[str, str, list[str]]:
        cid = choices.offer("?", [{"label": "a", "files": files}, {"label": "b", "files": {"direction.md": "b"}}])
        assert offers.picture(cid, 0).is_file()
        cmd, text = runs.pop()
        assert "--seed" not in cmd, "each choice with the same chance, whatever the play's seed"
        copy, p = choices.dir / cid / "1", Path(cmd[1])
        return (f"copy/{p.relative_to(copy).as_posix()}" if p.is_relative_to(copy) else str(p)), text, cmd

    of.offers = offers
    return of


def test_a_choice_is_pictured_on_the_level_it_is_about(reef, pictured):
    """The level being played, in the choice's version when it gives one; another level of the game
    when that is what the choice gives. Else three versions of level two are three pictures of one."""
    assert pictured({"look.json": "{}"})[:2] == ("copy/levels/one.json", '"one"')
    assert pictured({"levels/one.json": '"mine"'})[:2] == ("copy/levels/one.json", '"mine"')
    assert pictured({"levels/two.json": '"mine"'})[:2] == ("copy/levels/two.json", '"mine"')
    assert pictured({"levels/new.json": '"new"', "look.json": "{}"})[:2] == ("copy/levels/new.json", '"new"')
    assert pictured({"levels/two.json": '"b"', "levels/one.json": '"a"'})[:2] == ("copy/levels/one.json", '"a"')
    assert pictured({"levels/notes.txt": "no level", "tune.json": "{}"})[0] == "copy/levels/one.json"
    # the window went on to another level (a menu, a loaded save)
    play.serve_window(Window({"t": "playing", "level": "two", "path": str(reef.two)}), None, pictured.offers)
    assert pictured({"look.json": "{}"})[:2] == ("copy/levels/two.json", '"two"')
    assert pictured({"levels/one.json": '"mine"'})[:2] == ("copy/levels/one.json", '"mine"')
    # a level of the home, which no choice can change
    mine = save(reef.home / "stages" / "one.json", '"home"')
    play.serve_window(Window({"t": "playing", "level": "one", "path": str(mine)}), None, pictured.offers)
    assert pictured({"look.json": "{}"})[:2] == (str(mine), '"home"')
    assert pictured({"levels/one.json": '"mine"'})[:2] == ("copy/levels/one.json", '"mine"')


def test_a_picked_level_goes_where_the_play_shows_it(reef):
    """Into the home's file of that name, which is played in the place of the game's; but into the game's
    own when that one is on the screen (a window that was opened with its path)."""
    mine, choices = reef.home / "stages" / "one.json", making.Choices(reef.home, "reef")
    for playing, copied, picked in ((mine, True, mine), (reef.two, True, mine), (reef.one, True, reef.one), (reef.one, False, reef.one)):
        save(reef.one, '"one"')
        save(mine, '"home"')
        if not copied:
            mine.unlink()
        offers = play.Offers(choices, reef.game, playing, reef.home, lambda m: None, lambda: True)
        offers.chosen(choices.offer("?", [{"label": x, "files": {"levels/one.json": f'"{x}"'}} for x in "ab"]), 0)
        assert [p for p in (reef.one, mine) if p.is_file() and p.read_text(encoding="utf-8") == '"a"'] == [picked], (playing, copied)


def test_the_choices_of_one_offer_are_pictured_on_one_level(reef, pictured, monkeypatch):
    """The user plays on while the pictures are made, perhaps into another level."""
    o, on = pictured.offers, []
    monkeypatch.setattr(o, "_menu_shown", lambda folder: on.append(1) or setattr(o, "level", reef.two) or [])
    shown = []
    monkeypatch.setattr(play.subprocess, "run", lambda cmd, **kw: shown.append(Path(cmd[1]).name))
    o.show({"id": o.choices.offer("?", [{"label": x, "files": {"direction.md": x}} for x in "abc"]),
            "title": "?", "items": [{"label": x, "note": ""} for x in "abc"]})
    assert shown == ["one.json"] * 3 and len(on) == 3


def test_a_choice_of_menus_is_pictured_with_its_start_menu_open(reef, pictured):
    """A scripted window does not open the start menu by itself: three title screens would be
    three pictures of the same game."""
    menus = {"title": {"title": "REEF", "items": [{"text": "go", "do": "resume"}]}, "end": {"items": [{"text": "go", "do": "restart"}]}}
    look = {"menus": menus, "start_menu": "title", "background": "#000000"}
    save(reef.own / "look.json", json.dumps(look))

    def menu(files: dict) -> list[str]:
        cmd = pictured(files)[2]
        return cmd[cmd.index("--menu") + 1:][:1] if "--menu" in cmd else []

    def given(**more) -> list[str]:
        return menu({"look.json": json.dumps({k: v for k, v in {**look, **more}.items() if v is not None})})

    assert given(menus={**menus, "title": {**menus["title"], "title": "DEEP"}}) == ["title"]
    assert given(start_menu="end") == ["end"]
    assert given(texts={"keys_title": "Keys"}) == ["title"]
    assert given(background="#ffffff") == [], "nothing of the menus is changed: the game itself"
    assert given(start_menu=None) == [], "the game would open without one"
    assert menu({"levels/two.json": '"mine"'}) == []
    save(reef.own / "look.json", "{ half written")
    assert given() == ["title"]


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_choices_of_title_screens_and_of_another_level_look_different(tmp_path, monkeypatch):
    """With the window itself: Delve is played on its first level; the choices are about its title
    screen, then about a level that is not being played."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    look = json.loads((ROOT / "games" / "delve" / "look.json").read_text(encoding="utf-8"))
    choices = making.Choices(tmp_path, "delve")
    offers = play.Offers(choices, load_game("delve"), CASES["delve"][0], tmp_path, lambda m: None, lambda: True)

    def pictures(*files: dict) -> list[bytes]:
        cid = choices.offer("?", [{"label": str(n), "files": f} for n, f in enumerate(files)])
        return [offers.picture(cid, n).read_bytes() for n in range(len(files))]

    def title(text: str) -> dict:
        menus = {**look["menus"], look["start_menu"]: {**look["menus"][look["start_menu"]], "title": text}}
        return {"look.json": json.dumps({**look, "menus": menus})}

    a, b = pictures(title("THE WELL"), title("DOWN"))
    assert a != b, "two title screens"
    a, b = pictures({"levels/cave.txt": "#####\n#P.E#\n#####\n"}, {"levels/cave.txt": "#####\n#P.E#\n#...#\n#####\n"})
    assert a != b, "two versions of a level that is not played now"


def test_the_hunts_last_line_names_the_commands_the_game_never_took(tmp_path, monkeypatch):
    """A play that was refused every card has tried nothing: the user is told, after the result."""
    sent = []
    h = play.Hunts(SimpleNamespace(name="cards"), tmp_path, sent.append)

    def last(**more) -> str:
        monkeypatch.setattr(hunt, "hunt", lambda *a, **k: {"episodes": 6, "stopped": False, "new": [], **more})
        h.do("start")
        h.thread.join(30)
        return [m for m in sent if m["t"] == "hunt" and m["state"] == "done"][-1]["text"]

    plain = "6판, 새로 찾은 것 없음"
    assert last() == last(never_taken=[]) == plain, "as before when there is nothing to name"
    assert last(never_taken=[{"command": "deal", "why": "not your turn"}, {"command": "draw", "why": "no card"}]) \
        == plain + ". 게임이 한 번도 받지 않은 명령: deal, draw"
    many = last(never_taken=[{"command": f"card_{n}", "why": "?"} for n in range(9)])
    assert "card_0, card_1" in many and "card_8" not in many and many.endswith("외 3개"), "a line to read, not a list"


def test_look_files_parse_and_name_real_commands():
    """Each game's look.json is valid for the client (checked by the binary itself with --headless
    is not enough: the window reads it) and its input map sends commands the game declares."""
    for game in ("tilerun", "delve", "swarm"):
        look = json.loads((ROOT / "games" / game / "look.json").read_text(encoding="utf-8"))
        g = load_game(game)
        for item in look["input"].get("axes", []) + look["input"].get("buttons", []):
            assert item["command"] in g.commands and item["field"] in g.commands[item["command"]].fields, item
        assert set(look["kinds"]) <= set(g.prefabs), game
        assert set(look.get("tiles", {})) <= set(g.config.get("tiles", {})), game


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_window_and_tools_popup_draw(tmp_path, monkeypatch):
    """The game window draws the game alone; the DevTool panel beside it (folds to its title) and the
    prompt under it draw too, and --no-tools has neither."""
    import struct
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("delve")
    level = CASES["delve"][0]
    ins = tmp_path / "in.json"
    ins.write_text(json.dumps(inputs("delve", 0, 120)), encoding="utf-8")

    def size(p: Path) -> tuple[int, int]:
        return struct.unpack(">II", p.read_bytes()[16:24])  # PNG width, height

    ctl = tmp_path / "close.jsonl"
    ctl.write_text(json.dumps({"t": "do_dev", "do": "close"}), encoding="utf-8")
    said = {}
    for name, extra in (("tools", []), ("alone", ["--no-tools"]), ("closed", ["--control", str(ctl)])):
        out = tmp_path / f"{name}.png"
        cmd = play.command(g, level, tmp_path) + ["--inputs", str(ins), "--ticks", "120", "--screenshot", str(out)] + extra
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=120, encoding="utf-8", errors="replace")
        assert r.returncode == 0, r.stderr
        assert out.stat().st_size > 5000
        said[name] = r.stderr
    games = {size(tmp_path / f"{n}.png") for n in ("tools", "alone", "closed")}
    assert len(games) == 1, games  # the game window is the same with or without the tools
    assert (tmp_path / "tools.png").read_bytes() == (tmp_path / "alone.png").read_bytes(), "the tools draw nothing over the game"
    assert not (tmp_path / "alone_tools.png").exists()
    # the developer window is one window of its own, the prompt in it: its size is its own, not the game's
    (tw, th), (gw, gh) = size(tmp_path / "tools_tools.png"), games.pop()
    assert not (tmp_path / "tools_prompt.png").exists()
    assert 340 <= tw < gw and th >= 600, (tw, th, gw, gh)
    # its close button takes it away and the game goes on (the report key brings it back)
    assert not (tmp_path / "closed_tools.png").exists() and "개발자 창을 닫았습니다" in said["closed"]


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_a_run_that_stops_midway_makes_no_picture_and_says_why(tmp_path, monkeypatch):
    """--inputs with a command the rules refuse: the picture was of the moment where it stopped, and nothing said so."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    base = play.command(load_game("delve"), CASES["delve"][0], tmp_path) + ["--no-tools", "--ticks", "60"]
    right = {"tick": 20, "cmd": {"type": "move", "dx": 1, "dy": 0}}
    for name, given, words in (("good", [right], []),
                               ("refused", [right, {"tick": 30, "cmd": {"type": "move", "dx": 5, "dy": 0}}], ["dx", "no picture was made", "tick 30 of 60"]),
                               ("misspelt", [right, {"at": 30, "cmd": {"type": "move", "dx": 1, "dy": 0}}], ["number 2", '"at"'])):
        ins, out = tmp_path / f"{name}.json", tmp_path / f"{name}.png"
        ins.write_text(json.dumps(given), encoding="utf-8")
        r = subprocess.run(base + ["--inputs", str(ins), "--screenshot", str(out)], capture_output=True, text=True, timeout=120,
                           encoding="utf-8", errors="replace")
        assert (r.returncode, out.exists()) == ((2, False) if words else (0, True)) and all(w in r.stderr for w in words), (name, r.stderr)


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_while_the_game_is_paused_ticks_go_on_and_the_picture_stands(tmp_path, monkeypatch):
    """The game's own pause (the pause key and the pause menu send it): the rules get every tick,
    and what a game leaves as it stands looks stopped, its frame animations too."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("tilerun")
    level = CASES["tilerun"][0]
    walk = [{"tick": 2, "cmd": {"type": "move", "dir": 1}}]

    def shot(name: str, ticks: int, script: list) -> bytes:
        ins, out = tmp_path / f"{name}.json", tmp_path / f"{name}.png"
        ins.write_text(json.dumps(script), encoding="utf-8")
        cmd = play.command(g, level, tmp_path) + ["--no-tools", "--mute", "--inputs", str(ins), "--ticks", str(ticks), "--screenshot", str(out)]
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=120, encoding="utf-8", errors="replace")
        assert r.returncode == 0, r.stderr
        return out.read_bytes()

    at_40 = shot("at_40", 40, walk)
    paused = shot("paused", 133, walk + [{"tick": 40, "cmd": {"type": "pause", "on": True}}])
    assert paused == at_40, "93 paused ticks later the picture is the one of tick 40"
    assert shot("on", 133, walk) != at_40, "(unpaused, it is another picture by then)"
    resumed = shot("resumed", 153, walk + [{"tick": 40, "cmd": {"type": "pause", "on": True}}, {"tick": 133, "cmd": {"type": "pause", "on": False}}])
    assert resumed == shot("at_60", 60, walk), "and it goes on from where it stood"

    # the pause key itself (here pressed by a script line): the window tells the rules
    def keyed(name: str, ticks: int, *lines: dict) -> bytes:
        ctl, out = tmp_path / f"{name}.jsonl", tmp_path / f"{name}.png"
        ctl.write_text("".join(json.dumps(m) + "\n" for m in lines), encoding="utf-8")
        cmd = play.command(g, level, tmp_path) + ["--no-tools", "--mute", "--control", str(ctl), "--ticks", str(ticks), "--screenshot", str(out)]
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=120, encoding="utf-8", errors="replace")
        assert r.returncode == 0, r.stderr
        return out.read_bytes()

    assert keyed("key_120", 120, {"t": "do_pause"}) == keyed("key_5", 5, {"t": "do_pause"}), "paused from the start: nothing moves"
    assert keyed("free_120", 120) != keyed("free_5", 5)


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_a_menu_covers_the_game_and_saves_show_their_load_item(tmp_path, monkeypatch):
    """look.json menus: --menu opens one in a screenshot; "if_saved" items appear once the save exists."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("delve")
    level = CASES["delve"][0]
    base = play.command(g, level, tmp_path) + ["--no-tools", "--ticks", "30"]

    def shot(name: str, *extra: str) -> bytes:
        out = tmp_path / f"{name}.png"
        r = subprocess.run(base + ["--screenshot", str(out), *extra], capture_output=True, text=True, timeout=120,
                           encoding="utf-8", errors="replace")
        assert r.returncode == 0, r.stderr
        return out.read_bytes()

    plain, paused = shot("plain"), shot("pause", "--menu", "pause")
    assert plain != paused, "the menu draws over the game"
    assert shot("plain2") == plain, "a screenshot does not open the start menu by itself"
    # a save file in the window's home: the pause menu gains its "load" line
    home = Path(base[base.index("--home") + 1])
    (home / "saves" / "delve").mkdir(parents=True, exist_ok=True)
    (home / "saves" / "tilerun").mkdir(parents=True, exist_ok=True)
    (home / "saves" / "tilerun" / "save.json").write_text("{}", encoding="utf-8")
    assert shot("pause_other", "--menu", "pause") == paused, "another game's save is not this game's"
    (home / "saves" / "delve" / "save.json").write_text("{}", encoding="utf-8")
    assert shot("pause_saved", "--menu", "pause") != paused
    # a menu that is not there: no picture of the game without it, which would pass for one of the menu
    r = subprocess.run(base + ["--screenshot", str(tmp_path / "x.png"), "--menu", "nope"], capture_output=True, text=True,
                       timeout=120, encoding="utf-8", errors="replace")
    assert (r.returncode, (tmp_path / "x.png").exists()) == (2, False) and "nope" in r.stderr and "pause" in r.stderr, r.stderr


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_an_aseprite_file_is_a_sprite_and_a_players_keys_show(tmp_path, monkeypatch):
    """A look.json sprite may name an .aseprite file; keys.json in the window's home replaces look.json's keys."""
    import shutil
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("tilerun")
    level = CASES["tilerun"][0]
    base = play.command(g, level, tmp_path) + ["--no-tools", "--ticks", "5"]
    look = json.loads(play.look_file(g).read_text(encoding="utf-8"))
    game_dir = tmp_path / "game"
    shutil.copytree(play.look_file(g).parent / "sprites", game_dir / "sprites")
    shutil.copy(ROOT / "native" / "dive_play" / "tests" / "data" / "test.aseprite", game_dir / "sprites" / "hero.aseprite")

    def shot(name: str, look: dict, *extra: str) -> tuple[bytes, str]:
        (game_dir / "look.json").write_text(json.dumps(look), encoding="utf-8")
        cmd = list(base)
        cmd[cmd.index("--look") + 1] = str(game_dir / "look.json")
        out = tmp_path / f"{name}.png"
        r = subprocess.run(cmd + ["--screenshot", str(out), *extra], capture_output=True, text=True, timeout=120,
                           encoding="utf-8", errors="replace")
        assert r.returncode == 0, r.stderr
        return out.read_bytes(), r.stderr

    plain, _ = shot("plain", look)
    look["kinds"]["player"]["sprite"] = {"image": "sprites/hero.aseprite", "tag": "all"}
    ase, err = shot("ase", look)
    # (the window's own messages; a software renderer may print warnings of its own)
    # (and the desktop's libraries say so where there is no XDG_RUNTIME_DIR, as on a CI runner)
    err = "\n".join(line for line in err.splitlines() if not line.startswith("error: XDG_RUNTIME_DIR "))
    assert ase != plain and "오류" not in err and "그림:" not in err and not err.startswith("error"), err
    look["kinds"]["player"]["sprite"] = {"image": "sprites/hero.aseprite", "tag": "tail"}
    assert shot("ase_tail", look)[0] not in (ase, plain), "another tag, other frames"
    look["kinds"]["player"]["sprite"] = {"image": "sprites/missing.aseprite"}
    missing, _ = shot("missing", look)
    assert missing not in (ase, plain), "a missing file falls back to the colour box"

    keys, _ = shot("keys", look, "--menu", "keys")
    (tmp_path / "keys").mkdir()
    (tmp_path / "keys" / "tilerun.json").write_text(json.dumps({"jump.pressed": ["K"]}), encoding="utf-8")
    assert shot("keys2", look, "--menu", "keys")[0] != keys, "the player's key shows on the key screen"


@pytest.mark.skipif(sys.platform != "win32" and not os.environ.get("DISPLAY"), reason="needs a desktop to open windows")
def test_a_report_plays_again_and_any_tick_of_it_shows(tmp_path, monkeypatch):
    """The timeline: --replay opens a filed report at its first tick; --look-at shows another
    tick of it, the same picture the game had at that tick the first time."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("tilerun")
    level = CASES["tilerun"][0]
    ins = tmp_path / "in.json"
    ins.write_text(json.dumps(inputs("tilerun", 0, 400)), encoding="utf-8")
    base = play.command(g, level, tmp_path) + ["--no-tools"]
    rep = tmp_path / "r001.json"
    r = subprocess.run(base + ["--headless", "--inputs", str(ins), "--ticks", "400", "--report", str(rep)],
                       capture_output=True, text=True, encoding="utf-8", timeout=120)
    assert r.returncode == 0, r.stderr

    def shot(name: str, *extra: str) -> tuple[bytes, str]:
        out = tmp_path / f"{name}.png"
        r = subprocess.run(base + ["--screenshot", str(out), *extra], capture_output=True, text=True, encoding="utf-8", timeout=120)
        assert r.returncode == 0, r.stderr
        return out.read_bytes(), r.stderr

    first, err = shot("first", "--replay", str(rep))
    assert "differ" not in err, err
    # (at a tick over which no event's words hang: a moment looked back at shows none)
    at240, _ = shot("at240", "--replay", str(rep), "--look-at", "240")
    played, _ = shot("played", "--inputs", str(ins), "--ticks", "240")
    back, _ = shot("back", "--inputs", str(ins), "--ticks", "400", "--look-at", "240")
    assert first != at240
    assert at240 == played == back, "tick 240 looks the same played, replayed from the report, and looked back at"
    # a report of other rules: the window says from which tick the states differ
    bad = json.loads(rep.read_text(encoding="utf-8"))
    bad["state_hashes"][2][1] = "0" * len(bad["state_hashes"][2][1])
    (tmp_path / "bad.json").write_text(json.dumps(bad), encoding="utf-8")
    _, err = shot("bad", "--replay", str(tmp_path / "bad.json"))
    assert f"differ from the report's from tick {bad['state_hashes'][2][0]}" in err, err
    # and of one that ends where the rules failed that they did (nothing on the timeline shows it)
    stopped = "마지막 틱 바로 다음에 규칙 오류로 멈췄습니다"
    assert stopped not in err
    (tmp_path / "failed.json").write_text(json.dumps({**json.loads(rep.read_text(encoding="utf-8")), "failed": "right after this moment ..."}), encoding="utf-8")
    _, err = shot("failed", "--replay", str(tmp_path / "failed.json"))
    assert stopped in err and "differ" not in err, err
    # a tick that the report does not have, or a file that cannot be written: no picture, and not the end of a run that made one
    for name, extra, words in (("gone", ("--look-at", "9999"), "this play has the ticks"), ("not there/x", (), "no picture was made")):
        out = tmp_path / f"{name}.png"
        r = subprocess.run(base + ["--screenshot", str(out), "--replay", str(rep), *extra], capture_output=True, text=True, encoding="utf-8", timeout=120)
        assert (r.returncode, out.exists()) == (2, False) and words in r.stderr, (name, r.stderr)


def test_a_level_written_by_hand_gives_one_entity_its_own_values(tmp_path, monkeypatch):
    """A level is a text file: its tiles, and over them a header with what single entities have of
    their own ("props"). Written by hand or by an AI, it plays; a value the kind does not have is
    refused by the rules, with the reason."""
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    g = load_game("delve")
    level = tmp_path / "ed_1.txt"
    level.write_text('{"props": [{"at": [3, 2], "hp": 9}]}\n---\n#######.\n#...S.#.\n#.#S..#.\n#P...E#.\n#######.\n', encoding="utf-8")
    base = play.command(g, level, tmp_path)
    rep = tmp_path / "r.json"
    r = subprocess.run(base + ["--headless", "--ticks", "1", "--report", str(rep)], capture_output=True, text=True, encoding="utf-8", timeout=120)
    assert r.returncode == 0, r.stderr
    slimes = [e["hp"] for e in json.loads(rep.read_text(encoding="utf-8"))["keyframe_state"]["entities"] if e["kind"] == "slime"]
    assert sorted(slimes) == [2, 9], slimes
    level.write_text(level.read_text(encoding="utf-8").replace('"hp"', '"hpp"'), encoding="utf-8")
    r = subprocess.run(base + ["--headless", "--ticks", "1"], capture_output=True, text=True, encoding="utf-8", timeout=120)
    assert r.returncode != 0 and "has no field" in r.stderr, r.stderr
