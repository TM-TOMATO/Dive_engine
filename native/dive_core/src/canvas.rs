//! The draw hook's canvas (M3): what `Game::draw` paints on. A game that wants more than
//! look.json's vocabulary (tiles, boxes, circles, sprites) draws lines, polygons, text and
//! rotated pictures itself. Display only: `draw` gets the world read-only, so the rules,
//! recordings and hashes never depend on it. The canvas is a list of operations as JSON; the
//! window (dive_play/src/canvas.rs) asks for it with the serve op "draw" and paints it.
//!
//! Coordinates: world layers ("under": after the tiles, before look.json's entities; "over":
//! after them) use entity units and move with the camera. The "screen" layer uses game-screen
//! pixels (look.json "screen", top-left 0,0) for HUD-like drawing. Line widths and text sizes are
//! game-screen pixels on every layer. Colours: "#rrggbb" or "#rrggbbaa".

use serde_json::{json, Value};

/// More operations than this are dropped (a runaway loop must not freeze the window).
pub const MAX_OPS: usize = 20_000;

/// All the `rects`, `circles` and `sprites` of one draw together hold at most this many things.
pub const MAX_BATCH: usize = 200_000;

/// Pictures made by code: at most this many names, each at most this many pixels a side.
pub const MAX_PICTURES: usize = 16;
pub const MAX_PICTURE_SIDE: u32 = 512;

/// Pictures drawn into (`begin_picture`): at most this many names, each at most this many pixels a side.
pub const MAX_DRAWN_PICTURES: usize = 8;
pub const MAX_DRAWN_SIDE: u32 = 2048;

/// Shaders: at most this many names, each at most this many bytes of code.
pub const MAX_SHADERS: usize = 8;
pub const MAX_SHADER_CODE: usize = 16_000;

/// How what is drawn meets what is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// over it
    Normal,
    /// colours add (lights, glows, fire, lasers)
    Add,
    /// colours multiply: white changes nothing, black makes black (darkness, shadows, tinting)
    Multiply,
}

pub struct Canvas {
    ops: Vec<Value>,
    layer: &'static str,
    blend: Blend,
    /// the picture being drawn into
    into: Option<String>,
    shader: Option<(String, [f64; 4])>,
    /// pictures to draw into and shaders, as declared
    made: Vec<Value>,
    screen_shader: Option<Value>,
    batched: usize,
    camera: Option<[f64; 2]>,
    zoom: Option<f64>,
    pictures: Vec<Value>,
    /// the game screen in game-screen pixels (look.json "screen"), for the screen layer
    pub screen: [f64; 2],
}

/// A picture from the game folder, with the options `Canvas::sprite` takes.
#[derive(Clone, Debug)]
pub struct Sprite {
    image: String,
    frame: Option<(u32, [u32; 2])>,
    scale: f64,
    rotate: f64,
    flip_x: bool,
    tint: Option<String>,
    smooth: bool,
    size: Option<[f64; 2]>,
}

impl Sprite {
    /// A picture this draw made with `Canvas::picture` (or an earlier draw: the window keeps the
    /// last picture of each name).
    pub fn picture(name: &str) -> Sprite {
        Sprite::new(&format!("@{name}"))
    }
    /// `image`: a PNG path inside the game folder, as in look.json.
    pub fn new(image: &str) -> Sprite {
        Sprite { image: image.into(), frame: None, scale: 1.0, rotate: 0.0, flip_x: false, tint: None, smooth: false, size: None }
    }
    /// Cell `index` of a sheet of `size` pixel cells (left to right, top to bottom).
    pub fn frame(mut self, index: u32, size: [u32; 2]) -> Sprite {
        self.frame = Some((index, size));
        self
    }
    /// Times look.json "scale" (1.0: the picture's own pixels times that scale).
    pub fn scale(mut self, k: f64) -> Sprite {
        self.scale = k;
        self
    }
    /// Radians, clockwise on screen, about the centre.
    pub fn rotate(mut self, radians: f64) -> Sprite {
        self.rotate = radians;
        self
    }
    pub fn flip_x(mut self, on: bool) -> Sprite {
        self.flip_x = on;
        self
    }
    pub fn tint(mut self, colour: &str) -> Sprite {
        self.tint = Some(colour.into());
        self
    }
    pub fn smooth(mut self, on: bool) -> Sprite {
        self.smooth = on;
        self
    }
    /// Stretched to this width and height in the layer's own units (entity units in the world,
    /// game-screen pixels on the screen layer), instead of its pixels times `scale`: a picture
    /// over the whole screen is `.size(c.screen[0], c.screen[1])`. Not for `sprites`.
    pub fn size(mut self, w: f64, h: f64) -> Sprite {
        self.size = Some([w, h]);
        self
    }
}

fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Canvas {
    pub fn new(screen: [f64; 2]) -> Canvas {
        Canvas { ops: Vec::new(), layer: "over", blend: Blend::Normal, into: None, shader: None, made: Vec::new(), screen_shader: None, batched: 0, camera: None, zoom: None, pictures: Vec::new(), screen }
    }

    /// Additive drawing for what follows: colours add to what is already there (lights, glows,
    /// fire, lasers). `false` goes back to ordinary drawing.
    pub fn add_blend(&mut self, on: bool) -> &mut Canvas {
        self.blend(if on { Blend::Add } else { Blend::Normal })
    }

    /// How what follows meets what is already there.
    pub fn blend(&mut self, b: Blend) -> &mut Canvas {
        self.blend = b;
        self
    }

    /// What follows is drawn into the picture `name` (`w` x `h` pixels) and not on the screen,
    /// until `end_picture`. Draw the picture with `Sprite::picture(name)`. Inside, coordinates,
    /// line widths and text sizes are the picture's pixels (left-top 0,0), and a sprite's pixels
    /// are the picture's times its `scale`. `clear`: the colour the picture starts from each time
    /// ("#00000000": empty); None keeps what was drawn before (trails). For light and darkness,
    /// minimaps, mirrors, a scene to put a shader on.
    pub fn begin_picture(&mut self, name: &str, w: u32, h: u32, clear: Option<&str>, smooth: bool) {
        assert!(self.into.is_none(), "begin_picture {name:?} inside another picture");
        assert!(w >= 1 && h >= 1 && w <= MAX_DRAWN_SIDE && h <= MAX_DRAWN_SIDE, "picture {name:?}: 1 to {MAX_DRAWN_SIDE} pixels a side");
        assert!(name_ok(name), "picture name {name:?}: letters, digits, _ or -");
        let known = self.made.iter().any(|m| m["op"] == "target" && m["name"] == name);
        assert!(known || self.made.iter().filter(|m| m["op"] == "target").count() < MAX_DRAWN_PICTURES, "more than {MAX_DRAWN_PICTURES} pictures drawn into");
        if !known {
            // (drawing into it again goes on where the first left off)
            self.made.push(json!({"op": "target", "name": name, "w": w, "h": h, "clear": clear, "smooth": smooth}));
        }
        self.into = Some(name.into());
    }

    /// Back to drawing on the screen.
    pub fn end_picture(&mut self) {
        self.into = None;
    }

    /// A shader: what colour each pixel of a drawing gets, computed on the graphics card. `code`
    /// is WGSL with one function, `fn effect(p: Px) -> vec4<f32>`:
    ///   p.uv     where in the picture (0-1), for `pixel(uv)`: the picture's colour there
    ///   p.color  the drawing's colour (a sprite's tint, a shape's colour)
    ///   p.at     where on the game screen (0-1; inside a picture: where in that picture)
    ///   u.time   seconds of game time;  u.size  the game screen (or picture) in pixels
    ///   u.v      the four numbers given with `use_shader`
    /// Colours are premultiplied (red, green and blue already times alpha). What draws as usual:
    /// `return pixel(p.uv) * p.color;`. A mistake in the code is reported in the window, and
    /// the drawing is then made without the shader.
    pub fn shader(&mut self, name: &str, code: &str) {
        assert!(name_ok(name), "shader name {name:?}: letters, digits, _ or -");
        assert!(code.len() <= MAX_SHADER_CODE, "shader {name:?}: more than {MAX_SHADER_CODE} bytes");
        self.made.retain(|m| !(m["op"] == "shader" && m["name"] == name));
        assert!(self.made.iter().filter(|m| m["op"] == "shader").count() < MAX_SHADERS, "more than {MAX_SHADERS} shaders");
        self.made.push(json!({"op": "shader", "name": name, "code": code}));
    }

    /// What follows is drawn with the shader `name` (declared with `shader`), with `values` as its `u.v`.
    pub fn use_shader(&mut self, name: &str, values: [f64; 4]) -> &mut Canvas {
        self.shader = Some((name.into(), values));
        self
    }

    pub fn no_shader(&mut self) -> &mut Canvas {
        self.shader = None;
        self
    }

    /// The whole game screen (the world, the HUD, everything of the game) goes through the shader
    /// `name`: `pixel(p.uv)` is the screen as it would have been. For a screen that waves, a CRT,
    /// colour grading.
    pub fn screen_shader(&mut self, name: &str, values: [f64; 4]) {
        self.screen_shader = Some(json!({"op": "screen_shader", "name": name, "v": values}));
    }

    /// Put this world point at the centre of the game screen, instead of look.json's camera
    /// ("view": follow and bounds). Smoothing, look-ahead and rooms are the game's to compute.
    pub fn camera(&mut self, x: f64, y: f64) {
        self.camera = Some([x, y]);
    }

    /// Scale the world on screen (1.0: as look.json says; 2.0: twice as large). The HUD and the
    /// screen layer do not change.
    pub fn zoom(&mut self, k: f64) {
        self.zoom = Some(k);
    }

    /// A picture made by code: `rgba` is `w * h` pixels, four bytes each (red, green, blue,
    /// alpha), rows from the top. Draw it with `Sprite::picture(name)`. The window keeps the last
    /// picture of each name, so one that never changes can be sent now and then instead of every
    /// time. For light maps, fog, minimaps, generated textures.
    pub fn picture(&mut self, name: &str, w: u32, h: u32, rgba: &[u8], smooth: bool) {
        assert!(w >= 1 && h >= 1 && w <= MAX_PICTURE_SIDE && h <= MAX_PICTURE_SIDE, "picture {name:?}: 1 to {MAX_PICTURE_SIDE} pixels a side");
        assert!(rgba.len() == (w * h * 4) as usize, "picture {name:?}: {w}x{h} needs {} bytes, got {}", w * h * 4, rgba.len());
        assert!(name_ok(name), "picture name {name:?}: letters, digits, _ or -");
        self.pictures.retain(|p| p["name"] != name);
        assert!(self.pictures.len() < MAX_PICTURES, "more than {MAX_PICTURES} pictures");
        let mut hex = String::with_capacity(rgba.len() * 2);
        for b in rgba {
            hex.push(char::from_digit((b >> 4) as u32, 16).unwrap());
            hex.push(char::from_digit((b & 15) as u32, 16).unwrap());
        }
        self.pictures.push(json!({"op": "picture", "name": name, "w": w, "h": h, "px": hex, "smooth": smooth}));
    }

    /// Draw in the world, under look.json's entities (after the tiles).
    pub fn under(&mut self) -> &mut Canvas {
        self.layer = "under";
        self
    }
    /// Draw in the world, over look.json's entities (the default).
    pub fn over(&mut self) -> &mut Canvas {
        self.layer = "over";
        self
    }
    /// Draw in game-screen pixels, over the world and under look.json's HUD.
    pub fn on_screen(&mut self) -> &mut Canvas {
        self.layer = "screen";
        self
    }

    fn push(&mut self, mut op: Value) {
        if self.ops.len() < MAX_OPS {
            op["l"] = json!(self.layer);
            match self.blend {
                Blend::Normal => {}
                Blend::Add => op["b"] = json!("add"),
                Blend::Multiply => op["b"] = json!("multiply"),
            }
            if let Some(name) = &self.into {
                op["into"] = json!(name);
            }
            if let Some((name, v)) = &self.shader {
                op["s"] = json!(name);
                op["sv"] = json!(v);
            }
            self.ops.push(op);
        }
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, colour: &str) {
        self.push(json!({"op": "rect", "x": x, "y": y, "w": w, "h": h, "c": colour}));
    }
    pub fn rect_line(&mut self, x: f64, y: f64, w: f64, h: f64, width: f64, colour: &str) {
        self.push(json!({"op": "rect", "x": x, "y": y, "w": w, "h": h, "c": colour, "width": width}));
    }
    pub fn circle(&mut self, x: f64, y: f64, r: f64, colour: &str) {
        self.push(json!({"op": "circle", "x": x, "y": y, "r": r, "c": colour}));
    }
    pub fn circle_line(&mut self, x: f64, y: f64, r: f64, width: f64, colour: &str) {
        self.push(json!({"op": "circle", "x": x, "y": y, "r": r, "c": colour, "width": width}));
    }
    pub fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, width: f64, colour: &str) {
        self.push(json!({"op": "line", "pts": [[x0, y0], [x1, y1]], "c": colour, "width": width}));
    }
    /// A path through the points; `closed` joins the last to the first.
    pub fn polyline(&mut self, points: &[[f64; 2]], closed: bool, width: f64, colour: &str) {
        self.push(json!({"op": "line", "pts": points, "c": colour, "width": width, "closed": closed}));
    }
    /// A filled convex polygon.
    pub fn poly(&mut self, points: &[[f64; 2]], colour: &str) {
        self.push(json!({"op": "poly", "pts": points, "c": colour}));
    }
    /// Text centred on (x, y).
    pub fn text(&mut self, x: f64, y: f64, text: &str, size: f64, colour: &str) {
        self.push(json!({"op": "text", "x": x, "y": y, "text": text, "size": size, "c": colour}));
    }
    /// Text with its left-top corner at (x, y).
    pub fn text_left(&mut self, x: f64, y: f64, text: &str, size: f64, colour: &str) {
        self.push(json!({"op": "text", "x": x, "y": y, "text": text, "size": size, "c": colour, "left": true}));
    }
    // ---- many at once: one operation for thousands of things (far cheaper than one each) ----

    /// Filled rectangles `[x, y, w, h]`, all of one colour.
    pub fn rects(&mut self, items: &[[f64; 4]], colour: &str) {
        self.batch("rects", items.iter().flatten(), items.len(), json!({"c": colour}));
    }
    /// Filled circles `[x, y, r]`, all of one colour.
    pub fn circles(&mut self, items: &[[f64; 3]], colour: &str) {
        self.batch("circles", items.iter().flatten(), items.len(), json!({"c": colour}));
    }
    /// The same picture at many places: `[x, y, rotate, scale]` each (scale times the sprite's own).
    pub fn sprites(&mut self, items: &[[f64; 4]], s: &Sprite) {
        let mut op = json!({"image": s.image, "scale": s.scale, "flip_x": s.flip_x, "smooth": s.smooth});
        if let Some((i, size)) = s.frame {
            op["frame"] = json!(i);
            op["frame_size"] = json!(size);
        }
        if let Some(t) = &s.tint {
            op["tint"] = json!(t);
        }
        self.batch("sprites", items.iter().flatten(), items.len(), op);
    }

    fn batch<'a>(&mut self, name: &str, nums: impl Iterator<Item = &'a f64>, count: usize, mut op: Value) {
        if count == 0 {
            return;
        }
        let room = MAX_BATCH.saturating_sub(self.batched);
        let all: Vec<f64> = nums.copied().collect();
        let width = all.len() / count;
        let keep = count.min(room);
        if keep == 0 || self.ops.len() >= MAX_OPS {
            return;
        }
        self.batched += keep;
        op["op"] = json!(name);
        // numbers as one flat list: the cheapest thing to write and to read
        op["n"] = Value::Array(all[..keep * width].iter().map(|v| json!(*v as f32)).collect());
        self.push(op);
    }

    /// A picture centred on (x, y).
    pub fn sprite(&mut self, x: f64, y: f64, s: &Sprite) {
        let mut op = json!({"op": "sprite", "x": x, "y": y, "image": s.image, "scale": s.scale, "rotate": s.rotate,
                            "flip_x": s.flip_x, "smooth": s.smooth});
        if let Some((i, size)) = s.frame {
            op["frame"] = json!(i);
            op["frame_size"] = json!(size);
        }
        if let Some(t) = &s.tint {
            op["tint"] = json!(t);
        }
        if let Some(size) = s.size {
            op["size"] = json!(size);
        }
        self.push(op);
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
    /// The pictures first, then the pictures to draw into and the shaders, then the drawing, then
    /// the screen's shader and the camera.
    pub fn into_ops(self) -> Vec<Value> {
        let mut out = self.pictures;
        out.extend(self.made);
        out.extend(self.ops);
        out.extend(self.screen_shader);
        if self.camera.is_some() || self.zoom.is_some() {
            out.push(json!({"op": "camera", "at": self.camera, "zoom": self.zoom.unwrap_or(1.0)}));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_carry_their_layer_and_stop_at_the_limit() {
        let mut c = Canvas::new([960.0, 540.0]);
        c.under().rect(0.0, 0.0, 10.0, 10.0, "#ff0000");
        c.over().line(0.0, 0.0, 5.0, 5.0, 2.0, "#00ff00");
        c.on_screen().text(480.0, 20.0, "hi", 16.0, "#ffffff");
        c.sprite(1.0, 2.0, &Sprite::new("a.png").frame(3, [16, 16]).rotate(1.5).tint("#ffffff80"));
        let ops = c.into_ops();
        assert_eq!(ops.iter().map(|o| o["l"].as_str().unwrap()).collect::<Vec<_>>(), ["under", "over", "screen", "screen"]);
        assert_eq!(ops[3]["frame_size"], json!([16, 16]));
        let mut c = Canvas::new([1.0, 1.0]);
        for _ in 0..MAX_OPS + 50 {
            c.circle(0.0, 0.0, 1.0, "#000000");
        }
        assert_eq!(c.len(), MAX_OPS);
    }

    #[test]
    fn many_at_once() {
        let mut c = Canvas::new([960.0, 540.0]);
        c.rects(&[[0.0, 1.0, 2.0, 3.0], [4.0, 5.0, 6.0, 7.0]], "#ff0000");
        c.circles(&[[1.0, 2.0, 3.0]], "#00ff00");
        c.sprites(&[[1.0, 2.0, 0.5, 1.0]], &Sprite::new("a.png").frame(2, [8, 8]));
        c.rects(&[], "#ff0000");
        let ops = c.into_ops();
        assert_eq!(ops.len(), 3, "nothing for an empty list");
        assert_eq!(ops[0], json!({"op": "rects", "l": "over", "c": "#ff0000", "n": [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]}));
        assert_eq!((ops[1]["n"].as_array().unwrap().len(), ops[2]["frame"].clone()), (3, json!(2)));
        let mut c = Canvas::new([1.0, 1.0]);
        let lots = vec![[0.0, 0.0, 1.0]; MAX_BATCH + 5];
        c.circles(&lots, "#000000");
        c.circles(&lots, "#000000");
        let ops = c.into_ops();
        assert_eq!(ops[0]["n"].as_array().unwrap().len(), MAX_BATCH * 3);
        assert_eq!(ops.len(), 1, "past the limit: nothing more");
    }

    #[test]
    fn blend_camera_and_pictures() {
        let mut c = Canvas::new([960.0, 540.0]);
        c.rect(0.0, 0.0, 1.0, 1.0, "#ffffff");
        c.add_blend(true).circle(0.0, 0.0, 1.0, "#ff8000");
        c.add_blend(false);
        c.picture("glow", 2, 1, &[255, 0, 16, 255, 0, 0, 0, 0], true);
        c.picture("glow", 1, 1, &[1, 2, 3, 171], false); // the same name again: the last one
        c.sprite(0.0, 0.0, &Sprite::picture("glow"));
        c.camera(10.0, 20.0);
        c.zoom(1.5);
        let ops = c.into_ops();
        assert_eq!(ops[0], json!({"op": "picture", "name": "glow", "w": 1, "h": 1, "px": "010203ab", "smooth": false}));
        assert!(ops[1].get("b").is_none() && ops[2]["b"] == "add" && ops[3].get("b").is_none());
        assert_eq!(ops[3]["image"], "@glow");
        assert_eq!(ops[4], json!({"op": "camera", "at": [10.0, 20.0], "zoom": 1.5}));
        let bad = std::panic::catch_unwind(|| Canvas::new([1.0, 1.0]).picture("x", 2, 2, &[0; 4], false));
        assert!(bad.is_err(), "the wrong number of bytes");
    }

    #[test]
    fn pictures_drawn_into_blends_and_shaders_are_written() {
        let mut c = Canvas::new([320.0, 180.0]);
        c.shader("wave", "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv); }");
        c.begin_picture("light", 160, 90, Some("#000000"), true);
        c.add_blend(true).circle(10.0, 10.0, 5.0, "#ffffff");
        c.end_picture();
        c.on_screen().blend(Blend::Multiply);
        c.sprite(160.0, 90.0, &Sprite::picture("light").scale(2.0));
        c.blend(Blend::Normal).use_shader("wave", [1.0, 0.0, 0.0, 0.0]).rect(0.0, 0.0, 4.0, 4.0, "#ff0000");
        c.no_shader().rect(0.0, 0.0, 1.0, 1.0, "#ff0000");
        c.screen_shader("wave", [0.5, 0.0, 0.0, 0.0]);
        let ops = c.into_ops();
        assert_eq!(ops[0]["op"], "shader");
        assert_eq!(ops[1], json!({"op": "target", "name": "light", "w": 160, "h": 90, "clear": "#000000", "smooth": true}));
        assert_eq!((&ops[2]["into"], &ops[2]["b"]), (&json!("light"), &json!("add")));
        assert_eq!((&ops[3]["b"], &ops[3]["into"], &ops[3]["image"]), (&json!("multiply"), &Value::Null, &json!("@light")));
        assert_eq!((&ops[4]["s"], &ops[4]["sv"], &ops[4]["b"]), (&json!("wave"), &json!([1.0, 0.0, 0.0, 0.0]), &Value::Null));
        assert_eq!(ops[5]["s"], Value::Null);
        assert_eq!(ops[6], json!({"op": "screen_shader", "name": "wave", "v": [0.5, 0.0, 0.0, 0.0]}));
    }
}
