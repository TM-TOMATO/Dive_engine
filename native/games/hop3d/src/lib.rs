//! Hop3D: walk on boxes in 3D, jump gaps, collect coins, reach the goal (M1 E5 toy game).
//!
//! Units: metres, 60 ticks = 1 s; y is up. Positions are f64 (dive_core::physics3d): the same
//! operations in the same order as the frozen Python reference (games/hop3d/game.py), so results
//! are bit-identical.
//! Tick order: intent (player) -> physics -> interactions (coins, goal) -> hazards (falling off).

use dive_core::{overlap3, Body3, Entity, Game, Globals, JsonScene, Physics3, World};
use serde_json::{json, Map, Value};

pub const SPEED: f64 = 0.08; // m/tick along one axis
pub const DIAG: f64 = SPEED * 0.7071;
pub const GRAVITY: f64 = -0.012;
pub const MAX_FALL: f64 = 0.6;
pub const JUMP_V: f64 = 0.22;
pub const KILL_Y: f64 = -6.0; // below this the player has fallen off the world

const PHYS: Physics3 = Physics3 { gravity: GRAVITY, max_fall: MAX_FALL };

// ------------------------------------------------------------------ entities
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Player,
    Block,
    Coin,
    Goal,
}

const KINDS: [(Kind, &str); 4] = [(Kind::Player, "player"), (Kind::Block, "block"), (Kind::Coin, "coin"), (Kind::Goal, "goal")];

impl Kind {
    pub fn name(self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self).unwrap().1
    }
    fn parse(s: &str) -> Option<Kind> {
        KINDS.iter().find(|k| k.1 == s).map(|k| k.0)
    }
    /// Spawn priority (lower first), then file order.
    fn order(self) -> i32 {
        if self == Kind::Player { 0 } else { 1 }
    }
}

#[derive(Clone, Debug)]
pub struct Ent {
    pub id: i64,
    pub kind: Kind,
    pub alive: bool,
    pub b: Body3,
    // player (hopper)
    pub jump_buf: i64,
    pub coins: i64,
    pub falls: i64,
    pub spawn_x: f64,
    pub spawn_y: f64,
    pub spawn_z: f64,
}

impl Ent {
    /// The prefab's defaults.
    fn new(id: i64, kind: Kind) -> Ent {
        let b = match kind {
            Kind::Player => Body3::sized(0.6, 1.0, 0.6),
            Kind::Coin => Body3::sized(0.4, 0.4, 0.4),
            _ => Body3::sized(1.0, 1.0, 1.0),
        };
        Ent { id, kind, alive: true, b, jump_buf: 0, coins: 0, falls: 0, spawn_x: 0.0, spawn_y: 0.0, spawn_z: 0.0 }
    }
}

impl Entity for Ent {
    fn id(&self) -> i64 {
        self.id
    }
    fn kind(&self) -> &'static str {
        self.kind.name()
    }
    fn alive(&self) -> bool {
        self.alive
    }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        let b = &self.b;
        for (k, v) in [("x", b.x), ("y", b.y), ("z", b.z), ("w", b.w), ("h", b.h), ("d", b.d), ("vx", b.vx),
                       ("vy", b.vy), ("vz", b.vz), ("prev_x", b.prev_x), ("prev_y", b.prev_y), ("prev_z", b.prev_z)] {
            m.insert(k.into(), json!(v));
        }
        if self.kind == Kind::Player {
            m.insert("grounded".into(), json!(b.grounded));
            for (k, v) in [("jump_buf", self.jump_buf), ("coins", self.coins), ("falls", self.falls)] {
                m.insert(k.into(), json!(v));
            }
            for (k, v) in [("spawn_x", self.spawn_x), ("spawn_y", self.spawn_y), ("spawn_z", self.spawn_z)] {
                m.insert(k.into(), json!(v));
            }
        }
    }

    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let f = |k: &str| m.get(k).and_then(|v| v.as_f64()).ok_or_else(|| format!("entity field {k:?} missing or not a number"));
        let i = |k: &str| m.get(k).and_then(|v| v.as_i64()).ok_or_else(|| format!("entity field {k:?} missing or not an integer"));
        let kind = m.get("kind").and_then(|v| v.as_str()).and_then(Kind::parse)
            .ok_or_else(|| format!("unknown entity kind {:?}", m.get("kind")))?;
        let mut e = Ent::new(i("id")?, kind);
        e.alive = m.get("alive").and_then(|v| v.as_bool()).ok_or("entity field \"alive\" missing")?;
        let b = &mut e.b;
        (b.x, b.y, b.z, b.w, b.h, b.d) = (f("x")?, f("y")?, f("z")?, f("w")?, f("h")?, f("d")?);
        (b.vx, b.vy, b.vz, b.prev_x, b.prev_y, b.prev_z) = (f("vx")?, f("vy")?, f("vz")?, f("prev_x")?, f("prev_y")?, f("prev_z")?);
        if kind == Kind::Player {
            e.b.grounded = m.get("grounded").and_then(|v| v.as_bool()).ok_or("entity field \"grounded\" missing")?;
            (e.jump_buf, e.coins, e.falls) = (i("jump_buf")?, i("coins")?, i("falls")?);
            (e.spawn_x, e.spawn_y, e.spawn_z) = (f("spawn_x")?, f("spawn_y")?, f("spawn_z")?);
        }
        Ok(e)
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub dx: i64,
    pub dz: i64,
    pub jump: bool,
    pub completed: bool,
    pub pid: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("input".into(), json!({"dx": self.dx, "dz": self.dz, "jump": self.jump}));
        m.insert("completed".into(), json!(self.completed));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        if let Some(inp) = m.get("input") {
            self.dx = inp["dx"].as_i64().ok_or("input.dx")?;
            self.dz = inp["dz"].as_i64().ok_or("input.dz")?;
            self.jump = inp["jump"].as_bool().ok_or("input.jump")?;
        }
        if let Some(c) = m.get("completed") {
            self.completed = c.as_bool().ok_or("completed")?;
        }
        Ok(())
    }
}

pub type W = World<Ent, G, JsonScene>;

fn pm(w: &mut W) -> &mut Ent {
    let pid = w.g.pid;
    w.get_mut(pid).expect("player")
}

// ------------------------------------------------------------------ game
pub struct Hop3d;

fn defaults(kind: Kind) -> Map<String, Value> {
    let mut m = Map::new();
    Ent::new(0, kind).write_fields(&mut m);
    m
}

impl Game for Hop3d {
    type E = Ent;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "hop3d";

    fn scene(level_text: &str, name: &str) -> Result<JsonScene, String> {
        let sc = JsonScene::parse(level_text, name)?;
        let kinds: Vec<&str> = KINDS.iter().map(|k| k.1).collect();
        for (i, e) in sc.entities.iter().enumerate() {
            let k = e.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let kind = Kind::parse(k).ok_or_else(|| format!("entity {i}: unknown kind {k:?}; kinds: {}", kinds.join(", ")))?;
            let fields = defaults(kind);
            let bad: Vec<&str> = e.keys().filter(|f| *f != "kind" && !fields.contains_key(*f)).map(|f| f.as_str()).collect();
            if !bad.is_empty() {
                return Err(format!("entity {i} ({k}): unknown field(s) {}", bad.join(", ")));
            }
        }
        let n = sc.entities.iter().filter(|e| e.get("kind").and_then(|v| v.as_str()) == Some("player")).count();
        if n != 1 {
            return Err(format!("scene needs exactly 1 player (has {n})"));
        }
        Ok(sc)
    }

    fn new_globals() -> G {
        G::default()
    }

    fn populate(w: &mut W) -> Result<(), String> {
        let mut order: Vec<usize> = (0..w.scene.entities.len()).collect();
        let kind_of = |w: &W, i: usize| Kind::parse(w.scene.entities[i]["kind"].as_str().unwrap_or("")).unwrap();
        order.sort_by_key(|&i| (kind_of(w, i).order(), i));
        for i in order {
            let kind = kind_of(w, i);
            let mut m = defaults(kind);
            for (k, v) in &w.scene.entities[i] {
                if k != "kind" {
                    m.insert(k.clone(), v.clone());
                }
            }
            m.insert("kind".into(), json!(kind.name()));
            m.insert("alive".into(), json!(true));
            m.insert("id".into(), json!(0));
            let mut e = Ent::from_json(&m)?;
            w.spawn(|id| {
                e.id = id;
                e
            });
        }
        // remember the player's spawn point (Python: on_setup hook)
        Self::after_load(w);
        let p = pm(w);
        (p.spawn_x, p.spawn_y, p.spawn_z) = (p.b.x, p.b.y, p.b.z);
        Ok(())
    }

    fn after_load(w: &mut W) {
        w.g.pid = w.ids_where(|e| e.kind == Kind::Player).first().copied().unwrap_or(0);
    }

    fn describe() -> Value {
        let f = |k: Kind| Value::Object(defaults(k));
        json!({
            "config": {
                "gravity": GRAVITY, "max_fall": MAX_FALL,
                "about": "Headless deterministic toy 3D platformer core. Positions are real numbers in metres \
                          (x right, y up, z forward); 60 ticks = 1 s.",
                "units": "metres (floats)",
                "trace_fields": ["x", "y", "z", "vy", "grounded"],
            },
            "commands": [
                {"type": "move", "fields": [["dx", {"enum": [-1, 0, 1]}], ["dz", {"enum": [-1, 0, 1]}]],
                 "doc": "held until changed"},
                {"type": "jump", "fields": [["pressed", "bool"]], "doc": "press to jump when standing"},
            ],
            "prefabs": [
                {"kind": "player", "glyph": null, "map_char": null, "tags": ["controllable", "dynamic"],
                 "fields": f(Kind::Player),
                 "brief": [["vel", {"round": 3, "fields": ["vx", "vy", "vz"]}], ["grounded", "grounded"], ["coins", "coins"]]},
                {"kind": "block", "glyph": null, "map_char": null, "tags": ["solid"], "fields": f(Kind::Block), "brief": []},
                {"kind": "coin", "glyph": null, "map_char": null, "tags": [], "fields": f(Kind::Coin), "brief": []},
                {"kind": "goal", "glyph": null, "map_char": null, "tags": [], "fields": f(Kind::Goal), "brief": []},
            ],
            "globals": Self::globals_json(),
        })
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        let pid = w.g.pid;
        let ent = cmd.get("entity").cloned().unwrap_or(json!(pid));
        if ent.as_i64() != Some(pid) || ent.is_boolean() {
            return Err(format!("entity {ent} is not controllable; controllable entity ids: {pid}"));
        }
        let t = &cmd["type"];
        let enum3 = |k: &str| match cmd.get(k) {
            Some(v) if v.is_i64() && (-1..=1).contains(&v.as_i64().unwrap()) => Ok(()),
            _ => Err(format!("{}.{k} must be -1, 0 or 1", t.as_str().unwrap_or(""))),
        };
        match t.as_str() {
            Some("move") => enum3("dx").and_then(|_| enum3("dz")),
            Some("jump") => match cmd.get("pressed") {
                Some(Value::Bool(_)) => Ok(()),
                _ => Err("jump.pressed must be true or false".into()),
            },
            _ => Err(format!("unknown command type {t}; expected 'move' or 'jump'")),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some("move") => {
                w.g.dx = cmd["dx"].as_i64().unwrap_or(0);
                w.g.dz = cmd["dz"].as_i64().unwrap_or(0);
            }
            Some("jump") => {
                let pressed = cmd["pressed"].as_bool().unwrap_or(false);
                if pressed && !w.g.jump {
                    pm(w).jump_buf = 1;
                }
                w.g.jump = pressed;
            }
            _ => {}
        }
    }

    fn systems(w: &mut W) {
        player_intent(w);
        physics(w);
        interactions(w);
        hazards(w);
    }
}

// ------------------------------------------------------------------ systems
fn player_intent(w: &mut W) {
    let (dx, dz) = (w.g.dx, w.g.dz);
    let v = if dx != 0 && dz != 0 { DIAG } else { SPEED };
    let p = pm(w);
    p.b.vx = dx as f64 * v;
    p.b.vz = dz as f64 * v;
    let jumped = p.jump_buf != 0 && p.b.grounded;
    if jumped {
        p.b.vy = JUMP_V;
        p.b.grounded = false;
    }
    p.jump_buf = 0;
    if jumped {
        let id = p.id;
        w.emit("jumped", id, || json!({}));
    }
}

/// physics3d.physics: every alive dynamic body (here: the player) against the alive solids.
fn physics(w: &mut W) {
    let solids: Vec<(i64, Body3)> = w.ents.iter().flatten().filter(|e| e.kind == Kind::Block && e.alive).map(|e| (e.id, e.b)).collect();
    let mut landed = Vec::new();
    for e in w.ents.iter_mut().flatten() {
        if e.kind == Kind::Player && e.alive && PHYS.step_body(&mut e.b, true, e.id, &solids) {
            landed.push(e.id);
        }
    }
    for id in landed {
        w.emit("landed", id, || json!({}));
    }
}

fn interactions(w: &mut W) {
    let pid = w.g.pid;
    for i in w.ids_where(|e| e.alive) {
        let pb = w.get(pid).unwrap().b;
        let (kind, eb) = {
            let e = w.get(i).unwrap();
            (e.kind, e.b)
        };
        if kind == Kind::Coin && overlap3(&pb, &eb) {
            w.get_mut(i).unwrap().alive = false;
            pm(w).coins += 1;
            w.emit("coin_collected", pid, || json!({"coin_id": i}));
        } else if kind == Kind::Goal && !w.g.completed && overlap3(&pb, &eb) {
            w.g.completed = true;
            w.emit("level_complete", pid, || json!({}));
        }
    }
}

fn hazards(w: &mut W) {
    let p = pm(w);
    if p.b.y < KILL_Y {
        p.falls += 1;
        (p.b.x, p.b.y, p.b.z) = (p.spawn_x, p.spawn_y, p.spawn_z);
        (p.b.vx, p.b.vy, p.b.vz) = (0.0, 0.0, 0.0);
        let id = p.id;
        w.emit("fell_off", id, || json!({}));
    }
}
