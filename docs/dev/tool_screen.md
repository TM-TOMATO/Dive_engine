# Tool screens: developer tools the game draws itself

English · [한국어](ko/tool_screen.md)

A tool that parts (values, tables, buttons) cannot make is drawn by the game: a map, a graph, a path, a grid of tiles to paint. Put a screen in a tab of the developer tools, and the rules' code draws it and turns the mouse on it into commands. It is the draw hook (`draw_hook.md`) and the input hook (`input_hook.md`) of the game's screen, used in the tools.

Samples: a new game's "Map" tab (`devtools/templates/rust_game/lib.rs`: `tool_draw`, `tool_input`), Swarm's map tab (`games/swarm/look.json`, `native/games/swarm/src/lib.rs`), and for tile games the map tabs of Tilerun and Delve (`native/games/tilerun/src/dev.rs`, `native/games/delve/src/dev.rs`: `draw`, `input`).

A wide screen such as a map can be taken out with "New window" on the tab line and kept beside the game; the screen grows with that window's width.

## 1. Put a screen in a tab (`look.json`)

```json
"tabs": [{"name": "Map", "parts": [
  {"part": "select", "label": "Enemy to place", "name": "kind", "choices": ["drone", "brute"]},
  {"part": "screen", "name": "map", "size": [320, 180]}
]}]
```

* `name`: the screen's name (letters, digits, underscores). The rules' code knows which screen it is by this name.
* `size`: the screen's size **in its own units** (default `[320, 180]`, each 16 to 2048). It scales as a whole to the tools' width (inside a `row`, beside other parts, it never grows past its written size). Drawing and mouse positions are always in these units.

## 2. The rules draw (`Game::tool_draw`)

```rust
fn tool_draw(w: &W, t: &dive_core::Tool, c: &mut dive_core::Canvas) {
    if t.name != "map" {
        return;
    }
    c.rect(0.0, 0.0, t.size[0], t.size[1], "#0b0f1c");
    let k = t.size[0] / WIDE as f64;   // WIDE: the world's width (in entity units)
    for id in w.ids_where(|e| e.alive) {
        let e = w.get(id).unwrap();
        c.circle(e.x as f64 * k, e.y as f64 * k, 3.0, "#e0556a");
        if t.selected == Some(id) {
            c.circle_line(e.x as f64 * k, e.y as f64 * k, 6.0, 1.5, "#fbbf24");
        }
    }
}
```

What `Tool` tells:

| | |
| :--- | :--- |
| `t.name`, `t.size` | which screen, and its size |
| `t.input.mouse` | the mouse on the screen (`x`, `y`, the buttons `left`/`right`/`middle` with `down`/`pressed`/`released`, `wheel` where one notch is 1). `None` outside the screen. A drag begun on the screen goes on outside it |
| `t.from` | where the mouse was a frame before, or where the button went down since: a quick hand goes over more than one cell in between (`TileMap::passed`, 3.1) |
| `t.input.keys_held`, `keys_pressed` | keys while the mouse is over the screen. Empty while a text or number is being typed somewhere, and while looking back |
| `t.values`, `t.text("kind")`, `t.number("n")`, `t.on("god")` | the values of parts of the same tab that have a `name`. Keep a tool's settings (which brush, what size) as parts and read them here |
| `t.selected` | the id of the entity picked in the tools; `None` if none |
| `t.stroke()` | the cells painted in the drag that is going on (3.1) |

* The canvas is the game screen's (`rect`, `circle`, `line`, `poly`, `text`, `sprite`, and the calls that draw many at once). Layers and the camera mean nothing here.
* Not used: shaders, pasted images (`begin_picture`), images made by code (`picture`). If there are any, the rest is drawn and a line under the screen says so.
* It only reads. It is called again when the moment, the mouse or the tab's values change. Draw a highlight under the mouse from `t.input.mouse`.
* While looking back, that moment is drawn.

**A tile game's map: `dive_core::TileMap`.** It fits the whole level into the screen and tells which cell the mouse is over. A line of text (14 high) is left above the map.

```rust
let m = dive_core::TileMap::new(&w.scene, TILE, t);          // TILE: one cell in entity units
m.tiles(&w.scene, c, |ch| if ch == b'#' { "#6b5a48" } else { "#1a2038" });   // a colour per letter
m.thing(c, e.b.rect(), "#e0556a", t.selected == Some(e.id));   // one entity (the picked one framed)
if let Some(tile) = m.hover(t) {
    m.mark(c, tile, "#ffffff");
    m.words(c, "click: place a walker", "#c8d0e8");
}
```

`m.nearest(t, things)` is the id of the thing under the mouse: the topmost where they overlap, the nearest where there is none. Use it to pick with the right button. Pass the things **in drawing order** (the later drawn is on top). Drawing what stays in place and is large (the exit, a flag) first and the player last hides nothing.

## 3. The mouse as commands (`Game::tool_input`)

```rust
fn tool_input(w: &W, t: &dive_core::Tool) -> Vec<Value> {
    let Some(p) = t.input.mouse.filter(|_| t.name == "map") else { return Vec::new() };
    if p.left.pressed {
        return vec![json!({"type": "dev_spawn_at", "kind": t.text("kind"), "x": to_world(p.x), "y": to_world(p.y)})];
    }
    if p.right.pressed {
        return nearest(w, p).map(dive_core::Tool::select).into_iter().collect();
    }
    Vec::new()
}
```

* What is returned are **commands of the rules**. Like any command they are checked, go in on the next tick and are recorded in reports. List their names in `DEV_COMMANDS` (`making_a_game.md`, "Developer commands"). If the rules refuse one, the reason shows under the screen.
* `Tool::select(id)` is not a command but a word to the tools: that entity becomes the picked one (shown in the entity list; `"$selected"` in the tab's commands is its id).
* A screen that answers the wheel owns it: the tab does not scroll meanwhile. A wheel that is not answered scrolls the tab as anywhere. After a click on the screen the keyboard stays in the developer window (the code may use keys); after other parts it returns to the game.
* It is called only while a button is down or changes, when the wheel turns, or when a key goes down over the screen: not when the mouse merely passes. A tool that paints while dragging sends a command only where the state differs (otherwise the recording grows every frame). At most 64 at once (changes of the level's file, 3.1: 1024).
* It only reads. Only commands change the world.

## 3.1 Changing the level's file (`Tool::tile`, `Tool::shift`, `Tool::level`, `Tool::undo`)

Commands change only that play. To **keep** a map or a placement **in the game**, change the level's file. When `tool_input` returns one of the following instead of a command, the window rewrites the file of the level being played and starts the level over.

```rust
if p.left.down {
    return m.passed(t).into_iter().map(|at| dive_core::Tool::tile(at, '#')).collect();      // those cells' letter
}
```

`m.passed(t)` is the cells the mouse has gone over since the frame before. With `m.hover(t)`, the one it is on now, a quick hand leaves holes.

| | |
| :--- | :--- |
| `Tool::tile((tx, ty), letter)` | that cell of the level file becomes that letter: a tile, or a letter that places an entity (`P`, `c`) |
| `Tool::shift((ax, ay), (bx, by))` | moves what is in one cell to another (its values in the header's `props` go with it). For what there must be exactly one of (the player) |
| `Tool::level(text)` | the whole level file becomes this text. For games whose levels are not tile maps (`.json` levels) |
| `Tool::undo()` | takes back the last edit made with the tools. A tab's button can do it too: `{"part": "button", "label": "Undo", "command": {"tool": "undo"}}` |

* **Collected while dragging, written once when the button is let go.** The cells painted in one drag are one edit, and undo takes that edit back whole. Read the cells being painted with `t.stroke()` to draw them ahead (`TileMap::tiles` does so by itself). A whole text (`Tool::level`) takes the place of everything the drag asked for before it: a drag that builds a level up goes on from `t.pending[0]["text"]`. If another level begins during the drag, nothing is saved and a notice says so.
* Before writing, the rules are asked whether they can start that level. If not (the player was erased) the file stays as it is and the reason shows under the screen. If nothing would change, nothing happens.
* The header, empty lines and line endings are kept. Short lines are filled with the empty letter. Only moving a thing that has values in `props`, or painting over it (its values are taken out then), writes the header anew: the rest of it says the same, but the keys are sorted and laid out by the engine.
* No edits while looking back, replaying a report or writing one (the report is of the moment on the screen, and an edited level begins at its start).
* What is played has to be what the level's file holds. After loading a save of a level that lies in another folder, or one from before the level was edited, edits are refused, with the reason, until the level is started again (an undo still works).
* When an AI or an editor has only just written that file, painted cells go into its new text. Moving a thing (`Tool::shift`) and a whole text (`Tool::level`) are refused until the level has begun again, a moment later.
* An edit is a line by "the maker" in the shared work log, as is a value tuned with a slider. The AI sees what you did by hand in `recent_work`. If you undo what an AI changed, a level that you edited while it worked stays as your last edit left it.
* An undo is refused if the level file was changed elsewhere since the edit.

## 4. Good to know

* **Commands pile up while stopped.** The developer tools' "Pause" stops ticks, so commands made by clicking the screen meanwhile go in on "One tick" or "Resume". A tool that must send commands while the game stands still uses the game's own pause: there ticks pass and `Game::paused(w, commands)` gets the commands. Write `const COMMANDS_IN_PAUSE: bool = true;` in the rules too (without it the tools' commands go in after the pause ends). Level edits (3.1) are not commands and do not wait.
* It is called while looking back too, but commands do not go in, and a line under the screen says so. `Tool::select` works: it picks what was there at that moment.
* If the code fails (a panic) the reason shows under that screen; the world and the other tabs go on.
* An exported game has no developer tools, so this code is never called there.
* A game that needs a level editor makes its own this way: draw the grid and write the clicked cell to the level's file with 3.1. The engine has no general level editor, only the way in that a game's tools use.

## 5. In tests

Rules only: send the server `{"op": "tool_draw", "wid", "tool": {"name", "size", "input", "values", "selected"}}` and `{"op": "tool_input", ...}` (the tests in `native/games/swarm/src/lib.rs`). Inside a rules crate, make one with `Tool::from_json` and call directly (`native/games/delve/tests/dev.rs`).

With the window: a scripted line `{"t": "do_tool", "tab": "Map", "part": "map", "click": [80, 50], "button": "left"}` (`tests/test_own.py`; painting a level in `tests/test_new_game.py`; every button of three games in `tests/test_tool_tabs.py`).
