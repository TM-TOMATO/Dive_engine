//! The input hook's view of the player's devices (M3): what `Game::input` reads. look.json maps
//! keys to commands by data; a game that wants the mouse, or its own reading of the keys, turns
//! the raw input into commands itself. The hook only returns commands: they go through
//! `validate` and the recording like any other, so replays and hashes stay exact. The window
//! (dive_play) fills this in once per advance; scripted runs and the gateway never call the hook.

use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Button {
    /// held now
    pub down: bool,
    /// went down since the last call
    pub pressed: bool,
    /// went up since the last call
    pub released: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mouse {
    /// where it points in the world, in entity units (through the camera)
    pub x: f64,
    pub y: f64,
    /// where it points on the game screen, in game-screen pixels (look.json "screen")
    pub sx: f64,
    pub sy: f64,
    pub left: Button,
    pub right: Button,
    pub middle: Button,
    /// wheel turned since the last call: 1 for a notch, parts of it from a touchpad (up is positive)
    pub wheel: f64,
}

/// One gamepad. Button names: PadA PadB PadX PadY PadL1 PadR1 PadL2 PadR2 PadL3 PadR3 PadStart
/// PadSelect PadUp PadDown PadLeft PadRight (the last four: d-pad, or the left stick past half way).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pad {
    pub held: Vec<String>,
    /// buttons that went down since the last call
    pub pressed: Vec<String>,
    /// sticks, -1..1: x right is positive, y down is positive (as on screen); 0 inside the dead zone
    pub left: [f64; 2],
    pub right: [f64; 2],
    /// triggers, 0..1
    pub lt: f64,
    pub rt: f64,
}

impl Pad {
    pub fn held(&self, button: &str) -> bool {
        self.held.iter().any(|k| k == button)
    }
    pub fn pressed(&self, button: &str) -> bool {
        self.pressed.iter().any(|k| k == button)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    /// what was typed since the last call, as text (letters of any script, composed Hangul
    /// included). Only for games with `TEXT_INPUT`; empty otherwise.
    pub text: String,
    /// the letters still being composed, as they are now (a Hangul syllable half made): they come in
    /// `text` once they are finished. The system does not show them, so the game does, through its
    /// state (send them when they change). Empty when nothing is being composed.
    pub composing: String,
    /// the connected gamepads
    pub pads: Vec<Pad>,
    /// None while the pointer is outside the game area
    pub mouse: Option<Mouse>,
    /// key names as in look.json: "A".."Z", "0".."9", "F1".."F12", "Left", "Space", "LeftShift",
    /// "Comma"... (all of them in docs/dev/look_json.md, input)
    pub keys_held: Vec<String>,
    /// keys that went down since the last call
    pub keys_pressed: Vec<String>,
    /// the game screen in game-screen pixels
    pub screen: [f64; 2],
}

impl Input {
    pub fn held(&self, key: &str) -> bool {
        self.keys_held.iter().any(|k| k == key)
    }
    pub fn pressed(&self, key: &str) -> bool {
        self.keys_pressed.iter().any(|k| k == key)
    }

    /// From the serve op "input" request (what the window sends).
    pub fn from_json(v: &Value) -> Input {
        let names = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
        let button = |b: &Value| Button { down: b["down"] == true, pressed: b["pressed"] == true, released: b["released"] == true };
        let f = |m: &Value, k: &str| m[k].as_f64().unwrap_or(0.0);
        let mouse = v["mouse"].as_object().map(|_| {
            let m = &v["mouse"];
            Mouse { x: f(m, "x"), y: f(m, "y"), sx: f(m, "sx"), sy: f(m, "sy"), left: button(&m["left"]),
                    right: button(&m["right"]), middle: button(&m["middle"]), wheel: f(m, "wheel") }
        });
        let list = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect() };
        let pair = |v: &Value| [v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0)];
        let pads = v["pads"].as_array().into_iter().flatten().map(|p| Pad {
            held: list(&p["held"]), pressed: list(&p["pressed"]), left: pair(&p["left"]), right: pair(&p["right"]),
            lt: f(p, "lt"), rt: f(p, "rt"),
        }).collect();
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Input { text: text("text"), composing: text("composing"), pads,
                mouse, keys_held: names("keys_held"), keys_pressed: names("keys_pressed"),
                screen: [v["screen"][0].as_f64().unwrap_or(0.0), v["screen"][1].as_f64().unwrap_or(0.0)] }
    }
}

/// A tool screen of the developer tools, as the game's `Game::tool_draw` and `Game::tool_input`
/// see it (look.json tools.tabs: {"part": "screen", "name", "size"}). The screen has its own
/// units: `size` wide and high whatever room the tools give it, and the canvas and the mouse
/// (`input.mouse`: x, y and sx, sy are the same here) are in them.
#[derive(Clone, Debug, Default)]
pub struct Tool {
    /// which screen: the part's "name"
    pub name: String,
    /// the screen in its own units: the part's "size"
    pub size: [f64; 2],
    /// the mouse over this screen (None while it is elsewhere; a drag begun on it goes on
    /// outside, with x and y past the edges) and the keys while the mouse is over it
    pub input: Input,
    /// what the controls of the same tab that have a "name" are set to: {"kind": "brute", "n": 6}
    pub values: Value,
    /// the entity chosen in the tools (a table row, the entity list, `Tool::select`)
    pub selected: Option<i64>,
    /// the changes to the level's file that wait for the mouse button to be let go (`stroke`)
    pub pending: Value,
    /// where the mouse comes from: where it was a frame before, or where a button went down since
    /// (`TileMap::passed`)
    pub from: Option<(f64, f64)>,
}

impl Tool {
    /// A named control's value as text ("" when there is none such).
    pub fn text(&self, name: &str) -> &str {
        self.values[name].as_str().unwrap_or("")
    }

    /// A named control's value as a number (0 when there is none such).
    pub fn number(&self, name: &str) -> f64 {
        self.values[name].as_f64().unwrap_or(0.0)
    }

    /// A named switch's value.
    pub fn on(&self, name: &str) -> bool {
        self.values[name] == Value::Bool(true)
    }

    /// For `Game::tool_input` to return among its commands: not a command to the rules but a
    /// word to the tools, "this entity is the chosen one now" (it shows in the entity list, and
    /// "$selected" in the tab's commands is its id).
    pub fn select(id: i64) -> Value {
        serde_json::json!({"tool": "select", "id": id})
    }

    /// A word to the tools like `select`: write this character into this cell of the level's own
    /// file (a tile, a thing's glyph, or the empty tile to take away what is there). What is changed
    /// between pressing a mouse button and letting it go is written at once when it is let go; then
    /// the level starts again as it now is.
    pub fn tile((tx, ty): (i64, i64), to: char) -> Value {
        serde_json::json!({"tool": "tile", "at": [tx, ty], "to": to.to_string()})
    }

    /// ... move what stands in one cell of the level's file to another, with what it has of its own
    /// in the level's "props".
    pub fn shift((ax, ay): (i64, i64), (bx, by): (i64, i64)) -> Value {
        serde_json::json!({"tool": "shift", "from": [ax, ay], "to": [bx, by]})
    }

    /// ... the whole text of the level's file, for levels that are no tile maps.
    pub fn level(text: impl Into<String>) -> Value {
        serde_json::json!({"tool": "level", "text": text.into()})
    }

    /// ... take back the last change made to the level's file with the tools.
    pub fn undo() -> Value {
        serde_json::json!({"tool": "undo"})
    }

    /// The cells a stroke that is still going on has changed: not in the level yet.
    pub fn stroke(&self) -> impl Iterator<Item = ((i64, i64), char)> + '_ {
        self.pending.as_array().into_iter().flatten().filter(|e| e["tool"] == "tile")
            .filter_map(|e| Some(((e["at"][0].as_i64()?, e["at"][1].as_i64()?), e["to"].as_str()?.chars().next()?)))
    }

    /// From the serve ops "tool_draw" and "tool_input" (what the window sends).
    pub fn from_json(v: &Value) -> Tool {
        let size = [v["size"][0].as_f64().unwrap_or(0.0), v["size"][1].as_f64().unwrap_or(0.0)];
        let mut input = Input::from_json(&v["input"]);
        input.screen = size;
        let from = &v["input"]["mouse"]["from"];
        Tool { name: v["name"].as_str().unwrap_or("").to_string(), size, input,
               values: if v["values"].is_object() { v["values"].clone() } else { serde_json::json!({}) },
               selected: v["selected"].as_i64(), pending: v["pending"].clone(), from: from[0].as_f64().zip(from[1].as_f64()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_what_the_window_sends() {
        let i = Input::from_json(&json!({
            "mouse": {"x": 100.5, "y": 20, "sx": 3, "sy": 4, "left": {"down": true, "pressed": true}, "wheel": -1},
            "keys_held": ["A", "Space"], "keys_pressed": ["Space"], "screen": [960, 540]}));
        let m = i.mouse.unwrap();
        assert_eq!((m.x, m.y, m.sx, m.sy, m.wheel), (100.5, 20.0, 3.0, 4.0, -1.0));
        assert!(m.left.down && m.left.pressed && !m.left.released && !m.right.down);
        assert!(i.held("A") && i.pressed("Space") && !i.pressed("A") && !i.held("B"));
        assert_eq!(i.screen, [960.0, 540.0]);
        assert!(Input::from_json(&json!({"mouse": null})).mouse.is_none());
        assert!(i.text.is_empty() && i.composing.is_empty() && i.pads.is_empty());
        let i = Input::from_json(&json!({"text": "가나 a", "composing": "다", "pads": [
            {"held": ["PadA", "PadRight"], "pressed": ["PadA"], "left": [0.8, 0], "right": [0, -1], "lt": 0, "rt": 0.7}]}));
        assert_eq!((&*i.text, &*i.composing), ("가나 a", "다"));
        let p = &i.pads[0];
        assert!(p.held("PadRight") && p.pressed("PadA") && !p.pressed("PadRight"));
        assert_eq!((p.left, p.right, p.rt), ([0.8, 0.0], [0.0, -1.0], 0.7));
    }
}
