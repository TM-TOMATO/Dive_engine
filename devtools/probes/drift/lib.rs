//! drift: a probe game (devtools/any_game.py), unlike the others on purpose. A boat on a tile map in
//! real numbers (f64 pixels, 32 to a tile), its body a circle: there is a radius `r`, no width and
//! no height. A boat that hits a mine is gone, and for a second and a half there is no player at
//! all; the next one is another entity with another id. The helm is a number like 0.35, as a stick
//! gives it. Hundreds of sparks are of a kind the window does not receive (`MANY`), the hour comes
//! from outside (`OUTSIDE`), one level leads to the next, and the state has none of the names other
//! games have ("input", "completed"). How hard it is rowed is set in the developer tools (`tune`).
//! While the boat lies still its drawing code divides by nothing.

use dive_core::fmath::{self, get_f64};
use dive_core::{Clock, Entity, Game, Globals, Outside, TileScene, TileSet, World};
use serde_json::{json, Map, Value};

const TILE: f64 = 32.0;
const TILES: &[(u8, &str)] = &[(b'.', "empty"), (b'#', "solid")];
const BACK_AFTER: i64 = 90;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Boat,
    Mine,
    Buoy,
    Spark,
}

const KINDS: [(Kind, &str); 4] = [(Kind::Boat, "boat"), (Kind::Mine, "mine"), (Kind::Buoy, "buoy"), (Kind::Spark, "spark")];

#[derive(Clone, Debug)]
pub struct Thing {
    pub id: i64,
    pub kind: Kind,
    pub alive: bool,
    pub x: f64, // its middle
    pub y: f64,
    pub r: f64,
    pub vx: f64,
    pub vy: f64,
    pub left: i64, // spark: ticks to live
}

impl Thing {
    fn new(id: i64, kind: Kind, x: f64, y: f64) -> Thing {
        let r = match kind {
            Kind::Boat => 10.5,
            Kind::Spark => 1.5,
            _ => 8.0,
        };
        Thing { id, kind, alive: true, x, y, r, vx: 0.0, vy: 0.0, left: 0 }
    }
}

impl Entity for Thing {
    fn id(&self) -> i64 {
        self.id
    }
    fn kind(&self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self.kind).unwrap().1
    }
    fn alive(&self) -> bool {
        self.alive
    }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        for (k, v) in [("x", self.x), ("y", self.y), ("r", self.r), ("vx", self.vx), ("vy", self.vy)] {
            m.insert(k.into(), json!(v));
        }
        if self.kind == Kind::Spark {
            m.insert("left".into(), json!(self.left));
        }
    }
    fn from_json(m: &Map<String, Value>) -> Result<Thing, String> {
        let name = m.get("kind").and_then(Value::as_str).unwrap_or("");
        let kind = KINDS.iter().find(|k| k.1 == name).ok_or_else(|| format!("unknown entity kind {name:?}"))?.0;
        let mut t = Thing::new(m.get("id").and_then(Value::as_i64).ok_or("id")?, kind, get_f64(m, "x")?, get_f64(m, "y")?);
        (t.r, t.vx, t.vy) = (get_f64(m, "r")?, get_f64(m, "vx")?, get_f64(m, "vy")?);
        t.alive = m.get("alive") == Some(&json!(true));
        t.left = m.get("left").and_then(Value::as_i64).unwrap_or(0);
        Ok(t)
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub turn: f64, // held: -1.0 to 1.0
    pub row: bool, // held
    pub angle: f64,
    pub back_in: i64,
    pub sunk: i64,
    pub hour: i64, // -1: not known yet
    pub reached: bool,
    pub push: f64, // what a tick of rowing gives (tuned)
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("held".into(), json!({"turn": self.turn, "row": self.row}));
        m.insert("angle".into(), json!(self.angle));
        m.insert("back_in".into(), json!(self.back_in));
        m.insert("sunk".into(), json!(self.sunk));
        m.insert("hour".into(), json!(self.hour));
        m.insert("reached".into(), json!(self.reached));
        m.insert("push".into(), json!(self.push));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let i = |k: &str| m.get(k).and_then(Value::as_i64).ok_or_else(|| k.to_string());
        let held = m.get("held").ok_or("held")?;
        (self.turn, self.row) = (held["turn"].as_f64().ok_or("held.turn")?, held["row"] == true);
        self.angle = get_f64(m, "angle")?;
        (self.back_in, self.sunk, self.hour) = (i("back_in")?, i("sunk")?, i("hour")?);
        self.reached = m.get("reached") == Some(&json!(true));
        self.push = get_f64(m, "push")?;
        Ok(())
    }
}

type W = World<Thing, G>;

fn boat(w: &W) -> Option<i64> {
    w.ids_where(|e| e.kind == Kind::Boat).first().copied()
}

fn wall(w: &W, x: f64, y: f64) -> bool {
    w.scene.tile((x / TILE).floor() as i64, (y / TILE).floor() as i64) == b'#'
}

fn launch(w: &mut W) {
    let Some(&(_, tx, ty)) = w.scene.spawns.iter().find(|s| s.0 == b'B') else { return };
    let (x, y) = ((tx as f64 + 0.5) * TILE, (ty as f64 + 0.5) * TILE);
    let id = w.spawn(|id| Thing::new(id, Kind::Boat, x, y));
    w.emit("launched", id, || json!({}));
}

pub struct Drift;

impl Game for Drift {
    type E = Thing;
    type G = G;
    type Scene = TileScene;
    const NAME: &'static str = "drift";
    const CUSTOM_DRAW: bool = true;
    const MANY: &'static [&'static str] = &["spark"];
    const OUTSIDE: &'static [Outside] = &[Outside { source: "clock", command: "clock", every: 300 }];

    fn scene(text: &str, name: &str) -> Result<TileScene, String> {
        let sc = TileScene::parse(text, name, &TileSet { tiles: TILES, glyphs: b"BMo", edge_x: None, edge_y: Some(b'#') })?;
        if sc.spawns.iter().filter(|s| s.0 == b'B').count() != 1 {
            return Err("a level needs one B".into());
        }
        Ok(sc)
    }

    fn new_globals() -> G {
        G { hour: -1, push: 0.09, ..G::default() }
    }

    fn populate(w: &mut W) -> Result<(), String> {
        for (g, tx, ty) in w.scene.spawns.clone() {
            let (x, y) = ((tx as f64 + 0.5) * TILE, (ty as f64 + 0.5) * TILE);
            match g {
                b'M' => w.spawn_at(tx, ty, |id| Thing::new(id, Kind::Mine, x, y)),
                b'o' => w.spawn_at(tx, ty, |id| Thing::new(id, Kind::Buoy, x, y)),
                _ => continue,
            };
        }
        launch(w);
        Ok(())
    }

    fn describe() -> Value {
        let f = |k: Kind| Self::fields_of(&Thing::new(0, k, 0.0, 0.0));
        json!({
            "config": {
                "tile": TILE, "tiles": [[".", "empty"], ["#", "solid"]],
                "about": "A boat on a tile map in real numbers: x and y are the middle of a circle of radius r, in pixels.",
                "units": "pixels (32 to a tile)",
                "trace_fields": ["x", "y", "vx", "vy"],
            },
            "commands": [
                {"type": "steer", "fields": [["turn", {"float": [-1.0, 1.0]}]], "doc": "held until changed"},
                {"type": "row", "fields": [["on", "bool"]], "doc": "held until changed"},
                {"type": "clock", "fields": [["unix", "int"], ["offset", "int"]], "doc": "the hour outside, given by the window"},
                {"type": "tune", "fields": [["key", {"enum": ["push"]}], ["value", "float"]], "doc": "set in the developer tools: push 0 to 0.4"},
            ],
            "prefabs": [
                {"kind": "boat", "glyph": "B", "tags": ["controllable"], "fields": f(Kind::Boat), "brief": []},
                {"kind": "mine", "glyph": "M", "tags": [], "fields": f(Kind::Mine), "brief": []},
                {"kind": "buoy", "glyph": "o", "tags": [], "fields": f(Kind::Buoy), "brief": []},
                {"kind": "spark", "tags": [], "fields": f(Kind::Spark), "brief": []},
            ],
            "globals": Self::globals_json(),
        })
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        if let Some(e) = cmd.get("entity") {
            if e.as_i64() != boat(w) {
                return Err(format!("entity {e} is not controllable; controllable entity ids: {:?}", boat(w)));
            }
        }
        match cmd["type"].as_str() {
            Some("steer") if cmd["turn"].as_f64().is_some_and(|t| t.abs() <= 1.0) => Ok(()),
            Some("steer") => Err("steer.turn must be a number from -1 to 1".into()),
            Some("row") if cmd["on"].is_boolean() => Ok(()),
            Some("row") => Err("row.on must be true or false".into()),
            Some("clock") => Clock::from_cmd(cmd).map(|_| ()).ok_or_else(|| "clock: unix, offset".into()),
            Some("tune") if cmd["key"] == "push" && cmd["value"].as_f64().is_some_and(|v| (0.0..=0.4).contains(&v)) => Ok(()),
            Some("tune") => Err("tune: push, from 0 to 0.4".into()),
            _ => Err(format!("unknown command type {}", cmd["type"])),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some("steer") => w.g.turn = cmd["turn"].as_f64().unwrap_or(0.0),
            Some("row") => w.g.row = cmd["on"] == true,
            Some("clock") => w.g.hour = Clock::from_cmd(cmd).map_or(-1, |c| c.local().hour),
            Some("tune") => w.g.push = cmd["value"].as_f64().unwrap_or(0.09),
            _ => {}
        }
    }

    fn systems(w: &mut W) {
        for id in w.ids_where(|e| e.kind == Kind::Spark) {
            let s = w.get_mut(id).unwrap();
            s.left -= 1;
            (s.x, s.y) = (s.x + s.vx, s.y + s.vy);
            if s.left <= 0 {
                w.despawn(id);
            }
        }
        let Some(id) = boat(w) else {
            w.g.back_in -= 1;
            if w.g.back_in <= 0 {
                launch(w);
            }
            return;
        };
        w.g.angle += w.g.turn * 0.045;
        let (push, angle) = (if w.g.row { w.g.push } else { 0.0 }, w.g.angle);
        let (x, y, r) = {
            let b = w.get_mut(id).unwrap();
            b.vx = (b.vx + fmath::cos(angle) * push) * 0.97;
            b.vy = (b.vy + fmath::sin(angle) * push) * 0.97;
            (b.x + b.vx, b.y + b.vy, b.r)
        };
        let hit = wall(w, x - r, y) || wall(w, x + r, y) || wall(w, x, y - r) || wall(w, x, y + r);
        {
            let b = w.get_mut(id).unwrap();
            if hit {
                (b.vx, b.vy) = (-b.vx * 0.5, -b.vy * 0.5);
            } else {
                (b.x, b.y) = (x, y);
            }
        }
        if w.g.row {
            for _ in 0..4 {
                let (a, b) = (w.rng.below(100) as f64 / 50.0 - 1.0, w.rng.below(100) as f64 / 50.0 - 1.0);
                w.spawn(|id| Thing { vx: a, vy: b, left: 60, ..Thing::new(id, Kind::Spark, x, y) });
            }
        }
        let near = |w: &W, kind: Kind| {
            let b = w.get(id).unwrap();
            w.ids_where(|e| e.kind == kind && fmath::hypot(e.x - b.x, e.y - b.y) < e.r + b.r).first().copied()
        };
        if near(w, Kind::Buoy).is_some() && !w.g.reached {
            w.g.reached = true;
            w.emit("reached", id, || json!({}));
        }
        if near(w, Kind::Mine).is_some() {
            w.despawn(id);
            w.g.sunk += 1;
            w.g.back_in = BACK_AFTER;
            w.emit("sunk", id, || json!({"x": x, "y": y}));
        }
    }

    fn draw(w: &W, c: &mut dive_core::Canvas) {
        let sparks: Vec<[f64; 3]> = w.ents.iter().flatten().filter(|e| e.kind == Kind::Spark).map(|e| [e.x, e.y, e.r]).collect();
        c.circles(&sparks, "#ffd27a");
        // which way it goes. One that lies still goes no way: 0/0, and that line cannot be drawn
        for b in w.ents.iter().flatten().filter(|e| e.kind == Kind::Boat) {
            let speed = fmath::hypot(b.vx, b.vy);
            c.line(b.x, b.y, b.x + b.vx / speed * 20.0, b.y + b.vy / speed * 20.0, 2.0, "#ffffff");
        }
    }
}
