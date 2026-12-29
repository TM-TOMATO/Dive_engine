//! duel: a probe game (devtools/any_game.py), unlike the others on purpose. Two players at one
//! screen, a paddle each: both are of one kind, and neither is entity 1 (that is the ball, which is
//! removed and made again after every point, so ids keep growing). Positions are f64 around (0, 0),
//! so half of them are negative. A command says whose it is with "entity".

use dive_core::fmath::get_f64;
use dive_core::{Entity, Game, Globals, JsonScene, World};
use serde_json::{json, Map, Value};

const HALF_W: f64 = 8.0;
const HALF_H: f64 = 4.5;
const PADDLE: f64 = 0.8; // half its height
const SPEED: f64 = 0.09;

#[derive(Clone, Debug)]
pub struct Ent {
    pub id: i64,
    pub paddle: bool,
    pub alive: bool,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub points: i64, // paddle
    pub dir: i64,    // paddle: held
}

impl Ent {
    fn new(id: i64, paddle: bool, x: f64) -> Ent {
        Ent { id, paddle, alive: true, x, y: 0.0, vx: 0.0, vy: 0.0, points: 0, dir: 0 }
    }
}

impl Entity for Ent {
    fn id(&self) -> i64 {
        self.id
    }
    fn kind(&self) -> &'static str {
        if self.paddle { "paddle" } else { "ball" }
    }
    fn alive(&self) -> bool {
        self.alive
    }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        for (k, v) in [("x", self.x), ("y", self.y), ("vx", self.vx), ("vy", self.vy)] {
            m.insert(k.into(), json!(v));
        }
        if self.paddle {
            m.insert("points".into(), json!(self.points));
            m.insert("dir".into(), json!(self.dir));
        }
    }
    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let i = |k: &str| m.get(k).and_then(Value::as_i64).ok_or_else(|| format!("entity field {k:?} missing"));
        let paddle = match m.get("kind").and_then(Value::as_str) {
            Some("paddle") => true,
            Some("ball") => false,
            k => return Err(format!("unknown entity kind {k:?}")),
        };
        let mut e = Ent::new(i("id")?, paddle, get_f64(m, "x")?);
        (e.y, e.vx, e.vy) = (get_f64(m, "y")?, get_f64(m, "vx")?, get_f64(m, "vy")?);
        e.alive = m.get("alive").and_then(Value::as_bool).ok_or("alive")?;
        if paddle {
            (e.points, e.dir) = (i("points")?, i("dir")?);
        }
        Ok(e)
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub rallies: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("rallies".into(), json!(self.rallies));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.rallies = m.get("rallies").and_then(Value::as_i64).ok_or("rallies")?;
        Ok(())
    }
}

type W = World<Ent, G, JsonScene>;

fn paddles(w: &W) -> Vec<i64> {
    w.ids_where(|e| e.paddle)
}

/// Whose command it is: the entity it names, or the first player.
fn whose(w: &W, cmd: &Value) -> Result<i64, String> {
    let all = paddles(w);
    match cmd.get("entity") {
        None => all.first().copied().ok_or_else(|| "no paddle".into()),
        Some(e) => e.as_i64().filter(|i| all.contains(i)).ok_or_else(|| format!("entity {e} is not controllable; controllable entity ids: {all:?}")),
    }
}

fn serve(w: &mut W) {
    let side = if w.rng.below(2) == 0 { -1.0 } else { 1.0 };
    let slope = (w.rng.below(101) - 50) as f64 / 1000.0;
    w.spawn(|id| Ent { vx: side * 0.1, vy: slope, ..Ent::new(id, false, 0.0) });
}

pub struct Duel;

impl Game for Duel {
    type E = Ent;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "duel";

    fn scene(text: &str, name: &str) -> Result<JsonScene, String> {
        JsonScene::parse(text, name)
    }

    fn new_globals() -> G {
        G::default()
    }

    fn populate(w: &mut W) -> Result<(), String> {
        serve(w);
        for x in [-HALF_W + 0.5, HALF_W - 0.5] {
            w.spawn(|id| Ent::new(id, true, x));
        }
        Ok(())
    }

    fn describe() -> Value {
        let f = |p: bool| Self::fields_of(&Ent::new(0, p, 0.0));
        json!({
            "config": {
                "level_ext": ".json",
                "about": "Two paddles and a ball; real numbers around (0, 0), y grows downward.",
                "units": "court units (16 by 9)",
                "trace_fields": ["x", "y"],
            },
            "commands": [
                {"type": "steer", "fields": [["dir", {"enum": [-1, 0, 1]}]], "doc": "held until changed; \"entity\" says whose paddle"},
            ],
            "prefabs": [
                {"kind": "ball", "tags": ["dynamic"], "fields": f(false), "brief": [["x", "x"], ["y", "y"]]},
                {"kind": "paddle", "tags": ["controllable"], "fields": f(true), "brief": [["y", "y"], ["points", "points"]]},
            ],
            "globals": Self::globals_json(),
        })
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        if cmd["type"] != "steer" {
            return Err(format!("unknown command type {}; expected 'steer'", cmd["type"]));
        }
        whose(w, cmd)?;
        match cmd["dir"].as_i64() {
            Some(-1..=1) => Ok(()),
            _ => Err("steer.dir must be -1, 0 or 1".into()),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        if let Ok(id) = whose(w, cmd) {
            if let Some(e) = w.get_mut(id) {
                e.dir = cmd["dir"].as_i64().unwrap_or(0);
            }
        }
    }

    fn systems(w: &mut W) {
        for id in paddles(w) {
            let e = w.get_mut(id).unwrap();
            e.vy = e.dir as f64 * SPEED;
            e.y = (e.y + e.vy).clamp(-HALF_H + PADDLE, HALF_H - PADDLE);
        }
        let Some(&ball) = w.ids_where(|e| !e.paddle && e.alive).first() else { return };
        let (mut x, mut y, mut vx, mut vy) = {
            let b = w.get(ball).unwrap();
            (b.x + b.vx, b.y + b.vy, b.vx, b.vy)
        };
        if y.abs() > HALF_H {
            y = y.clamp(-HALF_H, HALF_H);
            vy = -vy;
        }
        for id in paddles(w) {
            let p = w.get(id).unwrap();
            if (x - p.x).abs() < 0.2 && (y - p.y).abs() < PADDLE && vx * p.x > 0.0 {
                vx = -vx * 1.05;
                vy += (y - p.y) * 0.05;
                x = p.x - 0.2 * p.x.signum();
                w.g.rallies += 1;
                w.emit("returned", id, || json!({"speed": vx.abs()}));
            }
        }
        if x.abs() > HALF_W {
            let ids = paddles(w);
            let winner = ids[usize::from(x < 0.0)];
            w.get_mut(winner).unwrap().points += 1;
            w.despawn(ball);
            w.emit("point", winner, || json!({}));
            serve(w);
            return;
        }
        let b = w.get_mut(ball).unwrap();
        (b.x, b.y, b.vx, b.vy) = (x, y, vx, vy);
    }
}
