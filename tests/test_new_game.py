"""devtools/new_game.py: a generated Rust game builds and works through every MCP tool, with a
Python side of three lines (dive.rust_game). There are two to start from: one with a tile map, and
(--plain) one without a map."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "devtools"))
import new_game  # noqa: E402

needs_rust = pytest.mark.skipif(shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir(),
                                reason="needs the Rust toolchain")

SCRIPT = r"""
import json, shutil
from dive import remote
from dive.gateway import server as D
out = {"levels": D.list_levels()["levels"], "status": D.core_status()}
w = D.create_world("gather_1")["world_id"]
out["bad"] = D.dispatch_action(w, "move", {"dx": 2, "dy": 0}).get("error")
assert D.dispatch_action(w, "move", {"dx": 1, "dy": 0})["ok"]
s = D.step_simulation(w, 200, until={"event": "coin_collected"})
out["stop"], out["player"] = s["stop_reason"], s["player"]
D.step_simulation(w, 100)
assert D.dispatch_action(w, "move", {"dx": 0, "dy": 1})["ok"]
out["done"] = D.step_simulation(w, 200, until={"event": "level_complete"})["stop_reason"]
out["obs"] = D.observe_surroundings(w, radius=4)
out["ents"] = D.query_entities(w)["entities"]
rid = D.dump_bug_report(w, "template test")["report_id"]
out["reproduced"] = D.replay_bug_report(rid)["reproduced"]
a = {"kind": "never", "range": {"from": "keyframe", "to": "end"}, "pred": {"overlaps_solid": "player"}}
out["eval"] = D.evaluate_assertion(rid, a)["pass"]
assert D.promote_to_regression(rid, a, "no_clip")["ok"]
out["suite"] = D.run_regression_suite()["passed"]
# a second level, made by copying the first, goes by its own name
shutil.copy("levels/gather_1.txt", "levels/gather_2.txt")
D.dump_bug_report(D.create_world("gather_2")["world_id"], "on the copy")
out["reports_on"] = [r["level"] for r in D.list_bug_reports()["reports"]]
# the tools' map (a tile is 32 wide there): a quick hand goes over more than one between two frames, here along row 1
def drag(brush, **button):
    mouse = {"x": 208, "y": 65, "from": [80, 65], "left": {"down": True, **button}}
    tool = {"name": "map", "size": [320, 180], "values": {"brush": brush}, "input": {"mouse": mouse}}
    return remote.process(D.G()).request({"op": "tool_input", "wid": D._session(w).world.wid, "tool": tool})["cmds"]
out["drags"] = [drag("벽"), drag("플레이어"), drag("플레이어", pressed=True)]
print(json.dumps(out))
"""

# the player died and was made again (the old body is still there), and a moment with no player at all;
# then states from before the rules had a field, and states with a value of the wrong kind
PLAYERS = r"""
import json
from dive import load_game, remote
from pathlib import Path
g = load_game("gather")
scene = g.parse_scene(Path("levels/gather_1.txt").read_text(encoding="utf-8"), "gather_1")
snap = remote.new_world(g, scene, 0).snapshot()
player, others = snap["entities"][0], snap["entities"][1:]
assert player["kind"] == "player" and "player" not in [e["kind"] for e in others]
right = {0: [{"type": "move", "dx": 1, "dy": 0}]}
again = {**player, "id": snap["next_id"]}
w = remote.restore_world(g, scene, {**snap, "next_id": again["id"] + 1, "entities": [{**player, "alive": False}, *others, again]})
w.run(40, right)
now = {e["id"]: e for e in w.snapshot()["entities"]}
out = {"moved": [now[p["id"]]["x"] - p["x"] for p in (player, again)], "coins": [now[p["id"]]["coins"] for p in (player, again)]}
w = remote.restore_world(g, scene, {**snap, "entities": others})
w.run(40, right)
out["without"] = [e["kind"] for e in w.snapshot()["entities"]]
def loaded(**state):
    try:
        s = remote.restore_world(g, scene, {**snap, **state}).snapshot()
    except remote.RemoteError as e:
        return str(e)
    return [s["entities"][0].get("coins"), s["entities"][0].get("vx"), s["input"], s["completed"]]
young = {k: v for k, v in player.items() if k not in ("coins", "vx", "grounded", "alive")}
out["older"] = loaded(entities=[young, *others], input={"dx": 1})
out["wrong"] = [loaded(entities=[{**player, "coins": "many"}, *others]), loaded(input={"dx": "left"}), loaded(input=1), loaded(completed=1),
                loaded(entities=[{k: v for k, v in player.items() if k != "x"}, *others])]
print(json.dumps(out))
"""

# a level with one gap in its outer wall, and ten seconds of walking through it, to each of the four sides
GAPS = r"""
import json
from dive import load_game, remote
g = load_game("gather")
out = []
for dx, dy in ((-1, 0), (1, 0), (0, -1), (0, 1)):
    gap = [2 + 2 * dx, 2 + 2 * dy]
    rows = [[*r] for r in ("#####", "#...#", "#.P.#", "#...#", "#####")]
    rows[gap[1]][gap[0]] = "."
    w = remote.new_world(g, g.parse_scene("\n".join("".join(r) for r in rows), "gap"), 0)
    w.run(600, {0: [{"type": "move", "dx": dx, "dy": dy}]})
    player = w.snapshot()["entities"][0]
    out.append([gap, [player["x"] // 4096, player["y"] // 4096]])
print(json.dumps(out))
"""

PAIRS = r"""
import json
from dive import remote
from dive.gateway import server as D
def state(w, *keys):
    return D.inspect_world(w, list(keys) or None)["state"]
def give(w, kind, **params):
    r = D.dispatch_action(w, kind, params)
    D.step_simulation(w, 1)
    return r.get("error", "ok")
def ask(w, op, **more):
    return remote.process(D.G()).request({"op": op, "wid": D._session(w).world.wid, **more})
out = {"levels": D.list_levels()["levels"], "status": D.core_status()}
w = D.create_world("pairs_1")["world_id"]
cards = state(w, "cards")["cards"]
out["shuffles"] = [state(D.create_world("pairs_1", seed=s)["world_id"], "cards")["cards"] for s in (0, 0, 1)]
out["refused"] = [give(w, "pick", card=len(cards)), give(w, "across", by=2), give(w, "flip"), state(w, "tries", "turned")]
# the keys: past the last card comes the first, and letting a key go is no second press
def at(kind, **params):
    assert give(w, kind, **params) == "ok"
    return state(w, "at")["at"]
out["pointer"] = [at("across", by=-1), at("across", by=0), at("across", by=1), at("down", by=1), at("down", by=0), at("down", by=-1)]
# the picture, and the mouse on it
def rects():
    return [[r[k] for k in ("x", "y", "w", "h")] for r in ask(w, "draw", screen=[960, 540])["ops"] if r["op"] == "rect" and r["w"] == 80]
def click(x, y):
    button = {"down": True, "pressed": True, "released": False}
    return ask(w, "input", input={"mouse": {"x": 0, "y": 0, "sx": x, "sy": y, "left": button}, "screen": [960, 540]})["cmds"]
drawn = rects()
out["drawn"] = drawn
out["clicks"] = [click(x + width / 2, y + height / 2) for x, y, width, height in drawn] + [click(5, 5)]
out["faces_shown"] = [[o["text"] for o in ask(w, "draw", screen=[960, 540])["ops"] if o["op"] == "text"]]
# two that are no pair lie open for a moment; two of the same stay open
other = next(i for i, face in enumerate(cards) if face != cards[0])
for card in (0, other):
    give(w, "pick", card=card)
out["faces_shown"].append([o["text"] for o in ask(w, "draw", screen=[960, 540])["ops"] if o["op"] == "text"])
out["other"], out["no_pair"] = other, state(w, "open", "tries", "completed")
D.step_simulation(w, 60)
out["turned_back"] = state(w, "open")["open"]
for face in dict.fromkeys(cards):
    for card in [i for i, f in enumerate(cards) if f == face]:
        assert give(w, "pick", card=card) == "ok"
out["end"] = state(w)
out["events"] = [e["type"] for e in D.get_event_log(w)["events"]]
rid = D.dump_bug_report(w, "template test")["report_id"]
r = D.replay_bug_report(rid, from_tick=0, fields=["world.tries", "world.completed"])
out["reproduced"], out["trace"] = r["reproduced"], [row["world"] for row in r["trace"] if "world" in row]
span = {"from": "keyframe", "to": "end"}
def holds(kind, path, op, value):
    return D.evaluate_assertion(rid, {"kind": kind, "range": span, "pred": {"cmp": [{"path": path}, op, value]}})["pass"]
out["eval"] = [holds("always", "world.tries", "<=", 7), holds("always", "world.completed", "==", False),
               holds("always", "world.cards.3", "==", cards[3]), holds("always", "world.open.3", "==", False)]
rule = {"kind": "never", "range": span, "pred": {"cmp": [{"path": "world.at"}, ">=", len(cards)]}}
assert D.promote_to_regression(rid, rule, "pointer_on_a_card")["ok"]
out["suite"] = D.run_regression_suite()["passed"]
# a save whose parts do not fit together is refused with a reason
snap = D._session(w).world.snapshot()
try:
    remote.process(D.G()).request({"op": "restore", "wid": "x", "saved": True, "level": D._session(w).world.scene.text, "name": "pairs_1", "snapshot": {**snap, "open": [True]}})
    out["bad_save"] = "taken"
except remote.RemoteError as e:
    out["bad_save"] = str(e)
print(json.dumps(out))
"""


@pytest.fixture(scope="module")
def repo(tmp_path_factory):
    """A copy of the engine with a game of each starter in it (one for all: its window builds once)."""
    root = tmp_path_factory.mktemp("new_game") / "repo"
    shutil.copytree(ROOT / "dive", root / "dive", ignore=shutil.ignore_patterns("__pycache__"))
    (root / "games").mkdir(parents=True)
    shutil.copy(ROOT / "games" / "__init__.py", root / "games")
    (root / "native").mkdir()
    shutil.copytree(ROOT / "native" / "dive_core", root / "native" / "dive_core",
                    ignore=shutil.ignore_patterns("target"))
    shutil.copytree(ROOT / "native" / "dive_play", root / "native" / "dive_play",
                    ignore=shutil.ignore_patterns("target"))
    for f in ("Cargo.toml", "Cargo.lock"):
        shutil.copy(ROOT / "native" / f, root / "native")
    text = (root / "native" / "Cargo.toml").read_text(encoding="utf-8")
    start = text.index("members = [")
    end = text.index("]", start)
    (root / "native" / "Cargo.toml").write_text(text[:start] + 'members = ["dive_core"]' + text[end + 1:],
                                                encoding="utf-8")
    new_game.create("gather", root)
    new_game.create("pairs", root, plain=True)
    return root


def cargo_target() -> str:
    return os.environ.get("DIVE_CARGO_TARGET") or str(ROOT / "runtime" / "test_cargo")  # shared, so deps build once


def run(repo: Path, game: str, home: Path, script: str) -> dict:
    """The script in a process of its own, for this game and home; what it prints last."""
    if not home.exists():
        shutil.copytree(repo / "games" / game / "levels", home / "levels")
    env = dict(os.environ, DIVE_GAME=game, DIVE_HOME=str(home), PYTHONPATH=str(repo),
               DIVE_BACKEND="python",  # a Rust-only game runs on Rust anyway
               DIVE_CARGO_TARGET=cargo_target())
    env.pop("TILERUN_HOME", None)
    r = subprocess.run([sys.executable, "-c", script], capture_output=True, text=True, env=env, cwd=home,
                       encoding="utf-8", timeout=900)
    assert r.returncode == 0, r.stderr[-3000:]
    return json.loads(r.stdout.strip().splitlines()[-1])


def play_both_windows(repo: Path, game: str, home: Path, level: str, tmp_path: Path, *more: str) -> list[dict]:
    """What both windows record of a moment of this level: the development one with its serve
    process, and the game's own <game>-play."""
    starts = run(repo, game, home, "import json; from pathlib import Path; from dive import play, remote, "
                 f"load_game; g = load_game('{game}'); c = play.command(g, Path('x.txt'), Path('.')); "
                 "print(json.dumps([[c[0], '--serve', c[3]], [str(remote.build(g, play=True))]]))")
    said, report = [], tmp_path / "r.json"
    for prefix in starts:
        r = subprocess.run([*prefix, "--headless", str(home / "levels" / level), "--ticks", "10", "--report", str(report), *more],
                           capture_output=True, text=True, encoding="utf-8", errors="replace")
        assert r.returncode == 0, (prefix, r.stderr)
        said.append(json.loads(report.read_text(encoding="utf-8")))
    return said


@needs_rust
def test_generated_game_runs_through_the_gateway(repo, tmp_path):
    with pytest.raises(FileExistsError):
        new_game.create("gather", repo)
    assert '"dive_core", "games/gather"' in (repo / "native" / "Cargo.toml").read_text(encoding="utf-8")
    init = (repo / "games" / "gather" / "__init__.py").read_text(encoding="utf-8")
    assert "rust_game" in init and "def " not in init  # no Python rules

    home = tmp_path / "home"
    out = run(repo, "gather", home, SCRIPT)
    assert out["levels"] == ["gather_1"] and out["status"]["backend"] == "rust"
    assert out["bad"] == "BAD_COMMAND"
    assert out["stop"] == "condition_met" and out["player"]["coins"] == 1
    assert out["done"] == "condition_met"
    assert out["obs"]["nearby"]
    assert {e["kind"] for e in out["ents"]} == {"player", "coin", "exit"}
    assert out["reproduced"] and out["eval"] and out["suite"] == ["no_clip"]
    assert sorted(out["reports_on"]) == ["gather_1", "gather_2"]
    assert out["drags"] == [[{"tool": "tile", "at": [x, 1], "to": "#"} for x in range(2, 7)], [], [{"tool": "shift", "from": [1, 1], "to": [6, 1]}]]

    # both windows run it, and its look.json names real commands
    look = json.loads((repo / "games" / "gather" / "look.json").read_text(encoding="utf-8"))
    assert {a["command"] for a in look["input"]["axes"]} == {"move"}
    play_both_windows(repo, "gather", home, "gather_1.txt", tmp_path)
    # (the tuned value that look_json.md gives a picture is one that this game takes)
    for page in ("look_json.md", "ko/look_json.md"):
        shown = re.search(r'\{"type": "tune"[^}]*\}', (ROOT / "docs" / "dev" / page).read_text(encoding="utf-8"))[0]
        (tmp_path / "in.json").write_text(f'[{{"tick": 0, "cmd": {shown}}}]', encoding="utf-8")
        play_both_windows(repo, "gather", home, "gather_1.txt", tmp_path, "--inputs", str(tmp_path / "in.json"))


@needs_rust
@pytest.mark.skipif(os.name != "nt" and not os.environ.get("DISPLAY"), reason="needs a display")
def test_what_its_maker_does_by_hand_in_a_new_game_stays_in_it(repo, tmp_path):
    """The starter's own tools, in its real windows: the map painted in the "맵" tab is in the level's
    file, the last change is taken back, and the speed set in "조정" is in tune.json."""
    home = tmp_path / "home"
    cmd = run(repo, "gather", home, "import json; from pathlib import Path; from dive import play, load_game; "
              "print(json.dumps(play.command(load_game('gather'), Path('levels/gather_1.txt').resolve(), Path('.').resolve())))")
    level, tune = home / "levels" / "gather_1.txt", repo / "games" / "gather" / "tune.json"
    assert level.read_text(encoding="utf-8").splitlines() == ["##########", "#P..c....#", "#.##.###.#", "#..c...#E#", "##########"]

    def tool(part: str, **more) -> dict:
        return {"t": "do_tool", "tab": "맵", "part": part, **more}

    def cell(tx: int, ty: int) -> list[int]:    # (the screen is 320 wide for 10 tiles; the map begins 17 down)
        return [tx * 32 + 16, 17 + ty * 32 + 16]
    msgs = [tool("붓", value="코인"), tool("map", click=cell(2, 1)), tool("붓", value="플레이어"), tool("map", click=cell(1, 3)),
            tool("map", click=cell(8, 1), button="right"),      # (nothing is there: nothing to write)
            tool("붓", value="벽"), tool("map", click=cell(5, 1)), tool("되돌리기"),
            tool("붓", value="플레이어"), tool("map", click=cell(0, 0)),     # (into a wall: the player is still one, so it is written)
            tool("되돌리기"), {"t": "do_tune", "key": "speed", "value": 480}]
    ctl, ins, out = tmp_path / "ctl.jsonl", tmp_path / "in.json", tmp_path / "out.png"
    ctl.write_text("\n".join(json.dumps(m) for m in msgs), encoding="utf-8")
    ins.write_text("[]", encoding="utf-8")
    try:
        r = subprocess.run(cmd + ["--inputs", str(ins), "--ticks", "20", "--screenshot", str(out), "--mute", "--control", str(ctl)],
                           capture_output=True, text=True, timeout=900, encoding="utf-8", errors="replace")
        assert r.returncode == 0 and "panicked" not in r.stderr, r.stderr[-2000:]
        assert level.read_text(encoding="utf-8").splitlines() == ["##########", "#.c.c....#", "#.##.###.#", "#P.c...#E#", "##########"], r.stderr[-2000:]
        assert json.loads(tune.read_text(encoding="utf-8")) == {"speed": 480}
        assert "tool: " not in r.stderr.replace("tools: ", ""), r.stderr[-2000:]
    finally:
        tune.unlink(missing_ok=True)


@needs_rust
def test_the_living_player_is_the_one_who_plays(repo, tmp_path):
    """After a load (a save, a replay, new rules in the open window) the first starter finds the
    player who is alive, not the first body; and it goes on while there is no player."""
    out = run(repo, "gather", tmp_path / "home", PLAYERS)
    assert out["moved"][0] == 0 and out["moved"][1] > 0, out
    assert out["coins"] == [0, 1]
    assert sorted(out["without"]) == ["coin", "coin", "exit"]
    # what an older state does not have is as it begins, so that a report from before a new field still plays
    assert out["older"] == [0, 0, {"dx": 1, "dy": 0}, False]
    assert [w.split(" cannot be ")[0].split()[-1] for w in out["wrong"][:4]] == ["coins", "dx", "input", "completed"], out["wrong"]
    assert '"x" missing' in out["wrong"][4]


@needs_rust
def test_a_gap_in_the_outer_wall_leads_nowhere(repo, tmp_path):
    """One click in the "맵" tab makes it. Through one at the top or the bottom the player walked out of the level for ever."""
    for gap, player in run(repo, "gather", tmp_path / "home", GAPS):
        assert player == gap, f"the gap is at {gap} of a level of 5 by 5, the player at {player}"


@pytest.mark.parametrize("page", ["docs/dev/making_a_game.md", "docs/dev/ko/making_a_game.md"])
def test_the_sections_that_the_page_names_are_there(page):
    text = (ROOT / page).read_text(encoding="utf-8")
    there = set(re.findall(r"^## (\d+)\. ", text, re.M))
    some = r"\d+(?:(?:, | and )\d+)*"
    named = {n for m in re.finditer(rf"{some}절|[Ss]ections? {some}", text)
             if ".md" not in text[m.start() - 25:m.start()] for n in re.findall(r"\d+", m[0])}  # (that is another document's)
    assert named and named <= there, named - there


def test_the_steps_for_one_more_kind_name_every_place_that_knows_the_coin():
    """(The "맵" tab was not among them: a kind that was added by the steps did not build, and its brush painted floor.)"""
    text = (ROOT / "devtools" / "templates" / "rust_game" / "lib.rs").read_text(encoding="utf-8")
    steps = text[text.index("//! To add a kind: "):text.index("//! A new field ")]
    item, places = "", set()
    for line in text.split("\n"):
        if m := re.match(r"(?:    )?(?:pub )?(?:fn|const|enum) (\w+)", line):
            item = m[1]
        if re.search(r"^    Coin,|Kind::Coin|\bc=coin|b'c'|b\"PcE|\"코인\"", line) and not line.lstrip().startswith("//"):
            places.add(item)
    assert {"Kind", "KINDS", "GLYPHS", "populate", "describe", "tool_draw", "tool_input", "interactions"} <= places
    assert not [p for p in places if p not in steps], steps


@needs_rust
def test_a_game_without_a_map_runs_through_the_gateway(repo, tmp_path):
    init = (repo / "games" / "pairs" / "__init__.py").read_text(encoding="utf-8")
    assert "rust_game" in init and "def " not in init
    home = tmp_path / "home"
    out = run(repo, "pairs", home, PAIRS)
    assert out["levels"] == ["pairs_1", "pairs_2"] and out["status"]["backend"] == "rust"
    # the shuffle is the seed's: the same one again, and another for another seed
    first, again, other = out["shuffles"]
    assert first == again != other and sorted(first) == sorted(other) == sorted([*"ABCDEF"] * 2)
    assert out["refused"] == ["BAD_COMMAND"] * 3 + [{"tries": 0, "turned": []}]
    assert out["pointer"] == [11, 11, 0, 4, 4, 0]

    # every card is drawn and can be clicked; what lies face down is not told
    assert len(out["drawn"]) == 12 and all(0 <= x <= 880 and 0 <= y <= 436 for x, y, _, _ in out["drawn"])
    assert out["clicks"] == [[{"type": "pick", "card": i}] for i in range(12)] + [[]]
    assert out["faces_shown"] == [[], [first[0], first[out["other"]]]]

    assert out["no_pair"] == {"open": [i in (0, out["other"]) for i in range(12)], "tries": 1, "completed": False}
    assert not any(out["turned_back"])
    assert out["end"]["completed"] and all(out["end"]["open"]) and out["end"]["tries"] == 7
    assert {"turned", "turned_back", "pair", "level_complete"} <= set(out["events"])

    assert out["reproduced"] and out["trace"][0] == {"tries": 0, "completed": False} and out["trace"][-1] == {"tries": 7, "completed": True}
    assert out["eval"] == [True, False, True, False] and out["suite"] == ["pointer_on_a_card"]
    assert "two lists of the same cards" in out["bad_save"]

    # both windows play it with its look.json, which names real commands and levels
    look = json.loads((repo / "games" / "pairs" / "look.json").read_text(encoding="utf-8"))
    keys = look["input"]["axes"] + look["input"]["buttons"]
    assert {k["command"] for k in keys} == {"across", "down", "turn"} and look["view"]["unit_px"]
    levels = [i["do"] for i in look["menus"]["end"]["items"]]
    assert levels == ["level:pairs_1", "level:pairs_2"]
    inputs = tmp_path / "inputs.json"
    inputs.write_text(json.dumps([{"tick": 2, "cmd": {"type": "pick", "card": 3}}]), encoding="utf-8")
    for rep in play_both_windows(repo, "pairs", home, "pairs_2.json", tmp_path, "--inputs", str(inputs),
                                 "--look", str(repo / "games" / "pairs" / "look.json")):
        assert [i["cmd"] for i in rep["input_history"]] == [{"type": "pick", "card": 3}]


@needs_rust
def test_the_starters_compile_without_a_warning(repo):
    r = subprocess.run(["cargo", "check", "--profile", "agent", "-p", "gather", "-p", "pairs", "--message-format", "short"],
                       cwd=repo / "native", capture_output=True, text=True, encoding="utf-8", timeout=900,
                       env=dict(os.environ, CARGO_TARGET_DIR=cargo_target(),
                                PATH=str(Path.home() / ".cargo" / "bin") + os.pathsep + os.environ.get("PATH", "")))
    assert r.returncode == 0 and "warning" not in r.stderr, r.stderr[-3000:]


# ------------------------------------------------------------------ names, and what is said at the end
@pytest.fixture
def workspace(tmp_path):
    """As much of a repository as the generator needs."""
    crate = tmp_path / "native" / "engine"
    crate.mkdir(parents=True)
    (crate / "Cargo.toml").write_text('[package]\nname = "engine_core"\n', encoding="utf-8")
    (tmp_path / "native" / "Cargo.toml").write_text('[workspace]\nmembers = ["engine"]\n', encoding="utf-8")
    (tmp_path / "native" / "Cargo.lock").write_text(
        '[[package]]\nname = "parking"\nversion = "2.2.1"\nsource = "registry+x"\n\n[[package]]\nname = "gone"\nversion = "0.1.0"\n', encoding="utf-8")
    return tmp_path


def files(root: Path) -> list[str]:
    return sorted(f.relative_to(root).as_posix() for f in root.rglob("*") if f.is_file())


def test_name_is_checked(tmp_path):
    for bad in ("Gather", "1st", "my-game", ""):
        with pytest.raises(ValueError):
            new_game.create(bad, tmp_path)


@pytest.mark.parametrize("plain", [False, True])
def test_a_name_that_would_not_compile_is_refused_before_anything_is_written(workspace, plain):
    before = files(workspace)
    bad = ["match", "type", "async", "try", "self_",          # words of Rust
           "std", "core", "alloc", "test",                    # crates that come with it
           "build", "deps", "target", "nul", "com1",          # cargo's folders, Windows' devices
           "game", "world", "map", "value", "g", "w",         # the type is one the rules use
           "option", "some", "string", "engine_core", "parking"]  # ... or one of Rust's; other crates
    bad += ["input", "canvas", "json_scene", "nobody"] if plain else ["kind", "ent", "body", "tile_set", "once_lock"]
    for name in bad:
        with pytest.raises(ValueError, match=re.escape(f"cannot be named {name}: ") + ".*" + re.escape(f"{name.rstrip('_')}_game")):
            new_game.create(name, workspace, plain)
    assert files(workspace) == before

    # and only those: a word of the rules that is not a type of its own is a good name
    good = ["match_game", "player", "coin", "overlap", "json", "union", "gone"]
    for name in good:
        new_game.create(name, workspace, plain)
        with pytest.raises(FileExistsError):
            new_game.create(name, workspace, plain)
    members = (workspace / "native" / "Cargo.toml").read_text(encoding="utf-8")
    assert members.count('"games/') == len(good)


def test_git_sees_every_game_that_can_be_made(workspace):
    """By the repository's own .gitignore no name hides a game; one hidden by a line of the maker's is refused."""
    def git(*args):
        return subprocess.run(["git", *args], cwd=workspace, capture_output=True, text=True, encoding="utf-8")
    git("init", "-q")
    shutil.copy(ROOT / ".gitignore", workspace)
    for name in ("runtime", "changes", "candidates", "dist", "bug_reports", "play_feedback"):
        made = [f.relative_to(workspace).as_posix() for f in new_game.create(name, workspace)]
        assert git("check-ignore", *made).stdout == "", name
        assert git("check-ignore", f"{name}/kept_in_a_play_home").returncode == 0      # (what the line is there for)

    with open(workspace / ".gitignore", "a", encoding="utf-8") as f:
        f.write("drafts/\n")
    before = files(workspace)
    with pytest.raises(ValueError, match="cannot be named drafts: git leaves out .* drafts_game"):
        new_game.create("drafts", workspace)
    assert files(workspace) == before
    # whoever keeps all their games out of git may name them as they like
    with open(workspace / ".gitignore", "a", encoding="utf-8") as f:
        f.write("games/\n")
    assert new_game.create("drafts", workspace)


def test_a_run_that_stops_half_way_leaves_nothing_behind(workspace, monkeypatch, capsys):
    before, manifest = files(workspace), workspace / "native" / "Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    monkeypatch.setattr(sys, "argv", ["new_game.py", "gather", "--root", str(workspace)])

    def refuse(src, dst):
        raise PermissionError(13, "Permission denied", str(src), None, str(dst))

    def stop(*a, **k):
        raise KeyboardInterrupt
    with monkeypatch.context() as m:
        m.setattr(new_game.os, "replace", refuse)
        assert new_game.main() == 2
    said = capsys.readouterr()
    assert said.err.startswith(f"error: {manifest}: Permission denied. No game was made") and len(said.err.splitlines()) == 1 and not said.out
    assert files(workspace) == before and manifest.read_text(encoding="utf-8") == text and not (workspace / "games" / "gather").exists()
    with monkeypatch.context() as m:
        m.setattr(new_game.os, "replace", stop)
        with pytest.raises(KeyboardInterrupt):
            new_game.main()
    assert files(workspace) == before
    done, flush, name = [], os.fsync, os.replace
    with monkeypatch.context() as m:
        m.setattr(os, "fsync", lambda f: (flush(f), done.append(os.fstat(f).st_size)))
        m.setattr(os, "replace", lambda a, b: (name(a, b), done.append("named")))
        assert new_game.main() == 0 and '"games/gather"' in manifest.read_text(encoding="utf-8")
    assert done == [manifest.stat().st_size, "named"]       # (on the disk before it took its name)

    # the power went between the files and the manifest: the next run says which two folders have to go
    capsys.readouterr()
    manifest.write_text(text, encoding="utf-8")
    assert new_game.main() == 2
    said = capsys.readouterr().err
    assert all(str(workspace / d / "gather") in said.split("delete ")[1] for d in ("native/games", "games")) and "does not list" in said


def test_a_repository_without_a_list_of_crates_is_left_as_it_is(workspace):
    (workspace / "native" / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
    before = files(workspace)
    with pytest.raises(ValueError, match="no workspace members list"):
        new_game.create("fresh", workspace)
    assert files(workspace) == before


@pytest.mark.parametrize("plain", [False, True])
def test_a_new_game_has_the_line_ends_of_the_repository(workspace, plain):
    """On Windows they were its own: from the copy that git gives to another PC the same rules were another build."""
    made = new_game.create("fresh", workspace, plain=plain)
    assert workspace / "native" / "Cargo.toml" in made and len(made) > 6
    assert [f.name for f in made if b"\r" in f.read_bytes()] == []


@pytest.mark.parametrize("plain", [False, True])
@pytest.mark.parametrize("lang", ["ko", "en"])
def test_the_key_screen_of_a_new_game_has_words_for_each_key(workspace, plain, lang):
    """(It had the rules' own names there: "move dx -".)"""
    new_game.create("fresh", workspace, plain, lang)
    keys = json.loads((workspace / "games" / "fresh" / "look.json").read_text(encoding="utf-8"))["input"]
    words = [w for a in keys["axes"] for w in a["labels"]] + [b["label"] for b in keys["buttons"]]
    assert len(words) == (5 if plain else 4) == len(set(words))
    assert all(bool(re.search("[가-힣]", w)) == (lang == "ko") for w in words), words


def test_it_says_once_what_to_do_next(workspace, monkeypatch, capsys):
    monkeypatch.setattr(sys, "argv", ["new_game.py", "cards", "--plain", "--root", str(workspace)])
    assert new_game.main() == 0
    out = capsys.readouterr().out
    assert out.count("dive play --game cards") == 1 and "use_game" in out and "say what is wrong and press Enter" in out
    assert "cards_2.json" in out and (workspace / "games" / "cards" / "levels" / "cards_1.json").is_file()
    left = [f for f in files(workspace) if "__NAME__" in (t := (workspace / f).read_text(encoding="utf-8")) or "__TYPE__" in t]
    assert not left
