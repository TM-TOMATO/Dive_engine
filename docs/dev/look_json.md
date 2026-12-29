# look.json: what the game window shows

English · [한국어](ko/look_json.md)

> Code: `native/dive_play/src/look.rs` (the format), `expr.rs` (the small language that ties values in), `window.rs` (the frame).

The game window is a **frame**, and what the frame does is fixed:
* it opens the game window and the developer tools (the DevTool panel, the prompt);
* it runs at a fixed 60 ticks and turns keys into commands;
* it draws the camera, nine HUD slots, overlays and effects.

The **content** is data, one `games/<name>/look.json` per game:
* what is drawn in which shape and colour,
* what the HUD shows,
* which text shows in which state,
* what shows when an event happens,
* what the developer tools show.

Making a new game, or an AI changing how a game looks, does not touch the window's code.

* **At once.** Save the file and the open window follows; the game does not stop.
* **Errors.** A mistake is named with its place ("look.json: …") in the window's notices and the events tab. Meanwhile the window keeps its previous look.
* **Unknown keys** are taken for typos and refused.
* **Nothing to do with the rules.** The screen only reads snapshots, so look.json never affects rules, recordings or hashes.
* **Words in two languages.** Wherever a text stands (a HUD line, a menu item, a tab's name, a label, a note), `{"ko": "점수 {g.score}", "en": "Score {g.score}"}` may stand instead: the window shows the Korean one on a Korean system and the English one everywhere else (`DIVE_LANG=ko` or `en` decides by hand), and an exported game does the same on the player's system. Both keys are needed and no other. A plain text is shown as it is in every language. Text that the game's code draws picks its language itself ([draw_hook.md](draw_hook.md), section 2). A tab or a part that is named by its text (`do_tool`) goes by the one being shown. While a look has such a text, an error in it is named without its line.
* **A word chosen by a value** ("the first night", "the second night"): one line of the HUD for each value, with an `if` of its own. In a menu, or for many values, the rules keep the words in the state, in both languages, and the text names them: `{"ko": "{g.night.ko}", "en": "{g.night.en}"}`.

## 1. The small language that ties values in

| Kind | Where | Examples |
| :--- | :--- | :--- |
| path | everywhere below | `hp`: that entity's field, else a global<br>`g.score`: a global<br>`count.enemy`: how many of that kind are alive<br>`tick`: the game's tick (an entity's or event's own `tick` if it has one; `g.tick` is always the game's)<br>`paused`: `true` while the game's own pause is on<br>`input.dx`: into an object<br>`cells.1`: an item of a list (the first is 0)<br>`cells.len`: the list's length |
| number | `x` `y` `w` `h` `r`, a bar's `value` `max` | `16` or `"w"` (a field's name) |
| condition | `if` | `hp > 0`, `!dead`, `completed`<br>`g.wave >= 3 && count.drone == 0`, `kind == boss`<br>`coins >= g.goal`, `hp < max_hp`: another value may stand on the right<br>operators `== != > >= < <=`, `&&`, `\|\|`. `&&` binds first; there are no brackets |
| text | `text` `sub` `label` | `"HP {hp}/{max_hp}"`: a number that is not whole shows two decimals<br>`"{x/256}"`: divided, one decimal<br>`"{speed:.3}"`: three decimals<br>`"{score:06}"`: six places, zeros in front (together: `{score/7:06.2}`) |
| colour | `color` and others | `"#rrggbb"`, with transparency `"#rrggbbaa"` |

A path that is not there shows as `-` and is false in a condition. A bare word on the right of a condition is that text if the left is a text (`kind == boss`), otherwise the value of that name (`hp < max_hp`). When in doubt write a text as `'boss'` and a global as `g.goal`.

## 2. The whole shape

```json
{
  "title": "Swarm",
  "background": "#0b0f1a",
  "tile_px": 16, "scale": 2,
  "view":     {"unit_px": 0.01, "follow": "none", "bounds": "arena", "border": "#24304a"},
  "tiles":    {"#": {"color": "#4e5468"}},
  "kinds":    {"drone": {"shape": "circle", "r": "r", "color": "#f87171"}},
  "hud":      [{"slot": "top_right", "text": "Score {g.score}"}],
  "overlays": [{"if": "over", "text": "Game over", "dim": true}],
  "events":   {"enemy_killed": {"text": "+{points}"}},
  "tools":    {"watch": [{"label": "Enemies", "text": "{count.drone}"}]},
  "input":    {"axes": [], "buttons": []}
}
```

Every part may be left out; defaults apply.

`title` is the window's title, `background` the colour behind everything. `tile_px` (16) is the side of a tile in pixels of its picture, and `scale` (2) how large one of those is drawn: with these numbers a tile takes 32 of the 960 by 540 pixels of `screen`. In a game without tiles `view.unit_px` takes the place of `tile_px`.

### screen: the size and proportion of the game's screen

`"screen": {"size": [960, 540], "pixel_perfect": false}`

* `size`: the game screen in game pixels, each 160–4096, default [960, 540].
* The window opens at this size. When the user resizes it, the game screen grows or shrinks keeping its proportion; black bands fill the rest.
* Pictures, text and HUD grow together. Text is drawn again at the larger size, so it stays sharp.
* `pixel_perfect`: at 1× and above, scale only by whole factors (2×, 3×), so pixel art keeps even pixels.
* Changing `size` in an open window resizes the window.
* `--window 1440x900` at start sets the first window size apart from it.

### view: camera and units

| Key | Meaning | Default |
| :--- | :--- | :--- |
| `unit_px` | pixels per entity unit, before `scale` (on the game's screen a unit takes `unit_px` × `scale` pixels) | tile games: `tile_px / config.tile`. A game without tiles must write it |
| `follow` | `"controllable"`, `"none"` (fixed), or a kind's name. When what it followed is gone the camera stays there | `"controllable"` |
| `bounds` | where the camera may not leave (entity units): `[w, h]`, `[x0, y0, x1, y1]`, or a key of the level's meta (e.g. `"arena"`) | the tile map |
| `border` | colour of a line around the bounds | none |

### tiles: the map letters of a tile game

`{"#": {"color": "#4e5468"}}`. A letter that is not written is not drawn.

### kinds: how each kind of entity is drawn

| Key | Meaning | Default |
| :--- | :--- | :--- |
| `shape` | `"rect"` or `"circle"` | `"rect"` |
| `color` | colour | grey |
| `x` `y` `w` `h` | position and size (a number or a field's name) | the fields `x` `y` `w` `h` |
| `r` | a circle's radius | half of `w` |
| `anchor` | what x, y point at: `"top_left"` or `"center"` | rectangles `top_left`, circles `center` |
| `layer` | drawing order (small first). Within a layer the controlled entity is drawn last | 0 |
| `outline` | outline colour | none |
| `dir` | a line from the centre in the direction of these two values (facing, aim), e.g. `["fx", "fy"]` | none |
| `states` | `[{"if", "color", "hide", "tint"}]`: when the condition holds, change colour or hide. The later one wins. `tint` multiplies a picture's colour (`"#ffffff80"` is half transparent) | none |
| `bar` | a bar over its head: `{"value", "max", "color", "back", "width", "height"}` | none |
| `label` | a text under it | none |
| `hide` | `true`: not drawn. For what has no place on screen (a deck, a clock, a spawn point) | `false` |

A kind that is not written is a grey rectangle, which needs the fields `x`, `y`, `w`, `h`. A kind whose place or size cannot be known is drawn as a small dot and the window says what is missing: write place and size in `kinds` (a game that uses cell numbers has its rules send `x`, `y` too), or `"hide": true` if it is not to be seen. In a game with a draw hook, kinds that are not written are the hook's to draw (`draw_hook.md`).

### sprite: pictures (for kinds and tiles alike)

```json
"sprite": {"image": "sprites/player.png", "frame": [16, 16], "frames": [0], "fps": 8,
           "anims": [{"if": "swing > 0", "frames": [3]}, {"if": "vx != 0 || vy != 0", "frames": [1, 2]}],
           "flip_x": "face_x < 0"}
```

| Key | Meaning | Default |
| :--- | :--- | :--- |
| `image` | a PNG's path inside the game's folder (where look.json is) | required |
| `frame` | the size of one cell (picture pixels). Cells count from 0, left to right, top to bottom | the whole picture |
| `frames` | the cells shown in turn when no `anims` entry fits | `[0]` |
| `fps` | cells a second (game time: it stops when paused) | 8 |
| `anims` | `[{"if", "frames", "fps"}]`: the cells of the first entry whose condition holds | none |
| `flip_x` | mirrored left-right while this condition holds | none |
| `smooth` | smooth scaling, for illustrations, photos, high-resolution pictures | off (crisp, as for pixel art) |
| `fit` | `"box"`: stretched to the entity's box | picture pixels as they are |
| `size` | `[w, h]` in pixels, before `scale`. Not together with `fit: "box"` | picture pixels as they are |

* **Size.** An entity's picture sits in the middle of the entity's box. By default it is the picture's own pixels (× `scale`), so pixel art is not squashed. Give a high-resolution picture its size with `size` or `fit`. A tile's picture fills the tile.
* **Any picture will do.** The format is PNG. Pixel art, hand drawings, illustrations, 3D renders and CC0 assets can be mixed in one game.
* **A missing picture.** If the file is missing or unreadable the window says so and draws with `color` meanwhile.
* **Drawing in text (`dive/pixels.py`).** A `<name>.pixels` text file with a palette and cells written as letters is turned by the launcher into a PNG of the same name; changed while the window is open, it changes at once. So any agent can change a picture the way it changes text. The format is in the head of such a file, e.g. `games/delve/sprites/*.pixels`.

**Aseprite files.** `image` may name an `.aseprite` or `.ase` file directly. No exporting needed: save in Aseprite and the open game window shows it.

```json
"sprite": {"image": "sprites/hero.aseprite", "tag": "idle",
           "anims": [{"if": "vx != 0", "tag": "walk"}]}
```

* `frame` need not be written (it is the file's canvas). Frame numbers are Aseprite's minus 1.
* `tag` is the name of a tag on Aseprite's timeline; its frames, direction (forward, reverse, ping-pong) and speed (frame durations) are used as they are. In `anims`, `fps` changes only the speed.
* With neither `frames` nor `tag` the whole file plays in order.
* Read: the visible layers merged (with cel and layer opacity), RGBA, greyscale and indexed colour, linked cels, hidden groups.
* Not read: blend modes other than normal (drawn as normal), tilemap layers, slices.

**A tile's `under`.** A tile may also have `"under": {sprite}`: the picture used when the cell right above is the same tile (grass on top, earth below).

### hud: information over the game's screen

A list of widgets. A widget sits in one of nine slots: `top_left` `top` `top_right` `left` `center` `right` `bottom_left` `bottom` `bottom_right` (names like `top_center` are taken too). Widgets in the same slot stack in the file's order.

| Key | Meaning | Default |
| :--- | :--- | :--- |
| `slot` | the slot | `top_left` |
| `text` | the text; with a bar, the label before the bar | |
| `bar` | a bar: `{"value", "max", "color", "back", "width", "height"}`; width 160 by default | |
| `icons` | small shapes in a row: `{"count", "max", "shape", "color", "empty", "size"}`. `count` of them filled, the rest up to `max` empty. `shape`: `heart` (default) `circle` `square` `diamond` `star`. `size` 4–128, default 16 | |
| `panel` | colour of a rounded plate behind the widget (e.g. `"#0b1020b0"`) | none |
| `if` | shown only while this holds | always |
| `of` | whose fields are used. `"boss"`: the first living entity of that kind<br>`{"kind": "paddle", "if": "x < 0"}`: the first of that kind that fits (two of a kind playing each other)<br>`2`: the entity with this id | the controlled entity (the first living one of several) |
| `color` `size` | text colour and size | white, 18 |

One of `text`, `bar`, `icons` is required; `bar` and `icons` do not go together. The old form `["hp", "gems"]` still works: one line `hp 3   gems 2` at the top left.

### overlays: large text for a state

`[{"if", "text", "sub", "color", "dim"}]`.
* Only the first entry whose condition holds is shown.
* `dim` darkens the game's screen and puts the text in the middle.
* Without `overlays`, "Clear!" ("클리어!" on a Korean system) shows when the global `completed` is `true`. A game with a clear menu of its own writes `"overlays": []`: the word would stand behind the menu.

### events: what shows briefly when an event happens

`{"event name": {"text", "color", "at", "secs", "size", "flash", "shake", "sound"}}`.

* **text** uses the event's fields (e.g. `"+{points}"`).
* **at**: by default `"entity"`: it rises from the event's `x`, `y` fields, or else from the centre of its entity (for an entity that vanished that tick, where it last was). For a kind the rules declare `MANY` the window does not know places, so put `x`, `y` in the event. A HUD slot's name (e.g. `"center"`) puts it in that slot.
* **shake**: shakes the screen by up to that many pixels, fading over `secs`.
* **flash**: flashes the whole screen in that colour; a half-transparent one is best (e.g. `"#ff000050"`).
* **secs**: how long it shows; 0.8 by default.
* Effects run on game time: paused, they stop and go on later, and flash and shake are not seen meanwhile. Effects of events that happen during a pause run their time without stopping.

### tools: what the developer tools (the DevTool panel) show

| Key | Meaning |
| :--- | :--- |
| `watch` | lines of the "State" panel: `[{"label", "text", "of"}]`. `of` as in the HUD, and also `"$selected"` (the entity picked in the tools) |
| `fields` | fields shown first in the "Entities" panel, per kind: `{"drone": ["hp", "x", "y"]}`. The rest follow, dimmed |
| `hide_events` | events left out of the "Events" panel (e.g. a frequent `"shot"`) |
| `tune` | values the maker sets by taste; they appear in the "Tune" panel as sliders, switches and buttons. A number's `value` lies between `min` and `max`: `own_look.md` section 4 |
| `open` | the panel open when the DevTool opens: one of `"watch"`, `"entities"`, `"events"`, `"reports"`, `"review"`, `"tune"`. Without it all are folded |
| `suggest` | example requests shown while the chat is empty (at most 6 lines of up to 80 characters). A click puts one in the prompt |
| `tabs` | this game's tabs under "Tools": each a list of parts (below). Without it, the four default tabs (State, Entities, Events, Tune) |

The frame (what is where) is the engine's; these seven are what each game changes.

#### tools.tabs: tabs that differ from game to game

Fixed as the engine's: the status line (pause, restart), the timeline, the AI chat, bugs, the prompt, pointing. What is under "Tools" is the game's: any number of tabs, each a row of the parts below.

```json
"tabs": [
  {"name": "State", "parts": [{"part": "watch"}]},
  {"name": "Waves", "parts": [
    {"part": "value", "label": "Wave", "text": "{g.wave}/{g.waves}"},
    {"part": "bar", "label": "Health", "value": "hp", "max": "max_hp", "text": "{hp} / {max_hp}"},
    {"part": "row", "parts": [
      {"part": "select", "label": "Kind", "name": "kind", "choices": ["drone", "brute"]},
      {"part": "slider", "label": "How many", "name": "n", "min": 1, "max": 50, "step": 1, "value": 10},
      {"part": "button", "label": "Spawn", "command": {"type": "dev_spawn", "kind": "$kind", "n": "$n"}}]},
    {"part": "button", "label": "Next wave", "if": "g.wave < g.waves", "command": {"type": "dev_wave"}},
    {"part": "group", "title": "Brutes", "open": true, "if": "count.brute > 0", "parts": [
      {"part": "table", "kind": "brute", "columns": ["id", "hp", "x", "y"], "limit": 12}]}
  ]}
]
```

| Part (`"part"`) | Keys | What it does |
| :--- | :--- | :--- |
| `text` | `text`, `dim` | a line of text (with the `{...}` of section 1) |
| `value` | `label`, `text` | a name and a value on one line |
| `bar` | `label`, `value`, `max`, `text` | a bar; `value` and `max` are numbers or paths |
| `table` | `kind`, `if`, `columns`, `limit` | a table of entities, filtered by `kind` and the condition `if`. `columns` are field paths (up to 8), `limit` the rows (1 to 200, default 20); with more, a line under the table says how many of how many. A click on a row's first cell picks that entity. Numbers that are not whole always show two decimals so the rows do not jitter. A field the row's entity lacks is `-` and is a missing value in the condition (it is not filled from the controlled entity) |
| `button` | `label`, `command`, `note` | a click sends `command` to the rules. Buttons written one after another share a line. `{"tool": "undo"}` as the command takes back the last level edit made with the tools (`tool_screen.md` 3.1) |
| `slider` | `label`, `min`, `max`, `step`, `value` + the common keys | picks a number. For whole numbers only write `"step": 1` |
| `switch` | `label`, `value` + common | on/off |
| `select` | `label`, `choices`, `value` + common | one of several (up to 12) |
| `input` | `label`, `value`, `number` + common | a text to type; Enter or "Send" sends it. With `"number": true` a number is sent, and a text that is not a number is not sent (nor does a button that uses its `name` send, and it says so) |
| `group` | `title`, `open`, `parts` | a group that folds (two deep at most) |
| `row` | `parts` | parts side by side (below) |
| `screen` | `name`, `size` | a screen the game draws itself (a map, a graph, a grid to paint on). The rules' `tool_draw` draws it and `tool_input` turns the mouse on it into commands: `tool_screen.md` |
| `watch`, `entities`, `events`, `tune` | (none) | what is already there: the lines of `tools.watch`, the entity list (`tools.fields`), the event log (`tools.hide_events`), the values of `tools.tune` |

`{...}` works in `text` only. `label`, `title` and `note` show as written.

Parts with a value (`slider`, `switch`, `select`, `input`) start from `value`; without it a `slider` starts at `min`, a `switch` off, a `select` at its first choice, an `input` empty. A `value` outside `min` and `max` or not among the choices is an error. The common keys:

* `command`: the command sent when the value changes. Its `"$value"` is replaced by the value.
* `name`: with a name, any command of the same tab can use the value as `"$name"` ("Spawn" above). Letters, digits and underscores (`value` and `selected` are taken). One of `command` and `name` is required. It must stand alone inside the quotes (mixed into a text like `"$n enemies"`, nothing is sent and the part says so). In one tab a name belongs to one part; if two show at once the earlier one is used and the later one says so (two that show one at a time by condition are fine: `if` below).
* `shows`: a path in the state (e.g. `"g.god"`). The part then shows the state's value now instead of the value last sent, which is right after a restart or looking back too. A state value outside `min` and `max` is shown as it is. If the state has no such value (a wrong name, no entity for `of`) or the part cannot show it (a text on a `slider`, a value not among the choices), the part says so below. A `switch` takes 0 as off and other numbers as on, and off when the state has nothing (some rules write it only while on). `input` has no `shows` (the text being typed would change): it starts from `value`.
* `of`: whose value `shows` is (below). On an `input`, only together with `if`.
* `note`: the explanation shown when the mouse is over the name.

In a command `"$selected"` is the id of the entity picked in the tools (in a table row, the entity list, a tool screen, or by pointing on the game's screen). With nothing picked there is none: a command that uses it is not sent and "pick an entity first" shows. When the picked entity is gone or the game restarts, nothing is picked again.

**Side by side (`row`).** Each part takes the room it needs, from the left. When the line runs out a part moves to the next line whole, with its name, so nothing is cut when the window narrows.

* What cannot go in are the parts that take the tab's full width: `group`, `row`, `watch`, `entities`, `events`, `tune`. Written there, the reason shows in their place.
* A `bar`'s bar and an `input`'s box have a fixed width (110); a `screen` has its written `size` (shrunk to the line if wider). Put them outside a `row` to use the width.
* What a part says about what it sent shows under the row with the part's name.
* Buttons alone need no `row`: buttons written one after another share a line.

**Shown only while a condition holds (`if`).** Any part may have one; the grammar is section 1's. A part whose condition fails is not shown and takes no room. On a `group` or `row` it hides what is inside (an `of` written there serves that `if` only; whose values the inner parts read is written on each).

* The condition sees what the part's text sees: the game's state (`g.`, `count.`, `tick`), the controlled entity's fields, and with `of` that entity's fields. A part that shows no value, such as a button, may have `of` with `if`. A button that shows only while a slime is picked: `{"part": "button", "label": "Remove", "of": "$selected", "if": "kind == slime", "command": {"type": "dev_remove", "id": "$selected"}}`.
* A `table`'s `if` filters rows. To hide a whole table put it in a `row` or `group` and write the condition there.
* A value chosen in a hidden part is kept and still used as `"$name"`. With two parts of the same `name`, the one that shows is used (sliders with a range per kind).
* A name the state does not have is not an error but a condition that fails (`!name` and `name != value` hold: a missing value is neither true nor that value). If a part never shows, or always does, check the names first. In a scripted window's `tools:` line, `hidden` lists the hidden parts.

**How long a chosen value is kept.** The window remembers values by the tab's name, the titles of the groups the part is in, and the part's name (`name`, else `label`).

* They survive a reload of `look.json`: with tabs or parts added before them, or wrapped in a group. The tab being looked at is found by name too. Only a value that no longer fits a changed range or choices returns to the first value. A renamed tab or part is a new part.
* Parts with the same `label` are told apart by their groups' titles. If two or more share a `label` in the same place and their number changes, they cannot be told apart and return to their first values. With a `name` a part is always found.
* On a restart or a loaded save, parts with a `command` return to their first value (what they sent is not in the new game). Parts with only a `name` keep theirs.
* Playing on from a moment looked back to, parts sent after it return to the value the game had at that moment. A value the rules refused stays with its reason until the same part is chosen again or new rules arrive.
* Closing the window forgets them (closing and reopening only the developer window does not). Values to keep in the game belong in `tune`.

**Whose value (`of`).** `text`, `value`, `bar`, value parts with `shows`, and `if` read the controlled entity's fields. For another entity write `of`: a kind's name, `{"kind", "if"}`, an id, or `"$selected"`. E.g. `{"part": "bar", "label": "Picked enemy", "of": "$selected", "value": "hp", "max": "max_hp"}`. With no such entity it shows `-`.

For a kind the rules declare `MANY` (`draw_hook.md`) the window gets no fields. It can be counted with `count.<kind>`, and a table shows only how many there are.

* What buttons and value parts send are **commands of the rules**. Like a key they go in on the next tick and are recorded in reports as they are. List them in the rules' `DEV_COMMANDS` (`making_a_game.md`, "Developer commands").
* Pressed during the developer window's "Pause", the part shows "Runs on the next tick" until a tick passes. During the game's own pause it says it goes in when the game goes on (commands that start or end the pause do not wait). Nothing can be sent while looking back; a press says so.
* A command the rules refuse shows its reason in red under the part: "Could not be sent" if refused when pressed, "The rules refused it" if taken and then turned down when run (the gold ran out meanwhile, or the rules changed). A command the rules do not list in `describe`'s `commands` shows "The rules have no such command" before it is pressed; it clears as soon as new rules have it. If the rules do take it, it is missing from `describe`.
* Click a slider's number to type one. It goes in once, on Enter or a click elsewhere; a number between steps goes to the nearest. Esc drops what was typed. `1,000` is a thousand. A text that is not a number is not set, and the part says so.
* After a part is clicked the keyboard returns to the game window, so you can press a button and play on. While typing a text or number, and after clicking a tool screen (`screen`), it stays in the developer window.
* A part that cannot be read shows the reason in its place, a tab that cannot be read inside that tab; the other tabs and the window keep working. A tab or group with a mistake gets a `!` by its name (seen when folded too). Mistakes of parts hidden by `if` are listed at the bottom of the tab. If `tabs` is not a list, one tab with the reason and the four default tabs show. Unlike the rest of `look.json`, a mistake in a tab does not turn the whole file down.
* Tabs are told apart by name. A second tab of the same name stays as "name (2)" with the reason, and only the first is used.
* Limits: 12 tabs (names up to 16 characters), 60 parts in a tab.
* Samples: the tabs of `games/swarm/look.json`, `games/tilerun/look.json`, `games/delve/look.json` (with `row` and `if`), and a new game's "Map" tab.
* "New window" on the tab line opens any tab as a window of its own; closing it brings the tab back.

### menus: menus, saving and loading

A menu is a title and a list of items to choose from. The game stands still while a menu is open. The menu is in the middle of the game's screen: the title, the small text, the items one under the other. Choose with up/down (or `W`/`S`) and Enter (or Space), the mouse, or a gamepad (d-pad, A, B); left/right (or `A`/`D`) change a value such as the volume. Up on the first item goes to the last, and down on the last to the first. Esc (B on a pad) goes back to the menu the player came from, if an item leads there, or else does what the menu's `resume` item does. The start menu, and one that opened by itself and has no such item (a game over), stay until something is chosen. An item that did its work closes the menu (a save, a load, a restart, a command); one that failed leaves it open and says why.

```json
"menus": {
  "title": {"title": "DELVE", "sub": "Arrow keys move", "items": [
    {"text": "Continue", "do": "load", "if_saved": true},
    {"text": "New game", "do": "restart"},
    {"text": "Quit", "do": "quit"}]},
  "pause": {"title": "Paused", "items": [
    {"text": "Resume", "do": "resume"},
    {"text": "Save", "do": "save"}]},
  "clear": {"title": "Clear!", "items": [
    {"text": "Play again", "do": "restart"},
    {"text": "Quit", "do": "quit"}]}
},
"start_menu": "title",
"pause_menu": "pause",
"auto_menus": [{"if": "completed", "menu": "clear"}],
"overlays": []
```

| Item | Meaning |
| :--- | :--- |
| `menus.<name>.title`, `sub` | the title and a small description. Values like `{gems}` work. `\n` breaks the line (in an item's `text` too); what is below moves down |
| `menus.<name>.items` | 1–12 items, each with `text`, `do`, and optionally `if` (shown only while it holds) and `if_saved` (`true`: shown only when there is a save, `false`: only when there is none; for an item that saves or loads it means the save that item names, for any other item any save of the game). On a small screen they shrink, and if they still do not fit only some show: keys scroll just far enough to show the chosen item, the wheel scrolls a line |
| `menus.<name>.color`, `background` | the colour of the title and the selection frame; the colour that covers the game |
| `start_menu` | the menu shown first when the game opens |
| `pause_menu` | the menu Esc or the pad's Start opens (Esc only, if the game uses `PadStart` in `input`). Without it Esc closes the window. In a menu reached from another one, Esc or the pad's B goes back to that one if an item there does (`"menu:<that menu>"`), whatever the other items do. Else it does what an item with `resume` does, if the menu has one, also in a menu that `auto_menus` opened: the item for "go on without saving" is better not `resume` but `{"command": {"type": "pause", "on": false}}`, which closes the menu just as well (every game has this command). Without a `resume` such a menu stays open (its items that lead to other menus are choices like any other) |
| `auto_menus` | menus opened the moment a condition becomes true (a clear screen, a game-over screen), or when a level starts or a save is loaded in which it is true already. The window looks once a frame, and a slow computer plays several ticks in one: a condition that is true for a few ticks only can pass unseen. Let the rules keep such a condition true until the menu is open and take it back in `Game::paused` (as `asked` in `input_hook.md`). If another menu is open it waits for that to close and opens if the condition still holds. What is pressed at that moment was meant for the game, so for its first half second such a menu takes no key, button or click and no item is lit (for up to one and a half while the player goes on pressing). One that follows another menu so closely that the game got no key in between takes them at once |

What `do` can be:

| Value | What it does |
| :--- | :--- |
| `"resume"` | closes the menu and goes on. A game stopped by the pause key before goes on too |
| `"restart"` | starts the level over (after a load, the level of the save) |
| `"save"`, `"save:name"` | saves this moment (default name `save`) |
| `"load"`, `"load:name"` | goes on from a saved moment |
| `"menu:name"` | goes to another menu |
| `"level:name"` | opens another level of the same folder |
| `"keys"` | opens the key settings (below) |
| `"volume"` | the volume. The item shows the value (`< 70% >`); left/right change it by 10%. Enter or a click raises it by 10% and goes from 100% to 0% |
| `"fullscreen"` | full screen on and off; the item shows the state (`[x]`) |
| `"quit"` | closes the window |
| `{"command": {...}}` | sends a command of the game and closes the menu (choosing a difficulty). If the rules refuse it the menu stays open and the player sees `refused` of `texts` (the reason is in the developer tools' notices) |

**Saves.** A save is `saves/<game>/<name>.json` under the window's home folder: readable JSON with the level (`level`), the tick (`tick`) and the whole state (`snapshot`: the globals by their names, and the list `entities`). Saving checks that the state can be read back; if not (a NaN in the state) nothing is saved and the reason is told. Loading starts the recording anew from that moment, so a bug report made after a load replays from the load. If the game's code changed the shape of the state, rules that read a missing field as its default (a new game's skeleton does) still load an old save. If it cannot be read, the window says why. When saving or loading fails the menu stays open and shows the player-facing text (`save_failed`, `load_failed` of `texts`).

**Asking before a save is written over.** In a game with one save, a new game that is saved takes the place of the old one. Write "New game" twice, for the two cases, and let the second lead to a menu that asks:

```json
"title": {"title": "MY GAME", "items": [
  {"text": "Continue", "do": "load", "if_saved": true},
  {"text": "New game", "do": "restart", "if_saved": false},
  {"text": "New game", "do": "menu:sure", "if_saved": true}]},
"sure": {"title": "Start anew?", "sub": "Your saved game will be written over", "items": [
  {"text": "No", "do": "menu:title"},
  {"text": "Yes", "do": "restart"}]}
```

A new game is `restart` and not `resume`: when the title was opened again, from the pause menu or after a game over, `resume` would go on with the old game. A game of several levels names its first one, `level:name`.

**Settings.** Volume and full screen are kept in `settings/<game>.json` under the window's home folder. With the developer tools beside it full screen can be turned on and off too, but what is chosen then holds for this run only and is not kept (the next start is a window).

**Key settings.** A `"do": "keys"` item opens the window's own key screen: one line per direction of each axis and per button of `input`, in the colour of the menu it was opened from and on that menu's background (darkened, for its words are white). Choose with up/down, press Enter, then the new key (or pad button); or click a line, then press the key. Esc or a click instead of the key leaves the line as it was. A keyboard key replaces only the keyboard key and leaves the pad button (and the other way round). Backspace returns to `look.json`'s value. Esc or a click beside the lines goes back to the menu. The keys are kept in `keys/<game>.json` under the window's home folder. The lines' names come from `labels` (axes, `["Left", "Right"]`) and `label` (buttons) in `input`. A text that names a key (a help page, a HUD hint) does not follow what the player changes: name the action there, and the key screen for its key.

When a menu closes the game takes no input until every key and button that was down is let go (the Space that chose an item does not become a jump). The window's own keys (`window_keys`) are heard at once. While a menu is open the music and sounds that were playing stop; new sounds are heard.

**What was pressed in a menu is recorded.** Keys, pad buttons and left mouse clicks taken by a menu or the key screen are not sent to the game's rules, but they are in the recording. The timeline gets a mark, and looking at that tick shows a line such as `menu title: Enter → Start`. In a bug report they are `menu_inputs`. `F12` is heard over a menu too (while the key screen waits for a new key, it becomes that key).

**Trying it out.** These options given to `dive play` are passed to the window: `--menu keys` starts with the key screen open (over the menu that leads to it), `--menu name` with that menu open (for screenshots too), `--skip-menu` skips the start menu. Screenshots and input replays do not open the start menu. `--look file` opens with that file in place of the game's `look.json`: saved changes show in the window at once, and the pictures and `tune.json` beside that file are used. It is for trying tabs or colours without touching the game's files (changes to the game's own `look.json` do not show in that window meanwhile).

**A picture without playing.** For tests, and for an AI that wants to see what it made:

```
uv run dive play <level> --game <name> --no-live --no-tools --ticks 90 --screenshot out.png
```

plays 90 ticks from the start of the level, saves the game window as `out.png` and closes it. The start menu does not open, there is no sound, and keys and mouse do nothing. Only the last tick is drawn: a picture that stays (`begin_picture` with `None`, `draw_hook.md`) has nothing of the ticks before.

| Option | What it does |
| :--- | :--- |
| `--ticks N` | the moment of the picture: N ticks after the start (60 are one second). Without `--screenshot` it does not close the window |
| `--inputs file.json` | the commands to give until then: `[{"tick": 30, "cmd": {"type": "jump", "pressed": true}}]` gives `jump` at tick 30. `input_history` of a bug report has this form |
| `--replay report.json` | a moment of a bug report instead: its first tick, or the one that `--look-at N` names. No `--ticks` then |
| `--menu name`, `--look file`, `--seed N` | with that menu open, with that look, with that random seed (0 when none is given) |
| `--window WxH` | how large the picture is, at a display scaling of 100% (at 150% it is one and a half times as large). Never larger than the screen |
| `--clock "2026-12-31 23:59"` | the time at which a game that asks for the clock starts |
| without `--no-tools` | the developer window is saved too, as `out_tools.png`, with the panel open that `tools.open` names (when only that one cannot be written, the reason is on stderr and the exit code stays 0) |

With `--inputs` the rules get the commands of the file (and the time, if `--clock` is given) and nothing else: no menu of `auto_menus` opens, and the values of `tune.json` are not sent. What the picture needs of these goes into the file, at tick 0: `{"type": "tune", "key": "speed", "value": 400}`. Without `--inputs` an open menu stops the game, as in play: with `--menu name` the first moment of the level is behind the menu, and once a menu of `auto_menus` opens, the moment at which it did. For a menu over the game at tick N give both: `--menu name --inputs file.json` (a file with `[]` will do).

When the rules refuse a command of the file, or stop with an error, no picture is saved: the reason and the tick stand on stderr and the exit code is 2. The same when the bug report does not have the tick of `--look-at`, `look.json` has no menu of the name after `--menu`, or the picture cannot be written.

### input: keys and commands

```json
"input": {
  "axes": [
    {"command": "steer", "field": "dir", "with": {"player": 1}, "neg": ["W"], "pos": ["S"]},
    {"command": "steer", "field": "dir", "with": {"player": 2}, "neg": ["Up"], "pos": ["Down"]}],
  "buttons": [
    {"command": "jump", "field": "pressed", "keys": ["Space", "PadA"], "label": "Jump"},
    {"command": "end_turn", "keys": ["Enter"], "label": "End turn"}]
}
```

* `axes`: `[{"command", "field", "with", "neg": [keys], "pos": [keys], "labels"}]`: sends the command with `field` at -1, 0 or 1 by which side is down.
* `buttons`: `[{"command", "field", "with", "keys": [keys], "label"}]`
  * with a `field`: `true` while held, `false` when let go;
  * without one: the command is sent once per press (play a card, end the turn, undo).
* `with`: values always sent with that command. A game for two at one keyboard writes the same command twice with `{"player": 2}` saying whose it is; the rules find which entity is the second player now. An entity's id (`{"entity": 3}`) is right only in a game where that id never changes: a player who dies and returns under another id would stop hearing its keys.
* Fields of the same command (same `with` too) go in one command, e.g. `dx` and `dy` of `move`.
* What is held is sent only when it changes. If the rules do not take it (no player yet) it is sent again until they do.

Key names (the same in the hook of `input_hook.md`):
* arrows `Left` `Right` `Up` `Down`
* one capital letter `A`–`Z`, digits `0`–`9`, function keys `F1`–`F12`
* `Space` `Enter` `Tab` `Escape` `Backspace` `Insert` `Delete` `Home` `End` `PageUp` `PageDown`
* symbol keys `Minus` `Equals` `LeftBracket` `RightBracket` `Backslash` `Semicolon` `Quote` `Comma` `Period` `Slash` `Backtick`
* `LeftShift` `RightShift` `LeftControl` `RightControl` `LeftAlt` `RightAlt` (left, on systems that do not tell)
* gamepad: `PadA` `PadB` `PadX` `PadY` (the bottom, right, left, top buttons), `PadL1` `PadR1` `PadL2` `PadR2` `PadL3` `PadR3`, `PadStart` `PadSelect`, `PadUp` `PadDown` `PadLeft` `PadRight` (the d-pad, or the left stick pushed past half)

Digit and symbol names are places on the keyboard (by the US layout): `1` with Shift is still `1`, and it is the same place on every country's layout. A letter's name is the letter that key types, so on a French layout `W` `A` `S` `D` are not together; on a layout that types no Latin letters (Russian) letter names are places too. A game may use `C`, `X`, `V` with Control. Gamepad names mix with key names (`"keys": ["Space", "PadA"]`); any connected pad counts. For a pad per player, a stick's tilt as a number, or typed text, use the input hook (`input_hook.md`).

Six keys are the window's own shortcuts (below). A key the game writes in `input` is the game's, and the window's shortcut on it is off.

**The window's keys.** `window_keys` changes or turns them off; what is not written keeps its default.

```json
"window_keys": {"report": "F9", "pause_menu": "Escape", "restart": null, "pause": "P", "fullscreen": "F11", "look_back": "LeftBracket"}
```

| Name | What it does | Default |
|---|---|---|
| `report` | a bug report (with the developer tools, you describe it in the prompt) | `F12` |
| `pause_menu` | opens the pause menu; without one, closes the window | `Escape` |
| `restart` | starts the level over | `R` |
| `pause` | pause | `P` |
| `fullscreen` | full screen on and off. With the developer tools beside it, it holds for this run only and is not kept. Alt+Enter does the same (off too when this key is `null` or the game uses Enter) | `F11` |
| `look_back` | stops the game and shows one tick back. Only with the developer tools on. A developer window that was closed opens again then | `LeftBracket` |

In an exported game `restart` and `pause` are off (they come on only when written in `window_keys`), and `report` works only when `export.reports` is on.

* A value is a keyboard key's name; `null` means no such shortcut.
* Keys the game uses are the game's without turning anything off: those in `input` and those the player chose in the key settings.
* In a game that takes typed text, keys that type (letters, symbols, `Space`, `Enter`) are not window shortcuts. `F12` and `Escape` still are.
* The window cannot know which keys a game reads in its input hook (`Game::input`): turn clashing shortcuts off with `null` here or move them.
* `Escape` for going back in a menu, cancelling the prompt and ending a look back, and `[` `]` while looking back, belong to moments when the game stands still and do not change.
* A report can always be sent from the developer tools' prompt, key or no key.

## 3. Examples

The same window draws these three games.
* `games/delve/look.json`: top-down tiles. Pictures (tiles, walk and attack animations, mirroring), shake when hit, heart icons in the HUD, menus.
* `games/tilerun/look.json`: a tile platformer. Pictures (`under` for grass and earth, run and jump animations), sound and music, menus, key settings.
* `games/swarm/look.json`: a shooter without tiles. Circles, health bars, waves, score, effects on a kill, flash when hit, game-over and clear texts, the developer tools' watch.

## Sound: sounds, music (the built-in synthesizer)

Without sound files, a small synthesizer in the engine makes sounds written as text. Like pictures, sound is on the screen's side only: it does not affect rules, recordings or hashes.

```json
"sounds": {
  "gem":  {"wave": "square", "notes": "E6 B6", "step": 0.06, "duty": 0.25, "volume": 0.3},
  "hurt": {"wave": "saw", "freq": [300, 90], "secs": 0.22, "lowpass": 1800}
},
"events": {"gem_collected": {"sound": "gem"}},
"music": {"tempo": 96, "steps_per_beat": 2, "volume": 0.22, "loop": true,
          "tracks": [{"wave": "triangle", "notes": "A2 - A2 - | E2 ~ ~ -"}]}
```

**A sound (one entry of `sounds`)**

| Key | Meaning | Default |
| :--- | :--- | :--- |
| `wave` | `square`, `saw`, `triangle`, `sine`, `noise` | `square` |
| `freq` | Hz (20–20000). `[from, to]` glides over the sound | 440 (noise: 8000) |
| `notes` | a short tune. Not together with `freq` | none |
| `step` | the length of one note (seconds) | 0.1 |
| `secs` | the whole length (seconds, at most 10) | with `notes`: notes × step + release; else 0.2 |
| `env` | `[attack s, decay s, sustain 0–1, release s]`. The release is no longer than what the attack leaves of the sound, so a very short sound is heard too | `[0.005, 0.05, 0.7, 0.08]` |
| `volume` | 0–1 | 0.5 |
| `duty` | the square wave's width (0.05–0.95); 0.25 or 0.125 sounds thin | 0.5 |
| `vibrato` | `[rate Hz, depth in semitones]` | none |
| `lowpass`, `highpass` | lowers what is above (below) this Hz | none |

**Writing notes** (`notes`, and a music track's too)
* a note's name and octave: `C4` (middle C), `F#3`, `Bb5`;
* `-` is a rest, `~` holds the previous note one step more;
* `|` is a bar line for the reader.

**Recorded files (`file`)**

A sound file in the game's folder can stand in for the synthesizer: WAV, OGG, MP3, FLAC.

```json
"sounds": {"voice": {"file": "sfx/voice.ogg", "gain": 0.8}},
"music":  {"file": "music/theme.ogg", "loop": true}
```

* With `file` the entry's synthesizer keys are not used. Loudness is `gain` (0–4, default 1.0 = the file as it is).
* The path must be inside the game's folder.
* An effect uses up to 30 seconds, music up to 300; the rest is cut. Stereo is mixed to mono.
* A file that cannot be read is told in the window, and only that sound is silent.

A sound whose pitch or loudness depends on the situation is made by the sound hook (`sound_hook.md`).

**Music (`music`)**
* `tempo` (BPM) and `steps_per_beat` (default 2) set the length of a step.
* 1–8 `tracks`, each with `wave`, `notes`, `env`, `volume`, `duty`, `lowpass`.
* `loop` (on by default) repeats it. At most 300 seconds.
* `volume` is the loudness of the whole music (default 0.3).

**In the window**
* Pausing stops the music and the sounds that were playing, and they go on afterwards (also after loading a save made while paused). Sounds of events during a pause, and of an event that opened a menu by itself, are heard at once.
* Music starts from the beginning when a level starts or a save is loaded.
* Several events with the same sound in one tick sound once (ten at once are not ten times as loud).
* "Sound off" in the developer tools mutes. Started with `--mute`, the sound device is not opened at all.
* A changed look.json or sound file changes effects at once; music restarts only if it changed.
* Screenshots and input replays (tests) do not open the sound device.
* Without a sound device the window says "no sound" and runs silently.

**Listening without a window**: make a WAV with `uv run dive-play <level> --game <game> --sound gem=gem.wav` (music: `--sound music=music.wav`).

### export, texts: the exported game

| Key | Meaning |
| :--- | :--- |
| `export` | `{"name", "id", "level", "icon", "fullscreen", "reports"}`, used when the game is exported as one executable (`icon` in the window during development too): its name, the name of its save folder, the starting level, the window icon, starting in full screen, the players' F12 reports |
| `texts` | the window's own words for the player, in the game's language: `keys_title`, `keys_press`, `keys_hint`, `report_ask`, `report_hint`, `report_saved`, `report_failed`, `report_open`, `report_close`, `save_failed`, `load_failed`, `refused`. Left alone they are English, or Korean on a Korean system |

More in `exporting.md`.

### style, font: holding this game's look together

| Key | Meaning |
| :--- | :--- |
| `style` | `{"palette": [...], "line_widths": [...], "text_sizes": [...]}`: the colours, line widths and text sizes that may be used. The window names what strays |
| `font` | a font file in the game's folder (ttf, otf); the game's text is drawn in it |

More in `own_look.md`.
