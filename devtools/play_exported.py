"""Plays an exported game the way a player does: its window is open and the keys come from the
operating system, not from a file of inputs. What came of them is read from the window's own
trace (`DIVE_TRACE`; its lines are listed in docs/dev/exporting.md) and from the save files in its home folder.

  uv run python devtools/play_exported.py dist/mygame/MyGame plan.json [--home DIR]

The plan is a JSON list of steps, done in order:

  {"press": "Enter"}                      a key down and up (names as in look.json "input")
  {"press": "Right", "ms": 400}           held that long
  {"press": ["Right", "Up"], "ms": 300}   held together
  {"press": "Right", "ticks": 30}         held for that many ticks of the game (a slow machine
                                          plays the same game; exact to about five ticks). They
                                          have 30 seconds, or "within"
  {"press": "Right", "until": {"t": "menu", "name": "clear"}, "within": 20}
                                          held until the window says so
  {"wait": 500}                           milliseconds
  {"wait_ticks": 30}                      as "ticks", with no key held (the other side's turn). They
                                          go on in a menu and in a pause too
  {"expect": {"t": "menu", "name": "clear"}, "within": 10}
                                          a trace line with these values, new since the last
                                          expect or "again", within that many seconds (default 10)
  {"saved": "save"}                       the save file of that name is there and reads as JSON
  {"again": true}                         close the window and start the game once more (same home)
  {"closed": true, "within": 5}           the window has closed by itself (after "quit"), with exit code 0
  {"args": ["--seed", "7"]}               only as the first step: what the game is started with. With a
                                          seed the same random numbers come in the same order each time
                                          (shuffled cards, dice). Keys come some ticks earlier or later:
                                          a game that draws by time as well can still go another way

After a press the plan waits 150 ms; "after": 0 in that step changes it. A step may carry "say": a few words for
the log. Any other word is an error. Exit code 0 when every step held. (There is no step for the mouse yet.)

Keys reach the window as the system's own: on Windows SendInput while the game's window is in
front (else WM_KEYDOWN/WM_KEYUP posted to it), on Linux the XTEST extension while it has the focus and
libXtst is there, else XSendEvent. (Both are X11's: under Wayland, too, the game opens a window of X11.)
LeftShift, LeftControl and LeftAlt can be held ("ms", "ticks", "until", or together with another key) only as the
system's own; where they cannot be, the step fails.
"""

from __future__ import annotations

import argparse
import ctypes
import ctypes.util
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# name -> (X11 keysym, Windows virtual key)
KEYS: dict[str, tuple[int, int]] = {
    "Left": (0xFF51, 0x25), "Up": (0xFF52, 0x26), "Right": (0xFF53, 0x27), "Down": (0xFF54, 0x28),
    "Enter": (0xFF0D, 0x0D), "Escape": (0xFF1B, 0x1B), "Space": (0x20, 0x20), "Tab": (0xFF09, 0x09),
    "Backspace": (0xFF08, 0x08), "Shift": (0xFFE1, 0x10), "Ctrl": (0xFFE3, 0x11),
    "Insert": (0xFF63, 0x2D), "Delete": (0xFFFF, 0x2E), "Home": (0xFF50, 0x24), "End": (0xFF57, 0x23),
    "PageUp": (0xFF55, 0x21), "PageDown": (0xFF56, 0x22),
    "Minus": (0x2D, 0xBD), "Equals": (0x3D, 0xBB), "LeftBracket": (0x5B, 0xDB), "RightBracket": (0x5D, 0xDD), "Backslash": (0x5C, 0xDC),
    "Semicolon": (0x3B, 0xBA), "Quote": (0x27, 0xDE), "Comma": (0x2C, 0xBC), "Period": (0x2E, 0xBE), "Slash": (0x2F, 0xBF), "Backtick": (0x60, 0xC0),
    "LeftShift": (0xFFE1, 0xA0), "RightShift": (0xFFE2, 0xA1), "LeftControl": (0xFFE3, 0xA2), "RightControl": (0xFFE4, 0xA3),
    "LeftAlt": (0xFFE9, 0xA4), "RightAlt": (0xFFEA, 0xA5),
    **{f"F{n}": (0xFFBD + n, 0x6F + n) for n in range(1, 13)},
    **{chr(c): (c + 32, c) for c in range(ord("A"), ord("Z") + 1)},
    **{str(n): (0x30 + n, 0x30 + n) for n in range(10)},
}
# (the keys whose WM_KEY* messages carry the "extended" bit)
WIN_EXTENDED = {"Left", "Up", "Right", "Down", "Insert", "Delete", "Home", "End", "PageUp", "PageDown", "RightControl", "RightAlt"}
# (a message names Shift, Control and Alt without their side, which its scan code tells)
WIN_SIDES = {0xA0: 0x10, 0xA1: 0x10, 0xA2: 0x11, 0xA3: 0x11, 0xA4: 0x12, 0xA5: 0x12}


class PlayError(Exception):
    pass


def key(name: str) -> tuple[int, int]:
    k = KEYS.get(name) or KEYS.get(name.upper() if len(name) == 1 else name)
    if k is None:
        raise PlayError(f"no key named {name!r} here (known: the names of look.json's keys, docs/dev/look_json.md; a gamepad's are not)")
    return k


def alone(name: str) -> None:
    """Before a key is held for the window alone: whether these three are down it asks the system, which knows nothing of it.
    (That they go down it hears, as of any key. "Shift" and "Ctrl" stay as they were: plans hold them as a key that their
    game does not use.)"""
    if name in ("LeftShift", "LeftControl", "LeftAlt"):
        raise PlayError(f"{name!r} cannot be held: the game sees it down only while the game's window is in front (on Linux with libXtst installed)")


class WindowsKeys:
    """Key presses for the window of the game's process: the system's own input (SendInput) while
    the window is in front, else WM_KEYDOWN/WM_KEYUP posted to it."""
    holds = False   # does the step hold its keys for some time, or several together?

    def __init__(self, pid: int, timeout: float, alive):
        from ctypes import wintypes
        u = self.u = ctypes.WinDLL("user32", use_last_error=True)
        k = ctypes.WinDLL("kernel32", use_last_error=True)
        u.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
        u.MapVirtualKeyW.argtypes = [wintypes.UINT, wintypes.UINT]
        u.GetForegroundWindow.restype = wintypes.HWND
        u.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
        u.GetWindowThreadProcessId.restype = wintypes.DWORD
        u.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
        u.IsWindowVisible.argtypes = [wintypes.HWND]
        u.IsWindow.argtypes = [wintypes.HWND]
        u.SetForegroundWindow.argtypes = [wintypes.HWND]
        u.BringWindowToTop.argtypes = [wintypes.HWND]
        u.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
        u.AttachThreadInput.argtypes = [wintypes.DWORD, wintypes.DWORD, wintypes.BOOL]
        u.keybd_event.argtypes = [wintypes.BYTE, wintypes.BYTE, wintypes.DWORD, ctypes.c_void_p]
        u.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
        self.hwnd = None
        self.held: set[str] = set()     # the keys that are down for the whole system
        found: list[tuple[int, int]] = []
        proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

        def each(hwnd, _):
            p = wintypes.DWORD()
            u.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
            if p.value == pid and u.IsWindowVisible(hwnd):
                r = wintypes.RECT()
                u.GetWindowRect(hwnd, ctypes.byref(r))
                found.append(((r.right - r.left) * (r.bottom - r.top), hwnd))
            return True

        each_c = proc(each)
        end = time.monotonic() + timeout
        while time.monotonic() < end and alive():
            found.clear()
            u.EnumWindows(each_c, 0)
            if found and max(found)[0] > 10000:  # (the game's, not a helper window of a few pixels)
                break
            time.sleep(0.1)
        if not found:
            raise PlayError("the game opened no window")
        self.hwnd = max(found)[1]
        cls = ctypes.create_unicode_buffer(128)
        u.GetClassNameW(self.hwnd, cls, 128)
        if cls.value == "#32770":       # (an exported game that cannot start says why in a message box, and waits there for a click)
            raise PlayError("the game shows a message box instead of its window")
        time.sleep(0.5)
        # in front, so that the keys are the system's own. Windows lets a program bring a window
        # forward only when it had the last input: a tap on Alt gives it that, and joining the
        # input of the thread in front does it another way.
        ours, theirs = k.GetCurrentThreadId(), u.GetWindowThreadProcessId(u.GetForegroundWindow(), None)
        u.keybd_event(0x12, 0, 0, None)
        u.keybd_event(0x12, 0, 2, None)
        if theirs and theirs != ours:
            u.AttachThreadInput(ours, theirs, True)
        u.ShowWindow(self.hwnd, 5)
        u.BringWindowToTop(self.hwnd)
        u.SetForegroundWindow(self.hwnd)
        if theirs and theirs != ours:
            u.AttachThreadInput(ours, theirs, False)
        time.sleep(0.3)
        front = u.GetForegroundWindow() == self.hwnd
        print(f"  (keys: {'the system\'s input, the window is in front' if front else 'messages posted to the window, which is not in front'};"
              f" window class {cls.value}, {len(found)} windows)", flush=True)

    def _send(self, name: str, down: bool) -> None:
        from ctypes import wintypes
        vk = key(name)[1]
        # (up the way it went down, whatever is in front by then: it would stay down for every program)
        system = self.u.GetForegroundWindow() == self.hwnd if down else name in self.held
        if not system and not self.u.IsWindow(self.hwnd):
            return  # (the key that chose "quit" goes up after the window has gone)
        # (a Korean layout has Hanja and Hangul in the places of the right Control and Alt, and answers 0 for those two)
        scan = {0xA3: 0x1D, 0xA5: 0x38}.get(vk) or self.u.MapVirtualKeyW(vk, 0)
        ext = name in WIN_EXTENDED
        if system:

            class KEYBDINPUT(ctypes.Structure):
                _fields_ = [("wVk", wintypes.WORD), ("wScan", wintypes.WORD), ("dwFlags", wintypes.DWORD),
                            ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t)]

            class MOUSEINPUT(ctypes.Structure):  # (the largest of the union: it gives INPUT its size)
                _fields_ = [("dx", wintypes.LONG), ("dy", wintypes.LONG), ("mouseData", wintypes.DWORD), ("dwFlags", wintypes.DWORD),
                            ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t)]

            class U(ctypes.Union):
                _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT)]

            class INPUT(ctypes.Structure):
                _fields_ = [("type", wintypes.DWORD), ("u", U)]

            i = INPUT(type=1, u=U(ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=(0 if down else 2) | (1 if ext else 0), time=0, dwExtraInfo=0)))
            if self.u.SendInput(1, ctypes.byref(i), ctypes.sizeof(INPUT)) == 1:
                (self.held.add if down else self.held.discard)(name)
                return
        if down and self.holds:
            alone(name)
        lparam = 1 | (scan << 16) | ((1 << 24) if ext else 0)
        if not down:
            lparam |= (1 << 30) | (1 << 31)
        if not self.u.PostMessageW(self.hwnd, 0x0100 if down else 0x0101, WIN_SIDES.get(vk, vk), lparam) and self.u.IsWindow(self.hwnd):
            raise PlayError(f"the window took no key message ({ctypes.get_last_error()})")

    def down(self, name: str) -> None:
        self._send(name, True)

    def up(self, name: str) -> None:
        self._send(name, False)

    def close(self) -> None:
        pass


class _XKeyEvent(ctypes.Structure):
    _fields_ = [("type", ctypes.c_int), ("serial", ctypes.c_ulong), ("send_event", ctypes.c_int), ("display", ctypes.c_void_p),
                ("window", ctypes.c_ulong), ("root", ctypes.c_ulong), ("subwindow", ctypes.c_ulong), ("time", ctypes.c_ulong),
                ("x", ctypes.c_int), ("y", ctypes.c_int), ("x_root", ctypes.c_int), ("y_root", ctypes.c_int),
                ("state", ctypes.c_uint), ("keycode", ctypes.c_uint), ("same_screen", ctypes.c_int)]


class _XWindowAttributes(ctypes.Structure):
    _fields_ = [("x", ctypes.c_int), ("y", ctypes.c_int), ("width", ctypes.c_int), ("height", ctypes.c_int),
                ("border_width", ctypes.c_int), ("depth", ctypes.c_int), ("visual", ctypes.c_void_p), ("root", ctypes.c_ulong),
                ("c_class", ctypes.c_int), ("bit_gravity", ctypes.c_int), ("win_gravity", ctypes.c_int),
                ("backing_store", ctypes.c_int), ("backing_planes", ctypes.c_ulong), ("backing_pixel", ctypes.c_ulong),
                ("save_under", ctypes.c_int), ("colormap", ctypes.c_ulong), ("map_installed", ctypes.c_int),
                ("map_state", ctypes.c_int), ("all_event_masks", ctypes.c_long), ("your_event_mask", ctypes.c_long),
                ("do_not_propagate_mask", ctypes.c_long), ("override_redirect", ctypes.c_int), ("screen", ctypes.c_void_p)]


class X11Keys:
    """Key presses on an X display: XTEST when its library is there and the window has the focus, else XSendEvent."""
    holds = False   # (as above)

    def __init__(self, pid: int, timeout: float, alive):
        name = ctypes.util.find_library("X11") or "libX11.so.6"
        try:
            x = self.x = ctypes.CDLL(name)
        except OSError as e:
            raise PlayError(f"no libX11 to press keys with ({e})") from None
        x.XOpenDisplay.restype = ctypes.c_void_p
        x.XOpenDisplay.argtypes = [ctypes.c_char_p]
        x.XDefaultRootWindow.restype = ctypes.c_ulong
        x.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
        x.XKeysymToKeycode.restype = ctypes.c_ubyte
        x.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
        x.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
                                 ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_uint)]
        x.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(_XWindowAttributes)]
        x.XFree.argtypes = [ctypes.c_void_p]
        x.XGetInputFocus.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int)]
        x.XSetInputFocus.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
        x.XWarpPointer.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong] + [ctypes.c_int] * 2 + [ctypes.c_uint] * 2 + [ctypes.c_int] * 2
        x.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.POINTER(_XKeyEvent)]
        x.XFlush.argtypes = [ctypes.c_void_p]
        x.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
        x.XCloseDisplay.argtypes = [ctypes.c_void_p]
        x.XSetErrorHandler.restype = ctypes.c_void_p
        # (a window that goes away between two calls is not the end of this program)
        self._quiet = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda d, e: 0)
        x.XSetErrorHandler(self._quiet)
        self.d = x.XOpenDisplay(None)
        if not self.d:
            raise PlayError("no X display to press keys on (DISPLAY)")
        self.root = x.XDefaultRootWindow(self.d)
        self.pid = pid
        self.held: set[str] = set()     # the keys that are down for the whole display
        x.XInternAtom.restype = ctypes.c_ulong
        x.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
        x.XGetWindowProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long, ctypes.c_int, ctypes.c_ulong,
                                         ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
                                         ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong))]
        self.pid_atom = x.XInternAtom(self.d, b"_NET_WM_PID", 0)
        self.xtst = None
        try:
            if os.environ.get("DIVE_PRESS") == "send":  # (to try the other way where both are there)
                raise OSError
            t = ctypes.CDLL(ctypes.util.find_library("Xtst") or "libXtst.so.6")
            t.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
            self.xtst = t
        except OSError:
            pass
        end = time.monotonic() + timeout
        self.win = 0
        while not self.win and time.monotonic() < end and alive():
            self.win = self._window()
            if not self.win:
                time.sleep(0.1)
        if not self.win:
            raise PlayError("the game opened no window")
        time.sleep(0.3)
        self.focus()

    def _pid_of(self, win: int) -> int:
        kind, fmt, n, left, data = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)()
        if self.x.XGetWindowProperty(self.d, win, self.pid_atom, 0, 1, 0, 0, ctypes.byref(kind), ctypes.byref(fmt), ctypes.byref(n),
                                     ctypes.byref(left), ctypes.byref(data)) != 0 or not data:
            return 0
        pid = data[0] if n.value else 0
        self.x.XFree(data)
        return pid

    def _window(self) -> int:
        """The largest window of the game's process that shows. (On a desktop each window lies in a frame of the
        window manager's: one or two below the root.)"""
        best, size, among = 0, 0, [(self.root, 0)]
        while among:
            above, deep = among.pop()
            root, parent, kids, n = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
            if not self.x.XQueryTree(self.d, above, ctypes.byref(root), ctypes.byref(parent), ctypes.byref(kids), ctypes.byref(n)):
                continue
            for i in range(n.value):
                a = _XWindowAttributes()
                if not self.x.XGetWindowAttributes(self.d, kids[i], ctypes.byref(a)) or a.map_state != 2:
                    continue
                if self._pid_of(kids[i]) != self.pid:
                    among += [(kids[i], deep + 1)] * (deep < 2)
                elif a.width * a.height > size:
                    best, size = kids[i], a.width * a.height
            if kids:
                self.x.XFree(kids)
        return best

    def _in_front(self) -> bool:
        win, back = ctypes.c_ulong(), ctypes.c_int()
        self.x.XGetInputFocus(self.d, ctypes.byref(win), ctypes.byref(back))
        return win.value == self.win

    def focus(self) -> None:
        self.x.XSetInputFocus(self.d, self.win, 1, 0)  # RevertToPointerRoot, CurrentTime
        self.x.XWarpPointer(self.d, 0, self.win, 0, 0, 0, 0, 0, 0, 20, 20)
        self.x.XSync(self.d, 0)

    def _send(self, name: str, down: bool) -> None:
        code = self.x.XKeysymToKeycode(self.d, key(name)[0])
        if not code:
            raise PlayError(f"this display's keyboard has no key for {name!r}")
        # (as on Windows: pressed for the display only while the game has the focus, and up the way it went down)
        if self.xtst is not None and (self._in_front() if down else name in self.held):
            self.xtst.XTestFakeKeyEvent(self.d, code, 1 if down else 0, 0)
            (self.held.add if down else self.held.discard)(name)
        else:
            if down and self.holds:
                alone(name)
            e = _XKeyEvent(type=2 if down else 3, display=self.d, window=self.win, root=self.root, time=0,
                           x=1, y=1, x_root=1, y_root=1, state=0, keycode=code, same_screen=1)
            self.x.XSendEvent(self.d, self.win, 1, 1 if down else 2, ctypes.byref(e))
        self.x.XFlush(self.d)

    def down(self, name: str) -> None:
        self._send(name, True)

    def up(self, name: str) -> None:
        self._send(name, False)

    def close(self) -> None:
        if self.d:      # (once: when a second start fails this comes twice)
            self.x.XCloseDisplay(self.d)
            self.d = None


def keys_for(pid: int, alive, timeout: float = 60.0):
    """alive: does the game still run? (one that has ended opens no window any more)"""
    return (WindowsKeys if sys.platform == "win32" else X11Keys)(pid, timeout, alive)


class Game:
    """One run of the executable, its window open."""

    def __init__(self, exe: Path, home: Path, trace: Path, more: list[str]):
        env = {**os.environ, "DIVE_TRACE": str(trace)}
        if sys.platform.startswith("linux"):    # (without these it opens a window of X11: the keys reach no other)
            env.update(WAYLAND_DISPLAY="", WAYLAND_SOCKET="")
        # (a file: a pipe that nobody reads while it plays is full after 4 KB on Windows, and the game stands still at its next line)
        self.err = tempfile.TemporaryFile()
        self.p = subprocess.Popen([str(exe), "--home", str(home), "--mute", *more], env=env,
                                  stdout=subprocess.DEVNULL, stderr=self.err)
        try:
            self.keys = keys_for(self.p.pid, alive=lambda: self.p.poll() is None)
        except PlayError as e:
            ended = "" if self.p.poll() is None else f" (it ended with exit code {self.p.returncode})"
            raise PlayError(f"{e}{ended}: {self.stop()[-400:]}") from None
        except BaseException:   # (Ctrl+C while the window is waited for)
            self.stop()
            raise

    def stop(self) -> str:
        if self.p.poll() is None:
            self.p.terminate()
            try:
                self.p.wait(10)
            except subprocess.TimeoutExpired:
                self.p.kill()
                self.p.wait()
        self.err.seek(0)
        err = self.err.read().decode("utf-8", "replace")
        self.err.truncate(0)    # (told once: a step that failed has it in its own words)
        return err


def no_panic(err: str) -> None:
    # (the line Rust writes when a thread stops on an error: "thread 'main' panicked at src/lib.rs:3:5:", with the thread's
    # number after its name in newer ones. The word alone may be the game's own: "Command refused: the herd has panicked")
    bad = [l for l in err.splitlines() if l.startswith("thread ") and " panicked" in l]
    if bad:
        raise PlayError(f"the game panicked: {bad[0][:300]}")


# what a step says -> what else it may say
STEPS = {"press": {"ms", "ticks", "until", "within", "after"}, "wait": set(), "wait_ticks": {"within"}, "expect": {"within"}, "saved": set(),
         "again": set(), "closed": {"within"}, "args": set()}


def check(plan) -> None:
    """A misspelt word would be passed over and the step would hold."""
    if not isinstance(plan, list) or not plan:
        raise PlayError("the plan is a list of steps, one at least")
    for n, step in enumerate(plan, 1):
        what = STEPS.keys() & step.keys() if isinstance(step, dict) else set()
        if len(what) != 1:
            raise PlayError(f"step {n}: not a step: {step}")
        if more := step.keys() - what - STEPS[min(what)] - {"say"}:
            raise PlayError(f"step {n}: {', '.join(sorted(more))}: not a word of {min(what)!r}")
        if "press" in step:
            keys = [step["press"]] if isinstance(step["press"], str) else step["press"]
            if not isinstance(keys, list) or not keys or not all(isinstance(k, str) for k in keys):
                raise PlayError(f"step {n}: press takes a key's name or a list of them, not {step['press']!r}")
            for k in keys:
                key(k)
        if "args" in step and (n > 1 or not isinstance(step["args"], list) or not all(isinstance(a, str) for a in step["args"])):
            raise PlayError(f"step {n}: args is the first step of a plan, with a list of texts such as [\"--seed\", \"7\"]")


def lines(trace: Path) -> list[dict]:
    text = ""
    for left in reversed(range(5)):
        if not trace.is_file():
            return []
        try:
            text = trace.read_text(encoding="utf-8", errors="replace")
            break
        except OSError as e:
            # (the game writes in it at this moment: on some disks, such as a Windows folder seen from WSL, a read fails then)
            if not left:
                raise PlayError(f"the trace does not read: {e}") from None
            time.sleep(0.03)
    out = []
    for l in text.splitlines():
        try:
            out.append(json.loads(l))
        except ValueError:
            pass
    return out


def gone(said: list[dict]) -> int:
    """How many ticks went by in these lines, by their numbers: a slow machine plays several in a frame, and the window
    writes one line for them. (A new level sets the number back, and a loaded save to its own.)"""
    n, at = 0, None
    for l in said:
        if "tick" in l:
            if at is not None and l["t"] != "load":
                n += max(0, l["tick"] - at)
            at = l["tick"]
    return n


def wait_for(g: Game, trace: Path, seen: int, want, within: float, n: int) -> int:
    """Waits for a trace line after the first `seen` that has the values of `want` (or that the
    function `want` takes); returns how many lines are used up then."""
    fits = want if callable(want) else (lambda l: all(l.get(k) == v for k, v in want.items()))
    told = "the tick" if callable(want) else json.dumps(want, ensure_ascii=False)
    end = time.monotonic() + within
    while True:
        over = g.p.poll() is not None
        got = lines(trace)
        hit = next((i for i in range(seen, len(got)) if fits(got[i])), None)
        if hit is not None:
            return hit + 1
        if over:
            raise PlayError(f"step {n}: the game ended (exit code {g.p.returncode}) before {told}: {g.stop()[-400:]}")
        if time.monotonic() > end:
            rest = [l for l in got[seen:] if l.get("t") != "tick"][-12:]
            raise PlayError(f"step {n}: no {told} within {within} s. The window said since the last expect: {json.dumps(rest, ensure_ascii=False)}")
        time.sleep(0.03)


def go_on(g: Game, trace: Path, ticks: int, within: float, n: int) -> None:
    """Waits until the game has gone on that many ticks from here."""
    told = len(lines(trace))
    end = time.monotonic() + within
    while gone(lines(trace)[told:]) < max(1, ticks):
        if g.p.poll() is not None:
            raise PlayError(f"step {n}: the game ended (exit code {g.p.returncode}) before it had gone on {ticks} ticks: {g.stop()[-400:]}")
        if time.monotonic() > end:
            raise PlayError(f"step {n}: the game did not go on {ticks} ticks within {within} s (60 ticks take a second at least: \"within\" gives them longer)")
        time.sleep(0.03)


def play(exe: Path, plan: list[dict], home: Path, more: list[str] | None = None, say=print) -> list[dict]:
    """Does the plan; returns the trace. Raises PlayError at the first step that does not hold."""
    check(plan)
    exe, home = Path(exe).resolve(), Path(home).resolve()
    home.mkdir(parents=True, exist_ok=True)
    trace = home / "trace.jsonl"
    trace.unlink(missing_ok=True)
    more = [*(more or []), *plan[0].get("args", [])]
    g = Game(exe, home, trace, more)
    seen = 0  # trace lines the expects have used up
    try:
        for n, step in enumerate(plan, 1):
            what = step.get("say") or json.dumps({k: v for k, v in step.items() if k != "say"}, ensure_ascii=False)
            say(f"  {n:>2}. {what}")
            if g.p.poll() is not None and not ({"again", "saved", "expect", "closed"} & step.keys()):
                raise PlayError(f"step {n}: the game is no longer running (exit code {g.p.returncode}): {g.stop()[-400:]}")
            if "press" in step:
                names = step["press"] if isinstance(step["press"], list) else [step["press"]]
                down = []
                g.keys.holds = len(names) > 1 or bool({"ms", "ticks", "until"} & step.keys())
                try:
                    for k in names:
                        g.keys.down(k)
                        down.append(k)
                    if "until" in step:
                        seen = wait_for(g, trace, seen, step["until"], step.get("within", 10), n)
                    elif "ticks" in step:
                        go_on(g, trace, step["ticks"], step.get("within", 30), n)
                    else:
                        time.sleep(step.get("ms", 80) / 1000)
                finally:
                    # (also when the game has ended: the key is down for the whole system)
                    for k in reversed(down):
                        g.keys.up(k)
                time.sleep(step.get("after", 150) / 1000)
            elif "wait" in step:
                time.sleep(step["wait"] / 1000)
            elif "wait_ticks" in step:
                go_on(g, trace, step["wait_ticks"], step.get("within", 30), n)
            elif "expect" in step:
                seen = wait_for(g, trace, seen, step["expect"], step.get("within", 10), n)
            elif "saved" in step:
                found = sorted(home.glob(f"saves/*/{step['saved']}.json"))
                if not found:
                    raise PlayError(f"step {n}: no save named {step['saved']!r} under {home / 'saves'}")
                try:
                    json.loads(found[0].read_text(encoding="utf-8"))
                except ValueError as e:
                    raise PlayError(f"step {n}: the save {found[0]} does not read: {e}") from None
            elif "closed" in step:
                try:
                    g.p.wait(step.get("within", 5))
                except subprocess.TimeoutExpired:
                    raise PlayError(f"step {n}: the window is still open") from None
            elif "again" in step:
                g.keys.close()
                no_panic(g.stop())
                seen = len(lines(trace))    # (what the run before said is not the next one's)
                g = Game(exe, home, trace, more)
            elif "args" not in step:    # (the game was started with those)
                raise PlayError(f"step {n}: not a step: {step}")
            # (after every step: the plan may be over then, or start the game again. A full stack or a fault in a graphics driver is no panic)
            if g.p.poll():
                raise PlayError(f"step {n}: the game ended with exit code {g.p.returncode}: {g.stop()[-400:]}")
        return lines(trace)
    finally:
        g.keys.close()
        no_panic(g.stop())


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("exe", type=Path)
    ap.add_argument("plan", type=Path)
    ap.add_argument("--home", type=Path, help="the game's home folder (saves); default: a new temporary one")
    a = ap.parse_args()
    try:
        plan = json.loads(a.plan.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError) as e:
        print(f"FAILED: {a.plan}: {e}")
        return 1
    with tempfile.TemporaryDirectory() as tmp:
        try:
            got = play(a.exe, plan, a.home or Path(tmp))
        except PlayError as e:
            print(f"FAILED: {e}")
            return 1
    print(f"ok: {len(plan)} steps, {len(got)} trace lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())
