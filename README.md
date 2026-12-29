# Dive Engine

English · [한국어](README.ko.md)

A 2D game engine for making games together with an AI. A game's rules give the same result for the same inputs, and every play is recorded. So when you press `F12` in the game window and say what looked wrong, the AI plays that exact moment again, fixes it, and checks the fix with an assertion.

* **You make the decisions.** The AI builds the tools each game needs (sliders, a map to paint, buttons that spawn things), and what you change by hand stays in the game: tuned values go to `tune.json`, a painted map goes to the level's own file, and both are in the exported game.
* **Free and open source** (MIT or Apache-2.0). The engine costs nothing, but the parts where an AI fixes and builds need your own subscription to a coding agent such as Claude Code or Codex.
* **Status**: pre-alpha. Windows and Linux. The engine core, Rust rules, the game window, the developer tools, exporting and the AI loop work; see [the goal](docs/dev/goal.md) and [the roadmap](docs/dev/roadmap.md).
* The engine speaks English, and Korean on a Korean system (its commands in the terminal mostly English). The games here are written in both. `DIVE_LANG=en` or `DIVE_LANG=ko` decides it by hand; for what the gateway writes into the window's AI chat, set it in the `env` of `.mcp.json` too.

## What you need

| What | Why |
| :--- | :--- |
| [uv](https://docs.astral.sh/uv/) (Python 3.12 or newer) | the gateway, the launcher, the tests |
| A Rust toolchain (`cargo`), 1.96 or newer | game rules and the game window are built on your machine |
| Linux only: `build-essential`, `pkg-config`, `libasound2-dev`, `libudev-dev` | a C compiler and linker, finding libraries, sound and gamepads |
| Windows only: "Desktop development with C++" of the Visual Studio Build Tools (a large download) | Rust uses its linker to make executables. A Visual Studio that already has this workload will do |
| Optional: a coding agent such as Claude Code or Codex | takes the window's prompts and changes the game |

`uv run dive doctor` checks all of this except the coding agent, and prints the command that installs what is missing.

## Start

```sh
git clone https://github.com/TM-TOMATO/Dive_engine
cd Dive_engine
uv sync
uv run dive doctor                 # is everything there to build and run a game?
uv run dive play --game delve      # the game window and the developer tools. The first run builds for a few minutes and shows its progress
uv run dive new mygame             # a new game to start from (rules, look.json, a first level). --plain: one without a map (cards, a puzzle, a story)
uv run dive play --game mygame
uv run dive export mygame          # one executable to give to players (dist/mygame/)
```

* Without git, "Code > Download ZIP" on the GitHub page gives the same files.
* Without a level's name the game's first level opens. Name another one to open it: `uv run dive play arena_1 --game swarm`. `uv run dive games` lists the games.
* Two windows open. The **game window** shows the game and nothing else, exactly as the exported game does. The **developer window** (DevTool) runs beside it as a process of its own: pause, one tick, look back in time, the AI chat, bug reports and the game's own tools are there, and what they do shows in the game window. Closing the developer window does not stop the game; `F12` opens it again.
* `F12` in the game window stops the game. Write what is wrong and press Enter: the play up to that moment (of a long play the last half minute) is filed as a bug report with your words. Esc goes on without filing.
* Code, `look.json`, images and levels you change are picked up by the open window at once.
* A new game with a map comes with tools you can use right away: a **Tune** tab with the player's speed, and a **Map** tab that paints the level and saves it to the level's file (with undo).
* How to make a game: [making_a_game.md](docs/dev/making_a_game.md). How things look: [look_json.md](docs/dev/look_json.md). Tools a game draws itself: [tool_screen.md](docs/dev/tool_screen.md). Keeping the game yours when an AI builds it: [own_look.md](docs/dev/own_look.md). Exporting: [exporting.md](docs/dev/exporting.md). Code a game can add: drawing ([draw_hook.md](docs/dev/draw_hook.md)), input ([input_hook.md](docs/dev/input_hook.md)), sound ([sound_hook.md](docs/dev/sound_hook.md)), values from outside such as the clock ([outside_values.md](docs/dev/outside_values.md)). Having bugs looked for: [hunting.md](docs/dev/hunting.md).

## Connect an AI agent

Register the gateway **once** as an MCP server in your coding agent, and the prompts of every game's window go to that chat (`.mcp.json`):

```json
{"mcpServers": {"dive": {"command": "uv", "args": ["run", "python", "-m", "dive.gateway.server"],
  "env": {"DIVE_HOME": "."}}}}
```

For Claude Code, save this as `.mcp.json` in the repository folder, start `claude` in that folder and approve the server when it asks. `DIVE_HOME` is `.`, so it works only from that folder.

Codex registers it with one command (the path is this repository's absolute path):

```sh
codex mcp add dive --env DIVE_HOME=/path/to/repo -- uv run --directory /path/to/repo python -m dive.gateway.server
```

* One registration serves every game. The agent sees the games with `list_games` and picks one with `use_game`; a request from a window says which game it is from.
* Say "open the game window" in the chat, or open it yourself. The agent **asks first** whether it should take the window's feedback.
* Once allowed, the agent waits for the window's prompt, gets it with the bug report of that moment, the screen and attached files, changes the game, and shows its progress in the DevTool. Nothing runs by itself: with no chat connected, a request is saved and waits.
* The agent does not commit. Whether to keep or undo a change to the game's folders and levels is yours to decide, under "Changed by the AI" in the DevTool's AI chat tab. What an agent changed elsewhere (the engine, documents) is seen with git.
* Requests and results are logged in `$DIVE_HOME/play_feedback/<game>/worklog.jsonl`, whichever agent handled them, and what you set by hand (a tuned value, a painted level) is logged beside the AI's work. Switching from one agent to another keeps the context.
* **Two games at once**: open two windows (`uv run dive play --game swarm`, `uv run dive play --game delve`). One chat takes the requests of both in the order they come. To have two chats take one each, tell each chat so ("take only the swarm window").
* A connection can be bound to one game: with `"DIVE_GAME": "delve"` in `env` it sees that game alone.
* With no chat connected, a request is saved with its report and waits until one connects (■ stops the waiting). To have requests handled without a chat, open the window with `--fallback claude`: the launcher then starts Claude Code itself. That run can change only the game's folders (`games/<game>/`, `native/games/<game>/`) and the folder of the level being played.
* When the agent waits in the chat for your permission, "Please check the chat" appears above the prompt of the developer window (a closed developer window opens again). You approve or refuse in the chat.
* Reports you wrote that say the same thing in different words are read and matched by the connected agent, and show as similar reports in the window's bug list (only while a chat is connected).
* What is under "Tools" in the DevTool differs from game to game. A game puts tabs in `tools.tabs` of `look.json` and fills them with parts (values, bars, tables, buttons, sliders). A button sends one of the rules' commands for makers (Swarm's "Spawn", "Next wave"); an exported game does not take those commands ([look_json.md](docs/dev/look_json.md)). A tool that parts cannot make (a map, a graph, a grid to paint) is drawn by the game itself, which takes clicks as commands ([tool_screen.md](docs/dev/tool_screen.md)). "New window" in the tab row turns a tab into a window of its own.
* A Codex started in another folder (your home folder, say) calls the tools but cannot change the repository's files; it then tells the window and the chat that it could not. Start `codex` **in the repository folder**.
* Codex cuts a tool call off at 60 seconds. When the client is Codex the gateway waits for the window's request 45 seconds at a time, several times over (for another client with the same limit: `DIVE_WAIT_S=45` in the server's entry).
* Codex asks for approval at every call of the gateway's tools. A run without a person (`codex exec`) cannot ask and refuses them all, so it needs `default_tools_approval_mode = "approve"` in that server's entry of `~/.codex/config.toml`.

## What is where

| Path | What |
| :--- | :--- |
| `native/dive_core/` | the engine core (Rust): world and entities, tile physics, snapshots and hashes, hooks for drawing, input and sound, the rules server |
| `native/dive_play/` | the game window (Rust, egui/wgpu): drawing from `look.json`, sound, input, menus, developer tools, timeline, review |
| `native/games/<game>/` | a game's rules (Rust) |
| `games/<game>/` | a game's data: `look.json`, levels, images, sounds, `direction.md` |
| `dive/` | the Python side: the MCP gateway, the launcher, recording and replay, assertions, the link between window and AI |
| `devtools/` | the new-game generator, the check of every game (`any_game.py`), playing exported games (`play_games.py`) |
| `tests/` | tests, including ones that open real windows and look at pixels |
| `docs/dev/` | design and usage documents |

The games in the repository: `tilerun` (a platformer), `delve` (a top-down dungeon), `swarm` (a shooter without tiles), `hop3d` (a toy that checks whether 3D fits: rules only, with no window, so it cannot be opened or exported).

## Checks

```sh
uv run pytest -q
cargo test --manifest-path native/Cargo.toml --workspace
uv run python devtools/any_game.py        # does the engine work whatever game is made? every game and sample games
```

## License

The engine is under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice. The engine asks nothing of the games made with it. The notices of other software that goes into an exported game are written when you export ([exporting.md](docs/dev/exporting.md)).
