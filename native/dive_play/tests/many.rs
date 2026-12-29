//! Very many things (Game::MANY): the window's every-frame state leaves out the kinds a game
//! draws itself, while saves, rebuilds and reports still hold everything.

use dive_core::{Canvas, Entity, Game, Globals, JsonScene, World};
use dive_play::backend::InProc;
use dive_play::session::Session;
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Ent {
    id: i64,
    ship: bool,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
}

impl Entity for Ent {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { if self.ship { "ship" } else { "mote" } }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        for (k, v) in [("x", self.x), ("y", self.y), ("vx", self.vx), ("vy", self.vy)] {
            m.insert(k.into(), json!(v));
        }
    }
    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let f = |k: &str| dive_core::fmath::get_f64(m, k);
        Ok(Ent { id: m["id"].as_i64().ok_or("id")?, ship: m["kind"] == "ship", x: f("x")?, y: f("y")?, vx: f("vx")?, vy: f("vy")? })
    }
}

#[derive(Clone, Default)]
struct G;

impl Globals for G {
    fn write(&self, _m: &mut Map<String, Value>) {}
    fn read(&mut self, _m: &Map<String, Value>) -> Result<(), String> { Ok(()) }
}

type W = World<Ent, G, JsonScene>;

struct Motes;

impl Game for Motes {
    type E = Ent;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "motes";
    const CUSTOM_DRAW: bool = true;
    const MANY: &'static [&'static str] = &["mote"];

    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G }
    fn populate(w: &mut W) -> Result<(), String> {
        let n = w.scene.meta.get("motes").and_then(|v| v.as_i64()).unwrap_or(0);
        w.spawn(|id| Ent { id, ship: true, x: 480.0, y: 270.0, vx: 0.0, vy: 0.0 });
        for _ in 0..n {
            let (x, y) = (w.rng.below(960) as f64, w.rng.below(540) as f64);
            let (vx, vy) = (w.rng.below(200) as f64 / 100.0 - 1.0, w.rng.below(200) as f64 / 100.0 - 1.0);
            w.spawn(|id| Ent { id, ship: false, x, y, vx, vy });
        }
        Ok(())
    }
    fn validate(_w: &W, cmd: &Value) -> Result<(), String> {
        if cmd["type"] == "push" && cmd["vx"].is_f64() { Ok(()) } else { Err(format!("unknown command {:?}", cmd["type"])) }
    }
    fn command(w: &mut W, cmd: &Value) {
        // the ship's speed; motes near it are carried along (so a lost command shows in every mote)
        let vx = cmd["vx"].as_f64().unwrap();
        for e in w.ents.iter_mut().flatten() {
            if e.ship { e.vx = vx; } else { e.vx += vx * 0.01; }
        }
    }
    fn systems(w: &mut W) {
        for e in w.ents.iter_mut().flatten() {
            e.x += e.vx;
            e.y += e.vy;
            if !(0.0..960.0).contains(&e.x) { e.vx = -e.vx; }
            if !(0.0..540.0).contains(&e.y) { e.vy = -e.vy; }
        }
    }
    fn draw(w: &W, c: &mut Canvas) {
        let motes: Vec<[f64; 4]> = w.ents.iter().flatten().filter(|e| !e.ship).map(|e| [e.x, e.y, 2.0, 2.0]).collect();
        c.rects(&motes, "#ffd27a");
    }
}

fn session(n: i64) -> Session {
    let level = json!({"entities": [], "motes": n}).to_string();
    Session::new(Box::new(InProc::<Motes>::new()), &level, "l", 1).unwrap()
}

#[test]
fn the_every_frame_state_leaves_them_out_and_everything_else_keeps_them() {
    let mut s = session(500);
    assert!(s.lean);
    s.advance(10, None).unwrap();
    assert_eq!(s.entities().count(), 1, "only the ship");
    assert_eq!(s.snap["left_out"], json!({"mote": 500}));
    assert_eq!(s.counts()["mote"], 500, "look.json's count(mote) still sees them");
    assert_eq!(s.draw_ops([960.0, 540.0]).unwrap()[0]["n"].as_array().unwrap().len(), 500 * 4, "the game draws them, in one operation");
    assert_eq!(s.full_snap().unwrap()["entities"].as_array().unwrap().len(), 501);

    // a save holds everything; a load brings every mote back where it was
    let save = s.save_data("b").unwrap();
    assert_eq!(save["snapshot"]["entities"].as_array().unwrap().len(), 501);
    assert!(save["snapshot"].get("left_out").is_none());
    s.dispatch(json!({"type": "push", "vx": 0.5})).unwrap();
    s.advance(50, None).unwrap();
    let later = s.full_snap().unwrap();
    let mut other = session(3);
    other.load_data(&save).unwrap();
    other.dispatch(json!({"type": "push", "vx": 0.5})).unwrap();
    other.advance(50, None).unwrap();
    assert_eq!(other.full_snap().unwrap(), later);
    // after a load, rebuilt rules that must replay start from the loaded state and its commands
    other.swap_with(Box::new(InProc::<Motes>::new()), true).unwrap();
    assert_eq!(other.full_snap().unwrap(), later);
    let rep = other.make_report("x", "r002", "b").unwrap();
    assert_eq!((rep["keyframe_tick"].as_i64(), rep["keyframe_state"]["entities"].as_array().map(|a| a.len())), (Some(60), Some(501)),
               "a report right after a swap starts there, whole");

    // rebuilt rules take over with everything (the snapshot hand-over and the replay agree)
    for replay in [false, true] {
        let mut t = session(500);
        t.advance(10, None).unwrap();
        t.dispatch(json!({"type": "push", "vx": 0.5})).unwrap();
        t.advance(50, None).unwrap();
        t.swap_with(Box::new(InProc::<Motes>::new()), replay).unwrap();
        assert_eq!(t.full_snap().unwrap(), later, "replay {replay}");
    }

    // a report's keyframe is whole
    let rep = s.make_report("x", "r001", "b").unwrap();
    assert_eq!(rep["keyframe_state"]["entities"].as_array().map(|a| a.len()), Some(501));
}

/// A slow game with much in its state: its last few moves are in a report all the same, though the replay
/// takes some seconds; more of them only while it stays light.
#[test]
fn a_heavy_state_keeps_the_last_few_moves() {
    let mut s = session(400);
    let mut moves = |n: i64, every: i64| -> i64 {
        for _ in 0..n {
            s.dispatch(json!({"type": "push", "vx": 0.5})).unwrap();
            s.advance(every, None).unwrap();
        }
        s.make_report("x", "r001", "b").unwrap()["keyframe_tick"].as_i64().unwrap()
    };
    // (a state is about 48 KB: half a minute of a replay comes to more than 80 MB)
    assert_eq!(moves(4, 700), 0, "2,800 ticks, four moves");
    assert_eq!(moves(6, 50), 1200, "seven keyframes, as ever");
}

/// Not a pass/fail check of speed: prints what a frame costs. `cargo test --release -p dive_play
/// --test many -- --nocapture timing`.
#[test]
fn timing() {
    use dive_core::serve::Server;
    for n in [1000i64, 10000, 50000] {
        let level = json!({"entities": [], "motes": n}).to_string();
        let mut s = Server::<Motes>::new();
        s.request(&json!({"op": "create", "wid": "w", "level": level, "name": "l", "seed": 1}));
        let mut time = |req: Value| {
            let t = std::time::Instant::now();
            for _ in 0..10 {
                assert_eq!(s.request(&req)["ok"], json!(true));
            }
            t.elapsed().as_secs_f64() * 100.0
        };
        let full = time(json!({"op": "run", "wid": "w", "ticks": 1, "final_hash": false}));
        let lean = time(json!({"op": "run", "wid": "w", "ticks": 1, "final_hash": false, "lean": true}));
        let draw = time(json!({"op": "draw", "wid": "w", "screen": [960, 540]}));
        let ops = s.request(&json!({"op": "draw", "wid": "w", "screen": [960, 540]}))["ops"].take();
        let t = std::time::Instant::now();
        for _ in 0..10 {
            dive_play::canvas::parse_owned(ops.clone()).unwrap();
        }
        let read = t.elapsed().as_secs_f64() * 100.0;
        println!("{n:>6} motes: tick + whole state {full:.2} ms | tick + lean state {lean:.2} ms | draw list {draw:.2} ms, read by the window {read:.2} ms");
    }
}

/// The timeline: any recorded tick can be looked at again, the game in play waits untouched,
/// and play can go on from the tick looked at.
#[test]
fn looking_back_shows_earlier_ticks_and_leaves_the_game_alone() {
    let mut s = session(50);
    assert!(s.look_range().is_none(), "nothing recorded yet");
    let mut whole = std::collections::BTreeMap::new();
    for t in 0..700 {
        if t == 100 || t == 333 {
            s.dispatch(json!({"type": "push", "vx": if t == 100 { 0.5 } else { -0.25 }})).unwrap();
        }
        whole.insert(t, s.full_snap().unwrap());
        s.advance(1, None).unwrap();
    }
    let live = s.full_snap().unwrap();
    assert_eq!((s.look_range(), s.command_ticks()), (Some((0, 700)), vec![100, 333]));
    // back, forward, a single step, far back again: always the state the game had then
    for t in [650, 12, 13, 400, 399, 101, 100, 0, 699] {
        s.look_at(t).unwrap();
        assert!(s.looking());
        assert_eq!((s.tick(), s.live_tick()), (t, 700));
        assert_eq!(s.snap["left_out"]["mote"], 50, "the look is lean like the play");
        assert_eq!(s.full_snap().unwrap(), whole[&t], "tick {t}");
    }
    assert_eq!(s.commands_at(100), vec![&json!({"type": "push", "vx": 0.5})]);
    assert!(s.advance(1, None).is_err(), "the game does not run while looking back");
    s.look_at(5000).unwrap();
    assert_eq!(s.tick(), 700, "clamped to now");
    // a report filed while looking back ends at the tick looked at
    s.look_at(450).unwrap();
    let rep = s.make_report("here", "r001", "b").unwrap();
    assert_eq!((rep["trigger_tick"].as_i64(), rep["input_history"].as_array().unwrap().len()), (Some(450), 2));
    assert!(rep["state_hashes"].as_array().unwrap().iter().all(|h| h[0].as_i64().unwrap() <= 450));
    s.look_end();
    assert!(!s.looking());
    assert_eq!(s.full_snap().unwrap(), live, "the game in play is as it was");
    s.advance(1, None).unwrap();
    assert_eq!(s.tick(), 701);

    // the report, played again: the same states, no mismatch, and its whole length to look at
    let mut r = Session::from_report(Box::new(InProc::<Motes>::new()), &rep).unwrap();
    assert_eq!((r.tick(), r.mismatch, r.look_range()), (450, None, Some((0, 450))));
    assert_eq!(r.full_snap().unwrap(), whole[&450]);
    r.look_at(200).unwrap();
    assert_eq!(r.full_snap().unwrap(), whole[&200]);
    // a report whose hashes are of other rules says where it stopped agreeing
    let mut other = rep.clone();
    other["state_hashes"][3][1] = json!("0000");
    let o = Session::from_report(Box::new(InProc::<Motes>::new()), &other).unwrap();
    assert_eq!(o.mismatch, other["state_hashes"][3][0].as_i64());

    // play on from tick 200: what came after is gone, and the new course is what a report holds
    r.play_from_look().unwrap();
    assert!(!r.looking());
    assert_eq!((r.tick(), r.look_range()), (200, Some((0, 200))));
    r.dispatch(json!({"type": "push", "vx": 2.0})).unwrap();
    r.advance(150, None).unwrap();
    assert_ne!(r.full_snap().unwrap(), whole[&350], "another course than the first time");
    let rep2 = r.make_report("", "r002", "b").unwrap();
    assert_eq!(rep2["input_history"].as_array().unwrap().iter().map(|i| i["tick"].as_i64().unwrap()).collect::<Vec<_>>(), vec![100, 200]);
    let again = Session::from_report(Box::new(InProc::<Motes>::new()), &rep2).unwrap();
    assert_eq!((again.mismatch, again.tick()), (None, 350));
}
