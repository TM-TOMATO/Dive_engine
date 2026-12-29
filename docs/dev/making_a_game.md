# Making a game with the Dive Engine

English · [한국어](ko/making_a_game.md)

> For whoever puts a new game on the engine: a person, or an AI.
> Examples: `games/tilerun/` (a 2D platformer), `games/delve/` (a top-down dungeon), `games/swarm/` (a shooter without tiles).
>
> What to read: to begin, sections 0, 1, 5 and 7 here (5 says what the rules may call, 7 what the engine does not do yet), and of `look_json.md` the parts your game shows. For a game begun with `--plain` also `draw_hook.md` and `input_hook.md`: its screen and its mouse are there. Any other game needs these two, like `sound_hook.md`, when data is not enough. `exporting.md` before you give it to others. The rest can wait until you need it.

## 0. Start: rules are written in Rust

A game's rules are Rust. A new game starts from the generator.

```
uv run dive doctor        # is everything there to build? (prints what to install if not)
uv run dive new <name>    # = uv run python devtools/new_game.py <name>
```

It writes

```
native/games/<name>/Cargo.toml   the crate's name, dependencies, executables
native/games/<name>/src/lib.rs   the rules: a top-down tile game that builds and runs as it is (player, coins, exit)
native/games/<name>/src/main.rs  trace | bench | serve
native/games/<name>/src/play.rs  the game window (dive_play)
games/<name>/__init__.py         three lines: dive.rust_game("<name>", modules=[tilemap2d, physics_tile2d])
games/<name>/look.json           everything the window shows: drawing, HUD, texts, effects, developer tools, keys (look_json.md)
games/<name>/levels/<name>_1.txt
```

and adds the crate to the workspace in `native/Cargo.toml`. The crate is built by itself when the window opens or when the gateway first uses the game; that first build adds it to `native/Cargo.lock` as well, and both files belong to the game's commit.

**To remove or rename a game**

* Remove: delete the two folders `games/<name>/` and `native/games/<name>/`, and take `"games/<name>"` out of `members` in `native/Cargo.toml`. While that line stays, no other game builds either.
* Rename: rename the two folders instead of making a new game and moving things over, so that none of the files added meanwhile (`direction.md`, `invariants.json`, `tune.json`, pictures, sounds, code) is lost. Then change the old name in these places: `members` in `native/Cargo.toml`, the game's `Cargo.toml` (the crate and the two executables), `main.rs`, `play.rs`, `NAME` in `lib.rs`, `__init__.py`, the names of the level files, `title` in `look.json` and the level names written there. The type's name (`MyGame` for `my_game`) may stay. Bug reports, regression tests and saves kept under the old name are used by the renamed game only once `"game"` in those files is changed too (for saves, also the folder's name inside `saves/`).

**A game without a map** (cards, a puzzle, a story, numbers) starts with `--plain`:

```
uv run dive new <name> --plain
```

The same files appear, but the rules are a game of matching pairs: no entities, all state in the globals (`G`), two levels that are `.json` files, and a screen drawn by the draw hook. It plays with keyboard and mouse.

**A game in real time without tiles** (a shooter, a ball, boats) starts with `--plain` too. The sample to read for it is Swarm (`native/games/swarm/src/lib.rs`, `games/swarm/look.json`): entities with places of their own, moved and tested against each other by the rules, and drawn by `look.json` (`view.unit_px` says how large a unit is) and the draw hook.

The starter's own words (tab names, menus) are in the language the engine speaks: Korean on a Korean system, English otherwise. `--lang ko` or `--lang en` decides it. A game that should speak both writes its texts in two languages in `look.json` (`{"ko": …, "en": …}`, [look_json.md](look_json.md)), as the games in this repository do; text that its code draws goes through `dive_core::lang::t` ([draw_hook.md](draw_hook.md), section 2).

A name is lowercase letters, digits and `_`, starting with a letter. A name that would not build (a word of Rust, a name the engine or the rules already use) is refused with the reason before any file is written.

**What you need, and what comes next**

* A Rust toolchain (`cargo`) and `uv`. Windows also needs the C++ build tools, Linux `build-essential`, `pkg-config`, `libasound2-dev` and `libudev-dev` ("What you need" in `README.md`). The first build takes a few minutes.
* To play it yourself: `uv run dive play --game <name>` (= `dive-play`). Opened from a terminal, the first build shows its progress. Without a level's name `<name>_1` opens; if there is none, `export.level` of `look.json`; if that is missing too, the first level in `games/<name>/levels`. Another level: `uv run dive play <level> --game <name>`. Press `F12` in the window, write what is wrong and press Enter: that files a bug report, which an AI replays as it is through the gateway.
* To hand it to an AI agent, the gateway has to be registered as an MCP server (`README.md`, "Connect an AI agent"). One registration per repository; the agent picks the new game with `use_game`.
* Before giving the game its look, write its direction in `games/<name>/direction.md`. Without it the AI asks first (`own_look.md`). The generator does not write this file.
* The game's spec (the text the assertion check reads to tell "a name that is not in the spec") goes in `docs/*.md` of the play home (`DIVE_HOME`). The home is one for all games, and it is this repository (`"DIVE_HOME": "."` in `README.md`). If the window's home and the AI's differ, a request written in the window does not reach the chat. Several specs are all read together, so say at the top of each which game it is for. Levels of one game alone go in `games/<name>/levels/`.
* Once the rules run, give the game its **basic developer commands** (heal, place, move, remove) and a tools tab that uses them: "Developer commands" in section 4.
* A new game with a map already has things to set by hand: the speed in the "Tune" tab (kept in `tune.json`), a "Map" tab whose painting is saved to the level's file (with undo; `tool_screen.md` 3.1) and the developer command `dev_move` that moves the player. Change them with the game.
* What `look.json` cannot draw, the game's code draws in the draw hook (`Game::draw`): `draw_hook.md`.
* Keeping the game from drifting to a common look when an AI builds it (direction document, choosing among proposals, style, tune panel, your own font): `own_look.md`.
* Reading keys in ways a table cannot say, and the mouse, is the input hook (`Game::input`): `input_hook.md`.
* On the Python side you only choose tool modules (map view, observation, the assertion language). Config texts, commands, prefabs and global state come from Rust's `Game::describe`, so a command or kind added in Rust shows in the tools at once.
* The steps to add one more kind are in the comment at the top of `lib.rs`.
* To give the game to others: `uv run dive export <name>` makes one executable (`exporting.md`).
* To have bugs looked for by themselves: `uv run python -m dive.hunt <name>` (in the developer window: "Hunt for bugs" in the "Bugs" tab). With the game's rules written as assertions in `games/<name>/invariants.json`, it finds rounds that break those rules as well as rounds that crash (`hunting.md`).
* `tests/test_new_game.py` checks the whole path: generate, build, commands, observation, bug report, replay, assertion, regression.

Tilerun, Delve and hop3d also have older rules written in Python; they are frozen and serve only as a reference the Rust rules are compared with. What below is said of commands, modules, levels and tools holds for Rust rules.

## 1. What a game declares

Rules implement `dive_core::Game`. `describe()` tells the tools what the game has: commands, kinds (prefabs), global state, config. The top of the generated `lib.rs` shows each part.

* **Entities are flat records** (`player.hp`, `e:3.x`). `id`, `kind`, `alive` are reserved.
* **Kinds** (`prefabs` in `describe()`) have a map letter (`glyph`; not one of the tile letters), their fields, the fields told in an observation's summary (`brief`; in a game without a map (`tilemap2d`) the place, `x`, `y` and `z` if there is one, is added as `pos` by itself unless `brief` tells the place already), and tags:
  * `controllable`: takes commands. The `player` of an assertion is the one with the smallest id among them; when it dies or is gone, the next living one.
  * `dynamic`: a body of the tile physics. Rust rules choose themselves what moves and hand it to `TilePhysics`. `carrier`: can be ridden. `enemy`: for display.
* **Commands.**
  * A field of the wrong type is a `BAD_COMMAND` error, and **in Rust rules it is the game's `validate` that has to check.** If `command` unwraps a value nobody checked, one wrong command stops the rules.
  * Field types in `describe()`: `"int"`, `"float"`, `"bool"`, `"str"`, `{"enum": [values]}`, `{"int": [min, max]}`, `{"float": [min, max]}`. With the range written, the bug hunt uses the command too. A plain `"int"` does not say which numbers fit, so the hunt leaves the command out and says so in its result.
  * A command that cannot be done at that moment is refused by the rules' `validate` with the reason (not an empty cell, a card not in hand). A refused command is not recorded. When rules are changed and an old report holds a command that is now refused, the replay leaves that command out (`refused` of `replay_bug_report`).
  * **Several commands in one tick.** All are checked against the state at the start of the tick and applied in the order they came. From the second on, each is checked once more just before it is applied, so that what an earlier command made impossible (playing the same card twice, gold already spent) is left out with its reason. So `validate` only has to answer "can this one command be done now".
  * When several things are controlled, the command has an `entity` field and the rules read whose it is. In the window that is `with` in `look.json` (look_json.md, input). An id in `with` is right only while that id does not change; a player who dies and comes back under another id is written by number, `{"player": 2}`, and the rules find which entity is number 2 now.
  * A handler should record the input (`w.g.input`, a buffer of the moment a key went down) and leave the real rule to the tick's systems.
* **The order of a tick** is the game's own: the `systems` function of the generated `lib.rs` (intent, then physics, then interactions).
* **Global state.**
  * With an `input` in it, it goes into the recording's frames and is `input.*` in assertions.
  * The rest is read in assertions as `world.<key>`; a list by position, `world.board.12`.
  * The AI sees it with `inspect_world`. The board of a game without entities (a puzzle, cards) is here.
  * Names the engine uses are not available: the globals `tick`, `seed`, `rng`, `next_id`, `paused`, `entities`, `left_out`, and an entity's `id`, `kind`, `alive`. Using one stops the game from loading, naming it. `tick`, `type`, `entity` in an event's data are kept with a `_` after them (`type_`).

## 2. Modules

| Module | What it gives | config |
| :--- | :--- | :--- |
| `tilemap2d` | the ASCII level parser, making entities, observation (`observe_surroundings`), the assertion `tile_at` | `tile`, `tiles` (letter → `empty`/`solid`/`oneway`/a name of the game's own), `edge_x`, `edge_y` |
| `physics_tile2d` | `body`, `falling`, `rider`; whole-number boxes against tiles (X then Y), one-way platforms, things to ride. Assertions `overlaps_solid`, `crossed_oneway`, `overlaps`, `entities_overlap`; derived fields `bottom`, `right`, `cx`, `cy` | `tile`, `gravity`, `max_fall` |
| `movers` | a `mover` that goes between two points (moving platforms) | |
| `triggers` | `touching(world, e)`: the entities it overlaps (by id) | |
| `scene3d` | a JSON scene (a list of entities), making entities | `level_ext` (default `.json`) |
| `physics3d` | a toy 3D box physics in real numbers | `gravity`, `max_fall` |

* `tiles` needs exactly one `empty` kind. A cell where an entity stood is filled with that letter.
* A top-down game sets `gravity: 0`, a very large `max_fall` and a wall as `edge_y` (by default the level is open above and below); the tile physics is then a plain wall collider.
* A tile of the game's own (Delve's `o` = `pit`, Tilerun's `^` = `spikes`) only registers its name; the game's rules give it meaning.

## 3. Levels

```
{"walkers": [{"dir": 1}]}
---
#######
#P..S.#
#######
```

An optional JSON header, a `---` line, then one letter per cell. Outside the map counts as `edge_x` (default: the first `solid`) and `edge_y` (default: `empty`). An empty line between the map's lines is a row of empty cells; empty lines above and below the map are not map.

The map belongs to the level file and does not change during play. Rules must not change `w.scene`: it is in neither saves nor reports, so replays would drift, and the screen would draw the old map. For a wall that breaks or ground that is dug, see section 7.

**Three ways to change a level.**

* In the game's own tools: a tool screen that paints writes the level's file (`Tool::tile` and its kin, `tool_screen.md` 3.1). A new game's "Map" tab does this. The engine has no general level editor; each game's tools use this way in.
* In a text editor. If the window is open on that level it starts over the moment you save (while a report is being written with F12, after it is sent or given up). Another level's file is read anew when that level opens.
* By asking the AI: point at a thing or a place in the window ("◎ Point" or Alt+click) and say it in the prompt (the entity's id, the position and the tile go along), or say it in the chat.

A level's name is always its file name without the extension (a `name` in the header is not looked at; a title to show goes under another key such as `title`): up to 100 characters, in any language. Characters a file name cannot hold (`/ \ : * ? " < > |`) are out; spaces and dots only inside the name.

To give one entity a value of its own, write it in the header's `props`: `{"props": [{"at": [8, 3], "hp": 9}]}` sets `hp` of the entity placed in column 8, row 3 to 9. A field that kind does not have is refused by the rules with the reason.

## 4. What the AI's tools (the MCP gateway) see

Start it with `DIVE_HOME=<data folder>` and `uv run dive-mcp` (in the `env` of the MCP configuration; README, "Connect an AI agent"). With `DIVE_GAME=<name>` the connection sees that one game; without it, every game (two more tools: `list_games`, `use_game`). The tools are the same for every game; what differs comes from the declaration and the config.

| config key | used for |
| :--- | :--- |
| `about` | what this game is, in a sentence or two. It is in the instructions of a connection that sees this game alone (the start of it if long) and in the answer of `use_game` |
| `units`, `inspect_units` | the units told by `inspect_entity` |
| `legend` | the legend of the observation map (made from tiles and kinds if missing) |
| `trace_fields` | the fields `replay_bug_report` follows by default. Globals as `world.<key>`. Without it, what changed in that stretch is shown; what is too long and what is past eight is left out and named in `fields_left_out` |
| `cell` | when entities have a cell instead of `x`, `y`: the names of those two fields, e.g. `["col", "row"]` |
| `level_dirs` | folders of the home to look for levels in (default `levels`, `rooms`). `games/<name>/levels` is always looked in |
| `level_ext` | the level files' extension (default `.txt`); one that starts with a dot: `.json`, `.board`. Exporting packs the files of this extension in `levels/` |
| `code_map` | "where would a bug be fixed" (default `games/<name>/`, `dive/`) |

### Pause: a command every game has

`{"type": "pause", "on": true|false}` is taken without the game declaring it. The window's pause key and pause menu (`pause_menu` in `look.json`) send it.

* While paused **ticks still pass and are recorded.** A report replayed pauses in the same places.
* Left alone, nothing moves in a paused tick and other commands of that tick are dropped. The window sends the keys that are down again when the pause ends.
* To make the pause part of the game, write `Game::paused(w, commands)`. It is called every paused tick with that tick's commands: what moves only while paused, what depends on how long the pause lasted.
  * Doing the commands is then the game's job. They are only checked against the state before the tick, so with several in a tick, call `validate` yourself before each from the second on (buying twice with the same gold).
  * A game that takes commands while paused (tactics: pause and give orders) also writes `const COMMANDS_IN_PAUSE: bool = true;`. Commands from the developer tools then go in at once; otherwise they wait for the pause to end.
* The state has `paused: true` only while paused. `paused` and `resumed` events mark its start and end.
* Ticks keep passing, so keep a timer as a number counted down each tick, not as a difference of `w.tick`.
* Frame animations of `look.json` stand still while paused. A game that draws by its draw hook decides for itself from the tick and `paused`.
* The bug hunt does not use this command.
* The developer tools' "Pause" is something else: there, no tick passes.

### Developer commands: commands only the developer tools send

What only the maker uses ("spawn 10 enemies", "next wave", "full health") is a command of the rules whose name is listed in `DEV_COMMANDS`. Buttons in the developer tools' tabs (`tools.tabs` in `look.json`) send it.

```rust
impl Game for Swarm {
    const DEV_COMMANDS: &'static [&'static str] = &["dev_spawn", "dev_wave", "dev_heal"];
    // listed in describe() like any command, taken in validate and command.
    // (A list made elsewhere joins the json! value afterwards, not inside the macro:
    //  d["commands"].as_array_mut().unwrap().extend(dev::declared());  as in native/games/delve)
}
```

* While making the game it is a command like any other: checked, recorded in reports, the same when replayed.
* **An exported game does not take it.** The players' game has no such command (the executable refuses it).
* The bug hunt does not use it. In the AI's list of commands it is marked as the maker's.
* Better not to add state for it: a new field changes the hash of plays that never use the command. The commands of Swarm, Tilerun and Delve only change state that is already there.
* Names that start with `dev_` are easy to tell (the engine does not require it).
* A tool that parts cannot make (a map, a graph, a grid to paint on) is drawn by the game: `Game::tool_draw`, `Game::tool_input` (`tool_screen.md`).

**A new game has the basic developer commands.** Once the rules run, make those of the following that fit the game and put a tab that uses them in `look.json`. Samples: `native/games/tilerun/src/dev.rs` and `native/games/delve/src/dev.rs` (declaration, check, action and map in one file) and the "Map" tab ("지도" in Korean) of the two games' `look.json`. **Once you write `tools.tabs`, the four default tabs no longer come by themselves, so write them too**:

```json
"tools": {"tabs": [
  {"name": "State", "parts": [{"part": "watch"}]},
  {"name": "Map", "parts": [{"part": "button", "label": "Full health", "command": {"type": "dev_heal"}}]},
  {"name": "Entities", "parts": [{"part": "entities"}]},
  {"name": "Events", "parts": [{"part": "events"}]},
  {"name": "Tune", "parts": [{"part": "tune"}]}
]}
```

| Command | What it does | Games it does not fit |
| :--- | :--- | :--- |
| heal (`dev_heal`) | fills the player's health | games without health. If something else runs down (time, stamina, moves left), fill that |
| place (`dev_place`) | makes one of the chosen kind at the chosen place | games without entities. With cards, "this card into the hand" is the same thing |
| move (`dev_move`) | moves the player or the picked thing to the chosen place | games without places. In a game of turns or scenes, "to that turn" |
| remove (`dev_remove`) | removes the picked thing | what the game cannot go on without (the player, the exit) must not be removable |

* **Do not make a command that sets any field (`dev_set` and the like).** It can make states the rules cannot go on from, and whoever reads a report cannot tell what was done. Make each thing a named action.
* `validate` takes only places the rules can go on from and says why not otherwise: inside a wall, outside the level, where one of that kind already is, where it would fall out of the world, an id that is missing or dead. The reason shows under the part that was pressed.
* Moving also settles what hangs on the place: speed, the platform it rode, jump leeway, the place to return to after a fall.
* What is made must be what reading a level makes: share the code that makes a thing with the code that reads levels.
* Values are the business of `tune` (`own_look.md`), not of developer commands. Do not make a command that changes speed or jump height.

## 5. Rules to keep (determinism)

Rules see the state and the commands, nothing else. They do not read the clock, the operating system or randomness directly. Randomness comes from the world's RNG; values from outside come in as declared commands (`outside_values.md`). Real numbers (`f64`) are allowed: use the functions of `dive_core::fmath`, and a game that does is promised the same replay only on the same build and the same machine. Entities are visited in ascending id.

**What rules may call.** `w` is the world (`dive_core::World`):

| For | Call |
| :--- | :--- |
| the tick, the random numbers | `w.tick`; `w.rng.below(6)` gives 0 to 5 |
| entities | `w.spawn(\|id\| …)`, `w.despawn(id)`, `w.get(id)`, `w.get_mut(id)`, `w.ids_where(\|e\| …)` (ids in ascending order) |
| the global state | `w.g` (your own `G`) |
| what a level says besides its entities | `w.scene.meta` |
| telling the window that something happened (`events` of `look.json`: a sound, an effect) | `w.emit("coin", id, \|\| json!({"value": 5}))` |
| real numbers | `dive_core::fmath`: `sin`, `cos`, `sqrt`, `hypot`, `atan2`, `lerp`, `approach`, `normalize` |
| tiles and boxes | `dive_core::TilePhysics`, `dive_core::overlap` |

The whole list with its arguments, also of what draws (`Canvas`, `Sprite`): in the folder `native/`, `cargo doc --no-deps -p dive_core --open` makes it from the source and opens it in the browser.

The world's RNG starts from the seed. In a play by hand the seed is chosen anew at every start, restart and change of level, and is kept in reports and saves. To always play the same seed: `uv run dive play --seed N`.

**Values that come from outside (`Game::check_state`)**: a function that refuses states the rules cannot go on from. It is called when a level is read and when a save is read. It looks at whether there is one player and whether values could knock the rules over (a speed over one tile per tick, a position out of range, a direction that is not -1 or 1, a negative timer). It does not look at the game's balance: raising an enemy's hp with a level's `props` is normal. It is not called for replaying bug reports, the timeline, or swapping code (a state a bug made must still be shown). Ranges are written with `within` and `either_way` (`native/games/*/src/lib.rs` are samples).

A whole number that overflows stops the tick with an error instead of going on with a wrong value (`overflow-checks`). Where overflow is meant, write `wrapping_*`.

## 6. What to check with tests

Rules tests live in the crate's `#[cfg(test)]` (`native/games/swarm/src/lib.rs` is a sample). That every state of random play passes `check_state` and that a save broken by hand is refused: `native/games/delve/tests/state.rs`. That developer commands do only what they say and the rules go on whatever they are told: `dev.rs` there. That the exported game refuses them: `exported.rs` there (Tilerun has the three too). Through the gateway: `tests/test_new_game.py`. What the window draws: `tests/test_swarm.py`.

## 7. What the engine does not do yet, and the way around

| You want | Now | The way around |
| :--- | :--- | :--- |
| to change the map's tiles during play (a wall that breaks, dug ground) | the map is the level file's and cannot change | keep the cells that change as entities or as global state (a list); the rules do the collision and the draw hook the picture |
| to carry score or items into the next level; rules that open the next level | a level always starts from its first state, and only a menu item (`level:name`) opens one | put several rounds in one level file (a JSON level, as with `scene3d`) and let the rules move on |
| several pieces of music, chosen or timed by the rules | a game has one `music`, played from the start when a level starts. The sound hook only changes volume | keep pieces under 30 seconds in `sounds` and chain them with the sound hook's `hold` |
| long text broken into lines to fit a width | text is drawn in one line. Menus and overlays that overflow only shrink, and rules cannot know a text's width | put `\n` where the line should break (also in a menu's title, description and items) |
| saving by itself (autosave, checkpoints) | saving is a menu item only | open a menu by itself at a good moment (`auto_menus`: the day is over, the board is cleared) and make `{"text": "Save and go on", "do": "save"}` its first item: one press saves and closes it |
| something that outlives a game (a best score, how far one came) | `restart` and `level:name` begin with the level's first state, and only a save is kept | keep it in the state, let a new game begin by a command of yours that clears all the rest (`{"command": {"type": "begin"}}`) and not by `restart`, and let the end screen's first item save. A save closes its menu, so write a second one with the same condition: it opens after the first and has an item for the new game too: `"auto_menus": [{"if": "over", "menu": "end"}, {"if": "over", "menu": "again"}]`. When the game is opened, the title stands on the level's first state: a game begun there has no best score, and its save writes the old one over. So let the title show "New game" only while there is no save (`"if_saved": false`), else "Continue" (`load`), and put a "New game" into the pause menu too |
| the player to choose the language in the game | the window speaks the system's language (`DIVE_LANG=ko` or `en` decides it at the start) | none for the texts of `look.json` |
| music on the title screen | the title is a menu, and music waits while a menu is open | leave out `start_menu`: the rules begin with a title picture of their own (the draw hook) where the music plays, and a key there opens the menu (`auto_menus`) |
| a help page with pictures | a menu holds a title, a small text and items | an item sends a command (`{"command": {"type": "help"}}`) that puts the rules into a state of its own, and the draw hook draws the page |
| assertions about pairs, or a condition for each item of a list | `any`/`all` look at entities of one kind, one at a time. A list can be asked its length, its sum and whether it has duplicates | let the rules count and keep the number in the state; the assertion asks for the number |

Gaps found while making Delve:

* **A body without gravity still has `falling.grounded`**, because the tile physics wants it on every `dynamic` body. A top-down game carries a field that means nothing.
* **Nothing stops entities against each other.** There are only tiles against boxes, so Delve's doors are handled by the game ("back to the previous position").
* **`tiles` must have a kind called `empty`**, even where it means "floor".
* **In assertions for a game several people control**, use `{"all": "kind", ...}` or `e:<id>` instead of `player` (`player` is one).
