"""What goes with the window's prompt: the game screen and the files the user attaches."""

import json
import os
import shutil
import struct
import subprocess
import sys
import time
import zlib

import pytest

from dive import agent, feedback, load_game, play

def png() -> bytes:
    """A 2x2 red picture."""
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = (b"\0" + b"\xff\0\0" * 2) * 2
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 2, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


PNG = png()


def test_what_is_attached_to_a_report(tmp_path):
    d = tmp_path / "bug_reports"
    d.mkdir()
    for n in ("r001.json", "r001_screen.png", "r001_2_a b.jpg", "r001_10.png", "r001_1_notes.md", "r001_notes.png", "r0010_1.png", "r002_1.png"):
        (d / n).write_bytes(PNG)
    assert [(w, p.name) for w, p in feedback.attached(tmp_path, "r001")] == [
        ("screen", "r001_screen.png"), ("file", "r001_1_notes.md"), ("picture", "r001_2_a b.jpg"), ("picture", "r001_10.png")]
    assert feedback.attached(tmp_path, "../r001") == [] and feedback.attached(tmp_path, "") == []


def test_the_agent_gets_the_attachments_in_its_message(tmp_path, monkeypatch):
    (tmp_path / "bug_reports").mkdir()
    (tmp_path / "bug_reports" / "r001_screen.png").write_bytes(PNG)
    (tmp_path / "bug_reports" / "r001_1.png").write_bytes(PNG)
    (tmp_path / "bug_reports" / "r001_2_note.txt").write_text("슬라임은 초록", encoding="utf-8")
    fake = tmp_path / "fake.py"
    fake.write_text("import json, sys\n"
                    f"open(r'{tmp_path / 'got.json'}', 'w', encoding='utf-8').write(sys.stdin.read())\n"
                    "print(json.dumps({'type': 'result', 'is_error': False, 'result': 'ok'}))\n", encoding="utf-8")
    monkeypatch.setenv("DIVE_AGENT_CMD", json.dumps([sys.executable, str(fake)]))
    sent = []
    agent.Agent(load_game("delve"), tmp_path, sent.append).start("색이 어색해", "r001")
    t0 = time.time()
    while not any(m["kind"] == "done" for m in sent) and time.time() - t0 < 30:
        time.sleep(0.05)
    assert "첨부 3개" in sent[0]["text"]
    content = json.loads((tmp_path / "got.json").read_text(encoding="utf-8"))["message"]["content"]
    assert [c["type"] for c in content] == ["text", "text", "image", "text", "image", "text"]
    assert "색이 어색해" in content[0]["text"] and "What comes after this text" in content[0]["text"]
    assert "game window" in content[1]["text"] and "Attached" in content[3]["text"]
    assert "슬라임은 초록" in content[5]["text"]


@pytest.mark.skipif(not shutil.which("cargo") or (os.name != "nt" and not os.environ.get("DISPLAY")), reason="needs cargo and a display")
def test_the_window_saves_its_screen_and_the_attached_files(tmp_path):
    g = load_game("delve")
    level = play.find_level(g, "delve_1", tmp_path)
    pic, txt, snd = tmp_path / "ref.png", tmp_path / "ref.txt", tmp_path / "a.wav"
    pic.write_bytes(PNG)
    txt.write_text("글", encoding="utf-8")
    (tmp_path / "broken.png").write_bytes(PNG[:-30])
    (tmp_path / "wrong.jpg").write_bytes(PNG)  # named for what it is not
    (tmp_path / "big.txt").write_text("x" * 300_000, encoding="utf-8")
    snd.write_bytes(b"RIFF\xff\xfe")
    control = tmp_path / "c.jsonl"
    control.write_text(json.dumps({"t": "do_prompt", "text": "이 그림처럼", "files": [str(pic), str(txt), str(snd), str(tmp_path / "broken.png"), str(tmp_path / "wrong.jpg"), str(tmp_path / "big.txt")]}) + "\n", encoding="utf-8")
    r = subprocess.run(play.command(g, level, tmp_path, 0) + ["--ticks", "5", "--mute", "--agent", "--control", str(control),
                                                              "--screenshot", str(tmp_path / "s.png")],
                       capture_output=True, text=True, encoding="utf-8", timeout=300)
    asked = [json.loads(line) for line in r.stdout.splitlines() if line.startswith("{")]
    assert [m["report"] for m in asked if m["t"] == "agent"] == ["r001"], r.stderr
    got = feedback.attached(tmp_path, "r001")
    assert [(w, p.name) for w, p in got] == [("screen", "r001_screen.png"), ("picture", "r001_1_ref.png"), ("file", "r001_2_ref.txt"),
                                               ("picture", "r001_3_wrong.png")]
    assert got[0][1].stat().st_size > 1000 and got[1][1].read_bytes() == PNG
    assert "a.wav: 그림(" in r.stderr and "broken.png: 그림을 읽을 수 없습니다" in r.stderr and "big.txt: 너무 큽니다" in r.stderr


def test_the_file_dialog_answers_the_window(monkeypatch):
    sent = []
    out = {"stdout": json.dumps(["C:/a.png"])}
    monkeypatch.setattr(play.subprocess, "run", lambda *a, **k: type("R", (), out))
    play.pick_files("image", sent.append)
    out["stdout"] = "[]"  # closed without choosing
    play.pick_files("file", sent.append)
    out["stdout"] = ""  # no dialog here
    play.pick_files("file", sent.append)
    assert sent[0] == {"t": "picked", "files": ["C:/a.png"]}
    assert [m["t"] for m in sent] == ["picked", "notice"]
