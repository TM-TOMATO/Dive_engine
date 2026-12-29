//! The state and the events have names of their own (tick, seed, entities; id, kind, alive; tick,
//! type, entity). A game that gives one of them to something else is told so when it is loaded, and
//! an event's own words stay true whatever a game puts in it.

use dive_core::serve::Server;
use dive_core::{step, Entity, Game, Globals, JsonScene, World};
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Card {
    id: i64,
}

impl Entity for Card {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "card" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, _m: &mut Map<String, Value>) {}
    fn from_json(m: &Map<String, Value>) -> Result<Card, String> {
        Ok(Card { id: m["id"].as_i64().ok_or("id")? })
    }
}

/// One number, under the name `N` picks.
#[derive(Clone, Default)]
struct G<const N: usize>;

const GLOBAL: [&str; 3] = ["score", "seed", "score"];
const FIELD: [&str; 3] = ["value", "value", "kind"];

impl<const N: usize> Globals for G<N> {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert(GLOBAL[N].into(), json!(5));
    }
    fn read(&mut self, _m: &Map<String, Value>) -> Result<(), String> { Ok(()) }
}

struct Cards<const N: usize>;

impl<const N: usize> Game for Cards<N> {
    type E = Card;
    type G = G<N>;
    type Scene = JsonScene;
    const NAME: &'static str = "cards";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> G<N> { G }
    fn populate(_w: &mut World<Card, G<N>, JsonScene>) -> Result<(), String> { Ok(()) }
    fn describe() -> Value {
        json!({"prefabs": [{"kind": "card", "fields": {FIELD[N]: 1}}]})
    }
    fn validate(_w: &World<Card, G<N>, JsonScene>, _cmd: &Value) -> Result<(), String> { Ok(()) }
    fn command(w: &mut World<Card, G<N>, JsonScene>, _cmd: &Value) {
        w.emit("played", 7, || json!({"type": "ace", "entity": "north", "tick": "tock", "suit": "spades"}));
    }
    fn systems(_w: &mut World<Card, G<N>, JsonScene>) {}
}

#[test]
fn a_game_that_takes_one_of_the_engines_names_is_told_when_it_is_loaded() {
    let ask = json!({"op": "describe"});
    let r = Server::<Cards<0>>::new().request(&ask);
    assert_eq!((&r["ok"], &r["game"]), (&json!(true), &json!("cards")), "{r}");
    let r = Server::<Cards<1>>::new().request(&ask);
    assert!(r["error"].as_str().is_some_and(|e| e.contains("Globals write a \"seed\"")), "{r}");
    let r = Server::<Cards<2>>::new().request(&ask);
    assert!(r["error"].as_str().is_some_and(|e| e.contains("\"card\" writes a field \"kind\"")), "{r}");
}

#[test]
fn an_events_own_words_stay_true_whatever_the_game_puts_in_it() {
    let mut w = Cards::<0>::new_world(r#"{"entities": []}"#, "l", 1).unwrap();
    step::<Cards<0>>(&mut w, &[json!({"type": "play"})]).unwrap();
    assert_eq!(w.events, vec![json!({"tick": 0, "type": "played", "entity": 7, "suit": "spades",
                                     "type_": "ace", "entity_": "north", "tick_": "tock"})]);
}
