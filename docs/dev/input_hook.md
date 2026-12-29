# The input hook: a game that reads input itself

English · [한국어](ko/input_hook.md)

`input` in `look.json` is a table that turns keys into commands (axes and buttons).
The mouse, and any reading of keys that a table cannot say, is done by the game's Rust code in the **input hook**.
The key table of `look.json` keeps working beside it.

## 1. How to use it

Add two things to the game's `impl Game`.

```rust
const CUSTOM_INPUT: bool = true;

fn input(w: &W, i: &dive_core::Input) -> Vec<Value> {
    let Some(m) = i.mouse else { return Vec::new() };       // the pointer is outside the game screen
    if m.left.pressed {
        return vec![json!({"type": "place", "x": m.x as i64, "y": m.y as i64})];
    }
    Vec::new()
}
```

Example: `input` in `native/games/swarm/src/lib.rs` (holding the left mouse button shoots toward the pointer).

## 2. What it gets (`dive_core::Input`)

| Value | Meaning |
| :--- | :--- |
| `mouse` | there only while the pointer is inside the game screen |
| `mouse.x`, `mouse.y` | world coordinates (the units of entities), through the camera |
| `mouse.sx`, `mouse.sy` | pixels of the game screen (`screen` in `look.json`, 0,0 at the top left) |
| `mouse.left`, `right`, `middle` | each has `down` (held), `pressed` (went down since last time), `released` (went up since last time). A button let go outside the screen comes as `released` when the pointer returns (so that a drag does not stay unfinished) |
| `mouse.wheel` | how far it was rolled since last time. One notch is 1, up is positive. A touchpad sends many values smaller than 1 |
| `keys_held`, `held("A")` | keys that are down |
| `keys_pressed`, `pressed("Space")` | keys that went down since last time. Some may be up again already |
| `screen` | the size of the game screen |
| `text` | characters typed since last time. Composed characters (Korean, for example) arrive finished. Only for a game with `TEXT_INPUT` on |
| `composing` | what the character still being composed looks like now (`ㅅ`, `사`). Empty once it is finished, and that character arrives in `text` |
| `pads` | the gamepads. Places do not shift: when the first pad is pulled out the second stays `pads[1]`, and the empty place looks like a pad with nothing pressed until a newly connected pad takes it |
| `pads[n].held`, `held("PadA")` | buttons that are down |
| `pads[n].pressed`, `pressed("PadA")` | buttons that went down since last time |
| `pads[n].left`, `right` | the tilt of a stick `[x, y]`, -1–1. Right and down are positive. Near the centre (under 0.15) it is 0 |
| `pads[n].lt`, `rt` | how far a trigger is pressed, 0–1 |

**Input after a menu.** When a menu, the report box or a look back closes, the hook sees nothing pressed until everything that was held at that moment has been let go of (the Space that chose an item is not a jump). What is already held when the hook hears again counts as pressed then, too.

**A pause menu for the mouse.** Keys and pads open the `pause_menu`; who plays with the mouse alone needs a button for it. Draw one (`draw_hook.md`) and return a command when it is clicked. The rules then set `asked` to `true`, and `look.json` opens the menu: `"auto_menus": [{"if": "asked", "menu": "pause"}]`. The open menu pauses the game, and there the rules take it back: `fn paused(w: &mut W, _: &[Value]) { w.g.asked = false; }`. (Not in `systems`: that runs in the same tick as the command, before the window looks, and the menu would never open.) Like every menu that opens by itself, it takes keys and clicks after half a second.

**Typing.** A game that needs characters (a typing game, entering a name) has `const TEXT_INPUT: bool = true;`. The window then takes the operating system's text input (composition included) in the game window. Send the characters to the rules in a command (for example `{"type": "type", "text": "a"}`). The operating system does not show the character being composed, so send it in a command whenever it changes and draw it after the finished characters. Otherwise the person typing always sees one character less.

```rust
let mut out = Vec::new();
if !i.text.is_empty() { out.push(json!({"type": "type", "text": i.text})); }
if i.composing != w.g.composing { out.push(json!({"type": "compose", "text": i.composing})); }
```

With text input on, keys such as `W` and `A` are composed into characters while a composing keyboard layout is active, so take care when mixing it with moving by keys.

**Gamepads.** For buttons alone no hook is needed: write names such as `PadA` in the key lists of `look.json`. Read `pads` in the hook when the tilt of a stick is needed (analog movement, aiming).

Key names are those of `look.json` (input in `look_json.md`: letters, digits, arrow keys, symbol keys such as `Comma`, `Backspace`, `RightShift` …). To read here a key the window uses as its own shortcut (`F12`, `Escape`, `R`, `P`, `F11`, and with the developer tools on, `LeftBracket` for looking back), turn that shortcut off or move it in `window_keys` of `look.json`.

## 3. The rules

* **It returns commands only.** The hook only reads the world (`&W`) and returns a list of the game's commands. They pass `validate` and are recorded like any command, so replays and hashes stay right.
* **Send only on a change.** The hook is called every time ticks run. A command that "holds while the button is down" is sent only when it differs from what the world has now. Sent every time, it fills the recording with commands.
* **Keep no state outside the world.** The hook has no memory. Read what is needed from the world (`w`) and this input (`i`).
* **It runs together with the key table of `look.json`.** The table's commands go in first, the hook's after them. In a game with `TEXT_INPUT` it is the other way round: the Enter that sends an answer is also the Enter that finishes the last character, so the hook's characters have to go in first. A character typed after a key of the table was pressed comes in the next `text` (it is the first character of the next answer).
* **Clicks and key presses during a pause are dropped.** They do not run late when the game goes on.
* **An error does not stop the window.** If `input` panics the window says "input code error" and uses only the keys of `look.json`. At most 64 commands are taken at a time.

## 4. How it works

* Just before running ticks, the window sends `{"op": "input", "wid", "input": {...}}` to the rules. The answer is `{"cmds": [...]}`.
* Replayed inputs (`--inputs`), screenshots and the gateway (an AI's MCP tools) do not call the hook. They give commands directly.
* Core: `native/dive_core/src/input.rs`. Window: `input_hook` in `native/dive_play/src/window/time.rs`.
