"""The plan player for exported games (devtools/play_exported.py): what needs no window."""

import ctypes
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "devtools"))

import play_exported  # noqa: E402


def test_keys_have_the_names_look_json_uses():
    for name in ("Left", "Right", "Up", "Down", "Enter", "Escape", "Space", "A", "Z", "0", "9", "F1", "F12"):
        x, win = play_exported.key(name)
        assert x and win, name
    assert play_exported.key("a") == play_exported.key("A")
    assert play_exported.key("F12") == (0xFFC9, 0x7B)
    with pytest.raises(play_exported.PlayError, match="no key named"):
        play_exported.key("Hyper")
    # and all the others that the document names: the list there, up to the gamepad's
    page = (ROOT / "docs" / "dev" / "look_json.md").read_text(encoding="utf-8")
    names = re.findall(r"`(\w+)`", page.split("\nKey names (", 1)[1].split("\n* gamepad", 1)[0].split("\n", 1)[1])
    assert len(names) > 30 and all(play_exported.key(n) for n in names)
    assert len({play_exported.key(n) for n in names}) == len(set(names)), "no two of them are one key"


def test_trace_lines_that_do_not_read_are_left_out(tmp_path):
    f = tmp_path / "trace.jsonl"
    f.write_text('{"t": "start"}\nhalf a li\n{"t": "menu", "name": "title", "tick": 0}\n', encoding="utf-8")
    assert [l["t"] for l in play_exported.lines(f)] == ["start", "menu"]
    assert play_exported.lines(tmp_path / "none.jsonl") == []


def test_a_trace_that_cannot_be_read_for_a_moment_is_read_again(tmp_path, monkeypatch):
    """(A Windows folder seen from WSL, while the game writes there: errno 61, now and then. That was the end of the plan.)"""
    f = tmp_path / "trace.jsonl"
    f.write_text('{"t": "start"}\n', encoding="utf-8")
    real, fails = Path.read_text, []

    def read_text(self, *a, **k):
        if self == f and fails:
            raise fails.pop()
        return real(self, *a, **k)
    monkeypatch.setattr(Path, "read_text", read_text)
    fails += [OSError(61, "No data available")] * 4
    assert play_exported.lines(f) == [{"t": "start"}] and not fails
    fails += [OSError(61, "No data available")] * 5
    with pytest.raises(play_exported.PlayError, match="the trace does not read: .*No data available"):
        play_exported.lines(f)


def test_every_plan_is_made_of_known_steps_for_a_game_that_is_there():
    plans = sorted((ROOT / "tests" / "play_plans").glob("*.json"))
    assert plans
    for p in plans:
        assert (ROOT / "games" / p.stem / "look.json").is_file(), f"{p.name}: no such game"
        play_exported.check(json.loads(p.read_text(encoding="utf-8")))


@pytest.mark.parametrize("plan, says", [
    ([], "one at least"), ({"press": "A"}, "a list of steps"), (["wait"], "step 1: not a step"), ([{"wait": 1}, {"say": "x"}], "step 2: not a step"),
    ([{"press": "A", "wait": 1}], "not a step"), ([{"press": "A", "tick": 300}], "tick: not a word of 'press'"),
    ([{"expect": {"t": "menu"}, "whithin": 60}], "whithin: not a word of 'expect'"), ([{"press": []}], r"not \[\]"), ([{"press": 5}], "not 5"),
    ([{"press": ["A", "Hyper"]}], "no key named 'Hyper'"), ([{"wait": 1}, {"args": ["--seed", "7"]}], "step 2: args is the first step"),
    ([{"args": "--seed 7"}], "step 1: args is the first step of a plan, with a list of texts"), ([{"args": ["--seed", 7]}], "a list of texts")])
def test_a_plan_that_asks_for_nothing_or_in_unknown_words_is_refused(tmp_path, plan, says):
    """Before the game starts. (What was not understood was passed over, and the step held.)"""
    with pytest.raises(play_exported.PlayError, match=says):
        play_exported.play(tmp_path / "no.exe", plan, tmp_path)


def test_a_plan_that_does_not_read_is_named(tmp_path, monkeypatch, capsys):
    """(some editors put a mark before the text, or write it in the system's own encoding)"""
    import play_games
    played = []
    monkeypatch.setattr(play_exported, "play", lambda exe, plan, home: played.append(plan) or [])
    monkeypatch.setattr(play_games, "PLANS", tmp_path)
    plan = [{"wait": 1}]
    for name, there, said in (("mark", json.dumps(plan).encode("utf-8-sig"), "ok: 1 steps"), ("half", b'[{"wait": 1}', "half.json: "),
                              ("other", '[{"note": "기다린다"}]'.encode("cp949"), "other.json: "), ("none", None, "none.json")):
        f = tmp_path / f"{name}.json"
        if there is not None:
            f.write_bytes(there)
        monkeypatch.setattr(sys, "argv", ["play_exported.py", str(tmp_path / "no.exe"), str(f)])
        good = name == "mark"
        assert play_exported.main() == (0 if good else 1) and said in capsys.readouterr().out, name
        if not good:
            assert said in play_games.one(name, tmp_path, say=lambda s: None)
    assert played == [plan]


def name_of(code):
    return next((n for n, codes in play_exported.KEYS.items() if code in codes), code)


class User32:
    """Windows. `front`: the window that has the focus (7 is the game's); `system`: the keys that went down (True) and up
    for every program; `alone`: those sent to the game's window only; `places`: where each lies on the keyboard (scan
    code, extended), as the window is told. `layout`: the scan codes that the system knows."""

    def __init__(self):
        self.front, self.there, self.system, self.alone, self.places, self.layout = 7, True, [], [], [], {}

    def keys(self):
        k = play_exported.WindowsKeys.__new__(play_exported.WindowsKeys)
        k.u, k.hwnd, k.held = self, 7, set()
        return k

    def IsWindow(self, hwnd):
        return self.there

    def MapVirtualKeyW(self, vk, _):
        return self.layout.get(vk, 0)

    def GetForegroundWindow(self):
        return self.front

    def SendInput(self, n, i, size):
        k = i._obj.u.ki
        self.system.append((name_of(k.wVk), not k.dwFlags & 2))
        self.places.append((k.wScan, k.dwFlags & 1))
        return 1

    def PostMessageW(self, hwnd, message, vk, lparam):
        self.alone.append((name_of(vk), message == 0x0100))
        self.places.append((lparam >> 16 & 0xFF, lparam >> 24 & 1))
        return 1


class Display:
    """An X display, as User32. `tree`: {window: (its process, width, height, the windows in it)}, 1 is the root."""

    def __init__(self, tree=None):
        self.front, self.system, self.alone, self.tree, self.closed = 7, [], [], tree, []

    def keys(self):
        k = play_exported.X11Keys.__new__(play_exported.X11Keys)
        k.x, k.xtst, k.d, k.root, k.win, k.held, k.pid, k.pid_atom = self, self, 5, 1, 7, set(), 42, 0
        return k

    def XKeysymToKeycode(self, d, sym):
        return sym

    def XGetInputFocus(self, d, win, back):
        win._obj.value = self.front

    def XTestFakeKeyEvent(self, d, code, down, delay):
        self.system.append((name_of(code), down == 1))

    def XSendEvent(self, d, win, propagate, mask, e):
        self.alone.append((name_of(e._obj.keycode), e._obj.type == 2))

    def XFlush(self, d):
        pass

    def XCloseDisplay(self, d):
        self.closed.append(d)

    def XQueryTree(self, d, w, root, parent, kids, n):
        inside = self.tree[w][3]
        self.kept = (ctypes.c_ulong * max(1, len(inside)))(*inside)
        ctypes.pointer(kids._obj)[0] = ctypes.cast(self.kept, ctypes.POINTER(ctypes.c_ulong))
        n._obj.value = len(inside)
        return 1

    def XGetWindowAttributes(self, d, w, a):
        a._obj.map_state, a._obj.width, a._obj.height = 2, *self.tree[w][1:3]
        return 1

    def XGetWindowProperty(self, d, w, atom, start, long, delete, want, kind, fmt, n, left, data):
        self.pid = (ctypes.c_ulong * 1)(self.tree[w][0])
        n._obj.value = self.tree[w][0] != 0
        ctypes.pointer(data._obj)[0] = ctypes.cast(self.pid, ctypes.POINTER(ctypes.c_ulong))
        return 0

    def XFree(self, p):
        pass


@pytest.mark.parametrize("system", [User32, Display])
def test_a_key_goes_up_as_it_went_down_and_none_goes_to_another_program(system):
    """(One that went down for the whole system and up for the game alone stays down in every program.)"""
    s = system()
    keys = s.keys()
    keys.down("Shift")
    s.front = 99            # (a click into another window)
    keys.up("Shift")
    keys.down("A")
    keys.up("A")
    s.front = 7
    keys.down("Enter")      # ("Quit": the window is gone before the key goes up)
    s.front, s.there = 99, False
    keys.up("Enter")
    assert s.system == [("Shift", True), ("Shift", False), ("Enter", True), ("Enter", False)]
    assert s.alone == [("A", True), ("A", False)]


@pytest.mark.parametrize("front", [7, 99])
def test_a_key_is_pressed_in_its_own_place_on_a_korean_windows(front):
    """(The window goes by the place. That layout answers 0 for the right Control and Alt, where it has Hanja and Hangul: the
    game got the left ones.)"""
    s = User32()
    s.front, s.layout = front, {0xA1: 0x36, 0x2E: 0x53, 0x41: 0x1E}
    for name, place in {"RightControl": (0x1D, 1), "RightAlt": (0x38, 1), "RightShift": (0x36, 0), "Delete": (0x53, 1), "A": (0x1E, 0)}.items():
        s.keys().down(name)
        assert s.places.pop() == place, name
    # (and a message to the window alone names Shift, Control and Alt without their side, as the system's own do)
    assert [k for k, _ in s.system + s.alone] == [["Ctrl", 0x12, "Shift"], ["RightControl", "RightAlt", "RightShift"]][front == 7] + ["Delete", "A"]


@pytest.mark.parametrize("desktop, tree", [
    ("without a window manager", {1: (0, 0, 0, [5, 7]), 5: (99, 1920, 1080, []), 7: (42, 960, 540, [])}),
    ("every window in a frame", {1: (0, 0, 0, [5, 6]), 5: (99, 1920, 1080, []), 6: (0, 964, 570, [7]), 7: (42, 960, 540, [])}),
    ("in two frames, and a small window beside it", {1: (0, 0, 0, [4, 5]), 4: (99, 964, 570, [6]), 5: (99, 20, 20, [8]), 6: (0, 960, 540, [7]),
                                                     7: (42, 960, 540, []), 8: (42, 10, 10, [])})])
def test_the_games_window_is_found_on_a_linux_desktop(desktop, tree):
    assert Display(tree).keys()._window() == 7, desktop


@pytest.mark.parametrize("system", [User32, Display])
@pytest.mark.parametrize("how", [{"ms": 1}, {"ticks": 1}, {"until": {"t": "menu"}}, {"with": "Z"}])
def test_a_key_that_the_game_would_not_see_held_is_an_error(plays, system, how):
    """(Whether the left Shift, Control and Alt are down the window asks the system. Held for it alone they were nothing, and
    the step held: of LeftControl and Z the game saw Z. That they go down it hears, as of any key: a tap gets there.)"""
    s = system()
    s.front = 99
    for name in ("LeftShift", "LeftControl", "LeftAlt"):
        with pytest.raises(play_exported.PlayError, match=f"'{name}' cannot be held: the game sees it down only while the game's window is in front"):
            held = {"press": [name, how["with"]]} if "with" in how else {"press": name, **how}
            plays("import time; time.sleep(60)", [{"press": name, "after": 0}, held], lambda pid, alive: s.keys())
    # (Shift is a plan's way to wait: a key that its game does not use, held for some ticks)
    plays("import time; time.sleep(60)", [{"press": ["RightShift", "Shift"], "ms": 1}], lambda pid, alive: s.keys())
    assert (s.system, [down for _, down in s.alone]) == ([], [True, False] * 3 + [True, True, False, False])


def test_a_window_that_comes_to_the_front_later_gets_the_system_s_own_keys():
    s = User32()
    keys = s.keys()
    s.front = 99    # (Windows did not let it come to the front when it opened)
    keys.down("A")
    s.front = 7     # (somebody clicked it)
    keys.down("LeftShift")
    assert (s.alone, s.system) == ([("A", True)], [("LeftShift", True)])


# a game in Python: it writes the trace as the window does, and a key that goes down is a file in its home
GAME = """
import json, os, sys, time
trace = open(os.environ["DIVE_TRACE"], "a")
def note(**line):
    trace.write(json.dumps(line) + "\\n")
    trace.flush()
def wait_for(key):
    f = os.path.join(os.path.dirname(os.environ["DIVE_TRACE"]), key)
    while not os.path.exists(f):
        time.sleep(0.01)
    os.unlink(f)
"""
QUITS = GAME + """
note(t="menu", name="title", tick=0)
wait_for("Enter")
note(t="do", what="Quit", tick=9)
"""


class Keys:
    """`held`: what is down for the whole system. (F12 is not on this keyboard.)"""

    def __init__(self, home):
        self.home, self.held = home, set()

    def down(self, name):
        if name == "F12":
            raise play_exported.PlayError("no key for 'F12'")
        self.held.add(name)
        (self.home / name).touch()

    def up(self, name):
        self.held.discard(name)

    def close(self):
        pass


@pytest.fixture
def plays(monkeypatch, tmp_path):
    """plays(code, plan): the player with a game that is this Python code."""
    real, ran, asked, keys = subprocess.Popen, [], [], Keys(tmp_path)

    def play(code, plan, keys_for=lambda pid, alive: keys):
        def start(cmd, **k):
            asked.append(cmd)
            ran.append(real([sys.executable, "-c", code], creationflags=0x08000000 if os.name == "nt" else 0, **k))
            return ran[-1]
        monkeypatch.setattr(play_exported.subprocess, "Popen", start)
        monkeypatch.setattr(play_exported, "keys_for", keys_for)
        return play_exported.play(Path("game.exe"), plan, tmp_path, say=lambda s: None)
    play.ran, play.asked, play.keys = ran, asked, keys
    yield play
    for p in ran:
        p.kill()
        p.wait()


@pytest.mark.parametrize("case, step, says", [
    ("the Enter that chose Quit goes up after the game has ended", {"press": "Enter", "ms": 700}, None),
    ("the second of two keys cannot be pressed", {"press": ["Right", "F12"]}, "no key for 'F12'")])
def test_no_key_stays_down_when_the_game_ends_or_the_step_fails(plays, case, step, says):
    said = None
    try:
        plays(QUITS, [step])
    except play_exported.PlayError as e:
        said = str(e)
    assert (said, plays.keys.held) == (says, set()), case


@pytest.mark.parametrize("dies, says", [("sys.exit(3)", "exit code 3"), ("print(\"thread 'sound' panicked at sound.rs:1\", file=sys.stderr)", "the game panicked"),
                                        # (the whole of what it wrote is read: the rules stopped, the window said so again and again, and it went on)
                                        ("print(\"thread 'main' (7412) panicked at src/main.rs:2:5:\\n\" + \"Rules error: runtime error (panic): boom\\n\" * 30, file=sys.stderr)",
                                         "the game panicked")])
@pytest.mark.parametrize("then", [[], [{"again": True}, {"expect": {"t": "menu", "name": "title"}}]])
def test_a_game_that_dies_as_it_quits_does_not_pass(plays, dies, says, then):
    with pytest.raises(play_exported.PlayError, match=says):
        plays(QUITS + dies, [{"press": "Enter", "after": 700}, {"expect": {"t": "do", "what": "Quit"}}, {"closed": True}, *then])


def test_the_word_in_what_the_game_itself_says_is_no_panic(plays):
    """(The window writes its notices to stderr, and the reason of a refused command is in the game's own words.)"""
    says = "print('Command refused: the herd has panicked', file=sys.stderr)"
    plays(QUITS + says, [{"press": "Enter", "after": 700}, {"expect": {"t": "do", "what": "Quit"}}, {"closed": True}])
    play_exported.no_panic("Command refused: the herd has panicked\nshown: a thread panicked\nthread count: 4\n")
    for line in ("thread 'main' panicked at src/lib.rs:3:5:", "thread '<unnamed>' (41) panicked at a.rs:1:1:", "thread panicked while processing panic. aborting."):
        with pytest.raises(play_exported.PlayError, match="the game panicked: thread "):
            play_exported.no_panic(f"Command refused: no\n{line}\nnote: run with RUST_BACKTRACE=1\n")


@pytest.mark.parametrize("plan", [[{"wait": 1}], [{"press": "Right"}], [{"wait": 1}, {"again": True}]])
def test_a_game_that_dies_while_it_plays_does_not_pass(plays, monkeypatch, plan):
    """Nobody looked after the last step, nor before another start. (A full stack or a fault in a graphics driver is no panic.)"""
    step = SimpleNamespace(monotonic=time.monotonic, sleep=lambda s: plays.ran[-1].wait(60))    # (goes on until the game has ended)
    monkeypatch.setattr(play_exported, "time", step)
    with pytest.raises(play_exported.PlayError, match="exit code 3"):
        plays("import sys; sys.exit(3)", plan)


def ticks(*numbers):
    return [{"t": "tick", "tick": n} for n in range(*numbers)]


@pytest.mark.parametrize("case, said, up_at", [
    ("a line for each fifth tick", ticks(5, 200, 5), 50),
    ("a slow machine: up to eight ticks in a frame, and one line for them", ticks(8, 200, 8), 56),
    ("a save is loaded meanwhile", [*ticks(5, 20, 5), {"t": "load", "tick": 900}, *ticks(905, 999, 5)], 935),
    ("a new level begins meanwhile", [*ticks(100, 115, 5), {"t": "level", "tick": 112}, *ticks(5, 200, 5)], 40)])
def test_a_key_is_held_as_many_ticks_as_the_plan_asks_for(plays, monkeypatch, case, said, up_at):
    read, up = [], []

    def lines(trace):       # (the window has written one more whenever it is looked at)
        read.append(said[len(read)])
        return list(read)
    monkeypatch.setattr(play_exported, "lines", lines)
    monkeypatch.setattr(plays.keys, "up", lambda name: up.append(read[-1]["tick"]))
    plays("import time; time.sleep(60)", [{"press": "Right", "ticks": 40}])
    assert up == [up_at], case
    # and the plan waits as long with no key held
    read.clear()
    plays("import time; time.sleep(60)", [{"wait_ticks": 40}])
    assert (read[-2]["tick"], up) == (up_at, [up_at]), case    # (the last look is for what `play` returns)


def test_a_wait_that_is_too_long_for_its_time_says_so(plays):
    """(It asked whether a menu was open. Ticks go on there: 30 seconds were too few for that many.)"""
    with pytest.raises(play_exported.PlayError, match=r'did not go on 2400 ticks within 0.2 s \(60 ticks take a second at least: "within" gives them longer\)'):
        plays("import time; time.sleep(60)", [{"wait_ticks": 2400, "within": 0.2}])


def test_a_plan_starts_the_game_with_its_own_words_each_time(plays):
    """(--seed 7: the cards fall the same way in every run of the plan, the second start too.)"""
    plays("import time; time.sleep(60)", [{"args": ["--seed", "7"]}, {"again": True}, {"wait": 1}])
    assert [c[-2:] for c in plays.asked] == [["--seed", "7"]] * 2


def test_a_game_that_does_not_start_is_not_waited_for_and_says_why(plays):
    real, t = play_exported.keys_for, time.monotonic()

    def keys_for(pid, alive):
        while alive():
            time.sleep(0.01)
        return real(pid, alive)     # (looks for a window of that game)
    with pytest.raises(play_exported.PlayError, match=r"\(it ended with exit code 1\): error: no suitable graphics adapter"):
        plays("import sys; sys.exit('error: no suitable graphics adapter')", [{"wait": 1}], keys_for)
    assert time.monotonic() - t < 30


def test_a_game_may_say_as_much_as_it_likes(plays):
    """(Its words went into a pipe that nobody read while it played: after 4 KB on Windows it stood still.)"""
    code = "print('w' * 100_000, file=sys.stderr)\nnote(t='tick', tick=5)\nsys.exit(\"thread 'main' panicked at main.rs:1\")"
    with pytest.raises(play_exported.PlayError, match=r"(?s)^step \d: the game ended with exit code 1: .*panicked"):
        plays(GAME + code, [{"expect": {"t": "tick"}}, {"closed": True}])


def test_the_message_box_of_a_game_that_does_not_start_is_not_taken_for_its_window(plays, monkeypatch, tmp_path):
    """On Windows it says there why, and lives on until somebody clicks. (No box here: the system is a stand-in.)"""
    def process(w, pid):
        if pid:
            pid._obj.value = plays.ran[-1].pid

    def rect(w, r):
        r._obj.right, r._obj.bottom = 400, 180

    def name(w, text, n):
        text.value = "#32770"
    does = {"EnumWindows": lambda each, _: each(9, 0), "GetWindowThreadProcessId": process, "GetWindowRect": rect, "GetClassNameW": name,
            "IsWindowVisible": lambda w: play_exported.lines(tmp_path / "trace.jsonl") != []}
    system = type("System", (), {"__getattr__": lambda self, call: does.get(call, lambda *a: 0)})()
    monkeypatch.setattr(ctypes, "WinDLL", lambda *a, **k: system, raising=False)
    monkeypatch.setattr(ctypes, "WINFUNCTYPE", ctypes.CFUNCTYPE, raising=False)
    with pytest.raises(play_exported.PlayError, match="^the game shows a message box instead of its window: error: no suitable graphics adapter"):
        plays(GAME + "print('error: no suitable graphics adapter', file=sys.stderr, flush=True)\nnote(t='box')\ntime.sleep(60)",
              [{"wait": 1}], lambda pid, alive: play_exported.WindowsKeys(pid, 60, alive))


def test_ctrl_c_while_the_window_is_waited_for_ends_the_game(plays):
    def keys_for(pid, alive):
        raise KeyboardInterrupt
    with pytest.raises(KeyboardInterrupt):
        plays("import time; time.sleep(60)", [{"wait": 1}], keys_for)
    assert plays.ran[-1].poll() is not None


def test_a_second_start_that_fails_closes_the_display_once(plays):
    """(After {"again": true} has closed it, it is memory that was freed.)"""
    display = Display()
    found = iter([display.keys()])

    def keys_for(pid, alive):
        for keys in found:
            return keys
        raise play_exported.PlayError("the game opened no window")
    with pytest.raises(play_exported.PlayError, match="opened no window"):
        plays("import time; time.sleep(60)", [{"again": True}], keys_for)
    assert display.closed == [5]


def test_what_the_first_run_said_is_not_taken_for_the_second_ones(plays):
    """(Nobody quits the second one: that line is the first one's.)"""
    with pytest.raises(play_exported.PlayError, match="^step 5: no "):
        plays(QUITS, [{"press": "Enter"}, {"closed": True, "within": 60}, {"again": True}, {"expect": {"t": "menu", "name": "title"}},
                      {"expect": {"t": "do", "what": "Quit"}, "within": 0.5}])


def test_the_game_opens_a_window_that_the_keys_reach_where_wayland_runs(plays, monkeypatch):
    """It would take Wayland, and the keys are for windows of X11."""
    monkeypatch.setenv("WAYLAND_DISPLAY", "wayland-0")
    monkeypatch.setenv("DISPLAY", ":0")
    monkeypatch.setattr(play_exported, "sys", SimpleNamespace(platform="linux"))
    plays(GAME + 'note(t="start", wayland=os.environ.get("WAYLAND_DISPLAY", ""), x11=os.environ["DISPLAY"])',
          [{"expect": {"t": "start", "wayland": "", "x11": ":0"}}])


def test_a_game_is_played_where_its_export_lies(monkeypatch, tmp_path):
    """(The folder has the name of look.json export.id.)"""
    import play_games
    from dive import export
    made, played = tmp_path / "my-delve" / "Delve.exe", []
    monkeypatch.setattr(export, "export", lambda game, out, log: {"exe": made.name, "exe_bytes": 1, "path": str(made)})
    monkeypatch.setattr(play_exported, "play", lambda exe, plan, home, say: played.append(exe) or [])
    assert play_games.one("delve", tmp_path, say=lambda s: None) is None and played == [made]
