"""What is kept is whole or not there: on a PC that loses its power, and on a disk that is full."""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dive import ai, hunt, making, remote  # noqa: E402


def test_a_candidate_that_cannot_be_promoted_leaves_no_empty_report_behind(tmp_path, monkeypatch):
    """(it takes its id by making the file, which would stand among the reports and say nothing)"""
    store, reports = hunt.Candidates(tmp_path), tmp_path / "bug_reports"
    store.save({"id": "h001", "status": "candidate", "candidate": {"rule": "falls_out"}})
    for why in (OSError(28, "No space left on device"), KeyboardInterrupt()):
        def fails(*_, why=why):
            raise why
        with monkeypatch.context() as m:
            m.setattr(os, "replace", fails)
            with pytest.raises(type(why)):
                store.promote("h001")
        assert list(reports.glob("r*.json")) == []
    assert store.promote("h001") == "r001" and json.loads((reports / "r001.json").read_text(encoding="utf-8"))["found_by"] == {"rule": "falls_out"}


def test_the_copy_of_a_program_is_on_the_disk_before_it_takes_its_name(tmp_path, monkeypatch):
    """(renamed and not flushed it is there after the cut, as long as it was, and full of zeros)"""
    done, flush, name = [], os.fsync, os.replace
    monkeypatch.setattr(os, "fsync", lambda f: (flush(f), done.append(os.fstat(f).st_size)))
    monkeypatch.setattr(os, "replace", lambda a, b: (name(a, b), done.append(Path(b).name)))
    (tmp_path / "built").write_bytes(b"MZ" * 5000)
    remote.copy_program(tmp_path / "built", tmp_path / "rules")
    assert done == [10000, "rules"] and [p.name for p in sorted(tmp_path.iterdir())] == ["built", "rules"]


def test_what_is_offered_and_picked_and_the_ai_settings_are_on_the_disk_before_they_take_their_names(tmp_path, monkeypatch):
    done, flush, name = [], os.fsync, os.replace
    monkeypatch.setattr(os, "fsync", lambda f: (flush(f), done.append("flushed")))
    monkeypatch.setattr(os, "replace", lambda a, b: (name(a, b), done.append(Path(b).name)))
    monkeypatch.setattr(remote, "ROOT", tmp_path)
    own = tmp_path / "games" / "reef"
    own.mkdir(parents=True)
    c = making.Choices(tmp_path / "home", "reef")
    cid = c.offer("색", [{"label": x, "files": {"direction.md": f"{x}\n"}} for x in ("어둡게", "밝게")])
    c.apply(cid, 0)
    c.answer(cid, 0)
    making.keep_strays(tmp_path / "home", "reef", [])
    ai.set_enabled(tmp_path / "home", True)
    assert done == [x for n in ("offer.json", "direction.md", "answer.json", "style.json", "ai.json") for x in ("flushed", n)]
    assert (own / "direction.md").read_bytes() == "어둡게\n".encode() and not list(tmp_path.rglob("*.tmp"))
