"""What the engine starts ends with the process that started it: nobody reads its answer any more."""

import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

from dive import feedback, review

ROOT = Path(__file__).resolve().parents[1]


def program(tmp_path: Path, code: str) -> subprocess.Popen:
    """A program of its own (a file: on Windows a hunt's workers load it again)."""
    p = tmp_path / "program.py"
    p.write_text(code, encoding="utf-8")
    return subprocess.Popen([sys.executable, "-X", "utf8", str(p)], env=os.environ | {"PYTHONPATH": str(ROOT)},
                            cwd=tmp_path, stdout=subprocess.PIPE, text=True)


def ends(pid: int) -> bool:
    end = time.time() + 15
    while feedback.pid_alive(pid) and time.time() < end:
        time.sleep(0.1)
    return not feedback.pid_alive(pid)


def test_a_call_of_the_engines_ai_ends_with_the_launcher(tmp_path):
    """The window is closed while a report is read: the call ran on for as long as it liked."""
    p = program(tmp_path, """
import os, sys, threading, time
from dive import ai
hangs = "import os, time; open('pid', 'w').write(str(os.getpid())); time.sleep(60)"
threading.Thread(target=ai._run, args=([sys.executable, "-c", hangs], "x", ".", dict(os.environ), 300), daemon=True).start()
while not (os.path.exists("pid") and open("pid").read()):
    time.sleep(0.05)
""")
    assert p.wait(60) == 0
    assert ends(int((tmp_path / "pid").read_text()))


def test_what_the_launchers_own_ai_did_is_recorded_before_the_launcher_ends(tmp_path, monkeypatch):
    """The window is closed while it works."""
    rules = tmp_path / "repo/native/games/swarm/src/lib.rs"
    rules.parent.mkdir(parents=True)
    rules.write_text("rules 1")
    monkeypatch.setenv("DIVE_AGENT_CMD", json.dumps([sys.executable, "-c", f"import time; open({str(rules)!r}, 'w').write('rules 2'); time.sleep(60)"]))
    p = program(tmp_path, """
import time
from pathlib import Path
from dive import agent, feedback, load_game, play, review
home, g = Path("home").resolve(), load_game("swarm")
box = feedback.Inbox(home, "swarm")
box.open_window("arena_1")
r = play.Router(box, agent.Agent(g, home, lambda m: None), lambda m: None, True, lambda: True, review.Changes(home, "swarm", "repo"))
r.start("faster", "r001")
while Path("repo/native/games/swarm/src/lib.rs").read_text() != "rules 2":
    time.sleep(0.02)
r.close()
""")
    assert p.wait(60) == 0
    assert [[f["path"] for f in c["files"]] for c in review.Changes(tmp_path / "home", "swarm", tmp_path / "repo").pending()] == [["native/games/swarm/src/lib.rs"]]


def test_the_workers_of_a_hunt_end_with_it_when_it_is_killed(tmp_path):
    p = program(tmp_path, """
import os, time
from concurrent.futures import ProcessPoolExecutor
from dive import hunt
if __name__ == "__main__":
    with ProcessPoolExecutor(1, initializer=hunt._init, initargs=("tilerun", {}, [], {}, 10)) as ex:
        print(os.getpid(), ex.submit(os.getpid).result(), flush=True)
        time.sleep(60)
""")
    hunt, worker = map(int, p.stdout.readline().split())
    assert feedback.pid_alive(worker)
    os.kill(hunt, signal.SIGTERM)       # (Windows: ended on the spot, as in the Task Manager)
    p.wait(20)
    assert ends(worker)
