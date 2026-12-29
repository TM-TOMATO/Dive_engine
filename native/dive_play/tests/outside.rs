//! Outside values (dive_core::outside): a game that declares the clock gets it as its own command,
//! at the start and then every `every` ticks; the command is in the recording, so a replay of the
//! recording alone (no clock) reaches the same state.

use dive_core::{Clock, Entity, Game, Globals, JsonScene, Outside, World};
use dive_play::backend::InProc;
use dive_play::session::Session;
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Nothing;

impl Entity for Nothing {
    fn id(&self) -> i64 { 0 }
    fn kind(&self) -> &'static str { "nothing" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, _m: &mut Map<String, Value>) {}
    fn from_json(_m: &Map<String, Value>) -> Result<Nothing, String> { Ok(Nothing) }
}

#[derive(Clone, Default)]
struct G {
    hour: i64,
    night: bool,
    /// ticks spent at night: the rules depend on the clock
    dark_ticks: i64,
    clocks: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("hour".into(), json!(self.hour));
        m.insert("night".into(), json!(self.night));
        m.insert("dark_ticks".into(), json!(self.dark_ticks));
        m.insert("clocks".into(), json!(self.clocks));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.hour = m["hour"].as_i64().ok_or("hour")?;
        self.night = m["night"].as_bool().ok_or("night")?;
        self.dark_ticks = m["dark_ticks"].as_i64().ok_or("dark_ticks")?;
        self.clocks = m["clocks"].as_i64().ok_or("clocks")?;
        Ok(())
    }
}

struct Night;

impl Game for Night {
    type E = Nothing;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "night";
    const OUTSIDE: &'static [Outside] = &[Outside { source: "clock", command: "clock", every: 120 }];

    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G { hour: -1, ..G::default() } }
    fn populate(_w: &mut World<Nothing, G, JsonScene>) -> Result<(), String> { Ok(()) }
    fn validate(_w: &World<Nothing, G, JsonScene>, cmd: &Value) -> Result<(), String> {
        match cmd["type"].as_str() {
            Some("clock") => Clock::from_cmd(cmd).map(|_| ()).ok_or_else(|| "clock: unix and offset".to_string()),
            t => Err(format!("unknown command {t:?}")),
        }
    }
    fn command(w: &mut World<Nothing, G, JsonScene>, cmd: &Value) {
        if let Some(c) = Clock::from_cmd(cmd) {
            w.g.hour = c.local().hour;
            w.g.night = !(6..20).contains(&w.g.hour);
            w.g.clocks += 1;
        }
    }
    fn systems(w: &mut World<Nothing, G, JsonScene>) {
        if w.g.night {
            w.g.dark_ticks += 1;
        }
    }
}

const LEVEL: &str = r#"{"entities": []}"#;

fn session() -> Session {
    Session::new(Box::new(InProc::<Night>::new()), LEVEL, "l", 1).unwrap()
}

/// Live play: the window feeds the clock before each advance.
fn play(s: &mut Session, start: i64, ticks: i64) {
    for _ in 0..ticks {
        let errs = s.feed_outside(dive_play::clock::now(Some(start), s.tick()));
        assert!(errs.is_empty(), "{errs:?}");
        s.advance(1, None).unwrap();
    }
}

#[test]
fn the_declared_clock_arrives_at_the_start_and_then_at_its_interval() {
    let mut s = session();
    assert_eq!(s.outside, vec![("clock".to_string(), "clock".to_string(), 120)]);
    assert_eq!(s.snap["hour"], -1, "not known before the first tick");
    // 19:59:58 where the player is: night falls two seconds (120 ticks) in
    let start = dive_play::clock::parse("2026-12-19 19:59").unwrap() + 58;
    play(&mut s, start, 1);
    assert_eq!((s.snap["hour"].as_i64(), s.snap["night"].as_bool()), (Some(19), Some(false)));
    play(&mut s, start, 299);
    assert_eq!(s.snap["clocks"], 3, "ticks 0, 120, 240");
    assert_eq!((s.snap["hour"].as_i64(), s.snap["night"].as_bool()), (Some(20), Some(true)));
    assert_eq!(s.snap["dark_ticks"], 300 - 120);
}

#[test]
fn a_replay_needs_no_clock_the_recording_has_it() {
    let start = dive_play::clock::parse("2026-12-19 19:59").unwrap() + 58;
    let mut live = session();
    play(&mut live, start, 300);
    let rep = live.make_report("x", "r001", "b").unwrap();
    let clocks: Vec<&Value> = rep["input_history"].as_array().unwrap().iter().filter(|r| r["cmd"]["type"] == "clock").collect();
    assert_eq!(clocks.len(), 3);
    assert_eq!(clocks[1]["tick"], 120);
    assert_eq!(clocks[1]["cmd"], json!({"type": "clock", "unix": start + 2, "offset": 0}));
    // the recording alone, at another time of day
    let script: Vec<Value> = rep["input_history"].as_array().unwrap().iter().map(|r| json!({"tick": r["tick"], "cmd": r["cmd"]})).collect();
    let mut again = session();
    again.advance(300, Some(&script)).unwrap();
    assert_eq!(again.snap, live.snap);
}

#[test]
fn a_report_that_is_played_on_gets_the_clock_of_now() {
    let start = dive_play::clock::parse("2026-12-19 12:00").unwrap();
    let mut live = session();
    play(&mut live, start, 200);
    let rep = live.make_report("x", "r001", "b").unwrap();
    let mut s = Session::from_report(Box::new(InProc::<Night>::new()), &rep).unwrap();
    assert_eq!((s.mismatch, &s.snap["clocks"], &s.snap["hour"]), (None, &json!(2), &json!(12)), "as recorded");
    // (it is evening by now)
    let now = dive_play::clock::parse("2026-12-19 21:00").unwrap();
    play(&mut s, now, 1);
    assert_eq!((&s.snap["clocks"], &s.snap["night"]), (&json!(3), &json!(true)));
}

#[test]
fn a_save_loads_to_the_same_moment_and_the_recording_starts_there() {
    let start = dive_play::clock::parse("2026-12-19 21:00").unwrap();
    let mut s = session();
    play(&mut s, start, 400);
    // through text, as a file would carry it
    let save: Value = serde_json::from_str(&serde_json::to_string(&s.save_data("b").unwrap()).unwrap()).unwrap();
    assert_eq!((save["tick"].as_i64(), save["game"].as_str()), (Some(400), Some("night")));
    play(&mut s, start, 200);
    assert_eq!(s.snap["dark_ticks"], 600);

    let mut other = session();
    other.load_data(&save).unwrap();
    assert_eq!(other.tick(), 400);
    assert_eq!(other.snap["dark_ticks"], 400);
    // the clock is sent again right after a load: real time moved on while the save lay
    let later = dive_play::clock::parse("2026-12-20 09:00").unwrap();
    play(&mut other, later, 10);
    assert_eq!((other.snap["hour"].as_i64(), other.snap["night"].as_bool()), (Some(9), Some(false)));
    assert_eq!(other.snap["dark_ticks"], 400, "it is day now");
    // a report made after the load replays from the loaded moment
    let rep = other.make_report("x", "r001", "b").unwrap();
    assert_eq!(rep["keyframe_tick"], 400);
    assert_eq!(rep["input_history"].as_array().unwrap().len(), 1);

    let mut bad = save.clone();
    bad["game"] = json!("other");
    assert!(other.load_data(&bad).unwrap_err().contains("another game"));
    bad = save.clone();
    bad["snapshot"]["hour"] = json!("noon");
    assert!(other.load_data(&bad).is_err());
    assert_eq!(other.tick(), 410, "a refused load changes nothing");
    play(&mut other, later, 10);
    assert_eq!(other.tick(), 420, "and the game goes on");
    // rebuilt rules after a load: the clock commands since the load are replayed, and sent anew
    other.swap_with(Box::new(InProc::<Night>::new()), true).unwrap();
    assert_eq!((other.tick(), other.snap["hour"].as_i64(), other.snap["dark_ticks"].as_i64()), (420, Some(9), Some(400)));
    let clocks = other.snap["clocks"].as_i64().unwrap();
    play(&mut other, later, 1);
    assert_eq!(other.snap["clocks"], clocks + 1, "the new rules get the clock at once");
    assert!(dive_play::clock::parse("2026-02-31 10:00").is_err(), "no such day");
    assert!(dive_play::clock::parse("2028-02-29 10:00").is_ok(), "a leap day");
}
