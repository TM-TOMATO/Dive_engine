//! Games in which little happens for long: the player thinks between two moves, the game is paused,
//! a report is made of the very first moment. What was done last must be in the recording.

#[path = "../../dive_core/tests/shop/mod.rs"]
mod shop;

use dive_core::{Game, JsonScene};
use dive_play::backend::InProc;
use dive_play::session::{Queue, Sent, Session};
use serde_json::{json, Value};
use shop::{Door, Shop, Table, W};

const LEVEL: &str = r#"{"entities": []}"#;

fn session() -> Session {
    Session::new(Box::new(InProc::<Shop>::new()), LEVEL, "l", 1).unwrap()
}

fn play(slot: i64) -> Value {
    json!({"type": "play", "slot": slot})
}

fn sell(slot: i64) -> Value {
    json!({"type": "sell", "slot": slot})
}

fn report(s: &mut Session) -> Value {
    s.make_report("x", "r001", "b").unwrap()
}

fn open(rep: &Value) -> Session {
    Session::from_report(Box::new(InProc::<Shop>::new()), rep).unwrap()
}

fn commands(rep: &Value) -> Vec<&Value> {
    rep["input_history"].as_array().unwrap().iter().map(|r| &r["cmd"]).collect()
}

/// The shop as a game of plans: orders are taken while it is paused.
struct Planned;

impl Game for Planned {
    type E = Door;
    type G = Table;
    type Scene = JsonScene;
    const NAME: &'static str = "shop";
    const COMMANDS_IN_PAUSE: bool = true;
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Shop::scene(text, name) }
    fn new_globals() -> Table { Shop::new_globals() }
    fn populate(w: &mut W) -> Result<(), String> { Shop::populate(w) }
    fn describe() -> Value { Shop::describe() }
    fn validate(w: &W, cmd: &Value) -> Result<(), String> { Shop::validate(w, cmd) }
    fn command(w: &mut W, cmd: &Value) { Shop::command(w, cmd) }
    fn systems(w: &mut W) { Shop::systems(w) }
    fn paused(w: &mut W, orders: &[Value]) {
        for (n, c) in orders.iter().filter(|c| c["type"] != "pause").enumerate() {
            if n == 0 || Shop::validate(w, c).is_ok() {
                Shop::command(w, c);
            }
        }
    }
}

#[test]
fn a_report_of_a_slow_game_holds_the_last_moves_however_long_ago() {
    let mut s = session();
    s.advance(60, None).unwrap();
    s.dispatch(play(0)).unwrap();
    // a minute and more of thought, a look at the menu in between (a pause is no move)
    s.advance(3000, None).unwrap();
    s.dispatch(json!({"type": "pause", "on": true})).unwrap();
    s.advance(600, None).unwrap();
    s.dispatch(json!({"type": "pause", "on": false})).unwrap();
    s.advance(3000, None).unwrap();
    let rep = report(&mut s);
    assert_eq!((&rep["keyframe_tick"], &rep["input_history"][0]["cmd"]), (&json!(0), &play(0)));
    assert_eq!(s.look_range(), Some((0, 6660)));
    s.look_at(61).unwrap();
    assert_eq!(s.snap["played"], json!([3]), "the timeline reaches the move");
    s.look_end();
    let again = Session::from_report(Box::new(InProc::<Shop>::new()), &rep).unwrap();
    assert_eq!((again.tick(), again.mismatch), (6660, None));

    // with many moves after it, the last half minute is enough
    for n in 0..40 {
        s.dispatch(json!({"type": "buy", "price": 1})).err(); // (refused once the gold is gone: no move)
        if n < 3 {
            s.dispatch(play(3 + n)).ok();
        }
        s.advance(10, None).unwrap();
    }
    assert_eq!(report(&mut s)["keyframe_tick"], 0, "a handful of moves: still all of it");
    // ten minutes are the most, moves or not
    s.advance(40_000, None).unwrap();
    let first = report(&mut s)["keyframe_tick"].as_i64().unwrap();
    assert!((s.tick() - 36_600..=s.tick() - 36_000).contains(&first), "{first} of {}", s.tick());
}

#[test]
fn a_game_with_many_commands_keeps_the_last_half_minute() {
    let mut s = session();
    for t in 0..4000 {
        s.dispatch(json!({"type": "look", "at": t})).unwrap();
        s.advance(1, None).unwrap();
    }
    assert_eq!(report(&mut s)["keyframe_tick"], 2100, "seven keyframes, as ever");
}

#[test]
fn a_report_carries_the_hash_of_its_very_moment() {
    // the first moment of all: nothing ran yet
    let mut s = session();
    let rep = report(&mut s);
    assert_eq!((&rep["keyframe_tick"], &rep["trigger_tick"], &rep["state_hashes"][0][0]), (&json!(0), &json!(0), &json!(0)));
    let hash = rep["state_hashes"][0][1].clone();
    assert_eq!(hash.as_str().unwrap().len(), 16);
    // twenty ticks: no multiple of sixty among them
    s.dispatch(play(1)).unwrap();
    s.advance(20, None).unwrap();
    let rep = report(&mut s);
    assert_eq!((rep["state_hashes"].as_array().unwrap().len(), &rep["state_hashes"][0][0]), (1, &json!(20)));
    let open = |rep: &Value| Session::from_report(Box::new(InProc::<Shop>::new()), rep).unwrap().mismatch;
    assert_eq!(open(&rep), None);
    let mut other = rep.clone();
    other["state_hashes"][0][1] = hash;
    assert_eq!(open(&other), Some(20), "another state at the end is said to be one");
    // looking back: the report ends at the moment looked at, and the hash is that one's
    s.advance(70, None).unwrap();
    s.look_at(20).unwrap();
    assert_eq!(report(&mut s)["state_hashes"], rep["state_hashes"]);
}

#[test]
fn a_report_after_the_rules_failed_holds_what_they_failed_on() {
    let mut s = session();
    s.dispatch(play(0)).unwrap();
    s.advance(70, None).unwrap();
    s.dispatch(sell(9)).unwrap();
    let why = s.advance(1, None).unwrap_err();
    assert!(why.contains("panic"), "{why}");
    assert!(s.advance(1, None).is_err(), "the world is gone");
    let rep = report(&mut s);
    assert_eq!((&rep["trigger_tick"], commands(&rep)), (&json!(70), vec![&play(0), &sell(9)]), "once, however often it is tried");
    let failed = rep["failed"].as_str().unwrap();
    assert!(failed.starts_with("right after this moment, within 1 tick(s), the rules failed: ") && failed.contains(&why), "{failed}");
    assert_eq!(rep["state_hashes"].as_array().unwrap().iter().map(|h| &h[0]).collect::<Vec<_>>(), [60, 70]);
    // it opens at the last whole moment, which is the one it was
    let again = open(&rep);
    assert_eq!((again.tick(), again.mismatch, &again.snap), (70, None, &s.snap));
    // the timeline reaches back all the same, and a report made there says nothing of it
    s.look_at(30).unwrap();
    let back = report(&mut s);
    assert_eq!((commands(&back), back.get("failed")), (vec![&play(0)], None));
    // played on from there: what they failed on is no part of the new course
    s.play_from_look().unwrap();
    s.dispatch(play(1)).unwrap();
    s.advance(60, None).unwrap();
    let on = report(&mut s);
    assert_eq!((commands(&on), on.get("failed"), open(&on).mismatch), (vec![&play(0), &play(1)], None, None));

    // the rules are mended: the game goes on from the last whole moment, and only what ran is played again
    for replay in [false, true] {
        let mut s = session();
        s.dispatch(play(0)).unwrap();
        s.advance(5, None).unwrap();
        s.dispatch(sell(9)).unwrap();
        s.advance(3, None).unwrap_err();
        s.swap_with(Box::new(InProc::<Shop>::new()), replay).unwrap();
        assert_eq!((s.tick(), &s.snap["gold"], &s.snap["hand"]), (5, &json!(5), &json!([0, 1, 2])));
        s.dispatch(sell(0)).unwrap();
        s.advance(3, None).unwrap();
        let rep = report(&mut s);
        assert_eq!((commands(&rep), rep.get("failed"), open(&rep).mismatch), (vec![&sell(0)], None, None));
    }
}

#[test]
fn what_the_level_did_while_it_was_made_is_in_every_play_of_it() {
    let told = |s: &Session| s.events.iter().map(|e| e["type"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let mut s = session();
    s.advance(1, None).unwrap();
    assert_eq!(told(&s), ["opened"]);
    let mut rep = report(&mut s);
    assert_eq!((&rep["keyframe_tick"], &rep["setup_events"][0]["type"]), (&json!(0), &json!("opened")));
    assert_eq!(told(&open(&rep)), ["opened"]);
    // looked at again tick by tick, and played on from the very beginning
    s.advance(20, None).unwrap();
    s.look_at(0).unwrap();
    s.look_at(1).unwrap();
    assert_eq!(told(&s), ["opened"]);
    s.look_at(0).unwrap();
    s.play_from_look().unwrap();
    s.advance(1, None).unwrap();
    assert_eq!(told(&s), ["opened"]);
    // new rules before the first tick, handed the state or making the level themselves
    for replay in [false, true] {
        let mut s = session();
        s.swap_with(Box::new(InProc::<Shop>::new()), replay).unwrap();
        s.advance(1, None).unwrap();
        assert_eq!(told(&s), ["opened"], "replay {replay}");
        assert_eq!(report(&mut s)["setup_events"], rep["setup_events"]);
    }
    // (a report of before they were kept, and one that begins later)
    rep.as_object_mut().unwrap().remove("setup_events");
    assert_eq!(told(&open(&rep)), [""; 0]);
    let save = s.save_data("b").unwrap();
    s.load_data(&save).unwrap();
    assert_eq!(report(&mut s).get("setup_events"), None);
}

#[test]
fn of_two_equal_commands_in_a_tick_the_recording_holds_the_one_that_was_done() {
    let mut s = session();
    s.dispatch(play(0)).unwrap();
    s.dispatch(play(0)).unwrap(); // (allowed as the state is before the tick; the first takes the card away)
    s.dispatch(play(2)).unwrap();
    s.advance(3, None).unwrap();
    assert_eq!(s.snap["played"], json!([3, 2]));
    let rep = report(&mut s);
    let cmds: Vec<&Value> = rep["input_history"].as_array().unwrap().iter().map(|r| &r["cmd"]).collect();
    assert_eq!(cmds, [&play(0), &play(2)]);
    assert_eq!(Session::from_report(Box::new(InProc::<Shop>::new()), &rep).unwrap().mismatch, None);
}

#[test]
fn what_a_developer_tool_sends_during_a_pause_waits_for_its_end() {
    let mut s = session();
    s.dispatch(json!({"type": "pause", "on": true})).unwrap();
    assert!(s.next_paused(), "the tick that takes the pause is a paused one already");
    assert_eq!(s.dispatch_tool(play(0)), Ok(Sent { n: 1, waits: true }));
    s.advance(100, None).unwrap();
    assert_eq!((&s.snap["paused"], &s.snap["played"]), (&json!(true), &json!([])));
    assert_eq!(s.dispatch_tool(json!({"type": "buy", "price": 9})).unwrap_err(), "only 5 gold is left");
    s.dispatch(json!({"type": "pause", "on": false})).unwrap();
    assert_eq!(s.dispatch_tool(play(1)), Ok(Sent { n: 2, waits: false }), "the pause ends with the next tick");
    s.advance(1, None).unwrap();
    assert_eq!(s.snap["played"], json!([3, 1]), "in the order they were sent");
    let rep = report(&mut s);
    assert_eq!(Session::from_report(Box::new(InProc::<Shop>::new()), &rep).unwrap().snap["played"], json!([3, 1]));
    // a game that takes orders while it is paused gets it at once
    let mut s = Session::new(Box::new(InProc::<Planned>::new()), LEVEL, "l", 1).unwrap();
    s.dispatch(json!({"type": "pause", "on": true})).unwrap();
    s.advance(5, None).unwrap();
    assert_eq!(s.dispatch_tool(play(0)), Ok(Sent { n: 1, waits: false }));
    s.advance(1, None).unwrap();
    assert_eq!((&s.snap["paused"], &s.snap["played"]), (&json!(true), &json!([3])));
    // (rules that no longer do, mid-pause)
    s.swap(Box::new(InProc::<Shop>::new())).unwrap();
    assert_eq!(s.dispatch_tool(play(1)), Ok(Sent { n: 2, waits: true }));
}

#[test]
fn a_tools_command_is_known_by_its_number_until_it_ran() {
    let q = |last: u64, next: &[u64], waits: &[u64]| Queue { last, next: next.to_vec(), waits: waits.to_vec(), refused: Default::default() };
    let mut s = session();
    assert_eq!(s.queue(), q(0, &[], &[]));
    s.dispatch(play(2)).unwrap(); // (a key's: not a tool's)
    s.dispatch_tool(play(0)).unwrap();
    assert!(s.dispatch_tool(json!({"type": "buy", "price": 9})).is_err());
    s.dispatch_tool(play(1)).unwrap();
    assert_eq!(s.queue(), q(2, &[1, 2], &[]), "a refused one has no number");
    assert!(s.look_at(0).is_err(), "nothing to look back at");
    assert_eq!(s.queue(), q(2, &[1, 2], &[]));
    // new rules at the same moment: the buttons pressed are still to come, but for what these do not take
    s.swap(Box::new(InProc::<Shop>::new())).unwrap();
    assert_eq!(s.queue(), q(2, &[1, 2], &[]));
    s.advance(1, None).unwrap();
    assert_eq!((s.queue(), &s.snap["played"]), (q(2, &[], &[]), &json!([3, 1])));
    // in the game's own pause they wait for its end, whatever ticks go by
    s.dispatch(json!({"type": "pause", "on": true})).unwrap();
    s.dispatch_tool(play(2)).unwrap();
    s.advance(30, None).unwrap();
    assert_eq!(s.queue(), q(3, &[], &[3]));
    s.dispatch(json!({"type": "pause", "on": false})).unwrap();
    s.advance(1, None).unwrap();
    assert_eq!((s.queue(), &s.snap["played"]), (q(3, &[], &[]), &json!([3, 1, 2])));
    // what is let go is not said to come: playing on from an earlier moment, a loaded save
    s.dispatch_tool(json!({"type": "buy", "price": 1})).unwrap();
    s.look_at(5).unwrap();
    assert_eq!(s.queue(), q(4, &[4], &[]), "looking back lets go of nothing");
    assert_eq!(s.play_from_look().unwrap(), [3, 4], "what ran after that moment, and what had not run yet");
    assert_eq!(s.queue(), q(4, &[], &[]));
    assert_eq!(s.play_from_look().unwrap(), [0; 0], "(not looking back)");
    let save = s.save_data("b").unwrap();
    s.dispatch_tool(json!({"type": "buy", "price": 1})).unwrap();
    s.load_data(&save).unwrap();
    assert_eq!(s.queue(), q(5, &[], &[]));
}

/// The shop where nobody can buy or play (an order of its own, `rest`, is taken).
struct Shut;

impl Game for Shut {
    type E = Door;
    type G = Table;
    type Scene = JsonScene;
    const NAME: &'static str = "shop";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Shop::scene(text, name) }
    fn new_globals() -> Table { Shop::new_globals() }
    fn populate(w: &mut W) -> Result<(), String> { Shop::populate(w) }
    fn describe() -> Value { Shop::describe() }
    fn validate(_: &W, cmd: &Value) -> Result<(), String> {
        if cmd["type"] == "sell" { Ok(()) } else { Err("the shop is shut".into()) }
    }
    fn command(w: &mut W, cmd: &Value) { Shop::command(w, cmd) }
    fn systems(w: &mut W) { Shop::systems(w) }
}

#[test]
fn what_a_tool_sent_before_a_pause_that_begins_in_the_same_tick_waits_for_its_end() {
    let pause = |on: bool| json!({"type": "pause", "on": on});
    // the button first and the pause after it, both before the next tick, which is the pause's first
    let mut s = session();
    assert_eq!(s.dispatch_tool(play(0)), Ok(Sent { n: 1, waits: false }));
    s.dispatch(play(2)).unwrap(); // (a key's: gone with the pause, as ever)
    s.dispatch(pause(true)).unwrap();
    assert!(s.drops("play") && !s.drops("buy"), "the tick to come is one that takes no orders");
    s.advance(10, None).unwrap();
    assert_eq!((s.queue().next.len(), s.queue().waits, &s.snap["played"], s.snap["paused"] == json!(true)), (0, vec![1], &json!([]), true));
    s.dispatch(pause(false)).unwrap();
    assert!(!s.drops("play"));
    s.advance(1, None).unwrap();
    assert_eq!((s.queue().waits.len(), &s.snap["played"]), (0, &json!([3])));
    // a tool's own button for the pause waits for nothing: it is what ends it
    assert_eq!(s.dispatch_tool(pause(true)), Ok(Sent { n: 2, waits: false }));
    s.advance(1, None).unwrap();
    assert_eq!(s.dispatch_tool(play(1)), Ok(Sent { n: 3, waits: true }));
    assert_eq!(s.dispatch_tool(pause(false)), Ok(Sent { n: 4, waits: false }));
    s.advance(1, None).unwrap();
    assert_eq!((s.snap["paused"] == json!(true), &s.snap["played"]), (false, &json!([3, 1])));
    // ... and the recording of all that plays the same again
    let rep = report(&mut s);
    let again = open(&rep);
    assert_eq!((again.mismatch, &again.snap["played"]), (None, &json!([3, 1])));
}

#[test]
fn a_tools_command_that_is_refused_later_says_why() {
    let buy = |price: i64| json!({"type": "buy", "price": price});
    let refused = |s: &Session| s.queue().refused.to_vec();
    let gold = |n: i64| format!("only {n} gold is left");
    // in its tick: two that are both possible before it, and one of them after the other
    let mut s = session();
    [buy(4), buy(4)].into_iter().for_each(|c| assert!(s.dispatch_tool(c).is_ok()));
    s.advance(1, None).unwrap();
    assert_eq!((refused(&s), s.queue().next.len(), &s.snap["gold"]), (vec![(2, gold(1))], 0, &json!(1)));
    // (a key's has no number and is told as before)
    [buy(1), buy(1)].into_iter().for_each(|c| assert!(s.dispatch(c).is_ok()));
    s.advance(1, None).unwrap();
    assert_eq!((refused(&s).len(), s.dropped.len()), (1, 1));
    // at the end of a pause: it was possible when it was sent
    let mut s = session();
    s.dispatch(json!({"type": "pause", "on": true})).unwrap();
    s.advance(1, None).unwrap();
    s.dispatch_tool(buy(4)).unwrap();
    s.dispatch_tool(buy(3)).unwrap();
    s.dispatch(json!({"type": "pause", "on": false})).unwrap();
    s.advance(1, None).unwrap();
    assert_eq!((refused(&s), &s.snap["gold"]), (vec![(2, gold(1))], &json!(1)));
    // new rules that do not take it, before its tick and in a pause
    for paused in [false, true] {
        let mut s = session();
        if paused {
            s.dispatch(json!({"type": "pause", "on": true})).unwrap();
            s.advance(1, None).unwrap();
        }
        s.dispatch_tool(buy(1)).unwrap();
        s.dispatch_tool(sell(0)).unwrap();
        s.swap(Box::new(InProc::<Shut>::new())).unwrap();
        let q = s.queue();
        assert_eq!((q.refused.to_vec(), if paused { q.waits } else { q.next }), (vec![(1, "the shop is shut".into())], vec![2]), "paused: {paused}");
    }
    // all of a tick's are told; of a whole play the last of them are enough
    let mut s = session();
    for round in 1..=8 {
        (0..301).for_each(|_| { s.dispatch_tool(buy(3)).unwrap(); });
        s.advance(1, None).unwrap();
        assert_eq!((refused(&s).len(), refused(&s).last().unwrap().0), (2000.min(300 * round), s.queue().last));
        s.look_at(0).unwrap();
        s.play_from_look().unwrap();
    }
}
