//! Rules with floating point (dive_core::fmath): the same inputs give the same hashes, and a
//! snapshot, as the JSON text a report or a code swap carries, restores to the same moment.

use dive_core::fmath::{self, get_f64};
use dive_core::{step, Entity, Game, Globals, JsonScene, World};
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Ball {
    id: i64,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    angle: f64,
}

impl Entity for Ball {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "ball" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        for (k, v) in [("x", self.x), ("y", self.y), ("vx", self.vx), ("vy", self.vy), ("angle", self.angle)] {
            m.insert(k.into(), json!(v));
        }
    }
    fn from_json(m: &Map<String, Value>) -> Result<Ball, String> {
        Ok(Ball { id: m["id"].as_i64().ok_or("id")?, x: get_f64(m, "x")?, y: get_f64(m, "y")?, vx: get_f64(m, "vx")?,
                  vy: get_f64(m, "vy")?, angle: get_f64(m, "angle")? })
    }
}

#[derive(Clone, Default)]
struct G {
    energy: f64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("energy".into(), json!(self.energy));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.energy = get_f64(m, "energy")?;
        Ok(())
    }
}

struct Orbit;

impl Game for Orbit {
    type E = Ball;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "orbit";

    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G::default() }
    fn populate(w: &mut World<Ball, G, JsonScene>) -> Result<(), String> {
        for n in 0..3 {
            // a start that is not a round number, from the world's own generator
            let jitter = w.rng.below(1000) as f64 / 7.0;
            w.spawn(|id| Ball { id, x: 100.0 + jitter, y: 0.1 * n as f64, vx: 0.0, vy: 1.3, angle: 0.0 });
        }
        Ok(())
    }
    fn validate(_w: &World<Ball, G, JsonScene>, cmd: &Value) -> Result<(), String> {
        cmd["push"].as_f64().map(|_| ()).ok_or_else(|| "push: a number".to_string())
    }
    fn command(w: &mut World<Ball, G, JsonScene>, cmd: &Value) {
        let p = cmd["push"].as_f64().unwrap_or(0.0);
        for id in w.ids_where(|_| true) {
            w.get_mut(id).unwrap().vx += p;
        }
    }
    fn systems(w: &mut World<Ball, G, JsonScene>) {
        let mut energy = 0.0;
        for id in w.ids_where(|_| true) {
            let b = w.get_mut(id).unwrap();
            // pulled toward the origin, turned a little, slowed a little: sin, cos, sqrt, division
            let (nx, ny) = fmath::normalize(-b.x, -b.y);
            let d = fmath::hypot(b.x, b.y).max(1.0);
            b.vx += nx * 30.0 / d;
            b.vy += ny * 30.0 / d;
            b.angle = fmath::atan2(b.vy, b.vx);
            b.vx = fmath::lerp(b.vx, b.vx * fmath::cos(0.01) - b.vy * fmath::sin(0.01), 0.5) * 0.9995;
            b.x += b.vx;
            b.y += b.vy;
            energy += b.vx * b.vx + b.vy * b.vy;
        }
        w.g.energy = energy;
    }
}

const LEVEL: &str = r#"{"entities": []}"#;

fn run(w: &mut World<Ball, G, JsonScene>, from: i64, to: i64) -> Vec<String> {
    let mut hashes = Vec::new();
    for t in from..to {
        let cmds = if t % 97 == 0 { vec![json!({"push": 0.37})] } else { vec![] };
        step::<Orbit>(w, &cmds).unwrap();
        if (t + 1) % 60 == 0 {
            hashes.push(w.state_hash());
        }
    }
    hashes
}

#[test]
fn the_same_inputs_give_the_same_hashes() {
    let mut a = Orbit::new_world(LEVEL, "l", 7).unwrap();
    let mut b = Orbit::new_world(LEVEL, "l", 7).unwrap();
    let (ha, hb) = (run(&mut a, 0, 1200), run(&mut b, 0, 1200));
    assert_eq!(ha, hb);
    assert_eq!(ha.iter().collect::<std::collections::HashSet<_>>().len(), ha.len(), "the state keeps changing");
    let mut c = Orbit::new_world(LEVEL, "l", 8).unwrap();
    assert_ne!(run(&mut c, 0, 60), ha[..1], "another seed, another game");
}

#[test]
fn a_snapshot_as_json_text_restores_the_same_moment() {
    let mut straight = Orbit::new_world(LEVEL, "l", 7).unwrap();
    let want = run(&mut straight, 0, 1200);

    let mut w = Orbit::new_world(LEVEL, "l", 7).unwrap();
    run(&mut w, 0, 500);
    // what a report's keyframe or a rules swap carries: text, read back by another process
    let text = serde_json::to_string(&w.snapshot()).unwrap();
    let snap: Value = serde_json::from_str(&text).unwrap();
    let mut back = Orbit::restore(LEVEL, "l", &snap).unwrap();
    assert_eq!(back.state_hash(), w.state_hash());
    let b0 = back.get(1).unwrap();
    assert_eq!(b0.x.to_bits(), w.get(1).unwrap().x.to_bits(), "bit for bit");
    assert!(b0.x.fract() != 0.0, "really a fraction: {}", b0.x);
    let rest = run(&mut back, 500, 1200);
    assert_eq!(rest[..], want[want.len() - rest.len()..]);
}

#[test]
fn nan_in_the_state_is_refused_with_its_reason() {
    let mut w = Orbit::new_world(LEVEL, "l", 7).unwrap();
    w.get_mut(1).unwrap().x = f64::NAN;
    let text = serde_json::to_string(&w.snapshot()).unwrap();
    let err = Orbit::restore(LEVEL, "l", &serde_json::from_str(&text).unwrap()).err().unwrap();
    assert!(err.contains("NaN"), "{err}");
}
