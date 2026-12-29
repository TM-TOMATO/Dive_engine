//! A small game of turns for the tests: gold, a hand of cards in the globals, and a door in the
//! level. What a command may do depends on what the one before it did, and `validate` looks into the
//! hand without asking whether the card is there, as a maker's first try does.

use dive_core::{Entity, Game, Globals, JsonScene, World};
use serde_json::{json, Map, Value};

#[derive(Clone, Default)]
pub struct Door {
    id: i64,
    /// the key that opens it (None: it is not locked)
    key: Option<String>,
}

impl Entity for Door {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { "door" }
    fn alive(&self) -> bool { true }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        m.insert("key".into(), json!(self.key));
    }
    fn from_json(m: &Map<String, Value>) -> Result<Door, String> {
        let key = match &m["key"] {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            other => return Err(format!("key: a text, not {other}")),
        };
        Ok(Door { id: m["id"].as_i64().ok_or("id")?, key })
    }
}

#[derive(Clone)]
pub struct Table {
    pub gold: i64,
    pub hand: Vec<i64>,
    pub played: Vec<i64>,
    pub weight: f64,
}

impl Globals for Table {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("gold".into(), json!(self.gold));
        m.insert("hand".into(), json!(self.hand));
        m.insert("played".into(), json!(self.played));
        m.insert("weight".into(), json!(self.weight));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let list = |k: &str| m[k].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect::<Vec<_>>()).ok_or_else(|| k.to_string());
        self.gold = m["gold"].as_i64().ok_or("gold")?;
        self.hand = list("hand")?;
        self.played = list("played")?;
        self.weight = m["weight"].as_f64().ok_or("weight")?;
        Ok(())
    }
}

pub struct Shop;
pub type W = World<Door, Table, JsonScene>;

impl Game for Shop {
    type E = Door;
    type G = Table;
    type Scene = JsonScene;
    const NAME: &'static str = "shop";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> Table { Table { gold: 5, hand: vec![3, 1, 2], played: Vec::new(), weight: 0.0 } }
    fn populate(w: &mut W) -> Result<(), String> {
        w.spawn(|id| Door { id, ..Door::default() });
        w.emit("opened", 0, || json!({}));
        Ok(())
    }
    fn describe() -> Value {
        json!({"commands": [{"type": "play", "fields": [["slot", {"int": [0, 6]}]], "doc": "play a card of the hand"},
                            {"type": "buy", "fields": [["price", {"int": [1, 5]}]], "doc": "buy a card for gold"},
                            {"type": "sell", "fields": [["slot", {"int": [0, 6]}]], "doc": "sell a card: the ones behind it move up"},
                            {"type": "look", "fields": [["at", "int"]], "doc": "look somewhere: nothing changes"}]})
    }
    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        match cmd["type"].as_str() {
            Some("play") if w.g.hand[cmd["slot"].as_u64().ok_or("slot")? as usize] == 0 => Err("an empty slot".into()),
            Some("play") => Ok(()),
            Some("buy") if cmd["price"].as_i64().is_some_and(|p| p <= w.g.gold) => Ok(()),
            Some("buy") => Err(format!("only {} gold is left", w.g.gold)),
            Some("sell" | "look") => Ok(()),
            _ => Err("unknown command".into()),
        }
    }
    fn command(w: &mut W, cmd: &Value) {
        if cmd["type"] == "play" {
            let card = std::mem::take(&mut w.g.hand[cmd["slot"].as_u64().unwrap() as usize]);
            w.g.played.push(card);
            w.emit("played", 0, || json!({"card": card, "weight": card as f64}));
        } else if cmd["type"] == "buy" {
            w.g.gold -= cmd["price"].as_i64().unwrap();
            assert!(w.g.gold >= 0, "gold below zero");
            w.g.hand.push(4);
        } else if cmd["type"] == "sell" {
            w.g.hand.remove(cmd["slot"].as_u64().unwrap() as usize); // (nobody asked whether it is there)
            w.g.gold += 1;
        }
    }
    fn systems(w: &mut W) {
        w.g.weight += 0.5;
    }
}
