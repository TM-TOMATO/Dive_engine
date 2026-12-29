//! Whom the window takes for the player: the first who lives; once nobody does, who lived last (the
//! camera and "game over" stay with who died just now), also in the timeline and in the developer
//! window's copy of the game.

use dive_core::{Entity, Game, Globals, JsonScene, World};
use dive_play::backend::InProc;
use dive_play::session::Session;
use serde_json::{json, Map, Value};

/// One of a team: it stays in the game when it falls, and can be helped up.
#[derive(Clone)]
struct Fighter {
    id: i64,
    up: bool,
}

impl Entity for Fighter {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "fighter" }
    fn alive(&self) -> bool { self.up }
    fn write_fields(&self, _m: &mut Map<String, Value>) {}
    fn from_json(m: &Map<String, Value>) -> Result<Fighter, String> {
        Ok(Fighter { id: m["id"].as_i64().ok_or("id")?, up: m["alive"].as_bool().ok_or("alive")? })
    }
}

#[derive(Clone, Default)]
struct G;

impl Globals for G {
    fn write(&self, _m: &mut Map<String, Value>) {}
    fn read(&mut self, _m: &Map<String, Value>) -> Result<(), String> { Ok(()) }
}

type W = World<Fighter, G, JsonScene>;

struct Team;

impl Game for Team {
    type E = Fighter;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "team";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G }
    fn populate(w: &mut W) -> Result<(), String> {
        for _ in 0..3 {
            w.spawn(|id| Fighter { id, up: true });
        }
        Ok(())
    }
    fn describe() -> Value {
        json!({"prefabs": [{"kind": "fighter", "tags": ["controllable"]}],
               "commands": [{"type": "fall", "fields": [["who", "int"]]}, {"type": "help", "fields": [["who", "int"]]}]})
    }
    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        cmd["who"].as_i64().and_then(|id| w.get(id)).map(|_| ()).ok_or("nobody".into())
    }
    fn command(w: &mut W, cmd: &Value) {
        w.get_mut(cmd["who"].as_i64().unwrap()).unwrap().up = cmd["type"] == "help";
    }
    fn systems(_w: &mut W) {}
}

const LEVEL: &str = r#"{"entities": []}"#;

fn backend() -> Box<InProc<Team>> {
    Box::new(InProc::<Team>::new())
}

fn session() -> Session {
    Session::new(backend(), LEVEL, "l", 1).unwrap()
}

fn player(s: &Session) -> Option<i64> {
    s.player().and_then(|e| e["id"].as_i64())
}

/// `ticks` ticks, the first with the fall (or the help up) of `who`.
fn turn(s: &mut Session, kind: &str, who: i64, ticks: i64) {
    s.dispatch(json!({"type": kind, "who": who})).unwrap();
    s.advance(ticks, None).unwrap();
}

/// 1 falls at tick 10, 3 at 20, 2 at 30: 2 is the last who lived.
fn fallen() -> Session {
    let mut s = session();
    assert_eq!(player(&s), Some(1), "before the first tick too");
    s.advance(10, None).unwrap();
    for (who, now) in [(1, 2), (3, 2), (2, 2)] {
        turn(&mut s, "fall", who, 10);
        assert_eq!(player(&s), Some(now), "after the fall of {who}");
    }
    s
}

#[test]
fn when_nobody_lives_it_is_the_one_who_lived_last() {
    let mut s = fallen();
    assert_eq!(s.make_report("x", "r001", "b").unwrap()["focus_entities"], json!([2]));
    turn(&mut s, "help", 3, 5);
    assert_eq!(player(&s), Some(3), "who is up again is the player");
    turn(&mut s, "fall", 3, 5);
    assert_eq!(player(&s), Some(3));
    // several falls in one run of many ticks: the rules say who it was between them
    let fall = |tick: i64, who: i64, kind: &str| json!({"tick": tick, "cmd": {"type": kind, "who": who}});
    s.advance(100, Some(&[fall(50, 1, "help"), fall(60, 2, "help"), fall(61, 1, "fall"), fall(70, 2, "fall")])).unwrap();
    assert_eq!(player(&s), Some(2));
    // nobody ever lived: the first there is
    let none = json!({"game": "team", "level": {"name": "l", "text": LEVEL}, "seed": 1, "trigger_tick": 0, "input_history": [], "state_hashes": [],
                      "keyframe_state": {"tick": 0, "seed": 1, "rng": 1, "next_id": 9, "paused": false,
                                         "entities": [{"id": 4, "kind": "fighter", "alive": false}, {"id": 8, "kind": "fighter", "alive": false}]}});
    assert_eq!(player(&Session::from_report(backend(), &none).unwrap()), Some(4));
}

#[test]
fn the_timeline_shows_who_it_was_then() {
    let mut s = fallen();
    s.advance(700, None).unwrap();
    for (tick, who) in [(5, 1), (740, 2), (11, 2), (10, 1), (31, 2), (300, 2)] {
        s.look_at(tick).unwrap();
        assert_eq!(player(&s), Some(who), "tick {tick}");
    }
    s.look_end();
    assert_eq!(player(&s), Some(2));
    // a report opened again, and its timeline
    let rep = s.make_report("x", "r001", "b").unwrap();
    let mut again = Session::from_report(backend(), &rep).unwrap();
    assert_eq!((again.mismatch, player(&again)), (None, Some(2)));
    again.look_at(9).unwrap();
    assert_eq!(player(&again), Some(1));
    // played on from before the falls, another way
    s.look_at(8).unwrap();
    s.play_from_look().unwrap();
    for who in [2, 3, 1] {
        turn(&mut s, "fall", who, 1);
    }
    assert_eq!(player(&s), Some(1));
    // new rules, by the state handed over and by playing it all again
    for replay in [false, true] {
        s.swap_with(backend(), replay).unwrap();
        assert_eq!(player(&s), Some(1), "replay {replay}");
    }
    // a play so long that its beginning is let go
    for _ in 0..22_000 {
        turn(&mut s, "fall", 2, 1);
    }
    assert!(s.look_range().unwrap().0 > 19_000 && s.recorded().1 < 6000, "{:?}", s.recorded());
    assert_eq!(player(&s), Some(1));
}

#[test]
fn the_developer_windows_copy_shows_the_same_one() {
    let mut s = fallen();
    let (from_game, _game) = std::io::pipe().unwrap();
    let mut copy = Session::mirror(backend(), LEVEL, "l", 1, dive_play::wire::Wire::new(Box::new(std::io::sink()), from_game, || {})).unwrap();
    assert_eq!(player(&copy), Some(1));
    copy.seen(&mut s.show());
    assert_eq!(player(&copy), Some(2));
    s.look_at(3).unwrap();
    copy.seen(&mut s.show());
    assert_eq!(player(&copy), Some(1));
}
