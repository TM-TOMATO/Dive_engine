# The draw hook: a game that draws for itself

English · [한국어](ko/draw_hook.md)

`look.json` draws with a fixed vocabulary: tiles, entities as rectangles, circles or pictures, the HUD, effects for events.
Anything else (lines, polygons, rotated pictures, text placed by hand) is drawn by the game's Rust code in the **draw hook**.
`look.json` stays in use; the hook draws only what it has to.

## 1. How to use it

Add two things to the game's `impl Game`.

```rust
const CUSTOM_DRAW: bool = true;

fn draw(w: &W, c: &mut dive_core::Canvas) {
    c.under();                                   // under look.json's entities (over the tiles)
    c.line(0.0, 0.0, 6400.0, 0.0, 1.0, "#141c30");
    c.over();                                    // over look.json's entities (the default)
    for id in w.ids_where(|e| e.alive && e.kind == Kind::Drone) {
        let e = w.get(id).unwrap();
        c.poly(&[[e.x as f64, e.y as f64 - 300.0], [e.x as f64 + 300.0, e.y as f64 + 300.0],
                 [e.x as f64 - 300.0, e.y as f64 + 300.0]], "#f87171");
    }
    c.on_screen();                               // pixels of the game screen (fixed, like the HUD)
    c.text(c.screen[0] / 2.0, 40.0, "text drawn by hand", 18.0, "#ffffff");
}
```

Example: `draw` in `native/games/swarm/src/lib.rs` (a floor grid, triangle drones that point where they fly, aiming dots).

## 2. The canvas

| Function | What it draws |
| :--- | :--- |
| `rect(x, y, w, h, colour)`, `rect_line(x, y, w, h, width, colour)` | a filled rectangle with its top left corner at (x, y), its outline only |
| `circle(x, y, r, colour)`, `circle_line(x, y, r, width, colour)` | a filled circle with its centre at (x, y), its outline only |
| `line(x0, y0, x1, y1, width, colour)`, `polyline(&points, closed, width, colour)` | a line, a line through several points (`closed`: `true` joins the last to the first) |
| `poly(&points, colour)` | a filled convex polygon |
| `text(x, y, text, size, colour)`, `text_left(x, y, text, size, colour)` | text with (x, y) at its centre, at its top left |
| `sprite(x, y, &sprite)` | a picture with its centre at (x, y): `Sprite::new("sprites/a.png")` with `.frame(cell, [w, h])`, `.scale(k)` (times the `scale` of `look.json`, which is 2 when not written), `.rotate(radians)`, `.flip_x(true)`, `.tint(colour)`, `.smooth(true)` |

Numbers are `f64` (only the cell and the size of `.frame`, and the sides of `picture` and `begin_picture` below, are whole numbers: `u32`), points are `[f64; 2]`, colours and texts are `&str`.

**Layers** (they apply to what is drawn after `under()`, `over()` or `on_screen()` is called)

| Layer | Coordinates | Order |
| :--- | :--- | :--- |
| `under` | units of entities. Moves with the camera | after the tiles, before the entities of `look.json` |
| `over` (default) | units of entities | after the entities of `look.json` |
| `on_screen` | pixels of the game screen (`screen` in `look.json`, 0,0 at the top left). `c.screen` is its size | after the world, before the HUD and effects |

* Line widths and text sizes are pixels of the game screen in every layer.
* Colours are `"#rrggbb"` or `"#rrggbbaa"`.
* **Text in two languages.** The window does not translate what is drawn here. `dive_core::lang::t("점수", "Score")` is the one of the two that the window speaks (Korean on a Korean system, English everywhere else), and `dive_core::lang::korean()` says which it is, for a sentence made with `format!`: `if dive_core::lang::korean() { format!("{n}번 남음") } else { format!("{n} left") }`. For drawing only. Rules never ask it: the same play would go differently on two PCs.
* The path of a picture must be inside the game folder.
* Up to 20,000 things are drawn at a time. The rest is dropped.
* Coordinates and sizes must be under 500 million (2^29). A shape with a larger value or one that is not a number (a division by zero) is left out alone, and the window says once what it left out.

### Additive blending, the camera, pictures made in code

| Function | What it does |
| :--- | :--- |
| `add_blend(true)` | what is drawn after it adds its colour (light, fire, lasers, afterglow). `add_blend(false)` turns it back |
| `camera(x, y)` | puts this world position at the centre of the game screen, in place of `view` in `look.json` (following, bounds). Smooth following, looking ahead and room-by-room switching are for the game to work out |
| `zoom(k)` | shows the world `k` times as large (0.05–20). The HUD and the `on_screen` layer stay as they are |
| `picture(name, w, h, rgba, smooth)` | a picture made in code. `rgba` is 4 bytes a pixel (red, green, blue, opacity), top row first. Up to 512 pixels a side and 16 names |
| `Sprite::picture(name)` | draws that picture with `sprite` (size, rotation and tint all work) |

```rust
c.picture("glow", 32, 32, &pixels, true);
c.add_blend(true);
c.sprite(x, y, &Sprite::picture("glow").scale(3.0).tint("#5aaaff50"));
c.add_blend(false);
if w.g.over { c.camera(px, py); c.zoom(1.5); }
```

* The window keeps the last picture of each name. Sending the same picture again does not make it again.
* Mouse coordinates and pointing at the screen follow the camera and zoom of the code.

### Drawing into a picture, multiply blending, shaders

| Function | What it does |
| :--- | :--- |
| `begin_picture(name, w, h, clear, smooth)` … `end_picture()` | what is drawn in between goes into the picture `name`, not onto the screen. Use it with `Sprite::picture(name)` |
| `blend(Blend::Multiply)` | what is drawn after it multiplies colours. White leaves things as they are, black makes black (darkness, shadows, tinting). There are also `Blend::Normal` and `Blend::Add` |
| `shader(name, code)` | defines a shader |
| `use_shader(name, [a, b, c, d])` … `no_shader()` | what is drawn in between is drawn with that shader. The four numbers are the shader's `u.v` |
| `screen_shader(name, [a, b, c, d])` | passes the whole game screen (world and HUD) through that shader |
| `Sprite::size(w, h)` | stretches the picture to that size in the layer's units. The whole screen is `.size(c.screen[0], c.screen[1])` |

**Drawing into a picture**
* Inside, coordinates, line widths and text sizes are pixels of that picture (0,0 at the top left). A picture (`sprite`) has its own pixels times its `.scale(k)`; the `scale` of `look.json` does not count here.
* `clear` is the colour it starts from each time (`Some("#00000000")` is an empty picture). With `None` what was drawn before stays (trails). Such a picture is not part of a save: after a restart, in another level and after a load it begins empty, so what has to be there then is drawn again from the state.
* Up to 2048 pixels a side and 8 names. A picture is drawn at most once a tick. On a slow computer several ticks pass between two drawings, and the first ticks of a level are often not drawn: what a picture that stays has to hold may not hang on one single tick.
* Blending and shaders work inside a picture too. A picture cannot be drawn into itself.

**A shader** is code that works out the colour of every pixel of what is drawn. It runs on the graphics card. Write a function `effect` in WGSL; constants and functions of your own may stand beside it.

```rust
c.shader("lost", "fn effect(p: Px) -> vec4<f32> {
    let c = pixel(p.uv);                                   // the picture's colour at that place
    let grey = dot(c.rgb, vec3<f32>(0.299, 0.587, 0.114));
    return vec4<f32>(mix(c.rgb, vec3<f32>(grey), u.v.x), c.a);
}");
c.screen_shader("lost", [0.85, 0.0, 0.0, 0.0]);
```

| Name | Meaning |
| :--- | :--- |
| `p.uv` | the place in the picture (0–1). `pixel(uv)` is the colour there |
| `p.color` | the colour of what is drawn (a picture's `tint`, a shape's colour) |
| `p.at` | the place in the game screen (0–1); when drawing into a picture, the place in that picture |
| `u.time` | game time in seconds. It stops during a pause |
| `u.size` | the size of the game screen (or the picture) in pixels |
| `u.v` | the four numbers given to `use_shader` |

* Colours are red, green and blue already multiplied by the opacity. Code that draws as usual is `return pixel(p.uv) * p.color;`. The numbers are the ones written in shapes, tints and pictures, and nothing converts them: 0.5 is `#808080`.
* If the code is wrong the window says what is wrong and draws that part without the shader. The game does not stop.
* Loops (`for`, `while`, `loop`) are not allowed: a loop that never ends stops the graphics card, and the engine cannot break it off. An effect that reads several times (a blur, an outline) is written out line by line. This does not apply to the game's Rust code.
* Up to 8 names, and 16,000 bytes of code.

**Darkness and light** (the end of Swarm's `draw`): draw lights additively into a picture that starts dark, then multiply that picture over the world.

```rust
c.begin_picture("light", 320, 180, Some("#9096b0"), true);
c.add_blend(true);
c.sprites(&lights, &Sprite::picture("glow").scale(7.0));
c.add_blend(false);
c.end_picture();
c.blend(Blend::Multiply);
c.sprite(aw / 2.0, ah / 2.0, &Sprite::picture("light").size(aw, ah));
c.blend(Blend::Normal);
```

### Very many things (bullets, particles, crowds)

A game with thousands of things uses two means.

**1. Drawing in batches.** Hand them over at once instead of one by one. For 10,000 things, one by one takes about 24 ms and a batch about 1.5 ms.

| Function | What is written for each |
| :--- | :--- |
| `rects(&[[x, y, w, h]], colour)` | filled rectangles |
| `circles(&[[x, y, r]], colour)` | many small dots: filled circles with 8 to 32 straight sides and no smoothed edge (one that is looked at closely is a `circle`) |
| `sprites(&[[x, y, rotation, scale]], &Sprite)` | many of the same picture |

One drawing may hold up to 200,000 things in batches altogether. The window skips what is off the screen.

**2. Leaving them out of the state sent every frame.** Name the kinds that are many in the game, as in `const MANY: &'static [&'static str] = &["bullet", "spark"];`. The window then does not receive those kinds every frame. For 10,000 things, about 6–10 ms becomes less than 0.1 ms.

* Those kinds cannot be drawn by `look.json`. Draw them in the draw hook.
* They are not in the developer tools' list of entities and cannot be pointed at on the screen.
* `count.<kind>` in `look.json` still counts them.
* They are all in recordings, hashes, saves and bug reports. Replays do not change. When an AI replays a report, these kinds are carried per frame only when a judging expression asks for them by name; if that is still too large, the answer is to narrow the span (`TOO_LARGE`).
* A hash (every second) and a keyframe (every 5 seconds) make the whole state, so with very many things that moment can be slow for an instant.

## 3. The rules

* **Read only.** `draw` cannot change the world (`&W`). So it has no effect on the game's rules, recordings or hashes.
* **Movement by `w.tick`.** It draws at most once a tick: on a slow computer several pass between two drawings. Work out what moves with time from `w.tick`. Ticks go on during the game's pause (a menu, the pause key); `w.paused` says whether it is paused. What has to stand still meanwhile is worked out from a number that `systems` in the rules counts up (`systems` is not called in paused ticks).
* **It shares the drawing with `look.json`.** In a game with the hook, `look.json` draws only the kinds written in its `kinds`. Kinds not written there are for the hook. (A game without the hook draws unwritten kinds as grey rectangles, as before.)
* **A change shows at once.** Drawing code is rebuilt like rule code and applied to the open window.
* **An error does not stop the window.** If `draw` panics, or draws something the window does not know, the window says "drawing code error". Meanwhile it draws from `look.json` alone, and unwritten kinds show as grey rectangles. The game does not stop.

## 4. How it works

* Whenever the tick changes, the window sends `{"op": "draw", "wid", "screen": [w, h]}` to the rules. The answer is a list of drawing commands (JSON).
* It takes the same road whether the rules run in the window's process (`<game>-play`) or apart from it (the development window).
* Core: `native/dive_core/src/canvas.rs`. Window: `native/dive_play/src/canvas.rs`.
* The gateway (the MCP tools an AI uses) does not call drawing. A headless run pays nothing for it.
