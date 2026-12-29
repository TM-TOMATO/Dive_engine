# The goal of the Dive Engine

English · [한국어](ko/goal.md)

> What is done at each stage is in `roadmap.md`. Where the two differ, this document wins.

## 1. The goal

> **A free, open-source 2D engine for indie developers who work with an AI.**
> Report a problem while you play, and the AI plays that moment again, fixes it, and shows that it is fixed.
> The AI helps with the making; the decisions and the feel are yours.

| | What was decided |
| :--- | :--- |
| Main user | An indie developer who uses an AI such as Claude Code or Codex |
| The user kept in mind beside them | A creator who does not read code. They should be able to use it to a degree |
| Scope | 2D first. 3D later |
| The first point to reach | **Someone else finishes a game with this engine** |
| Release | Free and open source (MIT or Apache-2.0) |

The engine is free, but the parts where an AI fixes and builds need the user's own AI subscription. Every introduction says so at its top.

## 2. Strength 1: a report is fixed and the fix is checked

A report made while playing keeps the whole play up to that moment. The AI runs it again to see the problem, fixes it, checks the fix with the same play, and leaves a regression check so that it does not break again. A report file left by a player of an exported game is played again the same way.

* **Evidence:** on the same feature tasks, the rate of work that was finished and verified is 95% (37 of 39). Godot with the same tools attached reached 62% (24 of 39). The comparison is kept with the private evaluation set.
* **Limits:** measured on one small game with one model (Haiku), and never compared with Talos. A report from another PC is guaranteed to replay the same only for a game that uses integers alone.

## 3. Strength 2: the decisions and the feel are yours

The person using it has to **feel that they took part in making the game themselves.** The AI builds the tuning tools each game needs, and the person works with them by hand. There is one principle: **what you change by hand stays in the game.**

| What the person does | Does it stay in the game now |
| :--- | :--- |
| Setting the direction, choosing among the AI's proposals | It stays (`own_look.md`) |
| Tuning a value with a slider | It stays (`tune.json`), and goes into the exported game |
| Spawning enemies, skipping a wave with a tool | For that play only |
| Changing a map and what stands on it by hand | It stays (the level file, 2026-12-26). `tool_screen.md`, section 3.1 |

What had to be filled before this could be called a strength:

1. **A way to save.** A map and a layout changed in a game's tool stay in the level file. This does not bring back the level editor that was taken out: the engine holds the path that a tool made by the AI uses.
2. **Values that reach the feel.** There were only two screen values of Swarm (darkness, the size of the light). Values that change the play, such as jump, speed and the number of enemies, come with a new game from the start.
3. **What I did can be seen.** A value set by hand and a proposal chosen show in the work log beside the AI's work.

> 2026-12-26: all three are made. The first is `Tool::tile`, `shift`, `level` and `undo` (`tool_screen.md`, section 3.1); the second is the speed in a new game's "Tune" tab and its "Map" tab (`devtools/new_game.py`); the third is the "user" lines of the work log (`by_hand` in `dive/play.py`). The easy install of alpha-2 is `uv run dive doctor`, `dive new`, `play`, `export`, and the progress shown during the first build. The English of alpha-3 follows `DIVE_LANG` and the system's language (`native/dive_play/src/lang.rs`, `dive/lang.py`).

## 4. How reaching it is measured

Three are added to G1 to G6 of the roadmap.

| # | Criterion | How it is measured |
| :--- | :--- | :--- |
| G7 | Three people we do not know go from install to export by themselves and finish a small game | What they really made after the alpha is out. Where they got stuck is written down |
| G8 | Values and layouts changed by hand, without opening the code, are in the exported game as they were set | Checked on three games, and kept as an automatic test |
| G9 | The engine's features work in any game, whatever its genre | At every large change `devtools/any_game.py` runs every game and sample games that were made different on purpose |

The alpha needs G3, G4, G5, G8 and G9. G1, the macOS part of G2, G6 and G7 are criteria of 1.0.

## 5. The order

The goal is that someone else finishes a game, so the time when others can try the engine has to come early. A small **alpha release** therefore stands before the making of three games (M7). "Good enough to stand beside other engines" is the criterion of 1.0.

| Order | What is done | When it counts as done |
| :--- | :--- | :--- |
| 1 to 4 | The AI loop (M6), strength 2 filled, an easier install, English documents and screens | Done |
| 5 | **The alpha release** | Reports come in from people who installed and used it |
| 6 | M7: three games of different genres, made in the open and kept as examples | G1 |
| 7 | 1.0: macOS, signing, a fixed API | G1 to G9 |

## 6. What is not done

* 3D. Looked at again after the alpha and 1.0.
* A large general editor. Tools are made by the AI for each game.
* Competing with Talos (talosengine.ai) on the number of features. It is an engine built around 3D and an editor, with closed source. We go with 2D, the two strengths and open source. When its site was read on 2026-12-24, reporting from inside the game and tools made for each game were not described there. It was not tried.

## 7. Decided along with it

* The alpha is released before M7.
* English is the default language and Korean stands beside it (documents and the words of the windows).
* The copyright holder named in the licenses is `The Dive Engine authors`.
* At every large change it is checked that the engine works whatever game is made (G9).
