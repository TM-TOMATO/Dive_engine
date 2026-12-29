# Roadmap

The goal this roadmap serves is in [goal.md](goal.md); where the two differ, the goal wins.

## Where the engine competes

Taking on all of Godot or Unity is not possible at this size. The aim is an engine that can be used for **small to medium 2D games**, with strengths other engines do not have:

1. **A report is fixed and the fix is checked.** Rules are deterministic and every play is recorded, so an AI can play a reported moment again, fix it, and verify the fix with an assertion.
2. **The decisions and the feel are yours.** The AI builds the tools each game needs; what you change by hand stays in the game.

3D is out of scope until after 1.0.

## Criteria

The alpha needs G3, G4, G5, G8 and G9. 1.0 needs all of them.

| # | Criterion |
| :--- | :--- |
| G1 | Three games of different genres can be made without changing the engine core |
| G2 | A finished small game can be exported as an executable for Windows, macOS and Linux |
| G3 | Performance: 2,000 entities at 60 Hz on an ordinary PC; headless, 200 entities at 50 times real time or more |
| G4 | The AI strength holds: the rate of verified completed work stays far above the same tools on Godot (95% against 62%, 2026-12-23) |
| G5 | A first-time user gets from install to a first running game within 15 minutes |
| G6 | A fixed public API 1.0; a game that uses integers alone replays the same recording with the same hashes on all three systems. A game that uses floating point is guaranteed to replay only on the same build and the same machine |
| G7 | Three people we do not know go from install to export by themselves and finish a small game |
| G8 | Values and layouts changed by hand, without opening the code, are in the exported game as they were set |
| G9 | The engine's features work in any game, whatever its genre (`devtools/any_game.py`) |

## Stages

| Stage | What | State |
| :--- | :--- | :--- |
| M0 | Foundations: repository, tests, CI | done |
| M1 | Games moved out of the core | done |
| M2 | Performance; the core and the rules in Rust | done |
| M3 | Drawing, sound, input | done |
| M4 | Tools for people: timeline, review of the AI's changes, the developer window | done |
| M5 | Exporting a game as one executable (Windows, Linux) | done |
| M6 | The AI loop: the automatic hunt, similar reports, tidying reports, judging, review aid, other MCP clients | done |
| Alpha-1 | What is changed by hand stays in the game: saving levels from tools, tuning values in a new game, the user's own lines in the work log | done |
| Alpha-2 | An easier install: `dive doctor`, `dive new`, `play`, `export`, progress during the first build | done |
| Alpha-3 | Getting ready to publish: a repository without the evaluation set, English by default with Korean beside it, guides for contributors and security reports | in progress |
| M7 | Three real games of different genres, made in the open and kept as examples | not started |
| M8 | 1.0: macOS, code signing, a fixed API, a documentation site and tutorials | not started |

## Not done yet

* Exporting for macOS, and code signing for Windows and macOS (M8).
* Exporting for the web (WASM) is not planned.
* An icon for the exported executable's file.
* Installing the engine without cloning the repository. The first build still takes minutes.
* Isolation of the AI agent that works from the window: its tools are limited, but game code it writes runs on your PC as it is. Part of the security review before 1.0.
* Values from the network as outside values (if a game of M7 needs them).
* Tuning the feel of a game with the AI's help beyond sliders (moved to M7).
* The games in the repository are few and small. M7 is where the engine meets real games, and where its API is expected to change most.

## What stays private

The evaluation set that measures the AI strength (planted bugs, scenarios, expected answers) is not published, now or after 1.0: publishing it would let future models train on the answers.
