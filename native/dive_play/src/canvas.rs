//! The window's side of the draw hook: the operations a game's `Game::draw` put on its canvas
//! (dive_core::canvas), parsed once per tick and painted every frame.

use serde::Deserialize;
use serde_json::Value;

use crate::expr::Color;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Under,
    Over,
    Screen,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Shape {
    Rect { x: f32, y: f32, w: f32, h: f32, c: Color, width: Option<f32> },
    Circle { x: f32, y: f32, r: f32, c: Color, width: Option<f32> },
    Line { pts: Vec<[f32; 2]>, c: Color, width: f32, #[serde(default)] closed: bool },
    Poly { pts: Vec<[f32; 2]>, c: Color },
    Text { x: f32, y: f32, text: String, size: f32, c: Color, #[serde(default)] left: bool },
    Sprite {
        x: f32, y: f32, image: String, frame: Option<u32>, frame_size: Option<[u32; 2]>,
        #[serde(default = "one")] scale: f32, #[serde(default)] rotate: f32, #[serde(default)] flip_x: bool,
        tint: Option<Color>, #[serde(default)] smooth: bool,
        /// width and height in the layer's units, instead of the picture's pixels times the scale
        size: Option<[f32; 2]>,
    },
    /// many at once: `n` is a flat list, 4 numbers a rectangle (x, y, w, h)
    Rects { c: Color, n: Vec<f32> },
    /// 3 numbers a circle (x, y, r)
    Circles { c: Color, n: Vec<f32> },
    /// 4 numbers a picture (x, y, rotate, scale)
    Sprites {
        image: String, frame: Option<u32>, frame_size: Option<[u32; 2]>, #[serde(default = "one")] scale: f32,
        #[serde(default)] flip_x: bool, tint: Option<Color>, #[serde(default)] smooth: bool, n: Vec<f32>,
    },
}

fn one() -> f32 {
    1.0
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Multiply,
}

/// The camera a game's draw code asks for: the world point at the screen's centre, and a zoom.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub at: Option<[f32; 2]>,
    #[serde(default = "one")]
    pub zoom: f32,
}

/// A picture made by the game's draw code.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub name: String,
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
    pub smooth: bool,
}

/// What one `Game::draw` asked for.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    pub ops: Vec<Op>,
    pub camera: Option<Camera>,
    pub pictures: Vec<Picture>,
    /// pictures to draw into, in the order they are drawn
    pub targets: Vec<Target>,
    /// shaders: name, code
    pub shaders: Vec<(String, String)>,
    /// the shader the whole game screen goes through, with its numbers
    pub screen_shader: Option<(String, [f32; 4])>,
    /// what was left out because a number of it was none, or far beyond any place ("circle x"):
    /// a thing thrown out of the world, a direction from nowhere to nowhere
    pub left_out: std::collections::BTreeSet<String>,
}

/// As far as the core lets things be (dive_core::physics::FAR): a long level in sub-pixels is past a million.
const FAR: f32 = (1u32 << 29) as f32;

/// A picture the game's draw code draws into.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub w: u32,
    pub h: u32,
    /// the colour it starts from each time; None: what was drawn before stays
    pub clear: Option<Color>,
    #[serde(default)]
    pub smooth: bool,
}

fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn picture(o: &Value) -> Result<Picture, String> {
    let name = o["name"].as_str().filter(|n| !n.is_empty() && n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .ok_or("a picture needs a name of letters, digits, _ or -")?;
    let side = |k: &str| o[k].as_u64().filter(|v| (1..=512).contains(v)).map(|v| v as usize).ok_or(format!("picture {name:?}: {k} must be 1 to 512"));
    let (w, h) = (side("w")?, side("h")?);
    let px = o["px"].as_str().filter(|p| p.len() == w * h * 8 && p.is_ascii()).ok_or(format!("picture {name:?}: px must be {} hex digits", w * h * 8))?;
    if !px.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("picture {name:?}: px is not hex"));
    }
    let rgba = (0..w * h * 4).map(|i| u8::from_str_radix(&px[i * 2..i * 2 + 2], 16).map_err(|_| format!("picture {name:?}: px is not hex")))
        .collect::<Result<Vec<u8>, String>>()?;
    Ok(Picture { name: name.to_string(), size: [w, h], rgba, smooth: o["smooth"] == Value::Bool(true) })
}

#[derive(Deserialize, Clone, Debug)]
pub struct Op {
    pub l: Layer,
    #[serde(default)]
    pub b: Blend,
    /// the picture this is drawn into, not on the screen
    #[serde(default)]
    pub into: Option<String>,
    /// the shader it is drawn with, and its numbers
    #[serde(default)]
    pub s: Option<String>,
    #[serde(default)]
    pub sv: [f32; 4],
    #[serde(flatten)]
    pub shape: Shape,
}

/// The serve "draw" answer's ops; the first bad one is named (the game's draw code has a mistake).
/// One whose numbers cannot be drawn is left out and the rest is drawn (`Drawing::left_out`): that
/// comes and goes with the play, and one thing far away must not take the others' pictures away.
pub fn parse(ops: &Value) -> Result<Drawing, String> {
    parse_owned(ops.clone())
}

/// `parse` without a copy (the window, every tick).
pub fn parse_owned(ops: Value) -> Result<Drawing, String> {
    let Value::Array(list) = ops else { return Err("draw: no ops".into()) };
    let mut d = Drawing::default();
    let out = &mut d.ops;
    for (i, o) in list.into_iter().enumerate() {
        let o = &o;
        let name = o["op"].as_str();
        // (a number the code could not work out, NaN or infinite, arrives as null)
        let odd = |(k, v): &(&String, &Value)| !matches!(k.as_str(), "n" | "into" | "s" | "tint" | "frame" | "frame_size" | "clear") && !(name == Some("camera") && *k == "at" && v.is_null()) && !sane(v);
        if let (Some(name), Some((k, _))) = (name, o.as_object().into_iter().flatten().find(odd)) {
            d.left_out.insert(format!("{name} {k}"));
            continue;
        }
        match name {
            Some("camera") => {
                let c: Camera = serde_json::from_value(o.clone()).map_err(|e| format!("draw: op {i} {o}: {e}"))?;
                if c.zoom <= 0.0 {
                    d.left_out.insert("camera zoom".into());
                    continue;
                }
                d.camera = Some(Camera { zoom: c.zoom.clamp(0.05, 20.0), ..c });
                continue;
            }
            Some("picture") => {
                d.pictures.push(picture(o).map_err(|e| format!("draw: op {i}: {e}"))?);
                continue;
            }
            Some("target") => {
                let t: Target = serde_json::from_value(o.clone()).map_err(|e| format!("draw: op {i} {o}: {e}"))?;
                if !name_ok(&t.name) || !(1..=2048).contains(&t.w) || !(1..=2048).contains(&t.h) || d.targets.len() >= 8 {
                    return Err(format!("draw: a picture to draw into needs a name of letters, digits, _ or -, and 1 to 2048 pixels a side; 8 at most ({})", short(o)));
                }
                d.targets.retain(|x| x.name != t.name);
                d.targets.push(t);
                continue;
            }
            Some("shader") => {
                let (name, code) = (o["name"].as_str().unwrap_or(""), o["code"].as_str().unwrap_or(""));
                if !name_ok(name) || code.is_empty() || code.len() > 16_000 || d.shaders.len() >= 8 {
                    return Err(format!("draw: a shader needs a name of letters, digits, _ or -, and code of at most 16000 bytes; 8 at most ({})", short(o)));
                }
                d.shaders.retain(|x| x.0 != name);
                d.shaders.push((name.into(), code.into()));
                continue;
            }
            Some("screen_shader") => {
                let v: [f32; 4] = serde_json::from_value(o["v"].clone()).ok().filter(|v: &[f32; 4]| v.iter().all(|f| f.is_finite()))
                    .ok_or(format!("draw: the screen's shader needs four numbers ({})", short(o)))?;
                d.screen_shader = Some((o["name"].as_str().unwrap_or("").to_string(), v));
                continue;
            }
            _ => {}
        }
        let mut op = Op::deserialize(o).or_else(|e| without_nulls(o).ok_or_else(|| format!("draw: op {i} {}: {e}", short(o))))?;
        let width = match &mut op.shape {
            Shape::Rects { n, .. } | Shape::Sprites { n, .. } => Some((4, n)),
            Shape::Circles { n, .. } => Some((3, n)),
            _ => None,
        };
        if let Some((k, n)) = width {
            if n.len() % k != 0 {
                return Err(format!("draw: op {i}: \"n\" must be numbers, {k} for each thing"));
            }
            let near = |v: &f32| v.abs() <= FAR; // (not so for a NaN either)
            if !n.iter().all(near) {
                *n = n.chunks_exact(k).filter(|one| one.iter().all(near)).flatten().copied().collect();
                d.left_out.insert(format!("{} n", name.unwrap_or("?")));
            }
        }
        let bad_image = matches!(&op.shape, Shape::Sprite { image, .. } | Shape::Sprites { image, .. }
            if !image.starts_with('@') && !crate::look::inside_folder(image));
        if bad_image {
            return Err(format!("draw: op {i}: the image must be a path inside the game folder"));
        }
        if op.into.as_ref().is_some_and(|n| !d.targets.iter().any(|t| &t.name == n)) {
            return Err(format!("draw: op {i} is drawn into a picture that was not begun: {:?}", op.into));
        }
        out.push(op);
    }
    let known = |n: &String| d.shaders.iter().any(|s| &s.0 == n);
    if let Some(n) = d.ops.iter().filter_map(|o| o.s.as_ref()).chain(d.screen_shader.as_ref().map(|s| &s.0)).find(|n| !known(n)) {
        return Err(format!("draw: the shader {n:?} was not declared (Canvas::shader)"));
    }
    Ok(d)
}

/// Numbers a draw operation may carry (positions in world units, sizes, angles): there, and not absurd.
fn sane(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|f| f.abs() <= FAR as f64),
        Value::Array(a) => a.iter().all(sane),
        Value::Null => false,
        _ => true,
    }
}

/// Many at once with a number among them that is none (null): read with one too far away in its
/// place, so that only the thing it belongs to is left out.
fn without_nulls(o: &Value) -> Option<Op> {
    let mut o = o.clone();
    for v in o.get_mut("n")?.as_array_mut()?.iter_mut().filter(|v| v.is_null()) {
        *v = Value::from(f64::MAX);
    }
    Op::deserialize(&o).ok()
}

/// An operation for an error message, without a long list of numbers.
fn short(o: &Value) -> String {
    let t = o.to_string();
    if t.len() > 300 { format!("{}...", t.chars().take(300).collect::<String>()) } else { t }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_core::canvas::{Canvas, Sprite};

    #[test]
    fn what_the_core_canvas_writes_is_what_the_window_reads() {
        let mut c = Canvas::new([960.0, 540.0]);
        c.under().rect(0.0, 0.0, 10.0, 10.0, "#ff0000");
        c.rect_line(0.0, 0.0, 10.0, 10.0, 2.0, "#ff0000");
        c.over().circle(1.0, 2.0, 3.0, "#00ff0080");
        c.circle_line(1.0, 2.0, 3.0, 1.0, "#00ff00");
        c.line(0.0, 0.0, 5.0, 5.0, 2.0, "#00ff00");
        c.polyline(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], true, 1.0, "#ffffff");
        c.poly(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], "#ffffff");
        c.on_screen().text(480.0, 20.0, "hi", 16.0, "#ffffff");
        c.text_left(4.0, 4.0, "hi", 12.0, "#ffffff");
        c.sprite(1.0, 2.0, &Sprite::new("a.png").frame(3, [16, 16]).rotate(1.5).tint("#ffffff80").flip_x(true));
        c.sprite(1.0, 2.0, &Sprite::new("b.png").scale(2.0).smooth(true));
        let ops = parse(&Value::Array(c.into_ops())).unwrap().ops;
        assert_eq!(ops.len(), 11);
        assert_eq!(ops[0].l, Layer::Under);
        assert!(matches!(ops[1].shape, Shape::Rect { width: Some(w), .. } if w == 2.0));
        assert!(matches!(ops[5].shape, Shape::Line { closed: true, .. }));
        assert!(matches!(&ops[9].shape, Shape::Sprite { frame: Some(3), flip_x: true, .. }));
    }

    #[test]
    fn blend_camera_and_pictures_arrive() {
        let mut c = Canvas::new([960.0, 540.0]);
        c.picture("glow", 2, 1, &[255, 0, 16, 255, 0, 0, 0, 7], true);
        c.add_blend(true).sprite(1.0, 2.0, &Sprite::picture("glow"));
        c.add_blend(false).circle(0.0, 0.0, 1.0, "#ffffff");
        c.camera(10.0, 20.0);
        c.zoom(100.0);
        let d = parse(&Value::Array(c.into_ops())).unwrap();
        assert_eq!(d.pictures, vec![Picture { name: "glow".into(), size: [2, 1], rgba: vec![255, 0, 16, 255, 0, 0, 0, 7], smooth: true }]);
        assert_eq!((d.ops[0].b, d.ops[1].b), (Blend::Add, Blend::Normal));
        assert_eq!(d.camera, Some(Camera { at: Some([10.0, 20.0]), zoom: 20.0 }), "the zoom is kept within 0.05 to 20");
        let mut c = Canvas::new([1.0, 1.0]);
        c.zoom(2.0);
        assert_eq!(parse(&Value::Array(c.into_ops())).unwrap().camera, Some(Camera { at: None, zoom: 2.0 }));
        let bad = serde_json::json!([{"op": "picture", "name": "a", "w": 1, "h": 1, "px": "zz"}]);
        assert!(parse(&bad).unwrap_err().contains("hex digits"));
        let long = parse(&serde_json::json!([{"l": "over", "op": "circle", "x": 40_000_000, "y": 3, "r": 256, "c": "#fff000"}])).unwrap();
        assert!(long.ops.len() == 1 && long.left_out.is_empty(), "ten thousand tiles to the right");
        let out = serde_json::json!([{"op": "sprites", "l": "over", "image": "/x.png", "n": []}]);
        assert!(parse(&out).unwrap_err().contains("inside the game folder"));
    }

    #[test]
    fn a_number_that_is_none_takes_only_its_own_thing_from_the_picture() {
        let nan = f64::NAN;
        let mut c = Canvas::new([960.0, 540.0]);
        c.rect(0.0, 0.0, 1.0, 1.0, "#ffffff");
        c.circle(nan, 0.0, 1.0, "#ffffff");
        c.rect_line(0.0, 0.0, 1.0, 1.0, nan, "#ffffff");
        c.polyline(&[[0.0, 0.0], [1.0 / 0.0, 0.0]], false, 1.0, "#ffffff");
        c.text(1e300, 0.0, "far", 12.0, "#ffffff");
        c.circles(&[[1.0, 2.0, 3.0], [nan, 2.0, 3.0], [4.0, 5.0, 6.0]], "#ffffff");
        c.rects(&[[0.0, 0.0, 1.0, 1.0], [1e30, 0.0, 1.0, 1.0]], "#ffffff");
        c.use_shader("wave", [nan, 0.0, 0.0, 0.0]).rect(0.0, 0.0, 1.0, 1.0, "#ffffff");
        c.camera(nan, 0.0);
        let d = parse(&Value::Array(c.into_ops())).unwrap();
        assert_eq!(d.ops.len(), 3, "the first box, the two circles and the box that is somewhere");
        assert!(matches!(&d.ops[1].shape, Shape::Circles { n, .. } if n == &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
        assert!(matches!(&d.ops[2].shape, Shape::Rects { n, .. } if n.len() == 4));
        assert_eq!(d.camera, None, "look.json's camera then");
        let left: Vec<&str> = d.left_out.iter().map(String::as_str).collect();
        assert_eq!(left, ["camera at", "circle x", "circles n", "line pts", "rect sv", "rect width", "rects n", "text x"]);
        let d = parse(&serde_json::json!([{"op": "camera", "at": null, "zoom": 0}, {"op": "camera", "at": null, "zoom": 2}])).unwrap();
        assert_eq!((d.camera.map(|c| c.zoom), d.left_out.len()), (Some(2.0), 1));
        // a mistake in the code, not in a number, is still told
        assert!(parse(&serde_json::json!([{"op": "camera", "at": "here"}])).unwrap_err().contains("camera"));
        assert!(parse(&serde_json::json!([{"op": "circles", "l": "over", "c": "red", "n": [null, 1, 2]}])).unwrap_err().contains("#rrggbb"));
    }

    #[test]
    fn pictures_drawn_into_blends_and_shaders_arrive() {
        use dive_core::canvas::Blend as B;
        let mut c = Canvas::new([320.0, 180.0]);
        c.shader("wave", "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv); }");
        c.begin_picture("light", 160, 90, Some("#000000"), true);
        c.add_blend(true).circle(10.0, 10.0, 5.0, "#ffffff");
        c.end_picture();
        c.on_screen().blend(B::Multiply).sprite(160.0, 90.0, &Sprite::picture("light").scale(2.0));
        c.blend(B::Normal).use_shader("wave", [1.0, 2.0, 3.0, 4.0]).rect(0.0, 0.0, 4.0, 4.0, "#ff0000");
        c.screen_shader("wave", [0.5, 0.0, 0.0, 0.0]);
        let d = parse(&Value::Array(c.into_ops())).unwrap();
        assert_eq!(d.targets, vec![Target { name: "light".into(), w: 160, h: 90, clear: Some(Color([0, 0, 0, 255])), smooth: true }]);
        assert_eq!(d.shaders.len(), 1);
        assert_eq!((d.ops[0].into.as_deref(), d.ops[0].b), (Some("light"), Blend::Add));
        assert_eq!((d.ops[1].into.as_deref(), d.ops[1].b), (None, Blend::Multiply));
        assert_eq!((d.ops[2].s.as_deref(), d.ops[2].sv), (Some("wave"), [1.0, 2.0, 3.0, 4.0]));
        assert_eq!(d.screen_shader, Some(("wave".into(), [0.5, 0.0, 0.0, 0.0])));
        let no = serde_json::json!([{"op": "rect", "l": "over", "into": "x", "x": 0, "y": 0, "w": 1, "h": 1, "c": "#ffffff"}]);
        assert!(parse(&no).unwrap_err().contains("not begun"));
        let no = serde_json::json!([{"op": "rect", "l": "over", "s": "x", "x": 0, "y": 0, "w": 1, "h": 1, "c": "#ffffff"}]);
        assert!(parse(&no).unwrap_err().contains("not declared"));
        let big = serde_json::json!([{"op": "target", "name": "a", "w": 4096, "h": 1}]);
        assert!(parse(&big).unwrap_err().contains("2048"));
    }

    #[test]
    fn many_at_once_arrive() {
        let mut c = Canvas::new([960.0, 540.0]);
        c.rects(&[[0.0, 1.0, 2.0, 3.0], [4.0, 5.0, 6.0, 7.0]], "#ff0000");
        c.add_blend(true).circles(&[[1.0, 2.0, 3.0]], "#00ff00");
        c.sprites(&[[1.0, 2.0, 0.5, 1.0]], &Sprite::picture("glow").scale(2.0));
        let ops = parse(&Value::Array(c.into_ops())).unwrap().ops;
        assert!(matches!(&ops[0].shape, Shape::Rects { n, .. } if n.len() == 8));
        assert!(matches!(&ops[1].shape, Shape::Circles { n, .. } if n == &[1.0, 2.0, 3.0]) && ops[1].b == Blend::Add);
        assert!(matches!(&ops[2].shape, Shape::Sprites { image, scale, n, .. } if image == "@glow" && *scale == 2.0 && n.len() == 4));
        let bad = serde_json::json!([{"op": "rects", "l": "over", "c": "#ffffff", "n": [1, 2, 3]}]);
        assert!(parse(&bad).unwrap_err().contains("4 for each"));
    }

    #[test]
    fn a_bad_operation_is_named() {
        let bad = serde_json::json!([{"op": "rect", "l": "over", "x": 0, "y": 0, "w": 1, "h": 1, "c": "red"}]);
        assert!(parse(&bad).unwrap_err().contains("op 0"));
        let out = serde_json::json!([{"op": "sprite", "l": "over", "x": 0, "y": 0, "image": "../x.png"}]);
        assert!(parse(&out).unwrap_err().contains("inside the game folder"));
    }
}
