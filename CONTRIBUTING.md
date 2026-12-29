# Contributing to the Dive Engine

Thank you for trying the engine. It is pre-alpha: the most useful thing you can send right now is **where you got stuck**.

## Tell us what happened

* **You could not install or build it.** Open an issue with the output of `uv run dive doctor` and the last lines of the failed command.
* **A game you are making misbehaves because of the engine.** Press `F12` in the game window at the moment it goes wrong and write what you saw. The report holds the play up to that moment (of a long play the last half minute), so we can play it again exactly. Attach the report (`bug_reports/<id>.json` and the files beside it whose names begin with that id, in the folder you ran `dive play` in or in `DIVE_HOME`) and the game's two folders (`games/<name>/` and `native/games/<name>/`: without its rules a report cannot be played) to the issue.
* **Something is hard to understand.** Say which page or which screen, and what you expected. Unclear documents are bugs.

## Change the engine

```sh
git clone https://github.com/TM-TOMATO/Dive_engine
cd Dive_engine
uv sync
uv run dive doctor
uv run pytest tests/test_cli.py tests/test_lang.py -q      # quick ones
cargo test --manifest-path native/Cargo.toml -p dive_core
uv run pytest -q                                           # everything (opens real windows; several minutes)
uv run python devtools/any_game.py                         # does the engine still work whatever game is made?
```

* **The engine must not know any one game.** Code in `native/dive_core`, `native/dive_play` and `dive/` that only fits one game is a bug. A change to these is checked against every game and the sample games with `devtools/any_game.py`.
* **Rules are deterministic.** The same inputs give the same states, tick by tick; replaying reports depends on it. No clocks, no unordered maps, no randomness outside the world's seeded generator in rules code ([making_a_game.md](docs/dev/making_a_game.md), section 5).
* **The game window shows only the game.** Developer tools live in their own window; nothing is drawn over the game except the mark of what you point at.
* **Words come in two languages.** A text the window or the launcher shows is written in Korean and English side by side (`lang::t("…", "…")`, `say!` in Rust; `L.t("…", "…")` in Python). `tests/test_lang.py` finds a Korean text that has no English beside it, and an English sentence put straight into a label or a notice of the window.
* **New dependencies need a reason.** The engine keeps few crates; open an issue before adding one.
* Tests are named by what they promise (`a_level_changed_in_the_developer_window_is_written_by_the_game`), and a fix comes with the test that would have caught it.
* Keep line endings as they are in the file you edit.

## Licence of contributions

The engine is under MIT or Apache-2.0, at the user's choice. Unless you say otherwise, what you contribute is offered under both, as the Apache-2.0 licence describes, without further terms.
