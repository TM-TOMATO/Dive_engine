//! lamps: a probe game (devtools/any_game.py), unlike the others on purpose. A turn-based puzzle:
//! no entities, no player, no map, no positions, nothing moves by itself. Pressing a lamp turns it
//! and its neighbours; all dark is solved. Drawn by the draw hook, played with the mouse, and the
//! player's name is typed. An engine that takes a player or a place for granted fails here.

use dive_core::{Entity, Game, Globals, Input, JsonScene, World};
use serde_json::{json, Map, Value};

/// This game has no entities.
#[derive(Clone, Debug)]
pub enum Nobody {}

impl Entity for Nobody {
    fn id(&self) -> i64 {
        match *self {}
    }
    fn kind(&self) -> &'static str {
        match *self {}
    }
    fn alive(&self) -> bool {
        match *self {}
    }
    fn write_fields(&self, _m: &mut Map<String, Value>) {
        match *self {}
    }
    fn from_json(_m: &Map<String, Value>) -> Result<Nobody, String> {
        Err("this game has no entities".into())
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub size: i64,
    pub lit: Vec<bool>,
    pub presses: Vec<i64>, // what undo takes back
    pub name: String,
    pub completed: bool,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("size".into(), json!(self.size));
        m.insert("lit".into(), json!(self.lit));
        m.insert("presses".into(), json!(self.presses));
        m.insert("name".into(), json!(self.name));
        m.insert("completed".into(), json!(self.completed));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.size = m.get("size").and_then(Value::as_i64).ok_or("size")?;
        self.lit = m.get("lit").and_then(Value::as_array).ok_or("lit")?.iter().map(|v| v == true).collect();
        self.presses = m.get("presses").and_then(Value::as_array).ok_or("presses")?.iter().filter_map(Value::as_i64).collect();
        self.name = m.get("name").and_then(Value::as_str).ok_or("name")?.into();
        self.completed = m.get("completed").and_then(Value::as_bool).ok_or("completed")?;
        Ok(())
    }
}

type W = World<Nobody, G, JsonScene>;

const CELL: f64 = 80.0;

/// The lamp and its neighbours change.
fn turn(g: &mut G, cell: i64) {
    let (x, y) = (cell % g.size, cell / g.size);
    for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
        let (cx, cy) = (x + dx, y + dy);
        if (0..g.size).contains(&cx) && (0..g.size).contains(&cy) {
            let i = (cy * g.size + cx) as usize;
            g.lit[i] = !g.lit[i];
        }
    }
}

pub struct Lamps;

impl Game for Lamps {
    type E = Nobody;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "lamps";
    const CUSTOM_DRAW: bool = true;
    const CUSTOM_INPUT: bool = true;
    const TEXT_INPUT: bool = true;

    fn scene(text: &str, name: &str) -> Result<JsonScene, String> {
        let sc = JsonScene::parse(text, name)?;
        let size = sc.meta.get("size").and_then(Value::as_i64).filter(|n| (2..=9).contains(n)).ok_or("a level needs \"size\": 2 to 9")?;
        let lit = sc.meta.get("lit").and_then(Value::as_array).ok_or("a level needs \"lit\": the lamps that are on")?;
        if lit.iter().any(|v| !v.as_i64().is_some_and(|c| (0..size * size).contains(&c))) {
            return Err("\"lit\": a lamp outside the board".into());
        }
        Ok(sc)
    }

    fn new_globals() -> G {
        G::default()
    }

    fn populate(w: &mut W) -> Result<(), String> {
        let size = w.scene.meta["size"].as_i64().ok_or("size")?;
        let on: Vec<i64> = w.scene.meta["lit"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        w.g.size = size;
        w.g.lit = (0..size * size).map(|c| on.contains(&c)).collect();
        Ok(())
    }

    fn describe() -> Value {
        json!({
            "config": {
                "level_ext": ".json",
                "about": "A turn-based lamp puzzle: no entities; the board is world.lit, row by row.",
                "units": "none: cells of a board",
            },
            "commands": [
                {"type": "press", "fields": [["cell", "int"]], "doc": "0 to size*size-1, row by row"},
                {"type": "undo", "fields": [], "doc": "takes the last press back"},
                {"type": "name", "fields": [["text", "str"]], "doc": "letters added to the player's name"},
            ],
            "prefabs": [],
            "globals": Self::globals_json(),
        })
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        match cmd["type"].as_str() {
            Some("press") => match cmd["cell"].as_i64() {
                Some(c) if (0..w.g.size * w.g.size).contains(&c) => Ok(()),
                _ => Err(format!("press.cell must be 0 to {}", w.g.size * w.g.size - 1)),
            },
            Some("undo") => Ok(()),
            Some("name") if cmd["text"].is_string() => Ok(()),
            Some("name") => Err("name.text must be a string".into()),
            _ => Err(format!("unknown command type {}", cmd["type"])),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some("press") if !w.g.completed => {
                let cell = cmd["cell"].as_i64().unwrap_or(0);
                turn(&mut w.g, cell);
                w.g.presses.push(cell);
                w.emit("pressed", 0, || json!({"cell": cell}));
                if w.g.lit.iter().all(|l| !l) {
                    w.g.completed = true;
                    w.emit("level_complete", 0, || json!({}));
                }
            }
            Some("undo") if !w.g.completed => {
                if let Some(cell) = w.g.presses.pop() {
                    turn(&mut w.g, cell);
                    w.emit("undone", 0, || json!({"cell": cell}));
                }
            }
            Some("name") => w.g.name.push_str(cmd["text"].as_str().unwrap_or("")),
            _ => {}
        }
    }

    fn systems(_w: &mut W) {}

    fn input(w: &W, i: &Input) -> Vec<Value> {
        let mut out = Vec::new();
        if !i.text.is_empty() {
            out.push(json!({"type": "name", "text": i.text}));
        }
        if let Some(m) = i.mouse.filter(|m| m.left.pressed) {
            let (cx, cy) = ((m.sx / CELL).floor() as i64, (m.sy / CELL).floor() as i64);
            if (0..w.g.size).contains(&cx) && (0..w.g.size).contains(&cy) {
                out.push(json!({"type": "press", "cell": cy * w.g.size + cx}));
            }
        }
        out
    }

    fn draw(w: &W, c: &mut dive_core::Canvas) {
        c.on_screen();
        for (i, lit) in w.g.lit.iter().enumerate() {
            let (x, y) = ((i as i64 % w.g.size) as f64 * CELL, (i as i64 / w.g.size) as f64 * CELL);
            c.rect(x + 4.0, y + 4.0, CELL - 8.0, CELL - 8.0, if *lit { "#ffdc5a" } else { "#2a3042" });
        }
    }
}
