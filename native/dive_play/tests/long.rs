//! A game left running for hours: what it has made and removed, and the commands it was given,
//! must not pile up (the world's entity list, the window's recording).

use dive_core::world::step;
use dive_core::{Entity, Game, Globals, JsonScene, World};
use dive_play::backend::InProc;
use dive_play::session::Session;
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Ent {
    id: i64,
    born: i64,
    x: i64,
}

impl Entity for Ent {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "spark" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        m.insert("born".into(), json!(self.born));
        m.insert("x".into(), json!(self.x));
    }
    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let i = |k: &str| m.get(k).and_then(|v| v.as_i64()).ok_or(format!("spark: no {k}"));
        Ok(Ent { id: i("id")?, born: i("born")?, x: i("x")? })
    }
}

#[derive(Clone, Default)]
struct G {
    wind: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("wind".into(), json!(self.wind));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.wind = m.get("wind").and_then(|v| v.as_i64()).unwrap_or(0);
        Ok(())
    }
}

type W = World<Ent, G, JsonScene>;

/// Two sparks are made every tick and each lives ten ticks: twenty alive at any time, for ever.
struct Sparks;

impl Game for Sparks {
    type E = Ent;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "sparks";

    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G::default() }
    fn populate(_w: &mut W) -> Result<(), String> { Ok(()) }
    fn validate(_w: &W, cmd: &Value) -> Result<(), String> {
        if cmd["type"] == "wind" && cmd["to"].is_i64() { Ok(()) } else { Err(format!("unknown command {:?}", cmd["type"])) }
    }
    fn command(w: &mut W, cmd: &Value) {
        w.g.wind = cmd["to"].as_i64().unwrap_or(0);
    }
    fn systems(w: &mut W) {
        let (tick, wind) = (w.tick, w.g.wind);
        for id in w.ids_where(|e| tick - e.born >= 10) {
            w.despawn(id);
        }
        for e in w.ents.iter_mut().flatten() {
            e.x += wind;
        }
        for _ in 0..2 {
            let x = w.rng.below(100) as i64;
            w.spawn(|id| Ent { id, born: tick, x });
        }
    }
}

const LEVEL: &str = r#"{"entities": []}"#;

#[test]
fn a_world_stays_as_small_as_what_is_alive_in_it() {
    let mut w: W = World::new(Sparks::scene(LEVEL, "l").unwrap(), 7, G::default());
    for t in 0..5000 {
        let cmds = if t % 50 == 0 { vec![json!({"type": "wind", "to": t % 3})] } else { Vec::new() };
        step::<Sparks>(&mut w, &cmds).unwrap();
    }
    assert_eq!(w.next_id, 10_001, "ids are never given twice");
    assert_eq!(w.ents.iter().flatten().count(), 20);
    assert!(w.ents.len() <= 100, "the places of the 9,980 removed ones are gone: {}", w.ents.len());
    // found by id, in id order, wherever they now are in the list
    let ids = w.ids_where(|_| true);
    assert!(ids.windows(2).all(|p| p[0] < p[1]) && ids[0] > 9_900, "{ids:?}");
    for id in &ids {
        assert_eq!(w.get(*id).map(|e| e.id), Some(*id));
    }
    assert!(w.get(1).is_none() && w.get(0).is_none() && w.get(-3).is_none() && w.get(10_001).is_none());
    w.despawn(1); // gone long ago: nothing happens
    // a world read back from the state goes on exactly as this one does
    let mut again: W = World::from_snapshot(Sparks::scene(LEVEL, "l").unwrap(), &w.snapshot(), G::default()).unwrap();
    for _ in 0..200 {
        step::<Sparks>(&mut w, &[]).unwrap();
        step::<Sparks>(&mut again, &[]).unwrap();
    }
    assert_eq!(w.state_hash(), again.state_hash());

    // a state edited by hand: any order is read, the same id twice is refused
    let mut snap = w.snapshot();
    snap["entities"].as_array_mut().unwrap().reverse();
    let back: W = World::from_snapshot(Sparks::scene(LEVEL, "l").unwrap(), &snap, G::default()).unwrap();
    assert_eq!(back.state_hash(), w.state_hash());
    let first = snap["entities"][0].clone();
    snap["entities"].as_array_mut().unwrap().push(first);
    let e = World::<Ent, G, JsonScene>::from_snapshot(Sparks::scene(LEVEL, "l").unwrap(), &snap, G::default()).err().unwrap();
    assert!(e.contains("two entities have the id"), "{e}");
}

#[test]
fn the_recording_of_a_long_play_keeps_only_what_can_still_be_reached() {
    let mut s = Session::new(Box::new(InProc::<Sparks>::new()), LEVEL, "l", 1).unwrap();
    // a command every tick, for a little over eleven minutes of play
    for t in 0..40_000 {
        s.dispatch(json!({"type": "wind", "to": t % 5})).unwrap();
        s.advance(1, None).unwrap();
    }
    let (all, log, hashes) = s.recorded();
    assert!(all < 25_000 && log < 25_000 && hashes < 400, "not all 40,000: {all} {log} {hashes}");
    let (first, last) = s.look_range().unwrap();
    assert_eq!(last, 40_000);
    // everything the timeline shows can still be looked at, and a report still starts at its keyframe
    s.look_at(first).unwrap();
    assert_eq!(s.tick(), first);
    assert_eq!(s.commands_at(first).len(), 1);
    s.look_end();
    let rep = s.make_report("x", "r001", "b").unwrap();
    assert_eq!(rep["keyframe_tick"], first);
    assert_eq!(rep["input_history"].as_array().unwrap().len() as i64, last - first);
    // rebuilt rules that must replay start from the oldest kept state and end at the same moment
    let now = s.full_snap().unwrap();
    s.swap_with(Box::new(InProc::<Sparks>::new()), true).unwrap();
    assert_eq!(s.full_snap().unwrap(), now);
}

#[test]
fn a_refused_command_stops_the_run_at_its_tick_and_the_ticks_before_it_stay() {
    let script = [json!({"tick": 2, "cmd": {"type": "wind", "to": 3}}), json!({"tick": 5, "cmd": {"type": "storm"}}),
                  json!({"tick": 6, "cmd": {"type": "wind", "to": 1}})];
    let mut s = Session::new(Box::new(InProc::<Sparks>::new()), LEVEL, "l", 1).unwrap();
    let e = s.advance(8, Some(&script)).unwrap_err();
    assert!(e.starts_with("tick 5:") && e.contains("storm"), "{e}");
    assert_eq!(s.tick(), 5, "the five ticks before it ran, and the window knows");
    let (all, log, _) = s.recorded();
    assert_eq!((all, log), (1, 1), "what was refused, and what was to come after it, is not in the recording");
    // the game goes on from there, the same as one that never had the refused command
    s.advance(3, None).unwrap();
    let mut t = Session::new(Box::new(InProc::<Sparks>::new()), LEVEL, "l", 1).unwrap();
    t.advance(8, Some(&script[..1])).unwrap();
    assert_eq!(s.full_snap().unwrap(), t.full_snap().unwrap());
    // and what it recorded replays to the same moment
    let rep = s.make_report("x", "r001", "b").unwrap();
    let mut again = Session::from_report(Box::new(InProc::<Sparks>::new()), &rep).unwrap();
    again.look_at(8).unwrap();
    assert_eq!(again.tick(), 8);
    // a report that has a command these rules refuse (it was made on others) opens all the same:
    // the play goes on without it, and says from where it is another play
    let mut old = rep.clone();
    old["input_history"] = json!([{"tick": 2, "src": "human", "cmd": {"type": "wind", "to": 3}},
                                  {"tick": 4, "src": "human", "cmd": {"type": "storm"}}]);
    let mut other = Session::from_report(Box::new(InProc::<Sparks>::new()), &old).unwrap();
    assert_eq!((other.tick(), other.mismatch, again.mismatch), (8, Some(4), None));
    assert_eq!(other.full_snap().unwrap(), t.full_snap().unwrap(), "the same as a play that never had it");
    other.look_at(6).unwrap();
    assert_eq!(other.tick(), 6);
    // refused on the very first tick: nothing ran, nothing is left queued
    assert!(s.advance(2, Some(&[json!({"tick": 8, "cmd": {"type": "storm"}})])).is_err());
    assert_eq!(s.tick(), 8);
    s.advance(1, None).unwrap();
    assert_eq!(s.tick(), 9);
}
