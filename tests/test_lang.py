"""The engine's own words come in two languages: English, and Korean where the system or DIVE_LANG says so."""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

import pytest

from dive import lang

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "devtools"))
import new_game  # noqa: E402

HANGUL = re.compile("[가-힣]")
RUST_TEXT = re.compile(r'"(?:[^"\\]|\\.)*"', re.S)
PY_TEXT = re.compile(r'f?"(?:[^"\\\n]|\\.)*"')
# the tables that hold both wordings side by side (their Korean is picked by lang, not written where it is used)
RUST_TABLES = {"look.rs": "pub const TEXTS", "tooltabs.rs": "const WORDS", "prompt.rs": "const ITEMS"}
# the files that hold tests only
RUST_TESTS = ("two.rs", "crossed.rs", "hands.rs", "courses.rs", "testing.rs")


@pytest.fixture
def speaking(monkeypatch):
    def set_to(code: str | None, **env) -> None:
        for k in ("DIVE_LANG", "LC_ALL", "LC_MESSAGES", "LANG"):
            monkeypatch.delenv(k, raising=False)
        if code:
            monkeypatch.setenv("DIVE_LANG", code)
        for k, v in env.items():
            monkeypatch.setenv(k, v)
        lang.reset()
    yield set_to
    monkeypatch.undo()
    lang.reset()


def test_dive_lang_decides_and_the_system_does_without_it(speaking):
    speaking("en")
    assert lang.t("닫기", "Close") == "Close" and lang.code() == "en"
    speaking("ko")
    assert lang.t("닫기", "Close") == "닫기" and lang.code() == "ko"
    if sys.platform != "win32":
        speaking(None, LANG="ko_KR.UTF-8")
        assert lang.korean()
        speaking(None, LANG="de_DE.UTF-8")
        assert not lang.korean()
        speaking(None, LANG="C")
        assert not lang.korean()
        speaking(None, LANG="en_US.UTF-8", LC_ALL="ko_KR.UTF-8")
        assert lang.korean()


def test_where_the_shell_says_english_the_engine_speaks_it_and_its_tests_do_not():
    """In processes of their own: words like the titles of what a hunt finds are chosen when their module is read."""
    said = [subprocess.run([sys.executable, "-X", "utf8", "-c", first + "from dive import hunt; print(hunt.TITLES['invariant'])"], cwd=ROOT / "tests",
                           env={**os.environ, "DIVE_LANG": "en", "PYTHONPATH": str(ROOT)}, stdout=subprocess.PIPE, text=True, encoding="utf-8", check=True).stdout.strip()
            for first in ("", "import conftest; ")]
    assert said == ["the game breaks a check", "판정식 위반"]


def rust_without_its_tests(text: str) -> str:
    # (the tests at the end of a file; `#[cfg(test)] mod testing;` and a test-only item higher up end nothing)
    return re.split(r"#\[cfg\(test\)\]\s*(?:pub(?:\([a-z]+\))? )?mod \w+ \{", text)[0]


def rust_korean_outside_a_choice(text: str, name: str) -> list[str]:
    body = rust_without_its_tests(text)
    if name in RUST_TABLES:                      # (the table itself, up to its closing line)
        at = body.index(RUST_TABLES[name])
        body = body[:at] + body[body.index("\n];", at):]
    out = []
    for m in RUST_TEXT.finditer(body):
        start = body.rfind("\n", 0, m.start()) + 1
        before = body[start:m.start()]
        if HANGUL.search(m.group()) and not before.lstrip().startswith("//") and not re.search(r"(lang::t\(|say!\()\s*$", before):
            out.append(f"{name}:{body.count(chr(10), 0, m.start()) + 1}: {m.group()[:60]}")
    return out


def test_every_korean_word_of_the_window_has_its_english_beside_it():
    """A Korean text in the window's code is one of two wordings (lang::t, say!), so that nobody reading
    English meets it. (The tests are written against the Korean words and are not looked at.)"""
    alone = []
    for f in sorted((ROOT / "native" / "dive_play" / "src").rglob("*.rs")) + sorted((ROOT / "native" / "dive_core" / "src").rglob("*.rs")):
        if f.name in RUST_TESTS:
            continue
        alone += rust_korean_outside_a_choice(f.read_text(encoding="utf-8"), f.name)
    # the few left are what serde's and the small language's English is turned into, in Korean only
    allowed = ("쓸 수 있는 것: ", "글을", "true나 false를", "목록([...])을", "1 이상의 정수를", "수를", "[수, 수]를", "적습니다 (지금은", '"개"', "조건 ", "글 ")
    alone = [a for a in alone if not any(k in a for k in allowed)]
    assert not alone, "\n".join(alone)


def test_no_english_sentence_is_shown_in_the_window_without_its_korean():
    """One given straight to a label, a notice, a hover text or the box of an exported game that does not open."""
    straight = re.compile(r'\b(?:label|notice|RichText::new|on_hover_text|fail_export)\((?:[&\s]|format!\()*("(?:[^"\\]|\\.)*")', re.S)
    alone = [f"{f.name}: {said}" for f in sorted((ROOT / "native" / "dive_play" / "src").rglob("*.rs")) if f.name not in RUST_TESTS
             for said in straight.findall(rust_without_its_tests(f.read_text(encoding="utf-8")))
             if re.search("[A-Za-z']+ [a-z']+ [a-z']+", re.sub(r"\{[^}]*\}", "", said))]
    assert not alone, "\n".join(alone)


def test_every_korean_word_the_launcher_says_has_its_english_beside_it():
    alone = []
    for f in sorted((ROOT / "dive").rglob("*.py")):
        doc = False
        for n, line in enumerate(f.read_text(encoding="utf-8").split("\n"), 1):
            if line.count('"""') % 2 == 1:
                doc = not doc
                continue
            if doc or line.lstrip().startswith("#") or "L.t(" in line:
                continue
            code = line.split("  # ")[0].split("    # ")[0]
            alone += [f"{f.name}:{n}: {m.group()[:60]}" for m in PY_TEXT.finditer(code) if HANGUL.search(m.group())]
    # (words looked for in the names of a game's documents; a continued line of a text given in both languages)
    alone = [a for a in alone if "tidy.py" not in a and "이 요청이 그리로" not in a and "판정식 {len(invariants)}" not in a]
    assert not alone, "\n".join(alone)


@pytest.mark.parametrize("plain", [False, True])
def test_a_game_started_in_english_has_no_korean_word_and_one_started_in_korean_does(tmp_path, plain):
    for code in ("en", "ko"):
        repo = tmp_path / code
        (repo / "native").mkdir(parents=True)
        (repo / "native" / "Cargo.toml").write_text('[workspace]\nmembers = ["dive_core"]\n', encoding="utf-8")
        files = new_game.create("gather", repo, plain=plain, lang=code)
        said = {f.name: f.read_text(encoding="utf-8") for f in files if f.name != "Cargo.toml"}
        assert any(HANGUL.search(t) for t in said.values()) == (code == "ko")
        look = json.loads(said["look.json"])
        if not plain:
            # the brushes the tab offers are the ones the rules know
            brushes = look["tools"]["tabs"][1]["parts"][0]["parts"][0]["choices"]
            assert brushes[0] == ("Wall" if code == "en" else "벽")
            assert all(f'"{b}" =>' in said["lib.rs"] for b in brushes if b not in ("Floor", "바닥"))
