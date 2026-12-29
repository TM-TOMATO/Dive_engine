# Exporting a game

English · [한국어](ko/exporting.md)

Turn the game you made into one executable you can give to others.

## How

```sh
uv run dive export tilerun        # = uv run python -m dive.export tilerun
```

Run it in the repository's folder. Three files appear under `dist/tilerun/` (under `dist/` of `DIVE_HOME` if you set one; `--out` changes it).

| File | What |
|---|---|
| `Tilerun.exe` (`Tilerun` on Linux) | the game. Pictures, sounds, levels and `look.json` are inside. This one file is what players get |
| `NOTICES.txt` | the licence notices of the software inside the game. Ship it with the game ("Notices" below) |
| `export.json` | the record of the export: build id, commit, the files that went in and their sizes. The developer keeps it |

* The first export builds every crate the engine uses and takes several minutes. After that, under a minute.
* The executable is for the system it was exported on. Export for Linux on Linux.
* `--level name` changes the starting level, `--out folder` where it goes. A level is given by name (not a file path): up to 100 characters, in any language; no characters a file name cannot hold (`/ \ : * ? " < > |`), spaces and dots only inside the name.
* Only games whose rules are Rust can be exported. The game's crate needs the `export` feature and the one `play!` line. Games made with `dive new` have them; for an older crate the export says what to add.
* To have an AI do it, say "export the game". The AI uses the gateway's `export_game` tool. The build is long, so the tool first answers "building" and waits on when called again.
* Commit before exporting if you can. Players' reports replay on the source that was exported, and `export.json` names that commit.

Before building, the export checks the following and says what to fix:

* that a starting level is settled (the only level, or `export.level` or `--level` when there are several);
* that every level a menu item goes to (`"do": "level:name"`) exists;
* that the pictures, sounds, fonts and icon `look.json` names are in the game's folder;
* that names match the files' names in letter case too. Windows opens `Player.png` written as `player.png`, but an exported game finds only the exact name; where they differ both are shown;
* that `export.id` can be a folder's name, and that no other game exported under the same `id` is where this one goes;
* that the tuned values (`tune.json`), if there are any, can be read;
* that files can be written where the game goes.

After building, the executable is run once without a window (`--check`: it unpacks what is inside, reads `look.json` as the window does, runs the starting level for 10 seconds' worth, and opens every level a menu item goes to. It also looks whether the pictures the draw hook uses in the first and last scene are in the pack. Names of pictures that appear only in between or later are not checked, nor whether picture and sound files open properly). If this fails the export fails, and a previously exported executable stays as it was.

## What goes in

The data files of the game's folder (`games/<game>/`): `look.json`, `tune.json`, the levels in `levels/` (with the extension the game sets as `level_ext`), pictures (`png`, `ase`, `aseprite`), sounds (`wav`, `ogg`, `mp3`, `flac`), fonts (`ttf`, `otf`), other `json` and `txt`.

What does not: `direction.md` and `direction/` (the maker's and the AI's), `docs/`, Python files, `*.pixels` (the sources of pictures), anything starting with a dot. `direction/` and `docs/` are left out only right under the game's folder (`sprites/direction/` goes in).

Every data file in the game's folder goes in, used or not. Keep picture sources (`.aseprite`) or notes (`.txt`) you do not want players to have outside the game's folder. `export.json` lists the files and sizes.

Levels are found in the order the development window finds them: `levels/` and `rooms/` of the home folder (or the folders the game names in `level_dirs`) first, then `games/<game>/levels/`. The starting level and the levels menus go to are put in the pack's `levels/`.

**What you set by hand is in the exported game**: the values tuned in the tools (`tune.json`) and the levels as painted in a tool screen (they are the level files).

## `export` in `look.json`

The values used when exporting (`icon` also in the development window). All optional.

```json
"export": {"name": "Tilerun", "id": "tilerun", "level": "tilerun_1", "icon": "icon.png", "fullscreen": false, "reports": true}
```

| Item | Meaning | Default |
|---|---|---|
| `name` | the executable's and the window's name | `title`, else the game's name |
| `id` | the name of the players' save folder (letters, digits, `-`, `_`). Changed after a release, players' saves stay in the old folder | the game's name |
| `level` | the level opened first | the only level, if there is one |
| `icon` | the window's icon (a PNG in the game's folder) | none |
| `fullscreen` | start in full screen | `false` |
| `reports` | players can file reports with F12 | `false` |

## How an exported game differs

* **No developer tools.** No prompt, no timeline, no link to an AI, and they cannot be turned on. A few command line options remain (`--look file`, a level file, `--inputs` and `--screenshot` for testing): players can try another look or level on their own copy, which was not treated as a boundary to defend.
* **The developer commands of the rules are refused.**
* **The window's keys.** Restart (R) and pause (P) are off, unless written in `window_keys`. Esc (the pause menu, or closing) and F11 (full screen) stay.
* **Where things are kept.** Saves, key settings, volume and full screen, and reports are in the player's user folder: `%APPDATA%\<id>` on Windows, `$XDG_DATA_HOME/<id>` on Linux (`~/.local/share/<id>` without it). `--home folder` changes it. Nothing is written beside the executable.
* **No console window** (Windows). If it cannot start (the game's files cannot be read, or no usable graphics device), Windows shows the reason in a message box; Linux writes it to the terminal.
* **How it draws.** DirectX 12 on Windows; Vulkan on PCs that cannot use it and on Linux (the same as the development window). On a PC where the window crashes or the picture is broken, start with the environment variable `WGPU_BACKEND` set to `vulkan` or `dx12` to try the other way.
* **Settings a menu can hold.** `"do": "volume"` (10% steps with left/right) and `"do": "fullscreen"`. The chosen values are kept for next time. Both work in the development window too (with the developer tools beside it, full screen holds for this run only and is not kept).
* **The seed.** As in the development window it is chosen anew at every start, restart and change of level, and kept in saves and reports. With `--seed N` every start, restart and level has that value.
* **Fonts.** The executable holds only egui's default font (Latin letters). Korean, Japanese, Chinese and other scripts are drawn with font files found at known paths on the player's PC (Malgun Gothic, Yu Gothic, Microsoft YaHei, Segoe UI on Windows, and their like on macOS and Linux). Without such a font on a PC those letters do not show. If they must show everywhere, name a font file in `look.json`'s `font` (and write that file's licence in `NOTICES.md`).

## Players' reports (`reports: true`)

The engine's F12 report holds the play up to that moment as it was (for a long play the last 30–35 seconds; for a game with few commands up to 10 minutes) and plays again exactly on the developer's side. It can be filed even when the rules stopped on an error: what was being done is in it. With `reports` on, an exported game has it too.

1. The player presses F12. The game stops and a box asks what happened. It works with a menu open too (start menu, game over).
2. On Enter a report file appears in `bug_reports/` under the player's save folder and its place is shown (with an "Open folder" button). The name, like `p19b2c4e7a10.json`, comes from the time and differs per player.
3. The player sends that file to the developer (mail, a messenger; the engine sends nothing).
4. The developer puts the file, under its name, into `bug_reports/` of the play home, the folder where `dive play` and the gateway keep reports (`DIVE_HOME`, else the folder it was run in). The AI then replays it with `replay_bug_report("p19b2c4e7a10")`.

Good to know:

* A report holds the level, seed, inputs, game state, build id, what the player wrote, and the platform's name (`windows-x86_64`). Not the player's name or anything else of the PC. The exception is what a game declares it takes in: for a game that uses outside values (a clock) those values, for a game that takes typed text the typed letters, are in the recording.
* No picture of the screen is attached (only when sent from the developer tools' prompt).
* A report replays on the build it was exported with. If the rules changed since, the replay may differ and the tools say "another build". Back at the commit in `export.json` it replays the same.
* A game that uses real numbers is promised the same replay only on the same build and machine; a report from another PC may drift. A game of whole numbers only (Tilerun) is the same from anywhere (the makers' automatic tests compare recordings of the same inputs on Windows and Linux).
* The box's words are changed with `texts` in `look.json` (to the game's language): `report_ask`, `report_hint`, `report_saved`, `report_failed`, `report_open`, `report_close`, the key screen's `keys_title`, `keys_press`, `keys_hint`, `save_failed`, `load_failed`, and `refused` for a menu's command that the rules refuse. Left alone they are English, or Korean on a Korean system.

```json
"texts": {"report_ask": "What happened?", "report_hint": "Enter: save · Esc: cancel"}
```

## What stays in the executable

* The compiler writes source file paths into an executable (to say where an error happened), and those paths hold the account name of the exporting PC. The export builds with the front of such paths replaced by names like `cargo` and `dive`, counts what is still left, and writes the count as `local_paths` in `export.json`. It should be 0, and the export says so in a note when it is not. A quick build with `DIVE_EXPORT_PROFILE=agent` (for trying things out) does not replace the paths and counts well over a thousand: give away only a build made without it.
* `export.json` is the developer's record. It holds the commit id and the file list; do not ship it with the game.

## Notices (`NOTICES.txt`)

An exported executable holds the engine, some hundreds of Rust crates (fewer on Windows) and egui's default font. Most of their licences ask that the copyright notice and the licence text go along when distributing. The export looks up the crates that really went in and collects those texts.

* Ship `NOTICES.txt` with the game. The same text is inside the executable: `./Tilerun --notices` on Linux; a Windows executable has no console, so pipe it: `.\Tilerun.exe --notices | more`.
* The engine cannot know where the game's pictures, sounds and fonts came from. Write `games/<game>/NOTICES.md` and it goes at the very front of the notices.
* The crate that reads sound files (symphonia) is MPL-2.0. That licence asks to say where the crate's source can be had, and the notices give the address. It puts no condition on the game itself.
* The engine is MIT or Apache-2.0 and asks nothing of games made with it. The Rust standard library that goes in is under the same two licences and is in the notices.
* A file called `NOTICES.txt` or `export.json` in the game's folder stops the export with a message (the export uses those names).
* These notices are the licence files found in the packages, collected; they have not been through legal review. A package without a licence file is listed by name and address only.

## Playing an exported game by script

To check that what came out still plays, a script can press real keys in the exported game's window and read what the window did.

* `DIVE_TRACE=<file>` makes any game window append one JSON line for each thing it did:

  | Line | When |
  | :--- | :--- |
  | `{"t":"start","game","level","exported"}` | the window opened |
  | `{"t":"menu","name","tick"}` | a menu opened. One that `auto_menus` opened: it takes keys from now on (half a second after it came up) |
  | `{"t":"do","what","tick"}` | a menu item was chosen. `what` is its `do` as the window reads it: `Resume`, `Restart`, `Quit`, `Save("save")`, `Load("save")`, `Level("name")`, `Menu("name")`, `Command(...)`, `Keys`, `Volume`, `Fullscreen` |
  | `{"t":"save","slot","ok","tick"}`, `{"t":"load",...}` | a save was written, or loaded |
  | `{"t":"level","level","tick"}` | a level started (a restart too) |
  | `{"t":"keys","held","tick"}` | the keys the game gets changed |
  | `{"t":"tick","tick"}` | every fifth tick; one line when a frame of a slow machine passes several |

  Moving up and down in a menu writes nothing; the choice shows as `do`. The tick starts again with a level and jumps with a loaded save, so compare lines, not tick numbers.
* `devtools/play_exported.py <executable> <plan.json>` plays a plan of steps (press, wait, expect a trace line, check a save, close and start again); the steps are described at the top of that file. In a game with chance (shuffled cards, dice) the plan begins with `{"args": ["--seed", "7"]}`: the same random numbers then come in the same order each time. The keys are real and come some ticks earlier or later in each run, so a game that draws by time as well (enemies that wander) can still go another way after a while: let the plan expect what holds either way. `devtools/play_games.py` exports and plays every game that has a plan in `tests/play_plans/`.
* The game's state itself is not in the trace. To let a plan see that something happened in the game, give the game a menu that opens then (`auto_menus`), or save and read the save file, which holds the whole state.

## Not there yet

* **Code signing.** Unsigned, so Windows warns on first run (SmartScreen); "More info → Run anyway" gets past it.
* **The executable's icon.** `icon` is the icon of the window and the taskbar. The file's icon in the file manager does not change.
* **macOS, the web.** macOS before 1.0; the web (WASM) is not planned.
* **Notices from the window.** A failed save or load, or a menu's command that the rules refuse, shows a line in the menu. Other notices (a sound file that could not be read, the refusal of a command sent by a key) show only in the developer tools, not to players. If the rules' code crashes while running (a panic) the game stays stopped and no reason is shown.
* **Automatic checks of the `export` profile.** For build time, the tests export with the window's build profile. An export with the real `export` profile was checked by hand.
* **Linux by hand.** The makers' automatic tests export a game on Linux, run it without a window, and run the window tests on a virtual screen. Nobody has yet opened one on a real Linux desktop.
