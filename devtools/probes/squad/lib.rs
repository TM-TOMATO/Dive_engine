//! squad: a probe game (devtools/any_game.py), unlike the others on purpose. A turn-based tactics
//! game on a tile map. Nobody is "the player": there are several units to command, at the start
//! none at all, and later ones have later ids. A unit stands on a cell (`col`, `row`): it has no
//! x, no y and no size. A promoted unit is of another kind from then on. What may be done depends on
//! the moment: an order without a unit and a cell that is taken are refused, so a player who tries
//! things is refused all the time. Three names the engine knows from other games mean something else
//! here: "input" is a list, "completed" a number and "over" a text. Much of the state is Korean text
//! and large numbers. Its level files are called .board.

use dive_core::{Entity, Game, Globals, Input, TileScene, TileSet, World};
use serde_json::{json, Map, Value};

const TILES: &[(u8, &str)] = &[(b'.', "empty"), (b'#', "solid")];
const TO: [(&str, i64, i64); 5] = [("north", 0, -1), ("east", 1, 0), ("south", 0, 1), ("west", -1, 0), ("wait", 0, 0)];
const MAX_UNITS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Soldier,
    Captain,
    Goblin,
}

const KINDS: [(Kind, &str); 3] = [(Kind::Soldier, "soldier"), (Kind::Captain, "captain"), (Kind::Goblin, "goblin")];

#[derive(Clone, Debug)]
pub struct Unit {
    pub id: i64,
    pub kind: Kind,
    pub alive: bool,
    pub col: i64,
    pub row: i64,
    pub hp: i64,
}

impl Entity for Unit {
    fn id(&self) -> i64 {
        self.id
    }
    fn kind(&self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self.kind).unwrap().1
    }
    fn alive(&self) -> bool {
        self.alive
    }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        for (k, v) in [("col", self.col), ("row", self.row), ("hp", self.hp)] {
            m.insert(k.into(), json!(v));
        }
    }
    fn from_json(m: &Map<String, Value>) -> Result<Unit, String> {
        let i = |k: &str| m.get(k).and_then(Value::as_i64).ok_or_else(|| format!("entity field {k:?} missing"));
        let name = m.get("kind").and_then(Value::as_str).unwrap_or("");
        let kind = KINDS.iter().find(|k| k.1 == name).ok_or_else(|| format!("unknown entity kind {name:?}"))?.0;
        Ok(Unit { id: i("id")?, kind, alive: m.get("alive") == Some(&json!(true)), col: i("col")?, row: i("row")?, hp: i("hp")? })
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub orders: Vec<String>, // "input" in the state: the last orders
    pub cleared: i64,        // "completed": how many waves
    pub over: String,        // a text: empty while the game goes on
    pub turn: i64,
    pub gold: i64,
    pub said: String,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("input".into(), json!(self.orders));
        m.insert("completed".into(), json!(self.cleared));
        m.insert("over".into(), json!(self.over));
        m.insert("turn".into(), json!(self.turn));
        m.insert("gold".into(), json!(self.gold));
        m.insert("said".into(), json!(self.said));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let i = |k: &str| m.get(k).and_then(Value::as_i64).ok_or_else(|| k.to_string());
        let s = |k: &str| m.get(k).and_then(Value::as_str).map(String::from).ok_or_else(|| k.to_string());
        self.orders = m.get("input").and_then(Value::as_array).ok_or("input")?.iter().filter_map(|v| v.as_str().map(String::from)).collect();
        (self.cleared, self.turn, self.gold) = (i("completed")?, i("turn")?, i("gold")?);
        (self.over, self.said) = (s("over")?, s("said")?);
        Ok(())
    }
}

type W = World<Unit, G>;

fn ours(w: &W) -> Vec<i64> {
    w.ids_where(|e| e.alive && e.kind != Kind::Goblin)
}

fn free(w: &W, col: i64, row: i64) -> bool {
    w.scene.tile(col, row) == b'.' && (0..w.scene.height()).contains(&row) && !w.ents.iter().flatten().any(|e| e.alive && (e.col, e.row) == (col, row))
}

fn goblins_come(w: &mut W) {
    for (_, col, row) in w.scene.spawns.clone() {
        if free(w, col, row) {
            w.spawn(|id| Unit { id, kind: Kind::Goblin, alive: true, col, row, hp: 2 });
        }
    }
}

pub struct Squad;

impl Game for Squad {
    type E = Unit;
    type G = G;
    type Scene = TileScene;
    const NAME: &'static str = "squad";
    const CUSTOM_INPUT: bool = true;

    fn scene(text: &str, name: &str) -> Result<TileScene, String> {
        TileScene::parse(text, name, &TileSet { tiles: TILES, glyphs: b"g", edge_x: None, edge_y: Some(b'#') })
    }

    fn new_globals() -> G {
        G { gold: 9_000_000_000_000, said: "부대를 배치하세요".into(), ..G::default() }
    }

    fn populate(w: &mut W) -> Result<(), String> {
        goblins_come(w);
        Ok(())
    }

    fn describe() -> Value {
        let f = |kind: Kind| Self::fields_of(&Unit { id: 0, kind, alive: true, col: 0, row: 0, hp: 2 });
        json!({
            "config": {
                "tile": 1, "tiles": [[".", "empty"], ["#", "solid"]],
                "about": "A turn-based tactics game on a tile map; units stand on cells (col, row).",
                "units": "cells",
                "cell": ["col", "row"],
            },
            "commands": [
                {"type": "deploy", "fields": [["col", {"int": [0, 11]}], ["row", {"int": [0, 7]}]], "doc": "a new soldier on a free cell; four at most"},
                {"type": "order", "fields": [["to", {"enum": TO.map(|t| t.0)}]], "doc": "\"entity\": which unit (the first when it is not said)"},
                {"type": "end_turn", "fields": [], "doc": "the goblins act"},
            ],
            "prefabs": [
                {"kind": "soldier", "map_char": "s", "tags": ["controllable"], "fields": f(Kind::Soldier), "brief": [["hp", "hp"]]},
                {"kind": "captain", "map_char": "C", "tags": ["controllable"], "fields": f(Kind::Captain), "brief": [["hp", "hp"]]},
                {"kind": "goblin", "glyph": "g", "map_char": "g", "tags": ["enemy"], "fields": f(Kind::Goblin), "brief": [["hp", "hp"]]},
            ],
            "globals": Self::globals_json(),
        })
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        match cmd["type"].as_str() {
            Some("deploy") => match (cmd["col"].as_i64(), cmd["row"].as_i64()) {
                (Some(_), Some(_)) if ours(w).len() >= MAX_UNITS => Err(format!("{MAX_UNITS} units at most")),
                (Some(col), Some(row)) if !free(w, col, row) => Err(format!("the cell {col},{row} is not free")),
                (Some(_), Some(_)) => Ok(()),
                _ => Err("deploy needs col and row".into()),
            },
            Some("order") => {
                let all = ours(w);
                if all.is_empty() {
                    return Err("no unit yet: deploy one first".into());
                }
                if let Some(e) = cmd.get("entity") {
                    if !e.as_i64().is_some_and(|i| all.contains(&i)) {
                        return Err(format!("entity {e} is not controllable; controllable entity ids: {all:?}"));
                    }
                }
                if TO.iter().any(|t| cmd["to"] == t.0) { Ok(()) } else { Err("order.to: north, east, south, west or wait".into()) }
            }
            Some("end_turn") => Ok(()),
            _ => Err(format!("unknown command type {}", cmd["type"])),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        if !w.g.over.is_empty() {
            return;
        }
        match cmd["type"].as_str() {
            Some("deploy") => {
                let (col, row) = (cmd["col"].as_i64().unwrap_or(0), cmd["row"].as_i64().unwrap_or(0));
                if free(w, col, row) && ours(w).len() < MAX_UNITS {
                    let id = w.spawn(|id| Unit { id, kind: Kind::Soldier, alive: true, col, row, hp: 3 });
                    w.g.gold -= 1_000_000_000;
                    w.emit("deployed", id, || json!({"type": "soldier", "col": col, "row": row})); // (an event has a "type" of its own)
                }
            }
            Some("order") => {
                let Some(id) = cmd.get("entity").and_then(Value::as_i64).or_else(|| ours(w).first().copied()) else { return };
                let Some(&(to, dc, dr)) = TO.iter().find(|t| cmd["to"] == t.0) else { return };
                w.g.orders.push(to.into());
                if w.g.orders.len() > 5 {
                    w.g.orders.remove(0);
                }
                let (col, row) = { let u = w.get(id).unwrap(); (u.col + dc, u.row + dr) };
                let foe = w.ids_where(|e| e.alive && e.kind == Kind::Goblin && (e.col, e.row) == (col, row)).first().copied();
                if let Some(foe) = foe {
                    let hp = { let f = w.get_mut(foe).unwrap(); f.hp -= 1; f.hp };
                    if hp == 0 {
                        w.despawn(foe);
                        w.get_mut(id).unwrap().kind = Kind::Captain; // the same unit, of another kind from now on
                        w.g.said = format!("{id}번 병사가 대장이 되었다");
                        w.emit("promoted", id, || json!({}));
                    }
                } else if free(w, col, row) {
                    let u = w.get_mut(id).unwrap();
                    (u.col, u.row) = (col, row);
                }
            }
            Some("end_turn") => {
                w.g.turn += 1;
                for g in w.ids_where(|e| e.alive && e.kind == Kind::Goblin) {
                    let (gc, gr) = { let e = w.get(g).unwrap(); (e.col, e.row) };
                    let far = |w: &W, i: i64| { let u = w.get(i).unwrap(); (u.col - gc).abs() + (u.row - gr).abs() };
                    let Some(prey) = ours(w).into_iter().min_by_key(|&i| (far(w, i), i)) else { continue };
                    if far(w, prey) == 1 {
                        let hit = 1 + w.rng.below(2);
                        let hp = { let u = w.get_mut(prey).unwrap(); u.hp -= hit; u.hp };
                        if hp <= 0 {
                            w.despawn(prey);
                            w.emit("fallen", prey, || json!({}));
                        }
                    } else {
                        let u = w.get(prey).unwrap();
                        let step = if u.col != gc { ((u.col - gc).signum(), 0) } else { (0, (u.row - gr).signum()) };
                        if free(w, gc + step.0, gr + step.1) {
                            let e = w.get_mut(g).unwrap();
                            (e.col, e.row) = (gc + step.0, gr + step.1);
                        }
                    }
                }
                if w.g.gold < 8_990_000_000_000 {
                    w.g.over = "파산".into();
                }
                if w.ids_where(|e| e.alive && e.kind == Kind::Goblin).is_empty() {
                    w.g.cleared += 1;
                    w.emit("wave_cleared", 0, || json!({"n": 1}));
                    goblins_come(w);
                }
            }
            _ => {}
        }
    }

    fn systems(_w: &mut W) {}

    fn input(w: &W, i: &Input) -> Vec<Value> {
        let mut out = Vec::new();
        for (key, to) in [("Up", "north"), ("Right", "east"), ("Down", "south"), ("Left", "west")] {
            if i.pressed(key) && !ours(w).is_empty() {
                out.push(json!({"type": "order", "to": to}));
            }
        }
        if i.pressed("Enter") {
            out.push(json!({"type": "end_turn"}));
        }
        if let Some(m) = i.mouse.filter(|m| m.left.pressed) {
            out.push(json!({"type": "deploy", "col": m.x.floor() as i64, "row": m.y.floor() as i64}));
        }
        out
    }
}
