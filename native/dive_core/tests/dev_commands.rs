//! The maker's commands (`Game::DEV_COMMANDS`): what a game's developer tools send (spawn ten
//! enemies, skip the wave). They are commands like any other while the game is being made, they
//! are marked in the game's description, and a game exported for players refuses them.
//! (A test file of its own: the refusal is for the whole process and is not undone.)

use dive_core::world::{describe, validate};
use dive_core::{refuse_dev_commands, step, Entity, Game, Globals, JsonScene, World};
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Coin {
    id: i64,
}

impl Entity for Coin {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "coin" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, _m: &mut Map<String, Value>) {}
    fn from_json(m: &Map<String, Value>) -> Result<Coin, String> {
        Ok(Coin { id: m["id"].as_i64().ok_or("id")? })
    }
}

#[derive(Clone, Default)]
struct G {
    score: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("score".into(), json!(self.score));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.score = m["score"].as_i64().ok_or("score")?;
        Ok(())
    }
}

struct Coins;

type W = World<Coin, G, JsonScene>;

impl Game for Coins {
    type E = Coin;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "coins";
    const DEV_COMMANDS: &'static [&'static str] = &["dev_coins"];
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G { G::default() }
    fn populate(_w: &mut W) -> Result<(), String> { Ok(()) }
    fn describe() -> Value {
        json!({"commands": [{"type": "take", "fields": [], "doc": "take a coin"},
                            {"type": "dev_coins", "fields": [["n", "int"]], "doc": "developer tools: n coins appear"}]})
    }
    fn validate(_w: &W, cmd: &Value) -> Result<(), String> {
        match cmd["type"].as_str() {
            Some("take") => Ok(()),
            Some("dev_coins") if cmd["n"].as_i64().is_some_and(|n| (1..=9).contains(&n)) => Ok(()),
            Some("dev_coins") => Err("dev_coins.n: 1 to 9".into()),
            t => Err(format!("unknown command {t:?}")),
        }
    }
    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some("take") => w.g.score += 1,
            _ => {
                for _ in 0..cmd["n"].as_i64().unwrap_or(0) {
                    w.spawn(|id| Coin { id });
                }
            }
        }
    }
    fn systems(_w: &mut W) {}
}

#[test]
fn the_makers_commands_are_marked_and_an_exported_game_refuses_them() {
    let d = describe::<Coins>();
    assert_eq!(d["commands"][0].get("dev"), None, "a command of the play is as it was");
    assert_eq!(d["commands"][1]["dev"], json!(true));

    // while the game is being made: a command like any other, checked by the game
    let mut w = Coins::new_world(r#"{"entities": []}"#, "l", 1).unwrap();
    let dev = json!({"type": "dev_coins", "n": 3});
    assert!(validate::<Coins>(&w, &dev).is_ok());
    assert_eq!(validate::<Coins>(&w, &json!({"type": "dev_coins", "n": 99})).unwrap_err(), "dev_coins.n: 1 to 9");
    step::<Coins>(&mut w, &[dev.clone(), json!({"type": "take"})]).unwrap();
    assert_eq!((w.snapshot()["entities"].as_array().unwrap().len(), w.g.score), (3, 1));

    // exported for players
    refuse_dev_commands();
    let e = validate::<Coins>(&w, &dev).unwrap_err();
    assert!(e.contains("dev_coins") && e.contains("exported game"), "{e}");
    let before = w.state_hash();
    assert!(step::<Coins>(&mut w, &[dev]).is_err(), "a tick with one is not played");
    assert_eq!(w.state_hash(), before);
    step::<Coins>(&mut w, &[json!({"type": "take"})]).unwrap();
    assert_eq!(w.g.score, 2, "the play's own commands go on");
    assert_eq!(describe::<Coins>()["commands"][1]["dev"], json!(true));
}
