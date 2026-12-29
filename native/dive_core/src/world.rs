//! The world: entities by ascending id, world RNG, globals, events, snapshots and state hash.

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::rng::Pcg32;
use crate::scene::{SceneData, TileScene};

/// A game's entity type (usually one struct with a kind enum). `write_fields` adds the
/// entity's fields (everything except id, kind, alive) to its snapshot object; `from_json`
/// reads one snapshot entity back (the inverse, used to restore keyframes).
pub trait Entity: Clone + Sized {
    fn id(&self) -> i64;
    fn kind(&self) -> &'static str;
    fn alive(&self) -> bool;
    fn write_fields(&self, m: &mut Map<String, Value>);
    fn from_json(m: &Map<String, Value>) -> Result<Self, String>;
}

/// A game's global state; `write` adds its top-level snapshot keys (Python: world.g), `read`
/// takes them back from a snapshot (missing keys keep their defaults).
pub trait Globals: Clone {
    fn write(&self, m: &mut Map<String, Value>);
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String>;
}

/// A game: its scene format, how a level is populated, commands and the systems of one tick.
pub trait Game {
    type E: Entity;
    type G: Globals;
    /// The level format: TileScene for tile games, JsonScene for games without a grid (3D).
    type Scene: SceneData;
    const NAME: &'static str;

    fn scene(level_text: &str, name: &str) -> Result<Self::Scene, String>;
    fn new_globals() -> Self::G;
    /// Spawn the level's entities into a fresh world. (What it emits is handed out with the events
    /// of the first tick.)
    fn populate(w: &mut World<Self::E, Self::G, Self::Scene>) -> Result<(), String>;
    /// Rebuild derived state (e.g. the player id) after create or restore.
    fn after_load(_w: &mut World<Self::E, Self::G, Self::Scene>) {}
    /// Can the rules go on from this state? Asked about what comes from outside, a level as it is
    /// loaded and a save as it is read: the one player is there, no value is one the rules would
    /// trip over (see `within`). Not asked about the states the rules made themselves (a
    /// report's keyframes, the timeline, a code change): what a bug made must still be seen.
    fn check_state(_w: &World<Self::E, Self::G, Self::Scene>) -> Result<(), String> {
        Ok(())
    }
    /// Check a command without applying it (type, fields, controllable entity, and whether the state
    /// allows it: the gold is there, the card is in the hand). A tick's commands are all checked
    /// against the state before the tick; each after the first is checked once more when its turn
    /// comes, and left out when the ones before it made it impossible.
    fn validate(w: &World<Self::E, Self::G, Self::Scene>, cmd: &Value) -> Result<(), String>;
    /// Apply a command that `validate` took of this very state. A tick's commands come in their order.
    fn command(w: &mut World<Self::E, Self::G, Self::Scene>, cmd: &Value);
    /// All systems of one tick, in stage order.
    fn systems(w: &mut World<Self::E, Self::G, Self::Scene>);
    /// One tick while the game is paused (`World::paused`: the built-in command
    /// {"type": "pause", "on": true}, which the window sends for the pause key and the pause
    /// menu). The tick still counts and is recorded, so a pause is part of the play and of its
    /// replay. As it stands nothing moves and the tick's other commands are dropped. A game where
    /// pausing is part of the play does its own thing here (some systems go on, some commands
    /// are taken). `commands` were all checked against the state before the tick and none is applied
    /// yet: a game that takes several calls its own `validate` before each one after the first (two
    /// orders for the same gold). Keep timers as counters, not as differences of `w.tick`: the tick
    /// goes on.
    fn paused(_w: &mut World<Self::E, Self::G, Self::Scene>, _commands: &[Value]) {}
    /// True when `paused` takes commands: what the developer tools send during a pause (a brush, an
    /// order) then goes into the paused tick at once. Otherwise it waits for the pause's end, since a
    /// paused tick would drop it.
    const COMMANDS_IN_PAUSE: bool = false;
    /// Command types that are for the game's maker only: what the developer tools' buttons send
    /// ("spawn ten enemies", "next wave", "cannot die"). They are declared, checked and applied
    /// like any other command and a report records them as they were given; but a game exported
    /// for players refuses them (`refuse_dev_commands`), and `describe` marks them "dev": true so
    /// that the automatic bug hunt does not play them.
    const DEV_COMMANDS: &'static [&'static str] = &[];
    /// True when this game paints with `draw` (the window then asks for the canvas each tick, and
    /// look.json draws only the kinds it lists).
    const CUSTOM_DRAW: bool = false;
    /// The draw hook: paint this moment on the canvas (dive_core::canvas). Read-only, display
    /// only; anything animated should depend on `w.tick`. That goes on in the game's own pause
    /// (`w.paused` tells it): what has to stand still then goes by a counter that `systems` raises.
    fn draw(_w: &World<Self::E, Self::G, Self::Scene>, _c: &mut crate::canvas::Canvas) {}
    /// True when this game reads raw input with `input` (the window then calls it before each
    /// advance, next to look.json's key map).
    const CUSTOM_INPUT: bool = false;
    /// True when the input hook wants typed text (`Input::text`, `Input::composing`): the window
    /// then lets the system's text input (IME) compose in the game window.
    const TEXT_INPUT: bool = false;
    /// The input hook: turn the mouse and keys into this game's commands. Read-only; the
    /// commands are validated and recorded like any other. Send a held command only when it
    /// differs from what the world already has, or every frame fills the recording.
    fn input(_w: &World<Self::E, Self::G, Self::Scene>, _i: &crate::input::Input) -> Vec<Value> {
        Vec::new()
    }
    /// A tool screen's picture (look.json tools.tabs {"part": "screen", "name"}): what the game
    /// draws for its maker in the developer tools, a map, a graph, a grid to paint on. The
    /// canvas is the screen's own (`t.size` units, the layers and the camera mean nothing here;
    /// no shaders, no pictures drawn into or made in code). Read-only, display only. It is asked
    /// for when the moment, the mouse over it or the tab's values change.
    fn tool_draw(_w: &World<Self::E, Self::G, Self::Scene>, _t: &crate::input::Tool, _c: &mut crate::canvas::Canvas) {}
    /// The mouse and keys on a tool screen -> commands (name them in `DEV_COMMANDS`). Read-only;
    /// the commands are validated and recorded like any other and go in at the next tick. Also
    /// `Tool::select(id)` to choose an entity in the tools. Called while a button is down or
    /// changes, the wheel turns or a key goes down over the screen.
    fn tool_input(_w: &World<Self::E, Self::G, Self::Scene>, _t: &crate::input::Tool) -> Vec<Value> {
        Vec::new()
    }
    /// True when this game makes its own sound with `sound` (the window then calls it after each
    /// advance, next to look.json's event sounds).
    const CUSTOM_SOUND: bool = false;
    /// The sound hook: ask the speakers for this moment's sound (dive_core::sound). `events` are
    /// the events of the ticks just run. Read-only, display only.
    fn sound(_w: &World<Self::E, Self::G, Self::Scene>, _events: &[Value], _m: &mut crate::sound::Mix) {}
    /// The outside values this game wants (dive_core::outside): only these are read and recorded.
    const OUTSIDE: &'static [crate::outside::Outside] = &[];

    /// Kinds there are very many of (bullets, particles, a crowd) that the game draws itself in
    /// its draw hook: the window then does not receive them every frame. look.json cannot draw
    /// them, the developer tools do not list them and they cannot be pointed at; `count(kind)`
    /// still counts them. Recordings, hashes, saves and reports hold everything as always.
    const MANY: &'static [&'static str] = &[];
    /// What the gateway tells the AI about this game, as JSON (lists keep their order):
    /// ```text
    ///   config    {tile, tiles: [[char, kind]], about, units, inspect_units, legend, trace_fields, ...}
    ///   commands  [{type, fields: [[name, what it takes]], doc}]
    ///             what a field takes: "int" | "float" | "bool" | "str" | {"enum": [values]} |
    ///             {"int": [least, most]} | {"float": [least, most]}. The automatic hunt can only play
    ///             the commands whose fields say which values there are (an enum, a bool, two ends)
    ///   prefabs   [{kind, glyph, map_char, tags, fields: {name: default}, brief: [[label, spec]]}]
    ///             brief spec: "field" | ["field", ...] | {"scale": n, "fields": [...]} (value / n,
    ///             1 decimal); a label ending in "?" is left out when the value is falsy
    ///   globals   {name: default}
    /// ```
    fn describe() -> Value {
        Value::Object(Map::new())
    }

    /// Fields (with defaults) of one entity, for `describe`: its snapshot entry minus id/kind/alive.
    fn fields_of(e: &Self::E) -> Value {
        let mut m = Map::new();
        e.write_fields(&mut m);
        Value::Object(m)
    }

    /// The default globals as JSON, for `describe`.
    fn globals_json() -> Value {
        let mut m = Map::new();
        Self::new_globals().write(&mut m);
        Value::Object(m)
    }

    fn new_world(level_text: &str, name: &str, seed: u64) -> Result<World<Self::E, Self::G, Self::Scene>, String> {
        let mut w = World::new(Self::scene(level_text, name)?, seed, Self::new_globals());
        Self::populate(&mut w)?;
        apply_props(&mut w)?;
        Self::after_load(&mut w);
        Self::check_state(&w).map_err(|e| format!("level: {e}"))?;
        Ok(w)
    }

    fn restore(level_text: &str, name: &str, snap: &Value) -> Result<World<Self::E, Self::G, Self::Scene>, String> {
        let mut w = World::from_snapshot(Self::scene(level_text, name)?, snap, Self::new_globals())?;
        Self::after_load(&mut w);
        Ok(w)
    }

    /// `restore` for a state that was kept outside the program (a save): it is checked too.
    fn restore_saved(level_text: &str, name: &str, snap: &Value) -> Result<World<Self::E, Self::G, Self::Scene>, String> {
        let w = Self::restore(level_text, name, snap)?;
        Self::check_state(&w).map_err(|e| format!("state: {e}"))?;
        Ok(w)
    }
}

/// For `Game::check_state`: `v`, named `what` in the message, is in lo..=hi.
pub fn within(what: &str, v: i64, lo: i64, hi: i64) -> Result<(), String> {
    if (lo..=hi).contains(&v) {
        Ok(())
    } else {
        Err(format!("{what} is {v}, not in {lo}..={hi}"))
    }
}

/// For `Game::check_state`: a direction, -1 or 1.
pub fn either_way(what: &str, v: i64) -> Result<(), String> {
    if v == -1 || v == 1 {
        Ok(())
    } else {
        Err(format!("{what} is {v}, not -1 or 1"))
    }
}

/// Positions farther than this from the origin are not a game's (their squares still fit).
pub const FAR: i64 = 1 << 29;
/// More than any counter or timer of a game reaches.
pub const MANY_TIMES: i64 = 1 << 40;

/// Give the placed entities what the level says they have of their own (`SceneData::props`):
/// only fields the kind has, with values of the field's own type.
pub fn apply_props<E: Entity, G: Globals, S: crate::scene::SceneData>(w: &mut World<E, G, S>) -> Result<(), String> {
    for ((tx, ty), fields) in w.scene.props()? {
        let at = format!("props at {tx},{ty}");
        let id = w.placed.iter().find(|p| (p.1, p.2) == (tx, ty)).map(|p| p.0).ok_or_else(|| format!("{at}: nothing is placed there"))?;
        let e = w.get(id).ok_or_else(|| format!("{at}: nothing is placed there"))?;
        let mut m = Map::new();
        m.insert("id".into(), json!(e.id()));
        m.insert("kind".into(), json!(e.kind()));
        m.insert("alive".into(), json!(e.alive()));
        e.write_fields(&mut m);
        let kind = e.kind();
        for (k, v) in fields {
            let old = m.get(&k).filter(|_| !matches!(k.as_str(), "id" | "kind" | "alive"))
                .ok_or_else(|| format!("{at}: a {kind} has no field {k:?}"))?;
            let same = match (old, &v) {
                (Value::Null, _) => true, // (nothing by default: from_json below says what it takes)
                (Value::Number(a), Value::Number(b)) => a.is_f64() || !b.is_f64(),
                (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
            };
            if !same {
                return Err(format!("{at}: {k} is {old} in a {kind}, so it cannot be {v}"));
            }
            m.insert(k, v);
        }
        let new = E::from_json(&m).map_err(|e| format!("{at}: {e}"))?;
        if let Some(e) = w.get_mut(id) {
            *e = new;
        }
    }
    w.placed.clear();
    Ok(())
}

/// The most entity ids a snapshot may claim (a damaged save must not ask for all the memory). A game
/// that makes a thousand things every tick gets there after two days without a break.
pub const MAX_IDS: i64 = 10_000_000_000;

const PAGE: usize = 1024;

/// id -> its place in `World::ents`. In pages, and a page none of whose ids lives is given back: a
/// game that makes and removes things for hours stays as small as what is alive in it.
#[derive(Clone, Default)]
struct Slots(Vec<Option<Box<Page>>>);

#[derive(Clone)]
struct Page {
    /// the place + 1 (0: no such entity)
    at: [u32; PAGE],
    living: u32,
}

impl Slots {
    #[inline]
    fn get(&self, id: i64) -> Option<usize> {
        let page = self.0.get(id as usize / PAGE)?.as_ref()?;
        (page.at[id as usize % PAGE] as usize).checked_sub(1)
    }

    fn set(&mut self, id: i64, place: usize) {
        let (n, i) = (id as usize / PAGE, id as usize % PAGE);
        if self.0.len() <= n {
            self.0.resize_with(n + 1, || None);
        }
        let page = self.0[n].get_or_insert_with(|| Box::new(Page { at: [0; PAGE], living: 0 }));
        page.living += (page.at[i] == 0) as u32;
        page.at[i] = place as u32 + 1;
    }

    fn clear(&mut self, id: i64) {
        let (n, i) = (id as usize / PAGE, id as usize % PAGE);
        let Some(Some(page)) = self.0.get_mut(n) else { return };
        page.living -= (page.at[i] != 0) as u32;
        page.at[i] = 0;
        if page.living == 0 {
            self.0[n] = None;
        }
    }
}

#[derive(Clone)]
pub struct World<E, G, S = TileScene> {
    pub scene: S,
    pub seed: u64,
    pub tick: i64,
    pub rng: Pcg32,
    /// The entities, in id order. None = despawned during this tick: the place goes when the
    /// tick ends (`tidy`), so a game that makes and removes things for hours stays as small as
    /// what is alive in it. Find one by id with `get` / `get_mut`, never by its place here.
    pub ents: Vec<Option<E>>,
    slots: Slots,
    /// how many places in `ents` are None
    holes: usize,
    pub next_id: i64,
    pub g: G,
    /// The game is paused (the built-in command "pause"): `Game::paused` runs each tick in place
    /// of the commands and systems. In the snapshot only while true.
    pub paused: bool,
    pub events: Vec<Value>,
    /// Off for pure benchmarks: emit() then builds nothing.
    pub keep_events: bool,
    /// While a level is populated: which entity came from which cell (id, tx, ty), for the
    /// level's "props". Not part of the state.
    pub placed: Vec<(i64, i64, i64)>,
}

fn get_u64(m: &Map<String, Value>, k: &str) -> Result<u64, String> {
    m.get(k).and_then(|v| v.as_u64()).ok_or_else(|| format!("snapshot: missing or bad {k:?}"))
}

impl<E: Entity, G: Globals, S: Clone> World<E, G, S> {
    pub fn new(scene: S, seed: u64, g: G) -> Self {
        World { scene, seed, tick: 0, rng: Pcg32::new(seed), ents: Vec::new(), slots: Slots::default(), holes: 0, next_id: 1, g, paused: false,
                events: Vec::new(), keep_events: true, placed: Vec::new() }
    }

    /// The world a snapshot describes (Python: World.from_snapshot).
    pub fn from_snapshot(scene: S, snap: &Value, mut g: G) -> Result<Self, String> {
        let m = snap.as_object().ok_or("snapshot is not an object")?;
        if m.contains_key("left_out") {
            return Err("snapshot: this is the window's lean look at the state (kinds left out), not a whole state".into());
        }
        g.read(m)?;
        let next_id = get_u64(m, "next_id")? as i64;
        if !(1..=MAX_IDS).contains(&next_id) {
            return Err(format!("snapshot: next_id {next_id} is outside 1..={MAX_IDS}"));
        }
        let mut list: Vec<E> = Vec::new();
        for e in m.get("entities").and_then(|v| v.as_array()).ok_or("snapshot: no entities list")? {
            let em = e.as_object().ok_or("snapshot: entity is not an object")?;
            let ent = E::from_json(em)?;
            let id = ent.id();
            if id < 1 || id >= next_id {
                return Err(format!("snapshot: entity id {id} outside 1..next_id"));
            }
            list.push(ent);
        }
        list.sort_by_key(|e| e.id()); // (a snapshot lists them in id order; one edited by hand may not)
        let mut slots = Slots::default();
        for (i, e) in list.iter().enumerate() {
            if slots.get(e.id()).is_some() {
                return Err(format!("snapshot: two entities have the id {}", e.id()));
            }
            slots.set(e.id(), i);
        }
        let ents: Vec<Option<E>> = list.into_iter().map(Some).collect();
        Ok(World {
            scene,
            seed: get_u64(m, "seed")?,
            tick: get_u64(m, "tick")? as i64,
            rng: Pcg32::from_state(get_u64(m, "rng")?),
            ents,
            slots,
            holes: 0,
            next_id,
            g,
            paused: m.get("paused").and_then(Value::as_bool).unwrap_or(false),
            events: Vec::new(),
            keep_events: true,
            placed: Vec::new(),
        })
    }

    /// Spawn the entity built by `make(id)`; returns its id.
    pub fn spawn(&mut self, make: impl FnOnce(i64) -> E) -> i64 {
        let id = self.next_id;
        self.slots.set(id, self.ents.len());
        self.ents.push(Some(make(id)));
        self.next_id += 1;
        id
    }

    /// Where the entity is in `ents` right now (until the tick ends). For code that borrows
    /// `ents` apart from the rest of the world and so cannot call `get_mut`.
    #[inline]
    pub fn slot(&self, id: i64) -> Option<usize> {
        self.slots.get(id)
    }

    /// Drop the places of despawned entities once they are most of the list. `step` calls it
    /// when a tick ends; nothing else needs to.
    pub fn tidy(&mut self) {
        if self.holes < 32 || self.holes * 2 < self.ents.len() {
            return;
        }
        self.ents.retain(|e| e.is_some());
        for (i, e) in self.ents.iter().enumerate() {
            if let Some(e) = e {
                self.slots.set(e.id(), i);
            }
        }
        self.holes = 0;
    }

    /// `spawn` for an entity a level places in a cell: the level's "props" for that cell then
    /// reach it (what one walker, one door has of its own).
    pub fn spawn_at(&mut self, tx: i64, ty: i64, make: impl FnOnce(i64) -> E) -> i64 {
        let id = self.spawn(make);
        self.placed.push((id, tx, ty));
        id
    }

    pub fn despawn(&mut self, id: i64) {
        if let Some(s) = self.slot(id) {
            self.ents[s] = None;
            self.slots.clear(id);
            self.holes += 1;
        }
    }

    #[inline]
    pub fn get(&self, id: i64) -> Option<&E> {
        self.slot(id).and_then(|s| self.ents[s].as_ref())
    }

    #[inline]
    pub fn get_mut(&mut self, id: i64) -> Option<&mut E> {
        self.slot(id).and_then(|s| self.ents[s].as_mut())
    }

    /// Ids of the entities matching `f`, ascending (a list taken now, like Python's query()).
    pub fn ids_where(&self, f: impl Fn(&E) -> bool) -> Vec<i64> {
        self.ents.iter().flatten().filter(|e| f(e)).map(|e| e.id()).collect()
    }

    /// Record an event; `data` builds its extra keys only when events are kept. (A key of the data
    /// with one of the event's own names, "tick", "type" or "entity", is kept with a "_" after it.)
    pub fn emit(&mut self, typ: &str, entity: i64, data: impl FnOnce() -> Value) {
        if !self.keep_events {
            return;
        }
        let mut m = Map::new();
        m.insert("tick".into(), json!(self.tick));
        m.insert("type".into(), json!(typ));
        m.insert("entity".into(), json!(entity));
        if let Value::Object(d) = data() {
            for (k, v) in d {
                m.insert(if matches!(k.as_str(), "tick" | "type" | "entity") { k + "_" } else { k }, v);
            }
        }
        self.events.push(Value::Object(m));
    }

    pub fn snapshot(&self) -> Value {
        self.snapshot_without(&[])
    }

    /// The snapshot without the entities of the kinds in `skip`, and with how many living ones of
    /// each were left out ("left_out"). For the window's every-frame look at a game with very
    /// many things (`Game::MANY`); never for hashes, keyframes, saves or reports.
    pub fn snapshot_without(&self, skip: &[&str]) -> Value {
        let mut m = Map::new();
        let mut left: std::collections::BTreeMap<&'static str, i64> = Default::default();
        m.insert("tick".into(), json!(self.tick));
        m.insert("seed".into(), json!(self.seed));
        m.insert("rng".into(), json!(self.rng.state));
        m.insert("next_id".into(), json!(self.next_id));
        if self.paused {    // (only then: every state before there was a pause hashes as it did)
            m.insert("paused".into(), json!(true));
        }
        self.g.write(&mut m);
        let ents: Vec<Value> = self
            .ents
            .iter()
            .flatten()
            .filter(|e| {
                let out = !skip.is_empty() && skip.contains(&e.kind());
                if out && e.alive() {
                    *left.entry(e.kind()).or_insert(0) += 1;
                }
                !out
            })
            .map(|e| {
                let mut o = Map::new();
                o.insert("id".into(), json!(e.id()));
                o.insert("kind".into(), json!(e.kind()));
                o.insert("alive".into(), json!(e.alive()));
                e.write_fields(&mut o);
                Value::Object(o)
            })
            .collect();
        m.insert("entities".into(), Value::Array(ents));
        if !skip.is_empty() {
            m.insert("left_out".into(), json!(left));
        }
        Value::Object(m)
    }

    /// sha256 of the canonical snapshot JSON (sorted keys, no spaces), first 16 hex digits:
    /// the same value as Python's World.state_hash().
    pub fn state_hash(&self) -> String {
        hash_snapshot(&self.snapshot())
    }
}

pub fn hash_snapshot(snap: &Value) -> String {
    let blob = crate::canon::to_python_json(snap);
    let d = Sha256::digest(blob.as_bytes());
    d.iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

/// The built-in command every game has: {"type": "pause", "on": bool}. Some(on) for one.
pub fn pause_of(cmd: &Value) -> Option<bool> {
    (cmd.get("type").and_then(Value::as_str) == Some("pause")).then(|| cmd["on"].as_bool().unwrap_or(false))
}

static NO_DEV: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This process is a game exported for players: from now on the maker's commands
/// (`Game::DEV_COMMANDS`) are refused. Not undone.
pub fn refuse_dev_commands() {
    NO_DEV.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The state's own names: a game's global or an entity's field called the same would take their place
/// (a global "seed" would make every replay start from it).
pub fn check_names<GM: Game>(decl: &Value) -> Result<(), String> {
    let mut m = Map::new();
    GM::new_globals().write(&mut m);
    if let Some(k) = ["tick", "seed", "rng", "next_id", "paused", "entities", "left_out"].iter().find(|k| m.contains_key(**k)) {
        return Err(format!("the game's Globals write a {k:?}: that name is the engine's own in the state; give it another"));
    }
    for p in decl["prefabs"].as_array().into_iter().flatten() {
        if let Some(k) = ["id", "kind", "alive"].iter().find(|k| p["fields"].get(**k).is_some()) {
            return Err(format!("the entity {} writes a field {k:?}: that name is the engine's own in the state; give it another", p["kind"]));
        }
    }
    Ok(())
}

/// `Game::describe` with the maker's commands marked: {"type", ..., "dev": true}.
pub fn describe<GM: Game>() -> Value {
    let mut d = GM::describe();
    for c in d.get_mut("commands").and_then(Value::as_array_mut).into_iter().flatten() {
        if c["type"].as_str().is_some_and(|t| GM::DEV_COMMANDS.contains(&t)) {
            c["dev"] = json!(true);
        }
    }
    d
}

/// Check a command without applying it: the built-in ones here, the game's own by the game.
pub fn validate<GM: Game>(w: &World<GM::E, GM::G, GM::Scene>, cmd: &Value) -> Result<(), String> {
    if pause_of(cmd).is_some() {
        return if cmd["on"].is_boolean() { Ok(()) } else { Err("pause: \"on\" must be true or false".into()) };
    }
    if let Some(t) = cmd.get("type").and_then(Value::as_str).filter(|t| GM::DEV_COMMANDS.contains(t)) {
        if NO_DEV.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(format!("{t:?} is a command of the game's developer tools: an exported game does not take it"));
        }
    }
    GM::validate(w, cmd)
}

/// What a refusal begins with when the rules stopped with an error on the command (dive/hunt.py looks
/// for these words: such a command was not refused, it found a crash).
pub const PANICKED: &str = "the rules stopped with an error while they checked it (panic)";

/// `validate`, by rules that may have an error of their own: a command they stop on is one they do not
/// take. (They only look, so the state is as it was.)
pub fn check<GM: Game>(w: &World<GM::E, GM::G, GM::Scene>, cmd: &Value) -> Result<(), String> {
    crate::serve::guarded(|| validate::<GM>(w, cmd)).unwrap_or_else(|e| Err(format!("{PANICKED}: {e}")))
}

/// Advance exactly one tick: commands, then the game's systems; while the game is paused,
/// `Game::paused` in their place. The commands are all checked first, against the state as it is: one
/// that is refused there is an error and nothing happened. Each after the first is checked once more
/// when its turn comes (the same card played twice, gold that the one before spent): one that no
/// longer holds is left out. Returns those, by their place in `commands`, with the reason.
pub fn step<GM: Game>(w: &mut World<GM::E, GM::G, GM::Scene>, commands: &[Value]) -> Result<Vec<(usize, String)>, String> {
    for c in commands {
        validate::<GM>(w, c)?;
    }
    if w.tick > 0 { // (what `populate` emitted is handed out with the first tick)
        w.events.clear();
    }
    let mut left_out = Vec::new();
    for on in commands.iter().filter_map(pause_of) {
        if on != w.paused {
            w.paused = on;
            w.emit(if on { "paused" } else { "resumed" }, 0, || json!({}));
        }
    }
    if w.paused {
        GM::paused(w, commands);
    } else {
        let mut changed = false;
        for (n, c) in commands.iter().enumerate().filter(|(_, c)| pause_of(c).is_none()) {
            if changed {
                if let Err(e) = check::<GM>(w, c) {
                    left_out.push((n, e));
                    continue;
                }
            }
            GM::command(w, c);
            changed = true;
        }
        GM::systems(w);
    }
    w.tick += 1;
    w.tidy();
    Ok(left_out)
}
