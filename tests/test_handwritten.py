"""The files a person writes by hand: a level is called what its file is, also when it was copied from
another one, and the mark (U+FEFF) that some editors on Windows put before a text is not part of it."""

from __future__ import annotations

import dataclasses
import json
import shutil
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
from dive import export, hunt, judge, load_game, making, play, recorder, remote  # noqa: E402

CARGO = shutil.which("cargo") or shutil.which("cargo", path=str(Path.home() / ".cargo" / "bin"))
needs_rust = pytest.mark.skipif(CARGO is None, reason="cargo not installed")


@pytest.mark.parametrize("backend", ["python", pytest.param("rust", marks=needs_rust)])
@pytest.mark.parametrize("name,file", [("delve", "delve_1.txt"), ("hop3d", "hop_1.json")])
def test_a_copied_level_is_called_what_its_file_is(monkeypatch, name, file, backend):
    monkeypatch.setenv("DIVE_BACKEND", backend)
    text = (ROOT / "games" / name / "levels" / file).read_text(encoding="utf-8")
    assert '"name"' in text, "it says the name of the level it was copied from"
    game = load_game(name)
    scene = game.parse_scene(text, "cave")
    # (what a header says stays in it as it was written, for a game that shows it)
    assert scene.name == "cave" and scene.meta.get("name", "delve_1") == "delve_1"
    assert recorder.Session(game, scene, 0).make_report("", "r001")["level"]["name"] == "cave"
    assert dataclasses.replace(game.parse_scene("\ufeff" + text, "cave"), text=text) == scene


def test_what_an_editor_saved_with_a_mark_is_read(monkeypatch, tmp_path):
    from dive.gateway import server as gateway      # (it reads the engine's own files, so before ROOT is another)
    own = tmp_path / "games" / "swarm"
    shutil.copytree(ROOT / "games" / "swarm", own, ignore=shutil.ignore_patterns("__pycache__", "tune.json"))
    look = json.loads((own / "look.json").read_text(encoding="utf-8")) | {"export": {"level": "arena_1"}}
    (own / "look.json").write_text(json.dumps(look), encoding="utf-8")
    rule = {"name": "hp", "assertion": {"kind": "never", "pred": {"cmp": [{"path": "player.hp"}, "<", 0]}}}
    (own / "invariants.json").write_text(json.dumps({"invariants": [rule], "judge_notes": ["a wall is hard"]}), encoding="utf-8")
    (own / "direction.md").write_text("어둡게", encoding="utf-8")
    (own / "levels" / "a_try.json").write_text("{}", encoding="utf-8")
    for f in (own / "look.json", own / "invariants.json", own / "direction.md", own / "levels" / "arena_1.json"):
        f.write_text(f.read_text(encoding="utf-8"), encoding="utf-8-sig")
    assert export.gather(load_game("swarm"), tmp_path, root=tmp_path)[1]["level"] == "levels/arena_1.json"
    monkeypatch.setattr(remote, "ROOT", tmp_path)
    game = SimpleNamespace(name="swarm", config={"level_ext": ".json"}, commands={})
    assert "entities" in json.loads(hunt.level_files(game, tmp_path)["arena_1"])
    invariants, _, wrong = hunt.load_invariants(game, tmp_path)
    assert [a["name"] for a in invariants] == ["hp"] and wrong == []
    assert making.direction("swarm") == "어둡게" and judge.notes(game) == ["a wall is hard"]
    assert play.read_look(own / "look.json") == look and play.first_level(game, tmp_path).stem == "arena_1"
    monkeypatch.setattr(gateway, "GAME", "swarm")
    assert gateway.get_direction()["tune"], "what its maker sets by taste"
