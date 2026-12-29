"""What keeps a game its maker's own (dive/making.py, docs/dev/own_look.md): the direction file in
the AI's instructions, choices offered and picked, the style check, values set in the tools, and
the game's own font. The window's part is checked through the real window."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_swarm import LEVEL, ROOT, _pixels  # noqa: E402

sys.path.insert(0, str(ROOT))
from dive import lang, making  # noqa: E402

needs_window = pytest.mark.skipif(
    (shutil.which("cargo") is None and not (Path.home() / ".cargo" / "bin").is_dir())
    or (os.name != "nt" and not os.environ.get("DISPLAY")), reason="needs the Rust toolchain and a display")


@pytest.fixture
def game(tmp_path, monkeypatch):
    """A copy of Swarm's folder that the code under test takes for the game's."""
    d = tmp_path / "games" / "swarm"
    shutil.copytree(ROOT / "games" / "swarm", d, ignore=shutil.ignore_patterns("tune.json"))
    monkeypatch.setattr(making, "game_dir", lambda name: tmp_path / "games" / name)
    return d


def window(tmp_path: Path, look: Path, msgs: list[dict], ticks: int = 30, told: list | None = None) -> tuple:
    """told: gets the lines that the window has for its launcher."""
    from dive import load_game, play
    ctl, ins, out = tmp_path / "ctl.jsonl", tmp_path / "in.json", tmp_path / "out.png"
    ctl.write_text("\n".join(json.dumps(m) for m in msgs), encoding="utf-8")
    ins.write_text("[]", encoding="utf-8")
    cmd = play.command(load_game("swarm"), LEVEL, tmp_path)
    cmd[cmd.index("--look") + 1] = str(look)
    r = subprocess.run(cmd + ["--inputs", str(ins), "--ticks", str(ticks), "--screenshot", str(out), "--no-tools", "--control", str(ctl)]
                       + ["--live"] * (told is not None),
                       capture_output=True, text=True, timeout=900, encoding="utf-8", errors="replace", env=dict(os.environ, DIVE_BACKEND="rust"))
    assert r.returncode == 0, r.stderr[-2000:]
    if told is not None:
        told += [json.loads(line) for line in r.stdout.splitlines() if line.startswith("{")]
    w, h, px = _pixels(out)

    def at(x: int, y: int) -> tuple[int, int, int]:
        i = (y * w + x) * 4
        return px[i], px[i + 1], px[i + 2]
    return at, r.stderr, px


def edit_look(game: Path, **more) -> Path:
    p = game / "look.json"
    look = json.loads(p.read_text(encoding="utf-8"))
    look.update(more)
    p.write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
    return p


def test_the_direction_is_in_what_an_agent_is_told(game):
    none = making.brief("swarm")
    assert "no direction yet" in none and "offer_choices" in none and "direction.md" in none
    (game / "direction.md").write_text("종이에 연필로 그린 듯한 탄막 게임. 네온 금지.", encoding="utf-8")
    has = making.brief("swarm")
    assert "네온 금지" in has and "must fit it" in has and "no direction yet" not in has
    assert "ask which" in making.brief("swarm", choices=False), "an agent without the tool asks in words"
    text = making.strays_text([{"what": "color", "value": "#ff00ff", "where": "look.json hud"}])
    assert "#ff00ff" in text and making.strays_text([]) == ""


def test_a_long_direction_says_that_it_goes_on_in_its_file(game):
    rule = "그림자는 왼쪽 위에서 온다.\n"
    whole = "# 방향\n" + rule * 300
    assert len(whole) < making.BRIEF_CHARS
    (game / "direction.md").write_text(whole, encoding="utf-8")
    assert whole.strip() in making.brief("swarm") and "more characters" not in making.brief("swarm")
    for text, last in ((whole + rule * 200 + "빨간색은 쓰지 않는다.", rule.strip()), ("한 줄로 " + "길게 " * 4000 + "쓴 글", "길게 길게")):
        (game / "direction.md").write_text(text, encoding="utf-8")
        told = making.brief("swarm")
        told, note = told[told.index("<direction>\n") + 12:told.index("\n</direction>")].rsplit("\n", 1)
        assert text.startswith(told) and told.rstrip().endswith(last) and making.BRIEF_CHARS // 2 < len(told) <= making.BRIEF_CHARS
        assert f"{len(text) - len(told)} more characters" in note and "games/swarm/direction.md" in note
        assert making.direction("swarm") == text, "the tool gives all of it"


def test_a_picked_level_goes_to_the_file_that_is_played(tmp_path, game):
    from dive import load_game, play
    home, swarm, sent = tmp_path / "home", load_game("swarm"), []
    level = json.loads((game / "levels" / "arena_1.json").read_text(encoding="utf-8"))
    text = {n: json.dumps(dict(level, note=n)) for n in ("old", "one", "two", "three")}
    c = making.Choices(home, "swarm")
    o = play.Offers(c, swarm, LEVEL, home, sent.append, lambda: True)

    def pick(n: int, **files: str) -> None:
        cid = c.offer("판", [{"label": k, "files": {f"levels/{name}.json": text[t] for name, t in files.items()} | {"tune.json": json.dumps({"n": k})}}
                            for k in ("하나", "둘")])
        o.chosen(cid, n)
        assert c.answer_of(cid)["chosen"] == n + 1

    def note(p: Path) -> str | None:
        return json.loads(p.read_text(encoding="utf-8")).get("note") if p.is_file() else None

    # only the game's folder has it, or nobody: into the game's folder
    pick(0, arena_1="one", brand_new="two")
    assert note(game / "levels" / "arena_1.json") == "one" and note(game / "levels" / "brand_new.json") == "two"
    # the home has one of that name, and that is what is played
    (home / "rooms").mkdir(parents=True)
    (home / "rooms" / "arena_1.json").write_text(text["old"], encoding="utf-8")
    assert play.find_level(swarm, "arena_1", home) == home / "rooms" / "arena_1.json"
    pick(1, arena_1="three", brand_new="old")
    assert note(home / "rooms" / "arena_1.json") == "three" and note(game / "levels" / "arena_1.json") == "one"
    assert note(game / "levels" / "brand_new.json") == "old" and json.loads((game / "tune.json").read_text(encoding="utf-8")) == {"n": "둘"}
    assert not (home / "tune.json").exists() and not (home / "rooms" / "tune.json").exists()


def test_choices_are_checked_kept_apart_and_the_pick_goes_into_the_game(tmp_path, game):
    c = making.Choices(tmp_path / "home", "swarm")
    look = json.loads((game / "look.json").read_text(encoding="utf-8"))
    items = [{"label": name, "note": "배경이 " + bg, "files": {"look.json": json.dumps(dict(look, background=bg))}}
             for name, bg in (("밤", "#000010"), ("종이", "#f4ecd8"), ("숲", "#0c2a14"))]
    for bad, why in (([items[0]], "two to four"), (items[:2] + [{"label": "x", "files": {"../../evil.json": "{}"}}], "inside"),
                     (items[:2] + [{"label": "x", "files": {"src/lib.rs": "fn main() {}"}}], "data files"),
                     # (on Windows these two are "not absolute", and would still leave the folder)
                     (items[:2] + [{"label": "x", "files": {"/Users/someone/settings.json": "{}"}}], "inside"),
                     (items[:2] + [{"label": "x", "files": {"D:settings.json": "{}"}}], "inside"),
                     (items[:2] + [{"label": "x", "files": {"look.json": "{not json"}}], "not JSON"),
                     ([items[0], dict(items[0], label="again")], "the same"), (items[:2] + [{"label": "", "files": {"a.json": "{}"}}], "label")):
        with pytest.raises(making.ChoiceError, match=why):
            c.offer("배경", bad)
    assert c.waiting() is None, "a refused offer leaves nothing"
    cid = c.offer("배경", items)
    assert c.waiting()["id"] == cid and c.wait(cid, 0.2, poll_s=0.05) == {"pending": True, "choice_id": cid}
    assert c.wait(cid, 5, alive=lambda: False) == {"window_open": False}
    # a copy of the game folder per choice: the game itself is untouched until the pick
    folder = c.folder(cid, 1)
    assert json.loads((folder / "look.json").read_text(encoding="utf-8"))["background"] == "#f4ecd8" and (folder / "levels" / "arena_1.json").is_file()
    assert json.loads((game / "look.json").read_text(encoding="utf-8"))["background"] == look["background"]
    c.apply(cid, 1)
    assert c.answer(cid, 1) == {"chosen": 2, "label": "종이"} and c.waiting() is None
    assert json.loads((game / "look.json").read_text(encoding="utf-8"))["background"] == "#f4ecd8"
    assert c.wait(cid, 1) == {"chosen": 2, "label": "종이"}
    c.tidy()
    assert not (c.dir / cid / "2").exists() and (c.dir / cid / "offer.json").is_file(), "the copies made for the pictures are not kept"
    c.offer("하나 더", items)
    c.answer("c002", 0)
    shutil.rmtree(c.dir / "c001", ignore_errors=True)
    cid2 = c.offer("배경 다시", items)
    assert cid2 == "c003", "an id is not given twice, also after a folder was deleted"
    assert cid2 != cid and c.answer(cid2, None) == {"chosen": None, "label": None}, "none of these"


def test_a_choice_may_give_a_level_of_the_games_own_kind(tmp_path, game):
    ends = [{"label": name, "files": {"levels/끝.story": name}} for name in ("밝게", "어둡게")]
    with pytest.raises(making.ChoiceError, match="data files"):
        making.Choices(tmp_path / "home", "swarm").offer("결말", ends)
    c = making.Choices(tmp_path / "home", "swarm", {"level_ext": ".story"})
    cid = c.offer("결말", ends)
    assert (c.folder(cid, 1) / "levels" / "끝.story").read_text(encoding="utf-8") == "어둡게"
    for rel in ("outline.story", "src/lib.rs", "levels/make.py"):     # (in levels/ only, and still no code)
        with pytest.raises(making.ChoiceError, match=r"levels/\*\.story"):
            c.offer("결말", ends[:1] + [{"label": "x", "files": {rel: "x"}}])


def test_the_gateway_offers_only_to_an_open_window(tmp_path):
    code = ("import json, dive.gateway.server as s\n"
            "print(json.dumps([s.MAKING, s.offer_choices('t', [])['error'], s.get_direction()['file'], s.check_style()['strays'],"
            " 'offer_choices' in s.MAKING_INSTRUCTIONS]))")
    env = {k: v for k, v in os.environ.items() if k not in ("DIVE_INSTRUCTIONS", "TILERUN_INSTRUCTIONS", "DIVE_FEEDBACK", "DIVE_MAKING")}
    r = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, cwd=ROOT,
                       env=dict(env, DIVE_GAME="swarm", DIVE_HOME=str(tmp_path), PYTHONPATH=str(ROOT)))
    assert r.returncode == 0, r.stderr[-1500:]
    assert json.loads(r.stdout.strip().splitlines()[-1]) == [True, "NO_WINDOW", "games/swarm/direction.md", [], True]
    # evaluation runs keep their tool set
    r = subprocess.run([sys.executable, "-c", "import dive.gateway.server as s; print(s.MAKING, s.FEEDBACK)"], capture_output=True, text=True,
                       cwd=ROOT, env=dict(env, DIVE_GAME="swarm", DIVE_HOME=str(tmp_path), PYTHONPATH=str(ROOT), DIVE_INSTRUCTIONS="e"))
    assert r.stdout.split() == ["False", "False"], r.stderr[-1500:]


@needs_window
def test_the_window_says_what_strays_from_the_style(tmp_path, game):
    look = edit_look(game, style={"palette": ["#0b0f1a", "#FFFFFF"], "line_widths": [2], "text_sizes": [20]})
    ops = [{"op": "rect", "l": "screen", "x": 0, "y": 0, "w": 9, "h": 9, "c": "#ffffff80"},
           {"op": "line", "l": "screen", "pts": [[0, 0], [9, 9]], "c": "#c86432", "width": 3.5},
           {"op": "line", "l": "screen", "pts": [[0, 0], [9, 9]], "c": "#fff", "width": 2},
           {"op": "text", "l": "screen", "x": 5, "y": 5, "text": "#123456", "size": 31, "c": "#0b0f1a"},
           {"op": "text", "l": "screen", "x": 5, "y": 5, "text": "가", "size": 20, "c": "#0b0f1a"}]
    _, err, _ = window(tmp_path, look, [{"t": "do_canvas", "ops": ops}])
    found = sorted(line for line in err.splitlines() if line.startswith("style: ") and "그리기 코드" in line)
    assert found == ["style: color #c86432 (그리기 코드)", "style: line_width 3.5 (그리기 코드)", "style: text_size 31 (그리기 코드)"], err[-1500:]
    assert "(look.json hud)" in err, "look.json's own colours are checked too"
    assert "#0b0f1a" not in err and "#123456" not in err, "what is on the palette, and a text's words, are left alone"
    # no style: nothing is checked
    _, err, _ = window(tmp_path, edit_look(game, style={}), [{"t": "do_canvas", "ops": ops}])
    assert "style: " not in err


@needs_window
def test_a_value_set_in_the_tools_reaches_the_rules_and_is_kept(tmp_path, game):
    look = game / "look.json"
    bg = tuple(int(json.loads(look.read_text(encoding="utf-8"))["background"][i:i + 2], 16) for i in (1, 3, 5))
    at, err, _ = window(tmp_path, look, [])
    assert at(5, 5) != bg, "the arena starts dim"
    told = []
    at, err, _ = window(tmp_path, look, [{"t": "do_tune", "key": "dark", "value": 0}, {"t": "do_tune", "key": "nothing", "value": 1}], told=told)
    assert all(abs(a - b) <= 2 for a, b in zip(at(5, 5), bg)), (at(5, 5), bg, err[-800:])
    assert json.loads((game / "tune.json").read_text(encoding="utf-8")) == {"dark": 0}, "kept beside look.json"
    assert "no such key" in err
    assert [m for m in told if m["t"] == "tuned"] == [{"t": "tuned"}], "the launcher hears of what the person changed"
    # back at the value the game starts with: nothing is left to keep
    window(tmp_path, look, [{"t": "do_tune", "key": "dark", "value": 44}])
    assert json.loads((game / "tune.json").read_text(encoding="utf-8")) == {}


@needs_window
def test_choices_cover_the_game_until_one_is_picked(tmp_path, game):
    look = game / "look.json"
    plain, _, _ = window(tmp_path, look, [])
    msg = {"t": "choices", "id": "c001", "title": "배경을 골라 주세요", "items": [
        {"label": "밤", "note": "어둡게", "picture": None}, {"label": "종이", "note": "밝게", "picture": str(tmp_path / "out.png")},
        {"label": "숲", "note": "", "picture": str(tmp_path / "missing.png")}]}
    at, err, _ = window(tmp_path, look, [msg])
    assert sum(at(5, 5)) < sum(plain(5, 5)) and at(940, 300) == (32, 32, 32) and "choose" not in err, "dimmed, three cards, waiting"
    assert at(480, 200) not in ((32, 32, 32), (0, 0, 0)) and at(700, 200) == (0, 0, 0), "the second card shows its picture; a missing one is a black box"
    at, err, _ = window(tmp_path, look, [msg, {"t": "do_choose", "n": 1}])
    assert 'choose {"id":"c001","n":1,"t":"choose"}' in err and at(5, 5) == plain(5, 5), err[-800:]


@needs_window
def test_with_the_tools_the_choices_are_a_window_of_their_own(tmp_path, game):
    """The game's screen stays the game's: beside the developer tools the choices come as a popup."""
    from dive import load_game, play
    msg = {"t": "choices", "id": "c001", "title": "배경을 골라 주세요", "items": [
        {"label": "밤", "note": "어둡게", "picture": None}, {"label": "종이", "note": "밝게", "picture": None}]}

    def shot(name: str, msgs: list[dict]) -> tuple:
        ctl, ins, out = tmp_path / f"{name}.jsonl", tmp_path / "in.json", tmp_path / f"{name}.png"
        ctl.write_text("\n".join(json.dumps(m) for m in msgs), encoding="utf-8")
        ins.write_text("[]", encoding="utf-8")
        cmd = play.command(load_game("swarm"), LEVEL, tmp_path)
        cmd[cmd.index("--look") + 1] = str(game / "look.json")
        r = subprocess.run(cmd + ["--inputs", str(ins), "--ticks", "30", "--screenshot", str(out), "--mute", "--control", str(ctl)],
                           capture_output=True, text=True, timeout=900, encoding="utf-8", errors="replace", env=dict(os.environ, DIVE_BACKEND="rust"))
        assert r.returncode == 0, r.stderr[-2000:]
        return _pixels(out), out.with_name(f"{name}_choices.png")

    (w, h, plain), none = shot("a", [])
    (_, _, offered), popup = shot("b", [msg])
    assert not none.exists() and popup.is_file(), "the popup's picture is saved beside the game's"
    corner = (5 * w + 5) * 4
    assert offered[corner:corner + 3] == plain[corner:corner + 3], "nothing is drawn over the game"
    pw, ph, pp = _pixels(popup)
    # (both cards: the user's mouse may rest on one of them, which lights it)
    column = {tuple(pp[(y * pw + x) * 4:(y * pw + x) * 4 + 3]) for x in (pw // 4, pw * 3 // 4) for y in range(60, ph - 60)}
    assert pw > 400 and (32, 32, 32) in column, "the cards are in it"


@needs_window
def test_the_games_own_font_draws_its_text(tmp_path, game):
    fonts = [Path(p) for p in ("C:/Windows/Fonts/consolab.ttf", "C:/Windows/Fonts/arialbd.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                               "/System/Library/Fonts/Supplemental/Courier New Bold.ttf")]
    font = next((p for p in fonts if p.is_file()), None)
    if font is None:
        pytest.skip("no font file to try with")
    look = game / "look.json"
    _, _, plain = window(tmp_path, look, [])
    shutil.copy(font, game / "mine.ttf")
    _, err, own = window(tmp_path, edit_look(game, font="mine.ttf"), [])
    assert own != plain and "font" not in err, "the HUD's letters are drawn with it"
    (game / "mine.ttf").write_bytes(b"not a font at all")
    _, err, broken = window(tmp_path, look, [])
    assert broken == plain, "a file that is no font: the usual letters"


@needs_window
def test_the_launcher_shows_an_offer_and_writes_the_pick(tmp_path, game):
    from dive import load_game, play
    c = making.Choices(tmp_path / "home", "swarm")
    look = json.loads((game / "look.json").read_text(encoding="utf-8"))
    sent = []
    o = play.Offers(c, load_game("swarm"), LEVEL, tmp_path / "home", sent.append, lambda: True)
    cid = c.offer("배경", [{"label": name, "note": "", "files": {"look.json": json.dumps(dict(look, background=bg))}}
                         for name, bg in (("밤", "#000010"), ("종이", "#f4ecd8"))])
    o.show(c.waiting())
    shown = sent[-1]
    assert shown["t"] == "choices" and shown["id"] == cid and [i["label"] for i in shown["items"]] == ["밤", "종이"]
    pics = [_pixels(Path(i["picture"])) for i in shown["items"]]
    assert pics[0][:2] == (960, 540) and pics[0][2] != pics[1][2], "a picture of the game under each choice"
    o.chosen(cid, 1)
    assert json.loads((game / "look.json").read_text(encoding="utf-8"))["background"] == "#f4ecd8"
    assert c.answer_of(cid) == {"chosen": 2, "label": "종이"} and "종이" in sent[-1]["text"]
    o.chosen(cid, 0)
    assert json.loads((game / "look.json").read_text(encoding="utf-8"))["background"] == "#f4ecd8", "answered once"
    # an offer left unanswered when its window closed is over at the next start
    old = c.offer("지난 것", [{"label": name, "note": "", "files": {"look.json": json.dumps(dict(look, background=bg))}}
                           for name, bg in (("가", "#111111"), ("나", "#222222"))])
    play.Offers(c, load_game("swarm"), LEVEL, tmp_path / "home", sent.append, lambda: True)
    assert c.waiting() is None and c.answer_of(old)["chosen"] is None


def tools_shot(tmp_path: Path, look: Path, name: str, msgs: list[dict], extra: tuple = ()) -> tuple:
    """A scripted play of Swarm with the developer tools: the game's picture, the tools' picture,
    how much red writing is in the tools, and what the window said."""
    from dive import load_game, play
    ctl, ins, out = tmp_path / f"{name}.jsonl", tmp_path / "in.json", tmp_path / f"{name}.png"
    ctl.write_text("\n".join(json.dumps(m) for m in msgs), encoding="utf-8")
    ins.write_text("[]", encoding="utf-8")
    cmd = play.command(load_game("swarm"), LEVEL, tmp_path)
    cmd[cmd.index("--look") + 1] = str(look)
    r = subprocess.run(cmd + ["--inputs", str(ins), "--ticks", "40", "--screenshot", str(out), "--mute", "--control", str(ctl), *extra],
                       capture_output=True, text=True, timeout=900, encoding="utf-8", errors="replace", env=dict(os.environ, DIVE_BACKEND="rust"))
    assert r.returncode == 0, r.stderr[-2000:]
    tw, th, tools = _pixels(out.with_name(f"{name}_tools.png"))
    red = sum(1 for i in range(0, len(tools), 4) if tools[i] > 200 and tools[i + 1] < 140 and tools[i + 2] < 140)
    return _pixels(out)[2], tools, red, r.stderr


@needs_window
def test_the_developer_window_is_a_process_of_its_own(tmp_path, game):
    """The developer window is another process than the game's window (window/far.rs): it has a
    copy of the moment shown, and what its buttons do it asks of the game's window. So what is
    asked there is done here, what it shows is what the game said back, a closed window comes back
    with what it held, and the program does not start as one by hand."""
    from dive import load_game, play
    look = game / "look.json"
    said = {"t": "agent", "kind": "text", "text": "닫기 전에 한 말"}
    plain, _, _, err = tools_shot(tmp_path, look, "a", [said])
    assert "shown: running tick 40/40 talk 1" in err
    # a look back asked there is the game's window looking back: the picture of its own --look-at
    back, _, _, _ = tools_shot(tmp_path, look, "b", [], ("--look-at", "10"))
    asked, _, _, err = tools_shot(tmp_path, look, "c", [{"t": "do_dev", "do": "look", "tick": 10, "at": 1}])
    assert asked == back and asked != plain and "shown: looking tick 10/40" in err
    # ... and from there, play on: the game is at that tick, and what came after is gone
    on, _, _, err = tools_shot(tmp_path, look, "d", [{"t": "do_dev", "do": "look", "tick": 10, "at": 1}, {"t": "do_dev", "do": "play", "at": 1},
                                                    {"t": "do_dev", "do": "pause", "at": 1}])
    assert "틱 10부터 이어서 플레이" in err and "shown: paused tick 10/10" in err
    # one tick with its step button
    _, _, _, err = tools_shot(tmp_path, look, "e", [{"t": "do_dev", "do": "pause", "at": 1}, {"t": "do_dev", "do": "step", "at": 1}])
    assert "shown: paused tick 41/41" in err
    # closed and opened again: a new process, with the talk of the one before
    again, _, _, err = tools_shot(tmp_path, look, "f", [said, {"t": "do_dev", "do": "close", "at": 1}, {"t": "do_dev", "do": "open", "at": 1}])
    assert again == plain and "개발자 창을 닫았습니다" in err and "shown: running tick 40/40 talk 1" in err
    # by hand it does not start: it is the game's window that starts it and tells it what the game is
    cmd = play.command(load_game("swarm"), LEVEL, tmp_path)
    r = subprocess.run(cmd + ["--devtool"], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120, encoding="utf-8", errors="replace")
    assert r.returncode == 2 and "started by a game's window" in r.stderr


@needs_window
@pytest.mark.skipif(os.name != "nt", reason="panels that stick to the game's window: Windows")
def test_the_developer_panels_stick_to_the_games_window(tmp_path, game):
    """Beside the game's window (window/magnet.rs): the tools a panel as tall as it, the prompt a
    window of its own under it and as wide, the + menu another; a panel dragged away is free, put
    down near a side it sticks again, one folded away by its tab stays so, and a developer window
    opened again has them as they were."""
    look = game / "look.json"
    part = lambda name, tail: _pixels(tmp_path / f"{name}_{tail}.png")
    def shot(name: str, msgs: list[dict]) -> str:
        return tools_shot(tmp_path, look, name, msgs, ("--float",))[3]
    drop = lambda which, x, y: {"t": "do_panel", "panel": which, "drop": [x, y]}
    err = shot("a", [{"t": "do_menu"}])
    assert "panels: tools " in err and "free" not in err
    gw, gh, _ = _pixels(tmp_path / "a.png")
    (tw, th, _), (pw, ph, _), (mw, mh, _) = part("a", "tools"), part("a", "prompt"), part("a", "menu")
    assert abs(pw - gw) <= 20 and ph < 100 and th > ph * 4 and tw < gw, "the prompt is as wide as the game, the tools a narrow panel"
    assert mw < pw and mh > ph
    assert "panels: tools free prompt free" in shot("b", [drop("tools", 300, 200), drop("prompt", 0, 250)])
    assert not (tmp_path / "b_menu.png").exists()
    # put down a little off its place: it sticks, and goes to the place
    err = shot("c", [drop("tools", 12, 30), drop("prompt", 40, 20)])
    assert "panels: tools " in err and "free" not in err
    assert part("c", "prompt")[:2] == (pw, ph)
    # closed and opened again: as they were left
    err = shot("d", [drop("tools", 300, 200), {"t": "do_dev", "do": "close", "at": 1}, {"t": "do_dev", "do": "open", "at": 1}])
    assert "panels: tools free prompt " in err
    # folded away (the click on its tab): the + menu goes with the prompt; kept when opened again
    fold = lambda which, folded=True: {"t": "do_panel", "panel": which, "fold": folded}
    err = shot("e", [{"t": "do_menu"}, fold("tools"), fold("prompt")])
    assert "panels: tools right folded prompt below folded" in err
    assert not (tmp_path / "e_menu.png").exists()
    err = shot("f", [fold("tools"), {"t": "do_dev", "do": "close", "at": 1}, {"t": "do_dev", "do": "open", "at": 1}])
    assert "panels: tools right folded prompt below" in err and "below folded" not in err
    assert "folded" not in shot("g", [fold("tools"), fold("tools", False)])
    # a panel off the game's window has nothing to hang a tab on: it cannot be folded
    assert "panels: tools free prompt below" in shot("h", [drop("tools", 300, 200), fold("tools")])


@needs_window
def test_a_tab_can_be_taken_out_into_a_window_of_its_own(tmp_path, game):
    """A tab of "도구" in a window of its own (window/detach.rs): the developer window says
    where it went, its buttons work from there, it comes back with a developer window that was
    closed, and it can be put back."""
    look = game / "look.json"
    out = lambda name, k: tmp_path / f"{name}_tools_{k}.png"
    wave = {"t": "do_tab", "name": "웨이브", "window": True}
    plain, inside, _, _ = tools_shot(tmp_path, look, "a", [{"t": "do_tab", "name": "웨이브"}])
    assert not out("a", 1).exists()
    same, left, _, err = tools_shot(tmp_path, look, "b", [wave])
    assert same == plain and left != inside and "tool:" not in err, "the tab is not in the developer window"
    w, h, own = _pixels(out("b", 1))
    assert (w, h) == (420, 460)
    assert own[3] < 255, "a scripted run's glass is the plain tint: nothing of the screen is in its pictures"
    # its button, pressed while it is in its own window
    brutes, _, _, err = tools_shot(tmp_path, look, "c", [wave, {"t": "do_tool", "tab": "웨이브", "part": "종류", "value": "brute"},
                                                        {"t": "do_tool", "tab": "웨이브", "part": "몇 마리", "value": 6},
                                                        {"t": "do_tool", "tab": "웨이브", "part": "소환"}])
    assert brutes != plain and "tool:" not in err and _pixels(out("c", 1))[2] != own, "six brutes came in, and the window shows them"
    # the developer window closed and opened again: the tab's window is there again
    tools_shot(tmp_path, look, "d", [wave, {"t": "do_dev", "do": "close", "at": 1}, {"t": "do_dev", "do": "open", "at": 1}])
    assert _pixels(out("d", 1))[2] == own
    # ... and put back
    _, back, _, _ = tools_shot(tmp_path, look, "e", [wave, {"t": "do_tab", "name": "웨이브", "window": False}])
    assert not out("e", 1).exists() and back == inside


@needs_window
def test_a_games_own_tabs_are_built_from_parts_and_send_commands(tmp_path, game):
    """look.json tools.tabs: the game's tabs under "도구", each a list of parts. A button sends
    a command to the rules with the values of the tab's controls in it; what the rules refuse is
    said under the part; a tab or a part that cannot be read costs only its own place."""
    def shot(name: str, msgs: list[dict], look: Path = game / "look.json") -> tuple:
        return tools_shot(tmp_path, look, name, msgs)

    tab = {"t": "do_tab", "name": "웨이브"}
    kind, many = {"t": "do_tool", "tab": "웨이브", "part": "종류", "value": "brute"}, {"t": "do_tool", "tab": "웨이브", "part": "몇 마리", "value": 6}
    go = {"t": "do_tool", "tab": "웨이브", "part": "소환"}
    plain, tools0, red0, _ = shot("a", [])
    opened, tools1, _, _ = shot("b", [tab])
    assert opened == plain and tools1 != tools0, "the tab shows in the tools; the game's screen is the game's"
    brutes, _, red, err = shot("c", [tab, kind, many, go])
    assert brutes != plain and "tool:" not in err and red <= red0 + 5, "six brutes came in"
    drones, _, _, _ = shot("d", [tab, many, go])
    assert drones != plain and drones != brutes, "the select's first choice went with the button: drones"
    # refused by the rules (n is 1 to 50, this slider goes to 99): said under the button, nothing came
    look = lang.spoken(json.loads((game / "look.json").read_text(encoding="utf-8")))   # (its words as the window shows them)
    next(p for t in look["tools"]["tabs"] if t["name"] == "웨이브" for p in t["parts"] if p.get("label") == "몇 마리")["max"] = 99
    wide = tmp_path / "wide.json"
    wide.write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
    none, _, red, err = shot("e", [tab, kind, {**many, "value": 99}, go], wide)
    assert none == plain and "dev_spawn.n must be" in err and red > red0 + 40, (err[-300:], red, red0)
    # (a script's line that no hand could do says so)
    _, _, _, err = shot("f", [{**many, "value": 99}, {**kind, "value": "boss"}, {**go, "part": "없는 부품"}, {**go, "tab": "없는 탭"}])
    assert 'part "몇 마리" cannot be set to 99' in err and 'part "종류" cannot be set to "boss"' in err
    assert 'no part "없는 부품"' in err and 'no tab "없는 탭"' in err

    # what cannot be read is shown in its place, and the rest of the tools work
    look["tools"]["tabs"] = [
        {"name": "깨짐", "parts": 3},
        {"name": "웨이브", "parts": [
            {"part": "buton", "label": "x"},
            {"part": "slider", "label": "수", "min": 1, "max": 50, "command": {"type": "dev_spawn"}},
            {"part": "button", "label": "소환", "command": {"type": "dev_spawn", "kind": "brute", "n": 6}},
            {"part": "value", "label": "없는 값", "text": "{g.nothing_like_this}"}]},
        {"name": "엔티티", "parts": [{"part": "entities"}]}]
    broken = tmp_path / "broken.json"
    broken.write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
    same, _, red, err = shot("g", [tab, go], broken)
    assert same == brutes and "tool:" not in err and red > red0 + 40, "the button beside the bad parts did what it does"
    _, _, red, _ = shot("h", [{"t": "do_tab", "name": "깨짐"}], broken)
    assert red > red0 + 40, "the tab that could not be read says so"
    # a game that names no tabs has the four ready-made ones, and one that wants none has none
    for name, tabs in (("i", None), ("j", [])):
        look["tools"].pop("tabs", None)
        if tabs is not None:
            look["tools"]["tabs"] = tabs
        broken.write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
        got, _, _, err = shot(name, [{"t": "do_tab", "tab": "entities"}], broken)
        assert got == plain and "panicked" not in err


@needs_window
def test_a_tool_screen_is_drawn_by_the_game_and_its_clicks_are_commands(tmp_path, game):
    """{"part": "screen"}: a picture in the tools that the game's rules draw (Game::tool_draw) and
    whose mouse the rules read (Game::tool_input). Swarm's map: a click puts an enemy there."""
    def shot(name: str, msgs: list[dict]) -> tuple:
        return tools_shot(tmp_path, game / "look.json", name, msgs)

    def arena(tools: bytes) -> int:    # the map's arena colour, #111830
        return sum(1 for i in range(0, len(tools), 4) if tools[i:i + 3] == bytes((17, 24, 48)))

    tab = {"t": "do_tab", "name": "지도"}
    click = {"t": "do_tool", "tab": "지도", "part": "map", "click": [80, 50]}
    plain, other, _, _ = shot("a", [{"t": "do_tab", "name": "웨이브"}])
    same, tools, red, err = shot("b", [tab])
    assert same == plain and arena(other) == 0 and arena(tools) > 3000 and red == 0 and "tool:" not in err, "the map is drawn in its tab"
    drone, _, dot, err = shot("c", [tab, click])      # (dot: the red of the enemy on the map)
    assert drone != plain and "tool:" not in err, "a click put an enemy in the arena"
    brute, _, _, _ = shot("d", [tab, {"t": "do_tool", "tab": "지도", "part": "놓을 적", "value": "brute"}, click])
    assert brute != plain and brute != drone, "of the kind the tab's control is set to"
    for name, where in (("e", [1, 1]), ("f", [9999, 9999])):
        none, _, _, err = shot(name, [tab, {**click, "click": where}])
        assert none == plain and "tool:" not in err, "beside the arena a click is nothing"
    # a screen the rules do not draw is an empty one, not an error
    look = json.loads((game / "look.json").read_text(encoding="utf-8"))
    look["tools"]["tabs"] = [{"name": "지도", "parts": [{"part": "screen", "name": "nothing", "size": [100, 60]}, {"part": "screen", "name": "map"}]}]
    (game / "look.json").write_text(json.dumps(look, ensure_ascii=False), encoding="utf-8")
    again, tools, red, err = shot("g", [tab, click])
    assert again == drone and arena(tools) > 3000 and abs(red - dot) < 40 and "tool:" not in err
