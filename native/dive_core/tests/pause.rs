//! The game's own pause: the built-in command {"type": "pause", "on": bool}. Ticks go on and are
//! part of the play; `Game::paused` says what a paused tick does (as it stands: nothing).

use dive_core::{step, Entity, Game, Globals, JsonScene, World};
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Walker {
    id: i64,
    x: i64,
}

impl Entity for Walker {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "walker" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        m.insert("x".into(), json!(self.x));
    }
    fn from_json(m: &Map<String, Value>) -> Result<Walker, String> {
        Ok(Walker { id: m["id"].as_i64().ok_or("id")?, x: m["x"].as_i64().ok_or("x")? })
    }
}

#[derive(Clone, Default)]
struct G {
    speed: i64,
    ghost: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("speed".into(), json!(self.speed));
        m.insert("ghost".into(), json!(self.ghost));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.speed = m["speed"].as_i64().ok_or("speed")?;
        self.ghost = m["ghost"].as_i64().ok_or("ghost")?;
        Ok(())
    }
}

fn validate(cmd: &Value) -> Result<(), String> {
    cmd["speed"].as_i64().map(|_| ()).ok_or_else(|| "speed: a whole number".to_string())
}

type W = World<Walker, G, JsonScene>;

fn populate(w: &mut W) {
    w.g.speed = 1;
    w.spawn(|id| Walker { id, x: 0 });
}

fn walk(w: &mut W) {
    let v = w.g.speed;
    for id in w.ids_where(|_| true) {
        w.get_mut(id).unwrap().x += v;
    }
}

/// A game that leaves the pause as it stands.
struct Plain;

impl Game for Plain {
    type E = Walker;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "plain";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G::default() }
    fn populate(w: &mut World<Walker, G, JsonScene>) -> Result<(), String> {
        populate(w);
        Ok(())
    }
    fn validate(_w: &World<Walker, G, JsonScene>, cmd: &Value) -> Result<(), String> { validate(cmd) }
    fn command(w: &mut World<Walker, G, JsonScene>, cmd: &Value) { w.g.speed = cmd["speed"].as_i64().unwrap_or(1); }
    fn systems(w: &mut World<Walker, G, JsonScene>) { walk(w) }
}

/// A game where pausing is part of the play: while the world stands still a ghost walks on, and
/// it takes the speed command too.
struct Ghost;

impl Game for Ghost {
    type E = Walker;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "ghost";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G::default() }
    fn populate(w: &mut World<Walker, G, JsonScene>) -> Result<(), String> {
        populate(w);
        Ok(())
    }
    fn validate(_w: &World<Walker, G, JsonScene>, cmd: &Value) -> Result<(), String> { validate(cmd) }
    fn command(w: &mut World<Walker, G, JsonScene>, cmd: &Value) { w.g.speed = cmd["speed"].as_i64().unwrap_or(1); }
    fn systems(w: &mut World<Walker, G, JsonScene>) { walk(w) }
    fn paused(w: &mut World<Walker, G, JsonScene>, commands: &[Value]) {
        for c in commands.iter().filter(|c| c.get("speed").is_some()) {
            w.g.speed = c["speed"].as_i64().unwrap_or(1);
        }
        w.g.ghost += w.g.speed;
    }
}

const LEVEL: &str = r#"{"entities": []}"#;
const ON: &str = r#"{"type": "pause", "on": true}"#;
const OFF: &str = r#"{"type": "pause", "on": false}"#;

fn cmd(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn x(w: &W) -> i64 {
    w.snapshot()["entities"][0]["x"].as_i64().unwrap()
}

#[test]
fn a_paused_tick_counts_and_changes_nothing_else() {
    let mut w = Plain::new_world(LEVEL, "l", 1).unwrap();
    for _ in 0..10 {
        step::<Plain>(&mut w, &[]).unwrap();
    }
    let before = w.snapshot();
    assert!(before.get("paused").is_none(), "a state that was never paused reads (and hashes) as it always did");
    // the tick it begins is paused already, and the other commands of a paused tick are dropped
    step::<Plain>(&mut w, &[cmd(ON), json!({"speed": 5})]).unwrap();
    assert_eq!(w.events.iter().map(|e| e["type"].as_str().unwrap()).collect::<Vec<_>>(), ["paused"]);
    for _ in 0..49 {
        step::<Plain>(&mut w, &[json!({"speed": 9})]).unwrap();
    }
    let mut now = w.snapshot();
    assert_eq!((now["tick"].as_i64(), now["paused"].as_bool(), x(&w)), (Some(60), Some(true), 10));
    now.as_object_mut().unwrap().remove("paused");
    now["tick"] = json!(10);
    assert_eq!(now, before, "nothing but the tick moved");
    assert!(w.events.is_empty(), "said once, when it began");
    // a snapshot taken while paused restores paused
    let back = Plain::restore(LEVEL, "l", &serde_json::from_str(&serde_json::to_string(&w.snapshot()).unwrap()).unwrap()).unwrap();
    assert!(back.paused && back.state_hash() == w.state_hash());
    // the tick it ends runs as any other, with its commands
    step::<Plain>(&mut w, &[json!({"speed": 3}), cmd(OFF)]).unwrap();
    assert_eq!(w.events[0]["type"], "resumed");
    assert_eq!((w.tick, x(&w), w.snapshot().get("paused").is_none()), (61, 13, true));
    // asked twice, said once; and it must say which way
    step::<Plain>(&mut w, &[cmd(OFF)]).unwrap();
    assert!(w.events.is_empty());
    assert!(step::<Plain>(&mut w, &[json!({"type": "pause"})]).unwrap_err().contains("\"on\""));
    assert_eq!(w.tick, 62, "a refused tick did not run");
}

#[test]
fn a_game_may_make_the_pause_part_of_the_play() {
    let mut w = Ghost::new_world(LEVEL, "l", 1).unwrap();
    let mut same = Ghost::new_world(LEVEL, "l", 1).unwrap();
    for t in 0..40 {
        let cmds = match t {
            5 => vec![cmd(ON)],
            10 => vec![json!({"speed": 4})],
            25 => vec![cmd(OFF)],
            _ => vec![],
        };
        step::<Ghost>(&mut w, &cmds).unwrap();
        step::<Ghost>(&mut same, &cmds).unwrap();
    }
    // 5 ticks walked, 20 paused (5 at speed 1, 15 at speed 4: the ghost's), 15 walked at speed 4
    assert_eq!((x(&w), w.g.ghost, w.tick), (5 + 15 * 4, 5 + 15 * 4, 40));
    assert_eq!(w.state_hash(), same.state_hash(), "the same commands at the same ticks: the same play");
}
