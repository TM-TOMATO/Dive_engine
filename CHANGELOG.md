# Changelog

The engine is pre-alpha. Until 1.0 anything may change between versions; what changes is written here.

## Unreleased (towards the first alpha)

### Added
* `dive` command: `dive doctor` (is everything there to build? what to install if not), `dive new`, `dive play`, `dive export`, `dive games`. The first build shows its progress.
* A game's tool screen can change the level's own file: `Tool::tile`, `Tool::shift`, `Tool::level`, `Tool::undo`. Painted cells are written when the mouse button is let go and taken back step by step.
* A new game with a map starts with tools to set things by hand: the player's speed in the Tune tab (kept in `tune.json`) and a Map tab that paints the level.
* What the maker sets by hand (tuned values, level edits) is in the shared work log beside the AI's work.
* The words of the engine's windows in English, and in Korean on a Korean system (`DIVE_LANG=en|ko`; for the gateway in the `env` of `.mcp.json`). A new game's starter words follow (`dive new --lang`); the example games carry both languages in their `look.json`.
* `CONTRIBUTING.md`, `SECURITY.md`.
* Menus: `if_saved` may be `false` (shown while there is no save) and stands at any item, so a start menu can ask before a save is written over.
* The key settings are worked with the mouse too, and are drawn in the colours of the menu they are opened from.
* `dive play --help` and `docs/dev/look_json.md` say how to take a picture of a moment without playing.
* A plan for `devtools/play_exported.py` may begin with what the game is started with (`{"args": ["--seed", "7"]}`), may wait for ticks (`wait_ticks`), and knows every keyboard key of `look.json`.

### Fixed
* A sound no longer than its release was silent, and one only a little longer was faint. (One without an attack that is shorter than its release now fades out within its own length.)
* Esc and a pad's B go back to the menu that led to the open one, also when that one has a `resume` item: in a question ("start anew?") they are "no".
* A menu that opens by itself (game over, clear) takes no key, button or click for its first half second: what was meant for the game chose in it before it was seen.
* `--screenshot` makes no picture and ends with 2 when a command of `--inputs` is refused, the rules stop on the way, the bug report does not have the tick of `--look-at`, or the file cannot be written. It used to save another moment, or nothing, and to end with 0.
* `--clock` holds in a run with `--inputs` too.
* A `.pixels` file that is not UTF-8 is named, and the window opens without it. A `NOTICES.md` that is not UTF-8 stops the export, and so does a level that a menu goes to and that cannot be opened.
* `dive export` works while another new game was never built.
* `devtools/any_game.py` no longer fails a game that goes in phases, whose commands are possible only at some moments.
* `devtools/any_game.py --window` no longer fails a game whose `look.json` has a panel of the developer tools open from the start (`tools.open`): it took the window's own line about that tab for an error. A tab of the tools that could not be read is told with its reason, and so is such a part in the open tab, shown or hidden by an `if` (one inside a closed group is not).
* `devtools/play_exported.py` took the word "panicked" anywhere in what the game wrote for a crash, also in the game's own words (the reason of a refused command). It looks for the line Rust writes.
* A picture drawn into (`begin_picture`) that is larger than the window was cut to the window, and text in it could be missing in the frame in which one of its letters was new.
* A picture that stays (`begin_picture` with `None`) begins empty after a save is loaded, as it does after a restart.
* A restart, or another level, kept the pictures of the play before on the graphics card: in a game with a screen shader a whole screen of memory for each one.
* Under a screen shader, or drawn into a picture, a sprite was missing in the first frame in which it was drawn: such a game began, and began anew, with one frame without its sprites, and a picture that the draw code makes anew every tick was never seen.
* What is wrong with a shader is told once. It was told again at every moment, also after the shader had been put right.
* When the rules were built anew under the open window and the draw code is still wrong, the window says so again. `New rules applied` as the last word passed for the mend.
* `--screenshot` with `--menu` and a name that `look.json` does not have makes no picture and ends with 2. The picture of a menu lights the first item that is shown.
* The signs on the buttons of the developer window are in a font that comes with the engine: on Linux systems with few fonts some were empty boxes.
* `devtools/play_exported.py` reads the trace again when the system refuses it for a moment, instead of ending.

### Before this file
Milestones M0 to M6 (core, Rust rules, the game window, tools for people, exporting for Windows and Linux, the AI loop) are described in `docs/dev/roadmap.md`.
