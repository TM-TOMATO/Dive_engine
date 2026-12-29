"""The tabs of the developer tools ("도구", look.json tools.tabs) in every game's window: a second tab
of a name, a tab added before the one shown, values kept while look.json is written and when the game
starts over, a command that is still to run, many choices, a command the rules do not have, parts side
by side and parts that are there only while a condition holds. The game's own look.json is copied and a
tab for the test put into the copy. What the tabs show is the window's own word for it (its "tools:"
line, one for the pictures it saved)."""

from __future__ import annotations

import copy
import json
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_own import needs_window  # noqa: E402
from test_swarm import ROOT  # noqa: E402

sys.path.insert(0, str(ROOT))
from dive import lang, load_game, play, remote  # noqa: E402

READY = [{"name": n, "parts": [{"part": p}]} for n, p in (("상태", "watch"), ("엔티티", "entities"), ("이벤트", "events"), ("조정", "tune"))]
CHOICES = [f"선택지 {n}" for n in range(1, 13)]
LONG = ["짧은 것", "낱말이 여러 개 들어간 조금 긴 선택지", "a", "b", "이것도 한 줄에 다 들어가지는 않는 선택지", "c", "d", "e", "f", "g", "h", "마지막"]
NEXT = "다음 틱에 실행됩니다"
# per game: a level, a command a button sends as it is, one that takes a value, and that value's ends
GAMES = {
    "swarm": ("arena_1", {"type": "dev_heal"}, {"type": "dev_spawn", "kind": "drone", "n": "$value"}, (1, 9)),
    "tilerun": ("tilerun_1", {"type": "jump", "pressed": True}, {"type": "move", "dir": "$value"}, (-1, 1)),
    "delve": ("delve_1", {"type": "attack", "pressed": True}, {"type": "move", "dx": "$value", "dy": 0}, (-1, 1)),
}


class Windows:
    """The scripted windows of one game, three side by side."""

    def __init__(self, name: str, tmp: Path):
        self.name, self.tmp = name, tmp
        self.game = load_game(name)
        self.level = play.find_level(self.game, GAMES[name][0], ROOT)
        self.dir = tmp / "games" / name
        # (beside its own pictures and sounds, which look.json names)
        shutil.copytree(ROOT / "games" / name, self.dir, ignore=shutil.ignore_patterns("tune.json", "levels", "docs", "*.py", "__pycache__"))
        self.look = lang.spoken(json.loads((self.dir / "look.json").read_text(encoding="utf-8")))   # (its words as the window shows them)
        self.pool = ThreadPoolExecutor(3)

    def write(self, name: str, tabs: list[dict]) -> Path:
        look = copy.deepcopy(self.look)
        look.setdefault("tools", {})["tabs"] = tabs
        p = self.dir / f"{name}.json"
        p.write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
        return p

    def open(self, name: str, tabs: list[dict], msgs: list[dict], level: str | None = None):
        """What the tabs show at the end of a scripted window, once it has closed. `level`: its text,
        if it is not the game's."""
        home = self.tmp / name
        home.mkdir()
        ctl, ins, out = home / "ctl.jsonl", home / "in.json", home / "out.png"
        ctl.write_text("\n".join(json.dumps(m) for m in msgs), encoding="utf-8")
        ins.write_text("[]", encoding="utf-8")
        own = home / f"own{self.level.suffix}"
        if level is not None:
            own.write_text(level, encoding="utf-8")
        cmd = play.command(self.game, self.level if level is None else own, home)
        cmd[cmd.index("--look") + 1] = str(self.write(name, tabs))
        cmd += ["--inputs", str(ins), "--ticks", "20", "--screenshot", str(out), "--mute", "--control", str(ctl)]
        return self.pool.submit(self.run, cmd, out)

    def run(self, cmd: list[str], out: Path) -> dict:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=600, encoding="utf-8", errors="replace", env=dict(os.environ, DIVE_BACKEND="rust"))
        assert r.returncode == 0 and "panicked" not in r.stderr, r.stderr[-2000:]
        told = [line for line in r.stderr.splitlines() if line.startswith("tools: ")]
        assert len(told) == 1, r.stderr[-2000:]
        got = json.loads(told[0][len("tools: "):])
        return {**got, "err": r.stderr, "pictures": sorted(p.name for p in out.parent.glob("*.png")), "drawn": {t["tab"]: t for t in got["drawn"]}}


@pytest.fixture(scope="module", params=GAMES)
def windows(request, tmp_path_factory):
    w = Windows(request.param, tmp_path_factory.mktemp(request.param))
    yield w
    w.pool.shutdown()


def part(told: dict, tab: str, label: str) -> dict:
    return next(p for p in told["drawn"][tab]["parts"] if p["label"] == label)


def text(words: str) -> dict:
    return {"part": "text", "text": words}


def do(label: str, value=None, **more) -> dict:
    return {"t": "do_tool", "tab": "시험", "part": label, **({} if value is None else {"value": value}), **more}


@needs_window
def test_the_tools_tabs_in_every_games_window(windows):
    """(One test: the windows are open side by side.)"""
    _, press, give, (low, high) = GAMES[windows.name]
    tab = {"t": "do_tab", "name": "시험"}
    parts = [{"part": "slider", "label": "수", "name": "n", "min": 0, "max": 9, "step": 1},
             {"part": "select", "label": "종류", "name": "kind", "choices": ["가", "나", "다"]},
             {"part": "switch", "label": "켜기", "name": "on"},
             {"part": "input", "label": "글", "name": "word"},
             {"part": "slider", "label": "주기", "min": low, "max": high, "step": 1, "value": low, "command": give},
             {"part": "button", "label": "누르기", "command": press}]
    test = {"name": "시험", "parts": parts}
    values = [do("수", 5), do("종류", "다"), do("켜기", True), do("글", "검"), do("주기", high)]
    moved = [{"name": "새 탭", "parts": [text("앞에 넣은 탭")]}, *READY[1:],
             {"name": "시험", "parts": [text("앞에 넣은 부품"), {"part": "group", "title": "묶음", "open": True, "parts": parts[:3]}, *parts[3:]]}, READY[0]]
    look2 = windows.write("moved_2", moved)
    stop, step = {"t": "do_dev", "do": "pause", "at": 1}, {"t": "do_dev", "do": "step", "at": 1}
    many = [{"part": "select", "label": "종류", "name": "kind", "choices": CHOICES}, {"part": "group", "title": "묶음", "open": True, "parts": [
        {"part": "select", "label": "긴 것", "name": "long", "choices": LONG}]}, *({"part": "button", "label": c, "command": press} for c in LONG)]
    nobody = [{"part": "button", "label": "없는 명령", "command": {"type": "dev_nothing"}}, {"part": "button", "label": "있는 명령", "command": press},
              {"part": "slider", "label": "없는 값", "min": 0, "max": 9, "command": {"type": "dev_nobody", "n": "$value"}},
              {"part": "button", "label": "멈추기", "command": {"type": "pause", "on": True}}]
    row = [{"part": "value", "label": "틱", "text": "{tick}"}, {"part": "bar", "label": "막대", "value": "tick", "max": 40}, *parts,
           {"part": "button", "label": "또 누르기", "command": press}]
    side = [{"part": "row", "parts": row}, {"part": "button", "label": "아직", "if": "tick > 1000", "command": press},
            {"part": "row", "if": "tick > 5 && kind == player", "parts": [text("왼쪽"), {**text("틀린 이름"), "if": "tickk"}, text("오른쪽")]}]
    out = {**tab, "window": True}
    run = {k: windows.open(k, *v) for k, v in {
        "same": ([READY[0], {"name": "시험", "parts": [text("첫째 탭")]}, {"name": "시험", "parts": [text("둘째 탭")]}], [out]),
        "same_2": ([READY[0], {"name": "시험", "parts": [text("첫째 탭")]}, {"name": "시험", "parts": [text("둘째 탭")]}], [out, {**out, "name": "시험 (2)"}]),
        "moved": ([*READY, test], [tab, *values, {"t": "look", "file": str(look2), "at": 3}]),
        "over": ([*READY, test], [tab, *values, {"t": "do_dev", "do": "restart", "at": 3}]),
        # (the launcher's word that the level's file was written, while the window is closing: the game starts over)
        "closed": ([*READY, test], [tab, *values, {"t": "do_dev", "do": "close", "at": 1}, {"t": "do_dev", "do": "open", "at": 1}, {"t": "level", "at": 1}]),
        "again": ([*READY, test], [tab, *values, {"t": "do_dev", "do": "close", "at": 1}, {"t": "do_dev", "do": "open", "at": 1}]),
        "stopped": ([test], [tab, stop, do("누르기", at=1), step, do("누르기", at=1), do("누르기", at=1)]),
        "many": ([{"name": "시험", "parts": many}], [out, do("종류", CHOICES[-1]), do("긴 것", LONG[-1])]),
        "nobody": ([{"name": "시험", "parts": nobody}], [tab]),
        "side": ([{"name": "시험", "parts": side}], [out, *values, do("누르기"), do("아직")]),
    }.items()}
    got = {k: v.result() for k, v in run.items()}

    # a second tab of a name: an error in its place, and one window for the first alone
    for k, pictures in (("same", ["out.png", "out_tools.png", "out_tools_1.png"]), ("same_2", ["out.png", "out_tools.png", "out_tools_1.png", "out_tools_2.png"])):
        names, errors = zip(*got[k]["tabs"])
        assert names == ("상태", "시험", "시험 (2)") and errors[:2] == (None, None) and "같은 이름의 탭이 있습니다" in errors[2]
        assert got[k]["pictures"] == pictures
        assert got[k]["drawn"]["시험"]["parts"][0]["value"] == "첫째 탭"
    assert got["same_2"]["drawn"]["시험 (2)"] == {**got["same_2"]["drawn"]["시험 (2)"], "error": got["same_2"]["tabs"][2][1], "parts": []}

    # a tab put before it, a part before the parts and a group around them: the tab and its values stay
    set_to = {"수": 5, "종류": "다", "켜기": True, "글": "검", "주기": high}
    moved = got["moved"]
    assert (moved["shown"], [t[0] for t in moved["tabs"]][0]) == ("시험", "새 탭")
    assert {k: part(moved, "시험", k)["value"] for k in set_to} == set_to
    # the game started over: what told it something begins again, what only holds a value for others stays
    # ... and so it is in a developer window closed and opened again meanwhile; that alone changes nothing
    for k, want in (("over", {**set_to, "주기": low}), ("closed", {**set_to, "주기": low}), ("again", set_to)):
        assert got[k]["shown"] == "시험" and {p: part(got[k], "시험", p)["value"] for p in set_to} == want, k

    # pressed while the game stands still: said to come, and gone once a tick took it (two of three are left)
    assert "shown: paused tick 21/21" in got["stopped"]["err"]
    assert part(got["stopped"], "시험", "누르기")["says"] == [f"{NEXT} (2번)"]

    # every choice can be reached in a window of the smallest usual width
    many, area = got["many"], got["many"]["drawn"]["시험"]["area"]
    for label, names in (("종류", CHOICES), ("긴 것", LONG)):
        places = {what: at for what, at in part(many, "시험", label)["places"]}
        assert list(places) == names and all(area[0] <= x and x + w <= area[0] + area[2] for x, _, w, _ in places.values()), (area, places)
        assert part(many, "시험", label)["value"] == names[-1]
    assert all(p["rect"][0] + p["rect"][2] <= area[0] + area[2] for p in many["drawn"]["시험"]["parts"])

    # a command the rules do not have is said before anybody presses it
    says = {p["label"]: p["says"] for p in got["nobody"]["drawn"]["시험"]["parts"]}
    why = "(규칙에 있다면 describe에도 적어 주세요)"
    assert says == {"없는 명령": [f'없는 명령: 규칙에 없는 명령입니다: "dev_nothing" {why}'], "있는 명령": [], "없는 값": [f'규칙에 없는 명령입니다: "dev_nobody" {why}'], "멈추기": []}

    # parts side by side: in the order they are written, line under line, none cut off or over another
    side = got["side"]["drawn"]["시험"]
    area, cells = side["area"], [part(got["side"], "시험", p["label"])["rect"] for p in row]
    assert all(area[0] <= x and x + w <= area[0] + area[2] for x, _, w, _ in cells), (area, cells)
    lines = [[cells[0]]]
    for last, cell in zip(cells, cells[1:]):
        if cell[0] >= last[0] + last[2]:
            lines[-1].append(cell)
        else:
            assert cell[1] >= max(y + h for _, y, _, h in lines[-1]), cells
            lines.append([cell])
    assert len(lines) > 1 and len(lines[0]) > 1, cells
    assert {k: part(got["side"], "시험", k)["value"] for k in set_to} == set_to
    # a part whose "if" does not hold is not there, for a script either; the others are
    assert side["hidden"] == ["시험/button 아직", "시험/text (2)"] and [p["value"] for p in side["parts"] if p["id"].startswith("시험/text")] == ["왼쪽", "오른쪽"]
    assert 'tool: part "아직" in tab "시험" is not shown now' in got["side"]["err"]


# ---- the tabs the games have of their own
# (the hurt player, and one of each kind to work on)
TILES = {
    "tilerun": '{"props": [{"at": [1, 1], "hp": 1}]}\n---\n..........\n.P..W..C..\n..........\n##########\n',
    "delve": '{"props": [{"at": [1, 1], "hp": 1}]}\n---\n##########\n#P#.S.#D.#\n###...#.g#\n##########\n',
}


def every(parts: list[dict]) -> list[dict]:
    return [q for p in parts for q in (every(p["parts"]) if "parts" in p else [p])]


def test_what_the_tabs_send_are_commands_of_the_rules():
    """... and, but for what a player gives as well, the maker's own: an exported game refuses them."""
    for name in GAMES:
        game = load_game(name)
        remote.process(game)
        tabs = lang.spoken(json.loads((ROOT / "games" / name / "look.json").read_text(encoding="utf-8")))["tools"]["tabs"]
        assert {"상태", "엔티티", "이벤트", "조정"} < {t["name"] for t in tabs}
        sent = {p["command"]["type"]: p["command"] for t in tabs for p in every(t["parts"]) if "command" in p}
        assert sent and all(game.commands[t].dev for t in sent), (name, sent)
        assert all(set(c) - {"type"} == set(game.commands[t].fields) for t, c in sent.items()), (name, sent)


@needs_window
def test_the_buttons_of_the_games_own_tabs_do_what_they_say(windows):
    """Every button and control the games' own look.json has in its tabs is pressed as a hand would
    (`pressed`: none is forgotten), and what came of it is read from the tabs themselves."""
    name, tabs = windows.name, copy.deepcopy(windows.look["tools"]["tabs"])
    seen = [{"part": "value", "label": "플레이어", "text": "{x} {y} {hp}"}, {"part": "value", "label": "누구", "of": "$selected", "text": "{kind} {x}"}]
    if name == "swarm":
        tab, kinds = "웨이브", ["drone", "brute"]
    else:
        tab, level = "지도", TILES[name]
        kinds, screen = {"tilerun": ["walker", "coin"], "delve": ["slime", "gem", "key", "heart"]}[name], next(p for t in tabs for p in every(t["parts"]) if p["part"] == "screen")
        (w, h), (cols, rows) = screen["size"], (10, 4)
        k = min(w / cols, (h - 14) / rows)
    for t in tabs:
        if t["name"] in ("웨이브", "지도"):
            t["parts"] += seen + [{"part": "table", "kind": kind, "columns": ["id"]} for kind in kinds]
    pressed = set()

    def do(label: str, value=None, tab: str = tab, **more) -> dict:
        pressed.add((tab, label))
        return {"t": "do_tool", "tab": tab, "part": label, **({} if value is None else {"value": value}), **more}

    def at(tx: int, ty: int, button: str = "left") -> dict:
        return do("map", click=[(w - cols * k) / 2 + (tx + .5) * k, 14 + (h - 14 - rows * k) / 2 + (ty + .5) * k], button=button)

    def counts(told: dict, tab: str = tab) -> dict:
        lines = [p["value"] for p in told["drawn"][tab]["parts"] if isinstance(p["value"], str)]
        return {kind: next(int(line.split()[1][:-1]) for line in lines if line.startswith(kind + " ") and line.endswith("개")) for kind in kinds}

    def value(told: dict, label: str, tab: str = tab):
        return part(told, tab, label)["value"]

    def says(told: dict, tab: str = tab) -> list[str]:
        return [line for p in told["drawn"][tab]["parts"] for line in p["says"]]

    if name == "swarm":
        show = {"t": "do_tab", "name": tab, "at": 1}
        # (the player stands in the middle of the arena: an enemy put there hurts)
        hurt, stop, step = do("map", tab="지도", click=[160, 90]), {"t": "do_dev", "do": "pause", "at": 1}, {"t": "do_dev", "do": "step", "at": 1}
        run = {k: windows.open(f"own_{k}", tabs, v) for k, v in {
            "none": [show],
            "made": [do("종류", "brute"), do("몇 마리", 4), do("소환"), do("종류", "drone"), do("몇 마리", 3), do("소환")],
            "hurt": [hurt, show],
            "healed": [hurt, stop, do("다음 웨이브", at=1), do("체력 채우기", at=1), step],
            "map": [do("놓을 적", "brute", "지도"), do("map", tab="지도", click=[80, 50]), do("놓을 적", "drone", "지도"), do("map", tab="지도", click=[240, 50])],
            "choose": [do("map", tab="지도", click=[80, 50]), do("map", tab="지도", click=[82, 52], button="right", at=1)],
        }.items()}
        got = {k: v.result() for k, v in run.items()}
        assert all(not says(g, g["shown"]) for g in got.values())
        full = value(got["none"], "체력")
        assert (full, counts(got["none"])) == ("5 / 5", {"drone": 0, "brute": 0})
        assert counts(got["made"]) == {"drone": 3, "brute": 4}
        assert value(got["hurt"], "체력") == "4 / 5" and counts(got["hurt"])["drone"] == 1
        assert (value(got["healed"], "체력"), counts(got["healed"])["drone"]) == (full, 0)
        assert [value(got[k], "웨이브").split()[0] for k in ("none", "hurt", "healed")] == ["0/5", "0/5", "1/5"], "the first wave did not wait"
        assert counts(got["map"], "지도") == {"drone": 1, "brute": 1}
        assert value(got["none"], "누구") == "- -" and value(got["choose"], "누구", "지도").startswith("drone")
    else:
        # (the tile a mover is put into, its middle; the walker walks on from there, a slime too)
        tile, near, most = 4096, 4096, {"tilerun": 3, "delve": 5}[name]
        free, enemy = {"tilerun": [(3, 0), (5, 0)], "delve": [(3, 2), (4, 2), (5, 2), (5, 1)]}[name], kinds[0]
        run = {k: windows.open(f"own_{k}", tabs, v, level) for k, v in {
            "none": [{"t": "do_tab", "name": tab}],
            "made": [do("체력 채우기"), *(m for kind, tile in zip(kinds, free) for m in (do("놓을 것", kind), at(*tile)))],
            "moved": [do("옮기기", True), at(8, 1)],
            "chosen": [at(4, 1, "right"), do("옮기기", True), at(8, 1)],
            "gone": [at(4, 1, "right"), do("없애기")],
            "refused": [at(0, 3)],
        }.items()}
        got = {k: v.result() for k, v in run.items()}
        one = {"tilerun": {"walker": 1, "coin": 1}, "delve": {"slime": 1, "gem": 1, "key": 0, "heart": 0}}[name]
        assert (value(got["none"], "체력"), counts(got["none"])) == (f"1 / {most}", one)
        assert (value(got["made"], "체력"), counts(got["made"])) == (f"{most} / {most}", {k: n + 1 for k, n in one.items()})
        x = [int(value(got[k], "플레이어").split()[0]) for k in ("none", "moved", "chosen")]
        assert x[0] == x[2] < 2 * tile and 8 * tile < x[1] < 9 * tile, "with nobody chosen it is the player who is moved"
        kind, x = value(got["chosen"], "누구").split()
        assert kind == enemy and abs(int(x) - 8 * tile) < near, "the one chosen on the map is moved"
        assert counts(got["gone"]) == {**one, enemy: 0}
        assert all(not says(got[k]) for k in ("none", "made", "moved", "chosen", "gone"))
        assert len(says(got["refused"])) == 1 and "tile 0, 3 is not empty" in says(got["refused"])[0]
        assert counts(got["refused"]) == one
        # who is chosen is told, and may be taken out where the rules allow it; then nobody is chosen
        # (it was chosen before the game's first tick, and never seen in one)
        chosen = {k: ([value(got[k], "고른 것").split()[0]] if "고른 것" in [p["label"] for p in got[k]["drawn"][tab]["parts"]] else [], got[k]["drawn"][tab]["hidden"]) for k in ("none", "chosen", "gone")}
        nobody = ([], [f"{tab}/row (3)", f"{tab}/value 고른 것", f"{tab}/button 없애기"])
        assert chosen == {"none": nobody, "chosen": ([enemy], []), "gone": nobody}
    does = {(t["name"], p.get("label", p.get("name"))) for t in windows.look["tools"]["tabs"] for p in every(t["parts"]) if p["part"] in ("button", "slider", "switch", "select", "input", "screen")}
    assert does == pressed
