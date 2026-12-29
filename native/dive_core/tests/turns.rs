//! Games of turns: a command changes what the next one may do, a hand is a list that can be asked
//! for a place it does not have, the first thing happens while the level is made.

mod shop;

use dive_core::serve::Server;
use dive_core::world::{MAX_IDS, PANICKED};
use dive_core::{step, Game, JsonScene, Pcg32, TileScene, TileSet, World};
use serde_json::{json, Value};
use shop::{Shop, W};

const LEVEL: &str = r#"{"entities": []}"#;

fn play(slot: i64) -> Value {
    json!({"type": "play", "slot": slot})
}

fn buy(price: i64) -> Value {
    json!({"type": "buy", "price": price})
}

fn sell(slot: i64) -> Value {
    json!({"type": "sell", "slot": slot})
}

fn served() -> Server<Shop> {
    let mut s = Server::<Shop>::new();
    assert_eq!(s.request(&json!({"op": "create", "wid": "w", "level": LEVEL, "name": "l", "seed": 0}))["ok"], true);
    s
}

#[test]
fn a_command_that_the_one_before_it_made_impossible_is_left_out() {
    let mut w = Shop::new_world(LEVEL, "l", 0).unwrap();
    // the same card twice, and more gold than there is
    let left_out = step::<Shop>(&mut w, &[play(0), play(0), buy(4), buy(4), play(1)]).unwrap();
    assert_eq!(left_out, vec![(1, "an empty slot".to_string()), (3, "only 1 gold is left".to_string())]);
    assert_eq!((w.g.played.clone(), w.g.gold), (vec![3, 1], 1), "the others were done, in their order");
    // one that is refused as the state is before the tick: nothing of the tick happened
    let before = w.state_hash();
    assert!(step::<Shop>(&mut w, &[play(2), play(0)]).is_err());
    assert_eq!(w.state_hash(), before);
}

#[test]
fn a_run_says_which_of_two_equal_commands_was_left_out() {
    let mut s = served();
    let run = json!({"op": "run", "wid": "w", "ticks": 2, "inputs": [[0, play(9)], [0, play(0)], [0, play(0)], [1, buy(9)]], "skip_refused": true});
    let r = s.request(&run);
    let skipped: Vec<(i64, i64)> = r["skipped"].as_array().unwrap().iter().map(|x| (x[0].as_i64().unwrap(), x[3].as_i64().unwrap())).collect();
    assert_eq!(skipped, vec![(0, 0), (0, 2), (1, 0)], "{r}");
    assert_eq!(r["snapshot"]["played"], json!([3]), "{r}");
}

#[test]
fn an_error_while_a_command_is_only_checked_does_not_take_the_game_away() {
    let mut s = served();
    let r = s.request(&json!({"op": "validate", "wid": "w", "cmd": play(9)}));
    assert_eq!((&r["ok"], &r["world_dropped"]), (&json!(false), &Value::Null), "{r}");
    assert!(r["error"].as_str().unwrap().contains("index out of bounds"), "{r}");
    let r = s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[0, play(9)]]}));
    assert_eq!((&r["stop_reason"], &r["tick"]), (&json!("refused"), &json!(0)), "{r}");
    let r = s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[0, play(1)]]}));
    assert_eq!(r["snapshot"]["played"], json!([1]), "the game goes on: {r}");
}

#[test]
fn an_error_in_the_second_check_leaves_the_command_out_like_a_refusal() {
    // (three cards: the third one is there as the tick begins, and gone once the first is sold)
    let mut w = Shop::new_world(LEVEL, "l", 0).unwrap();
    let left_out = step::<Shop>(&mut w, &[sell(0), play(2), play(0)]).unwrap();
    assert_eq!((left_out.len(), left_out[0].0, w.g.played.clone()), (1, 1, vec![1]));
    // (dive/hunt.py knows a crash by how the reason begins)
    assert!(left_out[0].1.starts_with(PANICKED) && left_out[0].1.contains("index out of bounds"), "{left_out:?}");
    assert_eq!(PANICKED, "the rules stopped with an error while they checked it (panic)");
    let mut s = served();
    let r = s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[0, sell(0)], [0, play(2)]]}));
    assert_eq!((&r["ok"], &r["skipped"][0][3], &r["snapshot"]["gold"]), (&json!(true), &json!(1), &json!(6)), "{r}");
    // an error in the tick itself: the state is half done, so the world goes
    let r = s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[1, sell(9)]]}));
    assert_eq!((&r["ok"], &r["world_dropped"]), (&json!(false), &json!(true)), "{r}");
}

#[test]
fn what_happens_while_the_level_is_made_is_told_with_the_first_tick() {
    let mut s = served();
    let types = |r: &Value| r["events"].as_array().unwrap().iter().map(|e| e["type"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    // (and to who made it: the state of tick 0 does not hold it, and a world put back to it is told what to tell)
    let made = s.request(&json!({"op": "create", "wid": "w", "level": LEVEL, "name": "l", "seed": 0}));
    assert_eq!(types(&made), ["opened"], "{made}");
    for (events, told) in [(Value::Null, vec![]), (made["events"].clone(), vec!["opened"])] {
        s.request(&json!({"op": "restore", "wid": "again", "level": LEVEL, "name": "l", "snapshot": made["snapshot"], "events": events}));
        assert_eq!(types(&s.request(&json!({"op": "run", "wid": "again", "ticks": 1}))), told);
        assert_eq!(types(&s.request(&json!({"op": "run", "wid": "again", "ticks": 1}))), [""; 0]);
    }
    let mut run = |ticks: i64, inputs: Value| s.request(&json!({"op": "run", "wid": "w", "ticks": ticks, "inputs": inputs}));
    let r = run(1, json!([[0, play(0)]]));
    assert_eq!(types(&r), ["opened", "played"], "{r}");
    assert_eq!(types(&run(1, json!([]))), [""; 0]);
    // (a state that is put back had its beginning before)
    let snap = r["snapshot"].clone();
    s.request(&json!({"op": "restore", "wid": "w", "level": LEVEL, "name": "l", "snapshot": snap}));
    assert_eq!(types(&s.request(&json!({"op": "run", "wid": "w", "ticks": 1}))), [""; 0]);
}

#[test]
fn a_run_until_an_event_reads_3_and_3_0_as_the_same_number() {
    for (weight, stops) in [(json!(3), true), (json!(3.0), true), (json!(3.5), false), (json!("3"), false)] {
        let r = served().request(&json!({"op": "run", "wid": "w", "ticks": 5, "inputs": [[1, play(0)]], "until": {"event": "played", "where": {"weight": weight}}}));
        assert_eq!(r["stop_reason"] == "condition_met", stops, "{weight}: {r}");
    }
}

#[test]
fn a_level_can_give_a_value_to_a_field_that_has_none() {
    #[derive(Clone)]
    struct Placed(Value);
    impl dive_core::SceneData for Placed {
        fn describe(&self) -> Value { Value::Null }
        fn props(&self) -> Result<Vec<((i64, i64), serde_json::Map<String, Value>)>, String> {
            Ok(vec![((5, 2), self.0.as_object().unwrap().clone())])
        }
    }
    let with = |fields: Value| {
        let mut w: World<shop::Door, shop::Table, Placed> = World::new(Placed(fields), 0, Shop::new_globals());
        w.spawn_at(5, 2, |_| <shop::Door as dive_core::Entity>::from_json(json!({"id": 1, "key": null}).as_object().unwrap()).unwrap());
        dive_core::world::apply_props(&mut w).map(|_| w.snapshot()["entities"][0]["key"].clone())
    };
    assert_eq!(with(json!({"key": "red"})), Ok(json!("red")));
    assert!(with(json!({"key": 7})).unwrap_err().contains("key: a text"), "what does not fit is still refused, by the entity itself");
}

#[test]
fn a_game_that_has_made_billions_of_things_can_still_be_put_back() {
    let w = Shop::new_world(LEVEL, "l", 0).unwrap();
    let mut snap = w.snapshot();
    snap["next_id"] = json!(5_000_000_000i64);
    snap["entities"][0]["id"] = json!(4_999_999_990i64);
    let mut w: W = Shop::restore(LEVEL, "l", &snap).unwrap();
    assert!(w.get(4_999_999_990).is_some() && w.get(1).is_none() && w.get(-1).is_none() && w.get(i64::MAX).is_none());
    let id = w.spawn(|_| <shop::Door as dive_core::Entity>::from_json(json!({"id": 5_000_000_000i64, "key": null}).as_object().unwrap()).unwrap());
    assert_eq!((id, w.slot(id)), (5_000_000_000, Some(1)));
    snap["next_id"] = json!(MAX_IDS + 1);
    assert!(Shop::restore(LEVEL, "l", &snap).is_err(), "a damaged state is still refused");
}

const TILES: &[(u8, &str)] = &[(b' ', "empty"), (b'#', "solid"), (b'-', "oneway")];
const DOTS: &[(u8, &str)] = &[(b'.', "empty"), (b'#', "solid")];

fn rows(tiles: &[(u8, &str)], text: &str) -> Result<Vec<String>, String> {
    let sc = TileScene::parse(text, "t", &TileSet { tiles, glyphs: b"P", edge_x: None, edge_y: None })?;
    Ok(sc.rows.iter().map(|r| String::from_utf8(r.clone()).unwrap()).collect())
}

#[test]
fn a_map_keeps_its_empty_rows_and_a_row_of_dashes_is_a_row() {
    // (the space is the empty tile: rows of nothing are rows, also the ones with no space in them)
    assert_eq!(rows(TILES, "   \n#P#\n\n###\n").unwrap(), ["   ", "# #", "   ", "###"]);
    // (no space in the game's tiles: a blank line between two rows is an empty row all the same)
    assert_eq!(rows(DOTS, "\n#P#\n  \n###\n\n").unwrap(), ["#.#", "...", "###"]);
    // a bridge as wide as the separator is long, in a map without a header
    assert_eq!(rows(TILES, " P\n---\n\n#####").unwrap(), ["     ", "---  ", "     ", "#####"]);
    // three dashes in the header's own text
    let sc = |t: &str| TileScene::parse(t, "t", &TileSet { tiles: DOTS, glyphs: b"P", edge_x: None, edge_y: None });
    let s = sc("{\"intro\": \"He left --- or did he?\",\n \"name\": \"one\"}\r\n---\r\n#P#\r\n").unwrap();
    assert_eq!((s.meta["intro"].as_str(), s.name.as_str(), s.rows.len()), (Some("He left --- or did he?"), "t", 1));
    assert_eq!(rows(DOTS, "---\n#.#").unwrap(), ["#.#"], "a separator with nothing above it");
    assert!(sc("{\"name\": \"one\"\n---\n#P#").unwrap_err().contains("level header is not a JSON object"), "a broken header is said to be one");
    assert_eq!(sc("\n  \n").unwrap_err(), "empty level");
}

#[test]
fn a_copied_level_has_its_own_name_and_a_mark_before_its_text_is_passed_over() {
    let s = JsonScene::parse("\u{feff}{\"name\": \"one\", \"w\": 3}", "two").unwrap();
    assert_eq!((&*s.name, json!(s.meta)), ("two", json!({"w": 3})));
    let s = TileScene::parse("\u{feff}{\"name\": \"one\"}\n---\n#P#", "two", &TileSet { tiles: DOTS, glyphs: b"P", edge_x: None, edge_y: None }).unwrap();
    assert_eq!((&*s.name, &s.meta["name"], s.rows.len()), ("two", &json!("one"), 1));
    assert_eq!(rows(DOTS, "\u{feff}#P#").unwrap(), ["#.#"], "a map without a header");
}

#[test]
fn a_random_number_reaches_as_far_as_it_is_asked_to() {
    let mut r = Pcg32::new(42);
    // from dive.rng.Pcg32(42)
    assert_eq!([r.below(50_000_000_000), r.below(6), r.below(1 << 32), r.below((1 << 32) + 1)], BELOW_42);
    let far = (0..100).map(|_| r.below(50_000_000_000)).max().unwrap();
    assert!(far > 40_000_000_000, "{far}");
}

const BELOW_42: [i64; 4] = [23501019305, 3, 1143034755, 1930385286];

#[test]
fn a_json_level_of_a_game_without_a_map_is_an_empty_object_too() {
    assert!(JsonScene::parse("{}", "l").is_ok());
}
