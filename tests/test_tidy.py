"""Tidying an F12 report with one question to a small model (M6-4, dive/tidy.py)."""

import json
import os
import shutil
import subprocess
import time
from pathlib import Path

import pytest

from dive import ai, hunt, load_game, play, remote, schema, tidy
from dive import recorder as R

ROOT = Path(__file__).resolve().parents[1]
JUMP = [[5, {"type": "move", "dir": 1}], [30, {"type": "jump", "pressed": True}], [45, {"type": "jump", "pressed": False}]]


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("DIVE_BACKEND", "rust")
    (tmp_path / "levels").mkdir()
    shutil.copy(ROOT / "levels/tilerun_1.txt", tmp_path / "levels/tilerun_1.txt")
    return tmp_path


def _file(home: Path, rid: str, comment: str, script: list, ticks: int = 200, **more) -> dict:
    g = load_game("tilerun")
    scene = g.parse_scene((home / "levels/tilerun_1.txt").read_text(encoding="utf-8"), "tilerun_1")
    w = remote.new_world(g, scene, 0)
    snap0 = w.snapshot()
    by: dict = {}
    for t, c in script:
        by.setdefault(t, []).append(c)
    r = w.run(ticks, by, hash_every=R.HASH_INTERVAL)
    rep = dict(hunt._report(g, scene, 0, snap0, script, r["hashes"], ticks), id=rid, status="open", user_comment=comment, notes=[], **more)
    (home / "bug_reports").mkdir(exist_ok=True)
    (home / "bug_reports" / f"{rid}.json").write_text(json.dumps(rep), encoding="utf-8")
    return rep


@pytest.fixture
def model(monkeypatch):
    """Answers every question with the window 28..50; the questions asked are in the list."""
    asked = []

    def run(model, prompt, system):
        asked.append(prompt)
        return {"text": 'Here it is:\n```json\n{"start": 28, "end": 50, "entities": [1], "summary": "점프한 뒤 착지가 늦다", "visible": true}\n```',
                "usage": {"input_tokens": 3000, "output_tokens": 60}}
    monkeypatch.setattr(ai, "RUN", run)
    return asked


class Game:
    """A game for made-up recordings: no more of it is asked than which kinds the player steers, which
    commands are held and what a map is made of."""
    commands, globals, prefabs = {}, {}, {}

    def __init__(self, *steered, **config):
        self.steered, self.config = steered, config

    def kinds_with(self, tag):
        return set(self.steered) if tag == "controllable" else set()


def _frames(n: int, ents=lambda t: (), **world) -> list[dict]:
    """`n` ticks: who is there at each, and the rest of the state (a value, or a function of the tick)."""
    return [{"tick": t, "ents": {e["id"]: e for e in ents(t)}, "input": {}, "events": [],
             "world": {"tick": t, **{k: v(t) if callable(v) else v for k, v in world.items()}}} for t in range(n)]


def _trace(game: Game, frames: list[dict], commands=(), **report) -> list[str]:
    return tidy.trace(game, {"focus_entities": [], "trigger_tick": len(frames),
                             "input_history": [{"tick": t, "cmd": c} for t, c in commands], **report}, frames).splitlines()


def test_the_question_is_the_recording_in_short(home):
    g = load_game("tilerun")
    rep = _file(home, "r001", '점프가 "이상"해요', JUMP)
    q = tidy.question(g, home, rep)
    assert "점프가 '이상'해요" in q and "=== SPECIFICATION ===" not in q and "(by the specification)" not in q
    assert "tilerun_1" not in q, "the level's name could give an answer away"
    assert '  0 ' in q and "#=solid" in q, "the rows of the level, numbered, with the legend"
    assert 't30 {"type": "jump", "pressed": true}' in q and "t30 jumped" in q
    assert "Ticks 0..199; the player pressed F12 at t200. 60 ticks" in q and "x and y are in tiles" in q and "stand as the game gives them" not in q
    assert "(row numbers on the left; x = column, y = row; " in q and "COMMANDS (as given, each held until changed):" in q
    assert "STATE EVERY 2 TICK(S):" in q and q.count("\nt") < 400
    assert "#1 player" in q and "prev_x" not in q and "spawn_x" not in q
    # the game's specification goes in when the home has one
    (home / "docs").mkdir()
    (home / "docs/spec.md").write_text("# Rules\nA jump lasts at most 40 ticks.", encoding="utf-8")
    q = tidy.question(g, home, rep, comment="다른 말")
    assert "A jump lasts at most 40 ticks." in q and "(by the specification)" in q and "다른 말" in q


def test_a_game_with_a_board_and_no_entities_is_written_out_too():
    """Its board is given when it changes; its commands are moves, not keys that are held."""
    boards = [[0, 0], [0, 0], [0, 1], [0, 1]]
    frames = [{"tick": t, "ents": {}, "input": {}, "events": [], "world": {"tick": t, "score": t // 2, "board": b, "deck": list(range(99))}}
              for t, b in enumerate(boards)]
    s = tidy.trace(Game(), {"focus_entities": [], "trigger_tick": 4, "input_history": [{"tick": 2, "cmd": {"type": "press", "cell": 1}}]}, frames)
    assert "COMMANDS (as given):" in s and 't2 {"type": "press", "cell": 1}' in s
    assert s.splitlines()[-4:] == ["t0 | world score=0 | board [0,0]", "t1", "t2 | world score=1 | board[1] 0->1", "t3"], s
    assert s.count("deck") == 1 and "\nThe world keeps deck=[0,1,2,3," in s and "… (99 in all).\n" in s, "what never changes is said once"
    assert tidy._short(list(range(200))).endswith("… (200 in all)")


def _boat(t: int, i: int = 5) -> dict:
    return {"id": i, "kind": "boat", "x": t, "r": 2, "alive": True}


MINE = {"id": 1, "kind": "mine", "x": 3}


def test_a_long_recording_is_given_by_its_moves_and_its_end():
    # a game of turns: three moves in ten minutes, and F12 long after the last
    at = (100, 5000, 20000)
    frames = _frames(36000, turn=lambda t: sum(t >= a for a in at))
    s = _trace(Game(), frames, [*[(a, {"type": "press"}) for a in at], (9000, {"type": "pause", "on": True})])
    rows = [x for x in s if x.startswith("t") and "press" not in x and "pause" not in x]
    assert rows[:5] == ["t0 | world turn=0", "t100 | world turn=1", "t5000 | world turn=2", "t20000 | world turn=3", "t33600"], rows[:6]
    assert "STATE EVERY 30 TICK(S) FROM t33600 ON, BEFORE THAT AFTER EACH COMMAND:" in "\n".join(s) and len(rows) < 90
    # as long as a busy play is kept, nothing is different
    assert any(x.startswith("STATE EVERY 30 TICK(S):") for x in _trace(Game(), frames[:2400], []))


def test_what_there_are_very_many_of_is_not_replayed_for_the_question(home, monkeypatch):
    g = load_game("tilerun")
    rep = _file(home, "r001", "?", JUMP)
    asked, replay = [], tidy.R.replay
    monkeypatch.setattr(tidy.R, "crowd", lambda game: ("coin",))
    monkeypatch.setattr(tidy.R, "replay", lambda *a, **k: asked.append(k.get("without")) or replay(*a, **k))
    q = tidy.question(g, home, rep)
    assert asked == [("coin",)] and "Not given here, because there may be very many of them: coin." in q


def test_it_is_about_whom_the_player_steers():
    # F12 just after the boat sank: nobody takes commands then, and the lowest id is a mine
    s = _trace(Game("boat"), _frames(40, lambda t: [MINE, _boat(t)] if t < 30 else [MINE]))
    assert "Entity #5 (boat, there t0..t29) is what the report is about; it keeps alive=True r=2." in s
    assert s[-1] == "t39 | #5 gone" and not any("#1" in x for x in s)
    # two at one screen: neither is more the report's than the other
    two = _frames(40, lambda t: [MINE, _boat(t, 2), _boat(-t, 3)])
    s = _trace(Game("boat"), two, focus_entities=[2])
    assert "Entities #2 (boat), #3 (boat) are the ones the player steers." in s and "#3 (boat) keeps alive=True r=2." in s
    assert not any("is what the report is about" in x for x in s) and s[-1] == "t39 | #2 boat x=39 | #3 boat x=-39"
    # what the user pointed at is what it is about, and the others are not
    s = _trace(Game("boat"), two, focus_entities=[2], pointed={"entity": 1, "kind": "mine", "tick": 40})
    assert [x for x in s if "is what the report is about" in x] == ["Entity #1 (mine) is what the report is about; it keeps x=3."]
    assert "Entities #2 (boat), #3 (boat) are the ones the player steers." in s
    s = _trace(Game("boat"), _frames(4, lambda t: [MINE, _boat(t)]), focus_entities=[5], pointed={"entity": 1})
    assert "Entity #5 (boat) is the one the player steers; it keeps alive=True r=2." in s
    # a game in which the player steers nothing: no entity is singled out
    s = _trace(Game(), _frames(4, lambda t: [MINE, {"id": 2, "kind": "cloud", "x": t}]))
    assert not any("report is about" in x or "steers" in x or "gone" in x for x in s) and s[-1] == "t3 | #2 cloud x=3"
    # one life after another: six of them are followed to where they are gone
    s = _trace(Game("boat"), _frames(80, lambda t: [_boat(t, 1 + t // 8)] if t < 72 else []))
    assert s[-1] == "t79 | " + " | ".join(f"#{i} gone" for i in range(1, 7)) and any("#9 (boat, there t64..t71)" in x for x in s)


def test_a_crowd_does_not_hide_whom_the_player_steers_nor_what_was_built():
    def ents(t):
        return [_boat(t, 2), _boat(-t, 3), *({"id": 10 + i, "kind": "spark", "x": t + i} for i in range(40)),
                *({"id": 60 + k, "kind": "tower", "hp": 5} for k, came in enumerate((12, 30)) if t >= came)]
    s = _trace(Game("boat"), _frames(40, ents), focus_entities=[2])
    assert "More than 12 other entities move: the rows only count them." in s
    assert s[-1] == "t39 | #2 boat x=39 | #3 boat x=-39 | moving: spark×40"
    assert "Came during the recording, and never change while they are there: tower×2 (t12, t30)." in s
    # an army has a limit, and it is said
    s = _trace(Game("boat"), _frames(4, lambda t: [_boat(t, i) for i in range(1, 51)]), focus_entities=[1])
    assert s[-1].count(" boat x=") == 1 + tidy.STEERED and s[-1].endswith(f"moving: boat×{49 - tidy.STEERED}")
    assert any(x.endswith(f"are the ones the player steers; so are {49 - tidy.STEERED} more, given like any other entity.") for x in s)


def test_of_a_board_that_changed_the_places_are_said():
    """Its beginning was printed again and again; what changed at place 80 was not in it."""
    def lit(t):
        return [i < 40 or (t >= 10 and i >= 78) for i in range(81)]
    s = _trace(Game(), _frames(40, lit=lit, presses=lambda t: [7] * (t >= 10) + [80] * (t >= 20)))[-40:]
    assert s[0].startswith("t0 | lit [true,true,") and s[0].endswith("… (81 in all) | presses []")
    assert s[10] == "t10 | lit[78] false->true, lit[79] false->true, lit[80] false->true | presses added at the end: [7] (1 now)"
    assert s[20] == "t20 | presses added at the end: [80] (2 now)" and {*s[1:10], *s[11:20], *s[21:]} == {f"t{t}" for t in range(40)} - {"t0", "t10", "t20"}

    def since(a, b):
        return tidy._since("k", a, b)
    assert since([0] * 200, [1] * 20 + [0] * 180) == ", ".join(f"k[{i}] 0->1" for i in range(8)) + " and 12 more"
    assert since([0] * 20, [1] * 20) == "k " + str([1] * 20).replace(" ", ""), "short, and nearly all of it is new: all of it"
    assert since([[0, 0], [0, 0]], [[0, 0], [5, 0]]) == "k[1][0] 0->5" and since(None, [1]) == "k null->[1]"
    assert since({"a": 1, "b": {"c": 2}, "d": 0}, {"a": 1, "b": {"c": 3}, "e": [4]}) == "k.b.c 2->3, k.d gone, k.e new: [4]"
    assert since(["S1", "H2", "C9"], ["H2", "C9"]) == 'k taken away at 0: ["S1"] (2 now)'
    assert since(["S1", "H2"], ["S1"]) == 'k taken away at the end: ["H2"] (1 now)'
    assert since([1, 2, 3], [9, 2, 4, 5]) == "k has 4 now (was 3): [9,2,4,5]"


def test_what_an_entity_carries_is_told_like_the_rest_of_the_state():
    """A hand that lost a card was nowhere in the text, and a chest that was emptied, a box that
    became an open one and a chest that broke were "never changing"."""
    def ents(t):
        return [{"id": 1, "kind": "seat", "hand": [1, 2, 3] if t < 5 else [1, 3], "deck": [9, 8]},
                {"id": 2, "kind": "chest", "x": 3, "alive": True, "inside": ["key"] if t < 7 else []},
                {"id": 3, "kind": "box" if t < 3 else "open_box", "x": 5, "alive": True},
                {"id": 4, "kind": "chest", "x": 9, "alive": t < 8, "inside": []},
                {"id": 5, "kind": "chest", "x": 11, "alive": True, "inside": ["gem"]},
                {"id": 6, "kind": "rat", "x": t, "alive": t < 6, "bag": [t // 4]}]
    s = _trace(Game("seat"), _frames(10, ents), focus_entities=[1])
    assert "Entity #1 (seat) is what the report is about; it keeps deck=[9,8]." in s
    assert [x.rpartition(": ")[2] for x in s if x.startswith("Never changing")] == ["chest×1."]
    assert "#2 (chest) keeps x=3." in s and "#3 (box) keeps x=5." in s and "#4 (chest) keeps inside=[] x=9." in s
    rows = s[s.index("STATE EVERY 1 TICK(S): (world and lists: only what changed since the row before)") + 1:]
    assert rows[0] == 't0 | #1 seat hand [1,2,3] | #6 rat x=0, bag [0] | #2 chest inside ["key"]'
    assert rows[3:] == ['t3 | #1 seat  | #6 rat x=3 | #3 open_box kind "box"->"open_box"', "t4 | #1 seat  | #6 rat x=4, bag[0] 0->1",
                        "t5 | #1 seat hand taken away at 1: [2] (2 now) | #6 rat x=5", "t6 | #1 seat  | #6 rat alive true->false",
                        't7 | #1 seat  | #2 chest inside taken away at the end: ["key"] (0 now)',
                        "t8 | #1 seat  | #4 chest alive true->false | #6 rat bag[0] 1->2", "t9 | #1 seat "], rows
    # nothing or an object, and what is there only now and then
    s = _trace(Game("hero"), _frames(4, lambda t: [{"id": 1, "kind": "hero", "carries": {"id": 7} if t > 1 else None},
                                                   {"id": 2, "kind": "post", **({"sign": [1]} if t == 1 else {})}]))
    assert s[-4:] == ["t0 | #1 hero carries null", "t1 | #1 hero  | #2 post sign [1]", 't2 | #1 hero carries null->{"id":7} | #2 post sign gone', "t3 | #1 hero "]
    # a whole field that ripens at once: some by name, the others counted
    s = _trace(Game(), _frames(4, lambda t: [{"id": i, "kind": "seed" if t < 2 else "wheat", "x": i} for i in range(1, 31)]))
    assert "30 others change only in a list, in their kind or in being alive: a row names 12 that did and counts the rest." in s
    assert not any("Never changing" in x for x in s) and s[-1] == "t3"
    assert s[-2].startswith('t2 | #1 wheat kind "seed"->"wheat" | #2 ') and s[-2].endswith(' | #12 wheat kind "seed"->"wheat" | 18 more like these')


def test_what_never_changed_and_what_was_held_before_is_said_too():
    """"The lamps do not react": the text had no lamps in it. And a player that walks without a command."""
    s = _trace(Game(), _frames(4, lit=[True, False] * 40, size={"w": 9}, presses=0), [(1, {"type": "press", "cell": 3})])
    assert [x for x in s if "lit" in x or "size" in x] == ["The world keeps lit=" + str([True, False] * 40).lower().replace(" ", "")[:tidy.LIST]
                                                           + '… (80 in all) size={"w":9}.']
    assert s[-4:] == ["t0 | world presses=0", "t1", "t2", "t3"]
    frames = [dict(f, input={"jump": False, "move": 1}) for f in _frames(4)]

    def commands(*given, **report):
        s = _trace(Game(), frames, given, **report)
        return s[s.index("COMMANDS (as given, each held until changed):") + 1:s.index("EVENTS:") - 1]
    assert commands() == ['held when the recording begins: {"move": 1}', "(none given)"]
    # the first frame has the first command in it: what was held before that is in the keyframe
    walk = (0, {"type": "move", "dir": 1})
    assert commands(walk, keyframe_state={"input": {"jump": False, "move": 0}}) == ['t0 {"type": "move", "dir": 1}']
    assert commands(walk, keyframe_state={"input": {"jump": True, "move": 0, "aim": {"x": 0}, "stick": [0, 0]}}) == [
        'held when the recording begins: {"jump": true}', 't0 {"type": "move", "dir": 1}']


def test_who_ended_the_recording_and_that_the_rules_failed_after_it_is_said(home):
    """Of a play of the hunt it said "the player pressed F12", and an AI looked for what a person saw there."""
    def ends(**report) -> str:
        return _trace(Game(), _frames(4), **report)[0].partition("; ")[2]
    assert ends() == ends(source="play") == "the player pressed F12 at t4. 60 ticks = 1 s."
    for made in ({"source": "hunt"}, {"candidate": {"kind": "invariant"}}, {"source": "hunt", "found_by": {"kind": "replay"}}):
        assert ends(**made) == "the recording ends at t4. 60 ticks = 1 s."
    assert ends(candidate={"kind": "crash"}) == ends(source="hunt", found_by={"kind": "crash"}) \
        == "the recording ends at t4, for the rules failed in the next tick. 60 ticks = 1 s."
    assert ends(candidate={"kind": "stuck"}) == "the recording ends at t4, for the rules did not answer in the next tick. 60 ticks = 1 s."
    # how they failed stands after the last tick there is, which looks like any other
    g = load_game("tilerun")
    rep = _file(home, "r001", "꺼졌어요", JUMP)
    without, failed = tidy.question(g, home, rep), "right after this moment, within 1 tick(s), the rules failed: index out of bounds"
    with_it = tidy.question(g, home, {**rep, "failed": failed})
    assert "failed" not in without and with_it == without.replace("\n\nAnswer with", f"\n{failed}\n\nAnswer with")
    assert with_it[:with_it.index(failed)].splitlines()[-1].startswith("t199 |")


def test_the_units_of_a_place_in_a_command_or_an_event_are_said():
    """The rows have tiles, and the explosion at x=94 in the tick beside a hero at x=2.94 was 91 tiles away."""
    def units(*commands, events=(), **config) -> str:
        return _trace(Game(**config), [dict(f, events=list(events)) for f in _frames(4)], [(1, c) for c in commands])[1]
    plain = "Units: x and y are in tiles from the top-left (1.0 = one tile); other numbers are raw: world units."
    assert units({"type": "move", "dir": 1}, events=[{"type": "won", "tick": 1}], tile=32) == plain
    more = plain + " In COMMANDS and EVENTS x and y stand as the game gives them, 32 of its units to a tile."
    assert units({"type": "place", "x": 160, "y": 96}, tile=32) == units(events=[{"type": "exploded", "x": 94.0}], tile=32) == more
    assert units({"type": "place", "x": 160}) == "Units: world units."


def test_only_what_is_held_is_said_to_be_held():
    """A single purchase stood under "each held until changed": the player went on buying."""
    game = Game()
    game.globals = {"input": {"dx": 0, "jump": False}}
    game.commands = {n: schema.Command("", f, None) for n, f in
                     {"walk": {"dx": int}, "jump": {"pressed": bool}, "buy": {"item": int}, "reload": {}}.items()}
    walk, jump, buy, reload = {"type": "walk", "dx": 1}, {"type": "jump", "pressed": True}, {"type": "buy", "item": 3}, {"type": "reload"}

    def head(*given) -> str:
        frames = [dict(f, input={"dx": 0, "jump": False}) for f in _frames(4)]
        return next(x for x in _trace(game, frames, [(1, c) for c in given]) if x.startswith("COMMANDS"))
    assert head() == head(walk, jump) == "COMMANDS (as given, each held until changed):"
    assert head(walk, buy, jump, reload) == "COMMANDS (as given; held until changed: jump, walk):"
    assert head(buy, reload) == "COMMANDS (as given):"


def test_a_story_is_no_map():
    """A text of any kind was headed "x = column, y = row"."""
    def head(**config) -> str:
        return tidy.level_text(Game(**config), {"level": {"text": "Once upon a time\nthere was a lamp."}}).splitlines()[0]
    assert head() == "(row numbers on the left)"
    assert head(tile=16) == head(tiles={"#": "wall"}) == "(row numbers on the left; x = column, y = row)"
    assert head(legend="#=wall") == "(row numbers on the left; x = column, y = row; #=wall)"


def test_a_field_is_left_out_only_when_it_says_nothing_new():
    """A nest that counts down to its next enemy was "never changing", for the name began with spawn_."""
    def ents(t):
        return [{"id": 1, "kind": "nest", "x": 5, "spawn_x": 5, "spawn_in": 9 - t}, {"id": 2, "kind": "flag", "prev_owner": t // 2},
                {"id": 3, "kind": "rat", "x": t, "prev_x": max(0, t - 1), "spawn_x": 0, "spawn_y": 0}]
    s = _trace(Game(), _frames(4, ents))
    assert s[-1] == "t3 | #1 nest spawn_in=6 | #2 flag prev_owner=1 | #3 rat x=3"
    assert not any("Never changing" in x or "prev_x" in x or "spawn_x" in x or "spawn_y" in x for x in s)
    # nor are the plays of a hunt compared by it, and by the others they are
    me = {"id": 1, "kind": "rat", "x": 3, "prev_x": 2, "spawn_x": 0, "spawn_in": 6, "prev_owner": 1}
    assert hunt._stats(Game("rat"), {"snapshot": {"entities": [me]}}) == {"end:x": 3, "end:spawn_in": 6, "end:prev_owner": 1}


def test_a_long_text_in_an_event_or_a_command_is_cut_and_says_so():
    """A story sent 500,000 characters to the small model: only the number of the lines had a limit."""
    frames = [dict(f, events=[{"type": "say", "tick": f["tick"], "who": 3, "text": "a" * 2000}]) for f in _frames(200)]
    s = _trace(Game(), frames, [(t, {"type": "write", "text": "b\n" * 350, "ch": "\n"}) for t in range(150)])
    assert 't0 {"type": "write", "text": "' + "b " * 40 + '… (700 characters)", "ch": "\\n"}' in s
    assert 't199 say {"who": 3, "text": "' + "a" * 80 + '… (2000 characters)"}' in s and sum(len(x) + 1 for x in s) < 60_000
    # a long list, and very many fields
    frames[0]["events"] = [{"type": "deal", "cards": list(range(200)), "to": {"x": 1}, "of": [4, 5]},
                           {"type": "much", **{f"k{i}": "x" * 60 for i in range(60)}}]
    s = _trace(Game(), frames[:1])
    assert any(x.startswith('t0 deal {"cards": [0,1,2,') and x.endswith('… (200 in all), "to": {"x": 1}, "of": [4, 5]}') and len(x) < 330 for x in s)
    assert any(x.startswith('t0 much {"k0": "xxx') and x.endswith("… (60 fields)") and len(x) < 520 for x in s)


def test_a_long_row_of_commands_is_folded_and_what_is_left_out_is_said():
    """The first were left out without a word: a reader took the 251st command for the first."""
    def aim(t):
        return (t, {"type": "aim", "x": t})
    s = _trace(Game(), _frames(4), [aim(t) for t in range(400)])
    k = s.index("COMMANDS (as given):")
    assert s[k + 1] == 't0 {"type": "aim", "x": 0} ... t250 {"type": "aim", "x": 250} (251 in a row, those between left out)'
    assert s[k + 2:k + 151] == [f't{t} {{"type": "aim", "x": {t}}}' for t in range(251, 400)] and s[k + 151] == ""
    # another command in between is not swallowed; whose a command is, a word and a switch are no numbers that go on
    jump = {"type": "jump", "pressed": True}
    s = _trace(Game(), _frames(4), [aim(0), aim(1), (2, jump), *(aim(t) for t in range(3, 300))])
    assert s[k + 1:k + 5] == ['t0 {"type": "aim", "x": 0}', 't1 {"type": "aim", "x": 1}', 't2 {"type": "jump", "pressed": true}',
                              't3 {"type": "aim", "x": 3} ... t153 {"type": "aim", "x": 153} (151 in a row, those between left out)']
    for other in ({"type": "aim", "x": "abc"}, {"type": "aim", "x": True}, {"type": "aim", "x": 1, "y": 2}, {"type": "go", "x": 1}):
        assert not tidy._goes_on({"type": "aim", "x": 5}, other)
    assert not tidy._goes_on({"type": "aim", "entity": 1, "x": 5}, {"type": "aim", "entity": 2, "x": 5})
    # words do not fold: the last are given, and how many came before
    s = _trace(Game(), _frames(4), [(t, {"type": "key", "ch": "abc"[t % 3]}) for t in range(400)])
    assert s[k] == "COMMANDS (as given): (the first 250 left out)" and s[k + 1].startswith("t250 ") and s[k + 150].startswith("t399 ")
    # both: what is left out is counted in commands, whether a line stands for one or for many
    both = [c for t in range(900) for c in ([aim(t), (t, jump)] if t % 5 == 0 else [aim(t)])]
    s = _trace(Game(), _frames(4), both)
    lines = s[k + 1:k + 151]
    shown = sum(int(x.rpartition("(")[2].split()[0]) if "in a row" in x else 1 for x in lines)
    assert s[k + 151] == "" and shown > 400 and s[k] == f"COMMANDS (as given): (the first {len(both) - shown} left out)"
    # few enough: as they are
    assert _trace(Game(), _frames(4), [aim(t) for t in range(150)])[k:k + 2] == ["COMMANDS (as given):", 't0 {"type": "aim", "x": 0}']


def test_a_long_text_of_the_state_is_one_short_line():
    """A story keeps the passage it shows in its state: it was written out in every row, line breaks and all."""
    s = _trace(Game(), _frames(2000, passage=lambda t: "가" * 2000 + "나" * (t >= 1000), page=lambda t: t // 1000, mood="calm\nand warm"))
    assert sum(len(x) + 1 for x in s) < 5000
    rows = s[s.index("STATE EVERY 25 TICK(S): (world: only what changed since the row before)") + 1:]
    assert rows[0] == "t0 | world mood=calm and warm page=0 passage=" + "가" * 80 + "… (2000 characters)"
    assert rows[1] == "t25" and rows[40] == "t1000 | world page=1 passage=…1990: " + "가" * 10 + "나 (2001 characters)" and rows[41] == "t1025"
    s = _trace(Game("hero"), _frames(4, lambda t: [{"id": 1, "kind": "hero", "says": "a" * 200 + str(t), "name": "b" * 100}]))
    assert s[-1] == "t3 | #1 hero says=" + "a" * 80 + "… (201 characters)" and any("name=" + "b" * 80 + "… (100 characters)." in x for x in s)


def test_what_is_cut_off_the_specification_and_off_a_level_is_said(home):
    g = load_game("tilerun")
    rep = _file(home, "r001", "이상해요", JUMP)
    docs = home / "docs"
    docs.mkdir()
    (docs / "b_notes.md").write_text("NOTE-B", encoding="utf-8")
    (docs / "a_story.md").write_text("STORY", encoding="utf-8")
    assert tidy.spec_text(home) == "STORY\n\nNOTE-B" and tidy.spec_left_out(home) == "", "it all fits: as it was"
    # too long: the rules first, and what is missing by name
    (docs / "a_story.md").write_text("s" * 60_000, encoding="utf-8")
    (docs / "Rules.md").write_text("RULE-X", encoding="utf-8")
    left = "a_story.md (the last 20008 characters), b_notes.md (all 6 characters)"
    text = tidy.spec_text(home)
    assert text.startswith("RULE-X\n\nsss") and text.endswith(f"\n\n[The specification goes on. Left out here: {left}.]")
    assert tidy.spec_left_out(home) == left and len(text) < tidy.SPEC_CHARS + 200
    q = tidy.question(g, home, rep)
    assert "RULE-X" in q and f"Left out here: {left}" in q
    # whatever a game calls the document of its rules (the guide says game_spec.md)
    for name in ("game_spec.md", "card_rules.md", "게임 명세.md", "규칙.md"):
        (docs / "Rules.md").unlink(missing_ok=True)
        (docs / name).write_text("RULE-X", encoding="utf-8")
        assert tidy.spec_text(home).startswith("RULE-X\n\nsss") and tidy.spec_left_out(home) == left, name
        (docs / name).unlink()
    # a level in JSON; one of tiles is given whole
    song = {"name": "secret", "notes": list(range(3000))}
    text = tidy.level_text(Game(level_ext=".json"), {"level": {"text": json.dumps(song)}})
    n = len(json.dumps({"notes": song["notes"]})) - tidy.LEVEL_CHARS
    assert n > 1000 and text.endswith(f"\n[The level goes on: its last {n} characters are left out here.]") and "secret" not in text
    assert tidy.level_left_out(Game(level_ext=".json"), json.dumps(song)) == n and tidy.level_left_out(g, "#" * 9000) == 0
    assert tidy.level_text(Game(level_ext=".json"), {"level": {"text": '{"name": "secret", "w": 3}'}}) == '{"w": 3}'
    assert tidy.level_text(Game(level_ext=".json"), {"level": {"text": '{"w": 3,'}}) == '{"w": 3,', "one that is broken is no map either"
    # it is JSON by what is in it, not by how the file is called; a map is none, with a header or of digits
    beat = Game(level_ext=".beat")
    assert tidy.level_text(beat, {"level": {"text": json.dumps(song)}}) == text and tidy.level_left_out(beat, json.dumps(song)) == n
    for board, rows in (('{"name": "secret", "w": 3}\n---\n#1#', '{"w": 3}'), ("121", "(row numbers on the left")):
        shown = tidy.level_text(g, {"level": {"text": board}})
        assert shown.startswith(rows) and shown.endswith(f"  0 {board[-3:]}") and tidy.level_left_out(g, board) == 0


def test_an_answer_becomes_a_window_inside_the_recording():
    rep = {"keyframe_tick": 100, "trigger_tick": 400}
    a = tidy.read_answer('{"start": 380, "end": 120, "entities": [1, "x", 7], "summary": " s ", "visible": false}', rep)
    assert a == {"start": 260, "end": 380, "entities": [1, 7], "summary": "s", "visible": False}, "sorted, and at most 120 wide"
    assert tidy.read_answer('{"start": 0, "end": 9999}', rep)["end"] == 400
    for bad in ("I cannot tell.", '{"start": "soon"}', "[1, 2]"):
        with pytest.raises(tidy.TidyError):
            tidy.read_answer(bad, rep)


def test_a_report_is_tidied_once_and_keeps_its_own_words(home, model):
    g = load_game("tilerun")
    _file(home, "r001", "점프가 이상해요", JUMP)
    path = home / "bug_reports/r001.json"
    before = path.read_text(encoding="utf-8")
    with pytest.raises(ai.AiOff):
        tidy.tidy(home, g, "r001")
    assert path.read_text(encoding="utf-8") == before and model == [], "off: nothing asked, nothing changed"
    ai.set_enabled(home, True)
    t = tidy.tidy(home, g, "r001")
    assert (t["start"], t["end"], t["entities"], t["summary"], t["visible"]) == (28, 50, [1], "점프한 뒤 착지가 늦다", True)
    rep = json.loads(path.read_text(encoding="utf-8"))
    assert rep["tidy"] == t and rep["user_comment"] == "점프가 이상해요" and R.replay(rep, game=g).divergence_tick is None
    assert tidy.tidy(home, g, "r001") == t and len(model) == 1, "asked once"
    with pytest.raises(tidy.TidyError):
        tidy.tidy(home, g, "../r001")
    # an answer that cannot be used: the report stays as it was, and its one question is spent
    _file(home, "r002", "뭔가 이상함", JUMP)
    ai.RUN = lambda *a: {"text": "모르겠습니다", "usage": {}}
    with pytest.raises(tidy.TidyError):
        tidy.tidy(home, g, "r002")
    with pytest.raises(ai.AiLimit):
        tidy.tidy(home, g, "r002")
    assert "tidy" not in json.loads((home / "bug_reports/r002.json").read_text(encoding="utf-8"))


def test_the_launcher_tidies_new_reports_and_older_ones_when_asked(home, model):
    g = load_game("tilerun")
    _file(home, "r001", "예전 신고", JUMP)
    sent = []
    t = play.Tidier(g, home, sent.append)
    _file(home, "r005", "꺼져 있을 때 낸 신고", JUMP)
    t.step()
    assert model == [] and sent == [], "the user has not turned the AI calls on"
    ai.set_enabled(home, True)
    t.step()
    assert model == [], "turning it on does not ask about all that was filed meanwhile in one go (M6 review)"
    os.utime(home / "bug_reports/r001.json", (time.time() + 10, time.time() + 10))     # (an old report written to again is still old)
    _file(home, "r002", "새 신고", JUMP)
    _file(home, "r003", "자동 사냥: 판정식 위반", JUMP, source="hunt")
    t.step()
    t.step()
    assert len(model) == 1 and "새 신고" in model[0], "the new report, once; not the old ones, not the hunt's"
    assert [m["t"] for m in sent] == ["notice", "reports", "ai"] and "r002 정리됨: 틱 28–50" in sent[0]["text"]
    # the old one on its button
    assert t.one("r001", asked=True) and len(model) == 2
    # the limit is said once, and no call is made
    ai.set_limit(home, "per_day", 2)
    _file(home, "r004", "또 새 신고", JUMP)
    os.utime(home / "bug_reports/r004.json", (time.time() + 10, time.time() + 10))
    sent.clear()
    t.step()
    t.step()
    assert len(model) == 2 and len(sent) == 1 and "한도" in sent[0]["text"]

    # the window's request reaches the tidier
    class Proc:
        stdout = [json.dumps({"t": "tidy", "id": "r009"}) + "\n"]
    asked = []
    t.ask = asked.append
    play.serve_window(Proc(), None, None, home, "tilerun", None, t)
    assert asked == ["r009"]


def test_the_gateway_gives_the_tidied_part(home, model, monkeypatch):
    import dive.gateway.server as D
    g = load_game("tilerun")
    _file(home, "r001", "점프가 이상해요", JUMP)
    monkeypatch.setattr(D, "HOME", home)
    monkeypatch.setattr(D, "REPORTS", home / "bug_reports")
    monkeypatch.setitem(D._state, "game", g)
    assert "tidy" not in D.get_bug_report("r001")
    ai.set_enabled(home, True)
    tidy.tidy(home, g, "r001")
    assert D.get_bug_report("r001")["tidy"]["start"] == 28
    # the same material, for an agent that would rather read the recording itself
    m = D.summarize_recording("r001")
    assert m["ok"] and "t30 jumped" in m["recording"] and "#=solid" in m["level"] and m["follows_recording"] is True
    assert m["user_comment"] == "점프가 이상해요" and D.summarize_recording("r404")["error"] == "REPORT_NOT_FOUND"


def test_the_window_shows_it_and_asks_for_older_reports(home, model):
    if os.name != "nt" and not os.environ.get("DISPLAY"):
        pytest.skip("no display")
    g = load_game("tilerun")
    _file(home, "r001", "점프가 이상해요", JUMP)
    ai.set_enabled(home, True)
    base = play.command(g, home / "levels/tilerun_1.txt", home, 0) + ["--ticks", "5", "--mute"]
    (home / "in.json").write_text("[]", encoding="utf-8")

    def shot(name, lines):
        ctl = home / f"{name}.jsonl"
        ctl.write_text("".join(json.dumps(x, ensure_ascii=False) + "\n" for x in lines), encoding="utf-8")
        r = subprocess.run(base + ["--inputs", str(home / "in.json"), "--screenshot", str(home / f"{name}.png"), "--control", str(ctl)],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180)
        assert r.returncode == 0, r.stderr
        return [json.loads(x) for x in r.stdout.splitlines() if x.startswith("{")]
    assert shot("ask", [ai.for_window(home), {"t": "do_tidy", "id": "r001"}]) == [{"t": "tidy", "id": "r001"}]
    tidy.tidy(home, g, "r001")
    assert shot("done", [ai.for_window(home), {"t": "reports"}, {"t": "do_tab", "tab": "reports"}]) == []
    shutil.copy(home / "done_tools.png", home / "keep.png")


def test_the_level_is_read_as_the_engine_reads_it():
    """(M6 review) A level saved with Windows line ends kept its header, name and all, in the question."""
    g = load_game("tilerun")
    # (an empty line inside the map is a row of it, and has its number)
    for text, y in (('{"name": "secret_cave", "w": 4}\r\n---\r\n#..#\r\n\r\n####\r\n', 2),
                    ('{"name": "secret_cave", "w": 4}\n---\n\n#..#\n####\n', 1)):
        out = tidy.level_text(g, {"level": {"name": "secret_cave", "text": text}})
        assert "secret_cave" not in out and '"w": 4' in out
        assert out.splitlines()[-1] == f"  {y} ####" and out.splitlines()[-1 - y] == "  0 #..#", out
