//! The play recording, same as dive/recorder.py's Session: commands stamped with the tick that
//! applies them, a ring of keyframes, a state hash every 60 ticks. `make_report` writes the bug
//! report format the Python tools read (gateway replay, assertions), so a report filed in the
//! game window replays in the MCP gateway like one the AI dumped.
//!
//! It drives the rules through a Backend (serve protocol), so it is the same for every game and
//! for rules in this process or in a serve process. `swap` moves the running game to new rules
//! (a rebuilt serve process) at the same moment: the state is handed over as a snapshot, or, when
//! the new rules cannot read it (fields changed), rebuilt by replaying every command since the
//! level started.

use crate::backend::Backend;
use dive_core::world::hash_snapshot;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Arc;

pub const HASH_INTERVAL: i64 = 60;
pub const KEYFRAME_INTERVAL: i64 = 300;
pub const KEYFRAMES_KEPT: usize = 7;
/// Older keyframes stay while the ones after them hold fewer commands of the player than this: who
/// thinks for a minute between two moves reports the last moves, not the last half minute...
const COMMANDS_KEPT: usize = 30;
/// ...for ten minutes at most...
const TICKS_KEPT: i64 = 36_000;
/// ...while a replay, which gives a state for every tick, stays below about this much JSON...
const REPLAY_SIZE: i64 = 80_000_000;
/// ...or below this much, where there would be fewer than so many commands else (a slow game with much
/// in its state reports its last moves all the same. Its replay takes some seconds, and a tool replays
/// several times)...
const FEW_COMMANDS: usize = 5;
const REPLAY_MOST: i64 = 150_000_000;
/// ...and while what moves in it comes to no more than three quarters of this, the entity states a tool
/// can look at (dive/recorder.py)
const MOST_ENTITIES: i64 = 2_000_000;
/// how many of the entities the player controls a report names as what it is about
const FOCUS: usize = 4;
/// the recording is trimmed to what the keyframes cover once it holds this many commands and hashes
const TRIM_FROM: usize = 20_000;
/// the "type" of what a menu got (`Session::menu_input`), beside the commands on the timeline
pub const MENU_INPUT: &str = "menu_input";
pub const REPORT_SCHEMA: i64 = 1;
const WID: &str = "play";
/// the world of the timeline: a second one beside the game in play, so looking back changes nothing
const LOOK_WID: &str = "look";
/// while looking back, a whole state is kept every this many ticks (a step back is at most this far to run)
pub const LOOK_EVERY: i64 = 30;

/// Looking back (the timeline): the game in play waits, as it was, while `snap` shows an earlier tick.
struct Looking {
    /// the game in play: its every-frame state and events, put back when the looking ends
    live: Value,
    /// the tick the look world is at (None: there is none yet, or it was lost)
    at: Option<i64>,
    /// whole states by tick, made on the way (and the recording's keyframes are used too)
    frames: BTreeMap<i64, Value>,
}

/// (a developer window's copy of a session is asked to move time: its window asks the game's)
const NOT_HERE: &str = "the developer window's copy of the game does not move time";

/// A run that a refused command stopped (serve.rs: "stop_reason": "refused"): why, as an error.
fn refused(r: &Value) -> Result<(), String> {
    match r["refused"].as_str() {
        Some(e) => Err(e.to_string()),
        None => Ok(()),
    }
}

/// How a swap kept the game going.
#[derive(Debug, PartialEq)]
pub enum Carried {
    Snapshot,
    Replayed,
}

/// The developer window's copy of a session (it is another process than the game's window, see
/// wire.rs): what the game's window last said of the moment shown, and the line to ask over.
struct Mirror {
    wire: std::sync::Arc<crate::wire::Wire>,
    live: i64,
    looking: bool,
    range: Option<(i64, i64)>,
    command_ticks: Vec<i64>,
    commands: Vec<Value>,
    /// `Session::lived_last` of this moment
    player: Option<i64>,
    /// the tool screens of this moment: what the game was told, and its answer
    drawn: Vec<(Value, Result<Value, String>)>,
    /// the tool screens asked for since `watched`
    watch: Vec<Value>,
    /// the tools' commands that have not run yet, as last told and with those sent since
    queue: Queue,
}

/// How many of `Queue::refused` are kept. (A slider dragged while the game stands sends a command for
/// each step, and all of them are for the same tick.)
const MOST_REFUSED: usize = 2000;

/// Why a command of the developer tools did not run, where the rules did not refuse it: they failed.
pub fn stopped() -> &'static str {
    crate::lang::t("규칙이 오류로 멈춰 실행되지 않았습니다", "The rules stopped on an error, so it did not run")
}

/// The developer tools' commands that have not run yet, by the numbers they were given.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Queue {
    /// the number given last (0: none was sent), as far as this window has heard: of a later one it
    /// cannot say whether it has run
    pub last: u64,
    /// for the next tick
    pub next: Vec<u64>,
    /// for the first tick after the game's own pause
    pub waits: Vec<u64>,
    /// the last ones the rules took when they were sent and refused when they were to run, and why
    pub refused: Arc<Vec<(u64, String)>>,
}

impl Queue {
    /// Is the command of this number still to run? Some: and does it wait for the end of the pause.
    pub fn find(&self, n: u64) -> Option<bool> {
        if self.waits.contains(&n) {
            return Some(true);
        }
        self.next.contains(&n).then_some(false)
    }

    fn put(&mut self, n: u64, waits: bool) {
        self.last = self.last.max(n);
        if waits { self.waits.push(n) } else { self.next.push(n) }
    }

    fn json(&self) -> Value {
        json!({"last": self.last, "next": self.next, "waits": self.waits})
    }

    fn read(v: &Value) -> Queue {
        let all = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        Queue { last: v["last"].as_u64().unwrap_or(0), next: all("next"), waits: all("waits"), refused: Default::default() }
    }
}

/// A command of the developer tools the rules took: its number (`Session::queue`), and whether it
/// waits for the end of the game's own pause.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sent {
    pub n: u64,
    pub waits: bool,
}

pub struct Session {
    be: Box<dyn Backend>,
    mirror: Option<Mirror>,
    pub game: String,
    pub decl: Value,
    /// the game paints with Game::draw (serve describe "custom_draw")
    pub custom_draw: bool,
    /// the game reads raw input with Game::input (serve describe "custom_input")
    pub custom_input: bool,
    /// the input hook wants typed text (serve describe "text_input")
    pub text_input: bool,
    /// the game makes its own sound with Game::sound (serve describe "custom_sound")
    pub custom_sound: bool,
    /// the game takes commands in a paused tick (serve describe "commands_in_pause")
    commands_in_pause: bool,
    /// the outside values the game declared (serve describe "outside"): (source, command, every
    /// ticks), and the tick each is next due at
    pub outside: Vec<(String, String, i64)>,
    /// the game has kinds it keeps from the every-frame state (serve describe "many"): `snap` is
    /// then without them, and `full_snap` asks for everything
    pub lean: bool,
    outside_due: Vec<i64>,
    /// why the game last refused one (said once)
    outside_said: Option<String>,
    /// goes up when the rules were swapped: what was drawn for a tick may differ now
    pub generation: u64,
    pub level_name: String,
    pub level_text: String,
    pub seed: u64,
    /// The scene as the gateway shows it (TileScene: rows, spawns, meta).
    pub scene: Value,
    /// The world now (serve snapshot: tick, globals, entities).
    pub snap: Value,
    /// commands for the next tick, each with its number (0: not from the developer tools)
    pending: Vec<(u64, Value)>,
    /// commands of the developer tools given while the game is paused: for the first tick that is not
    waiting: Vec<(u64, Value)>,
    /// `Queue::refused`
    refused: Arc<Vec<(u64, String)>>,
    /// the tools' commands that ran, by the tick they ran in, as far back as the timeline goes
    ran: Vec<(i64, u64)>,
    /// the number the last command of the developer tools was given
    sent: u64,
    input_log: Vec<Value>,
    /// every command since `base`: a swap that cannot hand over the state replays it
    all_inputs: Vec<(i64, Value)>,
    /// what the player pressed in a menu over the game, by the tick it was pressed in. The rules never
    /// get it, and a replay does not need it: the timeline and a report show it (`menu_input`)
    menu_inputs: Vec<(i64, Value)>,
    /// the whole state where `all_inputs` starts: a loaded save, or (after a very long play, see
    /// `trim`) the oldest kept keyframe. None: the level's start
    base: Option<Value>,
    /// `trim` looks again when the recording is this long
    trim_at: usize,
    /// the tick of the first command of the maker's own that ran
    maker_from: Option<i64>,
    keyframes: VecDeque<Value>,
    /// how much changed in one tick of each keyframe's interval, by that tick (a run's "moved", serve.rs)
    moved: BTreeMap<i64, i64>,
    /// how many keyframes are kept (all, while a report is played again: its whole length can be looked at)
    keep: usize,
    look: Option<Looking>,
    /// a replayed report: the first tick whose state hash is not the report's (other rules, another machine)
    pub mismatch: Option<i64>,
    hashes: BTreeMap<i64, String>,
    /// Events of the last advance (sounds, effects, the event log).
    pub events: Vec<Value>,
    /// commands of the last advance that another of the same tick made impossible: the tick, the command, and why
    pub dropped: Vec<(i64, Value, String)>,
    /// the state `snap` took the place of (what those events took out of the game is still in it)
    before: Value,
    /// what the making of the level emitted. The state of tick 0 does not hold it: it goes along
    /// wherever a world is made of that state (`restore`), and into a report that begins with it
    setup_events: Vec<Value>,
    controllable_kinds: HashSet<String>,
    /// who the player was, and from which tick on: where nobody lives, a state does not say who did last
    players: Vec<(i64, i64)>,
    /// the rules failed in the ticks after this moment: how, as a report says it
    failed: Option<String>,
    /// an opened report of rules that failed: how, as it says. What that tick was given is in `pending`, so
    /// one tick further they fail again
    pub fails_next: Option<String>,
    /// ... and in how many ticks (one of before the number was kept does not say it)
    failed_ticks: Option<i64>,
}

fn outside_of(d: &Value) -> Vec<(String, String, i64)> {
    d["outside"].as_array().into_iter().flatten().map(|o| {
        (o["source"].as_str().unwrap_or("").to_string(), o["command"].as_str().unwrap_or("").to_string(), o["every"].as_i64().unwrap_or(1).max(1))
    }).collect()
}

fn list(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn controllable_kinds(decl: &Value) -> HashSet<String> {
    decl["prefabs"].as_array().into_iter().flatten()
        .filter(|p| p["tags"].as_array().into_iter().flatten().any(|t| t == "controllable"))
        .filter_map(|p| p["kind"].as_str().map(String::from))
        .collect()
}

impl Session {
    pub fn new(mut be: Box<dyn Backend>, level_text: &str, level_name: &str, seed: u64) -> Result<Self, String> {
        let d = be.request(&json!({"op": "describe"}))?;
        let decl = d["decl"].clone();
        let scene = be.request(&json!({"op": "scene", "level": level_text, "name": level_name}))?;
        let mut scene = scene;
        if let Some(m) = scene.as_object_mut() {
            m.remove("ok");
        }
        let c = be.request(&json!({"op": "create", "wid": WID, "level": level_text, "name": level_name, "seed": seed}))?;
        let outside = outside_of(&d);
        // (the first state is the recording's first keyframe: a report can be filed before the
        // first tick, while a start menu is open for one)
        let first: VecDeque<Value> = [c["snapshot"].clone()].into();
        Ok(Session { be, mirror: None, outside_due: vec![0; outside.len()], outside, outside_said: None, lean: has_many(&d), custom_sound: d["custom_sound"] == Value::Bool(true), text_input: d["text_input"] == Value::Bool(true), custom_draw: d["custom_draw"] == Value::Bool(true), generation: 0, custom_input: d["custom_input"] == Value::Bool(true), game: d["game"].as_str().unwrap_or("?").to_string(),
                     commands_in_pause: d["commands_in_pause"] == Value::Bool(true), setup_events: list(&c["events"]), players: Vec::new(), failed: None, fails_next: None, failed_ticks: None,
                     controllable_kinds: controllable_kinds(&decl),
                     decl, level_name: level_name.into(), level_text: level_text.into(), seed, scene,
                     snap: c["snapshot"].clone(), pending: Vec::new(), waiting: Vec::new(), refused: Default::default(), ran: Vec::new(), sent: 0, input_log: Vec::new(), all_inputs: Vec::new(), menu_inputs: Vec::new(), base: None, trim_at: TRIM_FROM, maker_from: None,
                     keyframes: first, moved: BTreeMap::new(), keep: KEYFRAMES_KEPT, look: None, mismatch: None, hashes: BTreeMap::new(), events: Vec::new(), dropped: Vec::new(), before: Value::Null })
    }

    /// The developer window's session: a copy of the one in the game's window. `be` only says
    /// what the game is (`wire::Shown`); the moments come with `seen`, and what is asked of the
    /// rules goes over `wire`. Time is not this one's to move (`look_at`, `advance`: the window
    /// asks the game's window, which has the recording).
    pub fn mirror(be: Box<dyn Backend>, level_text: &str, level_name: &str, seed: u64, wire: std::sync::Arc<crate::wire::Wire>) -> Result<Self, String> {
        let mut s = Session::new(be, level_text, level_name, seed)?;
        s.mirror = Some(Mirror { wire, live: s.tick(), looking: false, range: None, command_ticks: Vec::new(), commands: Vec::new(), player: None, drawn: Vec::new(), watch: Vec::new(), queue: Queue::default() });
        Ok(s)
    }

    /// What the game is, as its rules say it (for the developer window's `mirror`).
    pub fn described(&mut self) -> Result<Value, String> {
        self.be.request(&json!({"op": "describe"}))
    }

    /// The moment shown, for the developer window (`seen` takes it there).
    pub fn show(&self) -> Value {
        json!({"snap": self.snap, "live": self.live_tick(), "looking": self.looking(), "range": self.look_range().map(|(a, b)| [a, b]), "player": self.lived_last(),
               "gen": self.generation, "mismatch": self.mismatch, "commands": self.told_at(self.tick()), "queue": self.queue().json()})
    }

    /// The game's window says what is shown now (`show`; "refused", "command_ticks" and "tools", the
    /// tool screens watched, when it sends them).
    pub fn seen(&mut self, m: &mut Value) {
        let Some(mi) = self.mirror.as_mut() else { return };
        self.snap = m["snap"].take();
        self.generation = m["gen"].as_u64().unwrap_or(self.generation);
        self.mismatch = m["mismatch"].as_i64();
        mi.player = m["player"].as_i64();
        mi.live = m["live"].as_i64().unwrap_or(0);
        mi.looking = m["looking"] == Value::Bool(true);
        mi.range = match (m["range"][0].as_i64(), m["range"][1].as_i64()) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        };
        mi.commands = m["commands"].as_array().cloned().unwrap_or_default();
        // (what was sent after this was said is not in it)
        let (mut told, before) = (Queue::read(&m["queue"]), std::mem::take(&mut mi.queue));
        told.refused = match m.get("refused") {
            Some(all) => Arc::new(all.as_array().into_iter().flatten().filter_map(|r| Some((r[0].as_u64()?, r[1].as_str()?.to_string()))).collect()),
            None => before.refused, // (as it was)
        };
        mi.queue = told.clone();
        for (all, waits) in [(before.next, false), (before.waits, true)] {
            all.into_iter().filter(|n| *n > told.last).for_each(|n| mi.queue.put(n, waits));
        }
        if let Some(c) = m.get("command_ticks") {
            mi.command_ticks = c.as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        }
        mi.drawn = m["tools"].as_array().into_iter().flatten().map(|t| {
            (t[0].clone(), match t[1]["err"].as_str() {
                Some(e) => Err(e.to_string()),
                None => Ok(t[1]["ops"].clone()),
            })
        }).collect();
    }

    /// The tool screens the developer window asked for since the last call (the game's window
    /// then draws them with each moment it sends). None: this is no copy.
    pub fn watched(&mut self) -> Option<Vec<Value>> {
        self.mirror.as_mut().map(|mi| std::mem::take(&mut mi.watch))
    }

    /// A filed report, played again to its end: the game is at the report's last tick, and its
    /// whole length can be looked at (`look_at`). `mismatch` says where the states stopped
    /// agreeing with the report, if they did (or where a command of it is refused by now).
    pub fn from_report(be: Box<dyn Backend>, rep: &Value) -> Result<Self, String> {
        let (Some(lv), Some(nm)) = (rep["level"]["text"].as_str(), rep["level"]["name"].as_str()) else {
            return Err("the report has no level".into());
        };
        let mut s = Session::new(be, lv, nm, rep["seed"].as_u64().unwrap_or(0))?;
        if rep["game"].as_str() != Some(s.game.as_str()) {
            return Err(format!("the report is of another game ({})", rep["game"]));
        }
        s.setup_events = list(&rep["setup_events"]);
        let first = s.restore(WID, &rep["keyframe_state"]);
        let mut r = s.be.request(&first).map_err(|e| format!("this build cannot read the report's state (the game's state changed since): {e}"))?;
        s.snap = r["snapshot"].take();
        s.base = Some(s.snap.clone());
        s.keyframes.clear();
        s.keyframes.push_back(s.snap.clone());
        s.keep = usize::MAX;
        s.maker_from = (rep["maker_before"] == true).then(|| s.tick() - 1);
        // (what came from outside is in the recording, and `go` asks for nothing: only who plays on from
        // here gets it anew)
        let script = list(&rep["input_history"]);
        let end = rep["trigger_tick"].as_i64().unwrap_or(s.tick());
        s.mismatch = s.go(end - s.tick(), Some(&script), true)?;
        s.menu_inputs = rep["menu_inputs"].as_array().into_iter().flatten().filter_map(|i| Some((i["tick"].as_i64()?, i["input"].clone()))).collect();
        s.keep = KEYFRAMES_KEPT; // (played on from here, it is a play like any other)
        if let Some(why) = rep["failed"].as_str() {
            s.fails_next = Some(why.into());
            s.failed_ticks = rep["failed_ticks"].as_i64();
            s.pending = script.iter().filter(|i| i["tick"] == end).map(|i| (0, i["cmd"].clone())).collect();
        }
        let last = s.hash()?;
        s.hashes.insert(s.tick(), last);
        for h in rep["state_hashes"].as_array().into_iter().flatten() {
            if let (Some(t), Some(want)) = (h[0].as_i64(), h[1].as_str()) {
                if s.hashes.get(&t).is_some_and(|got| got != want) {
                    s.mismatch = Some(s.mismatch.map_or(t, |m| m.min(t)));
                }
            }
        }
        Ok(s)
    }

    /// The request that makes a world of a whole state of this play.
    fn restore(&self, wid: &str, state: &Value) -> Value {
        let mut req = json!({"op": "restore", "wid": wid, "level": self.level_text, "name": self.level_name, "snapshot": state});
        if state["tick"] == 0 && !self.setup_events.is_empty() {
            req["events"] = json!(self.setup_events);
        }
        req
    }

    fn wid(&self) -> &'static str {
        if self.look.is_some() { LOOK_WID } else { WID }
    }

    /// Looking back at an earlier tick (the game in play waits).
    pub fn looking(&self) -> bool {
        if let Some(mi) = &self.mirror {
            return mi.looking;
        }
        self.look.is_some()
    }

    /// The tick of the game in play (while looking back, `tick` is the tick looked at).
    pub fn live_tick(&self) -> i64 {
        if let Some(mi) = &self.mirror {
            return mi.live;
        }
        self.look.as_ref().map_or(&self.snap, |l| &l.live)["tick"].as_i64().unwrap_or(0)
    }

    /// The ticks that can be looked at: from the oldest keyframe kept to now. None before the first tick.
    pub fn look_range(&self) -> Option<(i64, i64)> {
        if let Some(mi) = &self.mirror {
            return mi.range;
        }
        let first = self.keyframes.front()?["tick"].as_i64()?;
        Some((first, self.live_tick())).filter(|(a, b)| a < b)
    }

    /// The ticks in the range at which a command was applied or a menu got a key (marks on the timeline).
    pub fn command_ticks(&self) -> Vec<i64> {
        if let Some(mi) = &self.mirror {
            return mi.command_ticks.clone();
        }
        let Some((a, b)) = self.look_range() else { return Vec::new() };
        let mut v: Vec<i64> = self.all_inputs.iter().chain(&self.menu_inputs).map(|(t, _)| *t).filter(|t| (a..b).contains(t)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// What the game says a command is for (its "doc" in Game::describe), if it says.
    pub fn command_doc(&self, name: &str) -> Option<String> {
        if name == "pause" {
            return Some(crate::lang::t("게임의 일시정지 (엔진이 모든 게임에 두는 명령)", "the game\'s pause (a command the engine gives every game)").into());
        }
        if name == MENU_INPUT {
            return Some(crate::lang::t("메뉴가 받은 입력 (기록만 하고 게임의 규칙에는 보내지 않음)", "what a menu took (recorded only, not sent to the game's rules)").into());
        }
        self.declared(&json!({"type": name}))["doc"].as_str().filter(|d| !d.is_empty()).map(str::to_string)
    }

    /// How the game declares this command (null: it does not).
    fn declared(&self, cmd: &Value) -> &Value {
        self.decl["commands"].as_array().and_then(|all| all.iter().find(|c| c["type"] == cmd["type"])).unwrap_or(&Value::Null)
    }

    /// A menu over the game got this key (`{"menu", "key"}`, and the item it stood on or chose).
    pub fn menu_input(&mut self, mut input: Value) {
        input["type"] = json!(MENU_INPUT);
        self.menu_inputs.push((self.live_tick(), input));
    }

    /// What the timeline tells of a tick: its commands, and what a menu got in it.
    pub fn told_at(&self, tick: i64) -> Vec<&Value> {
        let mut all = self.commands_at(tick); // (a copy was sent both)
        all.extend(self.menu_inputs.iter().filter(|(t, _)| *t == tick).map(|(_, i)| i));
        all
    }

    /// The commands applied at the tick looked at (or about to be, in play).
    pub fn commands_at(&self, tick: i64) -> Vec<&Value> {
        if let Some(mi) = &self.mirror {
            // (a copy has the commands of the tick shown)
            return mi.commands.iter().filter(|_| tick == self.tick()).collect();
        }
        self.all_inputs.iter().filter(|(t, _)| *t == tick).map(|(_, c)| c).collect()
    }

    /// Show the state of `tick` (clamped to `look_range`): a second world is brought there from
    /// the nearest whole state and the recorded commands, and `snap` is its state until
    /// `look_end`. The game in play is not touched. `events` holds what happened on the way when
    /// this was a short step forward (so stepping shows effects), else nothing.
    pub fn look_at(&mut self, tick: i64) -> Result<(), String> {
        if self.mirror.is_some() {
            return Err(NOT_HERE.into());
        }
        let (first, last) = self.look_range().ok_or("nothing to look back at yet")?;
        let tick = tick.clamp(first, last);
        if self.look.is_none() {
            self.look = Some(Looking { live: std::mem::take(&mut self.snap), at: None, frames: BTreeMap::new() });
        }
        let r = self.look_run(tick);
        if r.is_err() {
            // the look world may be gone (a panic in the rules drops it): start it anew next time
            self.look.as_mut().unwrap().at = None;
            if self.snap.is_null() {
                self.look_end();
            }
        }
        r
    }

    fn look_run(&mut self, tick: i64) -> Result<(), String> {
        let l = self.look.as_ref().unwrap();
        // the nearest whole state at or before the tick: where the look world is, one made on
        // the way, or one of the recording's keyframes
        let kept = l.frames.range(..=tick).next_back().map(|(t, s)| (*t, s))
            .into_iter().chain(self.keyframes.iter().filter_map(|k| Some((k["tick"].as_i64()?, k))).filter(|(t, _)| *t <= tick))
            .max_by_key(|(t, _)| *t);
        let mut from = l.at.filter(|at| *at <= tick);
        // (a short step runs there, whatever is kept on the way: its events are told)
        let stepped = from.is_some_and(|at| tick - at <= 8);
        if let Some((t, state)) = kept.filter(|(t, _)| !stepped && from.is_none_or(|at| *t > at)) {
            let there = self.restore(LOOK_WID, state);
            self.be.request(&there)?;
            from = Some(t);
        }
        let from = from.ok_or("no recorded state before that tick")?;
        let inputs: Vec<Value> = self.all_inputs.iter().filter(|(t, _)| (from..tick).contains(t)).map(|(t, c)| json!([t, c])).collect();
        // (a report made on other rules: a command that today's refuse is left out, see serve.rs)
        let mut r = self.be.request(&json!({"op": "run", "wid": LOOK_WID, "ticks": tick - from, "inputs": inputs, "skip_refused": true,
                                            "keyframe_every": LOOK_EVERY, "final_hash": false, "lean": self.lean}))?;
        let l = self.look.as_mut().unwrap();
        l.at = Some(tick);
        if let Value::Array(ks) = r["keyframes"].take() {
            for k in ks {
                if let Some(t) = k["tick"].as_i64() {
                    l.frames.insert(t, k);
                }
            }
        }
        self.events = match r["events"].take() {
            Value::Array(v) if stepped => v,
            _ => Vec::new(),
        };
        self.before = std::mem::replace(&mut self.snap, r["snapshot"].take());
        self.generation += 1;
        Ok(())
    }

    /// Back to the game in play, as it was left.
    pub fn look_end(&mut self) {
        if self.mirror.is_some() {
            return;
        }
        if let Some(l) = self.look.take() {
            self.snap = l.live;
            self.events.clear();
            self.generation += 1;
            let _ = self.be.request(&json!({"op": "drop", "wid": LOOK_WID}));
        }
    }

    /// Play on from the tick looked at: what came after it is dropped from the game and from the
    /// recording (a report filed later replays this new course). Returns the numbers of the tools'
    /// commands that are gone with it, those that had not run yet too.
    pub fn play_from_look(&mut self) -> Result<Vec<u64>, String> {
        if self.mirror.is_some() {
            return Err(NOT_HERE.into());
        }
        if self.look.is_none() {
            return Ok(Vec::new());
        }
        let tick = self.tick();
        let state = self.full_snap()?;
        let there = self.restore(WID, &state);
        self.be.request(&there)?;
        let lean = std::mem::take(&mut self.snap);
        self.look_end();
        self.snap = lean;
        self.players.retain(|(t, _)| *t <= tick);
        self.all_inputs.retain(|(t, _)| *t < tick);
        self.menu_inputs.retain(|(t, _)| *t < tick);
        self.maker_from.take_if(|t| *t >= tick);
        self.input_log.retain(|r| r["tick"].as_i64().unwrap_or(0) < tick);
        self.hashes.retain(|t, _| *t <= tick);
        self.keyframes.retain(|k| k["tick"].as_i64().unwrap_or(0) <= tick);
        if self.keyframes.is_empty() {
            self.keyframes.push_back(state);
        }
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ran).into_iter().partition(|(t, _)| *t < tick);
        self.ran = stay;
        let left = self.pending.drain(..).chain(self.waiting.drain(..)).map(|(n, _)| n).filter(|n| *n > 0);
        let gone = gone.into_iter().map(|(_, n)| n).chain(left).collect();
        self.mismatch = None;
        self.failed = None;
        self.fails_next = None;
        self.outside_due = vec![0; self.outside.len()];
        Ok(gone)
    }

    pub fn tick(&self) -> i64 {
        self.snap["tick"].as_i64().unwrap_or(0)
    }

    /// The first and the last of the ticks in one of which the rules failed, if they did in those last asked of them:
    /// the same one where they say which it was (`Backend::failed_in`). Rules whose process is gone do not.
    pub fn failed_in(&self) -> Option<(i64, i64)> {
        let now = self.tick();
        let gone = self.failed_ticks.filter(|n| *n > 0 && self.failed.is_some()).map(|n| (now, now + n - 1));
        self.be.failed_in().map(|t| (t, t)).or(gone)
    }

    pub fn backend_label(&self) -> String {
        self.be.label()
    }

    pub fn entities(&self) -> impl Iterator<Item = &Value> {
        self.snap["entities"].as_array().into_iter().flatten()
    }

    /// Living entities by kind, the ones kept from the every-frame state included.
    pub fn counts(&self) -> std::collections::BTreeMap<String, i64> {
        let mut m = crate::expr::count_kinds(self.entities());
        for (k, n) in self.snap["left_out"].as_object().into_iter().flatten() {
            *m.entry(k.clone()).or_insert(0) += n.as_i64().unwrap_or(0);
        }
        m
    }

    /// The whole state of this moment (`snap` leaves out the kinds of `Game::MANY`).
    pub fn full_snap(&mut self) -> Result<Value, String> {
        if self.snap.get("left_out").is_none() {
            return Ok(self.snap.clone());
        }
        let mut r = self.be.request(&json!({"op": "snapshot", "wid": self.wid()}))?;
        Ok(r["snapshot"].take())
    }

    pub fn entity(&self, id: i64) -> Option<&Value> {
        self.entities().find(|e| e["id"].as_i64() == Some(id))
    }

    /// An entity as it was just before this moment (not of a moment long past, after a jump).
    pub fn entity_before(&self, id: i64) -> Option<&Value> {
        let t = self.before["tick"].as_i64()?;
        if !(0..=16).contains(&(self.tick() - t)) {
            return None;
        }
        self.before["entities"].as_array()?.iter().find(|e| e["id"].as_i64() == Some(id))
    }

    /// Who the window takes for the player: the first living controllable entity. When none lives,
    /// the one that lived last (the camera and "game over" stay with who died just now); the first
    /// there is when none ever did.
    pub fn player(&self) -> Option<&Value> {
        let last = self.lived_last();
        self.controlled().min_by_key(|e| {
            let (dead, id) = (e["alive"] == Value::Bool(false), e["id"].as_i64());
            (dead, dead && id != last, id)
        })
    }

    /// The player of the latest tick up to the one shown in which somebody lived.
    fn lived_last(&self) -> Option<i64> {
        if let Some(mi) = &self.mirror {
            return mi.player;
        }
        let n = self.players.partition_point(|(t, _)| *t <= self.tick());
        Some(self.players[n.checked_sub(1)?].1)
    }

    /// (what a run says of it: "players", serve.rs)
    fn note_players(&mut self, told: &Value) {
        for p in told.as_array().into_iter().flatten() {
            if let (Some(t), Some(id)) = (p[0].as_i64(), p[1].as_i64()) {
                if self.players.last().is_none_or(|l| l.1 != id) {
                    self.players.push((t, id));
                }
            }
        }
    }

    /// Entities with the "controllable" tag, in no order.
    fn controlled(&self) -> impl Iterator<Item = &Value> {
        self.entities().filter(|e| e["kind"].as_str().is_some_and(|k| self.controllable_kinds.contains(k)))
    }

    /// Entities with the "controllable" tag, ascending id (Python: World.controllable()).
    pub fn controllable(&self) -> Vec<i64> {
        let mut v: Vec<i64> = self.controlled().filter_map(|e| e["id"].as_i64()).collect();
        v.sort();
        v
    }

    /// Send the declared outside values that are due (live play only: a replay has them in its
    /// recording). `clock`: unix seconds and the local offset. Returns what could not be sent.
    pub fn feed_outside(&mut self, clock: (i64, i64)) -> Vec<String> {
        let (tick, mut errors) = (self.tick(), Vec::new());
        for n in 0..self.outside.len() {
            if tick < self.outside_due[n] {
                continue;
            }
            let (source, command, every) = self.outside[n].clone();
            self.outside_due[n] = tick + every;
            let cmd = match source.as_str() {
                "clock" => json!({"type": command, "unix": clock.0, "offset": clock.1}),
                _ => {
                    self.outside_due[n] = i64::MAX; // said once
                    errors.push(format!("outside value {source:?} is not one this window knows"));
                    continue;
                }
            };
            if let Err(e) = self.dispatch(cmd) {
                // (the next one may be taken: tried when it is due, the same reason said once)
                let e = format!("outside value {source:?}: the game refused its command {command:?}: {e}");
                if self.outside_said.as_ref() != Some(&e) {
                    self.outside_said = Some(e.clone());
                    errors.push(e);
                }
            }
        }
        errors
    }

    /// Will the next tick be a paused one, the queued pause commands counted? (The rules drop
    /// what else comes in such a tick, unless Game::paused takes it.)
    pub fn next_paused(&self) -> bool {
        self.pending.iter().rev().find_map(|(_, c)| dive_core::world::pause_of(c)).unwrap_or(self.snap["paused"] == Value::Bool(true))
    }

    /// Will the next tick, one of the game's own pause, drop a command of this type that is to go in with it?
    pub fn drops(&self, t: &str) -> bool {
        !self.commands_in_pause && self.next_paused() && self.pending.iter().any(|(_, c)| c["type"] == t)
    }

    /// A command of the tools that the rules took when it was sent and refuse now that it is to run.
    fn refuse(&mut self, n: u64, why: String) {
        let all = Arc::make_mut(&mut self.refused);
        all.push((n, why));
        let over = all.len().saturating_sub(MOST_REFUSED);
        all.drain(..over);
    }

    /// The tools' commands get the numbers after this one, the last of the play before: none of that
    /// play's is taken for one of this.
    pub fn count_from(&mut self, n: u64) {
        self.sent = n;
    }

    /// The developer tools' commands that have not run yet.
    pub fn queue(&self) -> Queue {
        if let Some(mi) = &self.mirror {
            return mi.queue.clone();
        }
        let of = |q: &[(u64, Value)]| q.iter().map(|(n, _)| *n).filter(|n| *n > 0).collect();
        Queue { last: self.sent, next: of(&self.pending), waits: of(&self.waiting), refused: self.refused.clone() }
    }

    /// Would the rules take this command now?
    pub fn check(&mut self, cmd: &Value) -> Result<(), String> {
        let req = json!({"op": "validate", "wid": WID, "cmd": cmd});
        let r = self.be.request(&req).map(|_| ());
        if let (Err(e), true) = (&r, self.be.ended_in().is_some_and(|(at, _)| *at == req)) {
            // (no word on the command: its check ended the rules, and the next tick, which checks it too, will again)
            let at = self.live_tick();
            let given: Vec<(i64, Value)> = self.pending.iter().map(|(_, c)| c).chain([cmd]).map(|c| (at, c.clone())).collect();
            self.fail(&given, &format!("while they checked the command {}", cmd["type"]), e, 1, "replay with extra_ticks 1 to see it");
        }
        r
    }

    /// The rules failed, and the world is gone. What these ticks were given goes into a report of this
    /// moment, and into nothing else (it did not run). Once: every try after it fails too.
    fn fail(&mut self, given: &[(i64, Value)], when: &str, e: &str, ticks: i64, see: &str) {
        if self.failed.is_none() {
            self.input_log.extend(given.iter().map(|(t, c)| json!({"tick": t, "src": "human", "cmd": c})));
            self.failed = Some(format!("right after this moment, {when}, the rules failed: {e} ({see})"));
            self.failed_ticks = Some(ticks);
            self.fails_next = None;
        }
    }

    /// Did the rules' process end while it was asked for something beside the ticks of the play (a drawing)?
    /// Then a report says that, and holds no command for it.
    fn ended_beside(&mut self) -> bool {
        let Some((req, e)) = self.be.ended_in().filter(|(req, _)| req["op"] != "run" || req["wid"] != WID).cloned() else { return false };
        let op = req["op"].as_str().unwrap_or("?");
        let hook = if ["draw", "sound", "input", "tool_draw", "tool_input"].contains(&op) { format!(": look at Game::{op}") } else { String::new() };
        self.fail(&[], &format!("asked for {op:?}"), &e, 0, &format!("a replay of the ticks does not show it{hook}"));
        true
    }

    /// The rules failed, and how: as a report of the latest moment says it, whichever moment is looked at.
    pub fn failed(&mut self) -> Option<&str> {
        self.ended_beside();
        self.failed.as_deref()
    }

    /// Validate and queue a command for the next tick.
    pub fn dispatch(&mut self, cmd: Value) -> Result<(), String> {
        self.check(&cmd)?;
        self.pending.push((0, cmd));
        Ok(())
    }

    /// `dispatch` for the developer tools' buttons and sliders. A paused tick would drop it, so
    /// while the game is paused it waits for the first tick that is not (but in a game that takes
    /// commands in a pause, Game::COMMANDS_IN_PAUSE). What begins or ends the pause waits for nothing.
    pub fn dispatch_tool(&mut self, cmd: Value) -> Result<Sent, String> {
        if let Some(mi) = &mut self.mirror {
            let r = mi.wire.call("dispatch", json!({"cmd": cmd}))?;
            let sent = Sent { n: r["sent"].as_u64().unwrap_or(0), waits: r["waits"] == Value::Bool(true) };
            mi.queue.put(sent.n, sent.waits);
            return Ok(sent);
        }
        self.check(&cmd)?;
        let waits = !self.commands_in_pause && dive_core::world::pause_of(&cmd).is_none() && self.next_paused();
        self.sent += 1;
        let q = if waits { &mut self.waiting } else { &mut self.pending };
        q.push((self.sent, cmd));
        Ok(Sent { n: self.sent, waits })
    }

    /// Run `n` ticks: the queued commands on the first, `script` ([{"tick", "cmd"}]) on any.
    pub fn advance(&mut self, n: i64, script: Option<&[Value]>) -> Result<(), String> {
        if !self.commands_in_pause && self.next_paused() {
            // the pause begins with this very tick, which would drop what the tools sent before it: that
            // waits for its end, like what they send during it (what a key holds is said again)
            let (wait, now): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|(n, c)| *n > 0 && dive_core::world::pause_of(c).is_none());
            self.pending = now;
            self.waiting.extend(wait);
            self.waiting.sort_by_key(|(n, _)| *n);
        } else if !self.waiting.is_empty() {
            let newer = std::mem::take(&mut self.pending);
            for (n, c) in std::mem::take(&mut self.waiting) {
                match self.check(&c) {
                    Ok(()) => self.pending.push((n, c)),
                    Err(e) => self.refuse(n, e),
                }
            }
            self.pending.extend(newer);
            // the tools' commands go in as they were sent (what a key says stays where it is)
            let at: Vec<usize> = (0..self.pending.len()).filter(|i| self.pending[*i].0 > 0).collect();
            let mut theirs: Vec<(u64, Value)> = at.iter().map(|i| self.pending[*i].clone()).collect();
            theirs.sort_by_key(|(n, _)| *n);
            at.into_iter().zip(theirs).for_each(|(i, c)| self.pending[i] = c);
        }
        self.go(n, script, false).map(|_| ())
    }

    /// `advance`. `skip`: a command the rules refuse is left out and the run goes on (a report made
    /// on other rules), else it stops there with an error. Returns the tick of the first left out.
    fn go(&mut self, n: i64, script: Option<&[Value]>, skip: bool) -> Result<Option<i64>, String> {
        if self.mirror.is_some() {
            return Err(NOT_HERE.into());
        }
        if n <= 0 {
            return Ok(None);
        }
        if self.look.is_some() {
            return Err("looking back: the game in play waits".into());
        }
        let t0 = self.tick();
        let sent: Vec<u64> = self.pending.iter().map(|(n, _)| *n).collect();
        let mut inputs: Vec<(i64, Value)> = std::mem::take(&mut self.pending).into_iter().map(|(_, c)| (t0, c)).collect();
        if let Some(sc) = script {
            for i in sc {
                if let Some(t) = i["tick"].as_i64().filter(|t| (t0..t0 + n).contains(t)) {
                    inputs.push((t, i["cmd"].clone()));
                }
            }
        }
        let req = json!({"op": "run", "wid": WID, "ticks": n, "inputs": inputs.iter().map(|(t, c)| json!([t, c])).collect::<Vec<_>>(),
                         "hash_every": HASH_INTERVAL, "keyframe_every": KEYFRAME_INTERVAL, "skip_refused": skip,
                         "final_hash": false, "lean": self.lean});
        let mut r = match self.be.request(&req) {
            Ok(r) => r,
            Err(e) => {
                if !self.ended_beside() {
                    let at = self.be.failed_in();
                    let n = at.map_or(n, |t| n.min(t - t0 + 1));
                    let see = format!("{}replay with extra_ticks {n} to see it", at.map(|t| format!("in tick {t}: ")).unwrap_or_default());
                    self.fail(&inputs, &format!("within {n} tick(s)"), &e, n, &see);
                }
                sent.into_iter().filter(|n| *n > 0).for_each(|n| self.refuse(n, stopped().into()));
                return Err(e);
            }
        };
        // recorded only once they ran: a refused command, and what was to come after it, leaves
        // nothing in the recording. The ticks before it did run, and are kept like any others.
        let stopped = refused(&r);
        let ran_to = r["tick"].as_i64().unwrap_or(t0 + n);
        // (by the tick and the place among its commands: the same one may be there twice)
        let left_out: Vec<(i64, i64)> = r["skipped"].as_array().into_iter().flatten()
            .filter_map(|s| Some((s[0].as_i64()?, s[3].as_i64()?))).collect();
        self.dropped = r["skipped"].as_array().into_iter().flatten().filter(|_| !skip)
            .map(|s| (s[0].as_i64().unwrap_or(t0), s[1].clone(), s[2].as_str().unwrap_or("").to_string())).collect();
        // (the first of the first tick's commands are those that were sent)
        for (place, n) in sent.into_iter().enumerate().filter(|(_, n)| *n > 0) {
            match r["skipped"].as_array().into_iter().flatten().find(|s| s[0] == t0 && s[3].as_u64() == Some(place as u64)) {
                Some(s) => self.refuse(n, s[2].as_str().unwrap_or("").to_string()),
                None if t0 < ran_to => self.ran.push((t0, n)),
                None => {}
            }
        }
        let mut places: BTreeMap<i64, i64> = BTreeMap::new();
        inputs.retain(|(t, _)| {
            let n = places.entry(*t).or_insert(-1);
            *n += 1;
            *t < ran_to && !left_out.contains(&(*t, *n))
        });
        for (t, c) in &inputs {
            self.input_log.push(json!({"tick": t, "src": "human", "cmd": c}));
        }
        self.maker_from = self.maker_from.or_else(|| inputs.iter().find(|(_, c)| self.declared(c)["dev"] == true).map(|(t, _)| *t));
        self.all_inputs.extend(inputs);
        self.fails_next = None;
        self.moved.extend(r["moved"].as_array().into_iter().flatten().filter_map(|m| Some((m[0].as_i64()?, m[1].as_i64()?))));
        if let Value::Array(ks) = r["keyframes"].take() {
            for k in ks {
                // (the state a play starts from is kept already)
                if self.keyframes.back().is_some_and(|b| b["tick"] == k["tick"]) {
                    continue;
                }
                self.keyframes.push_back(k);
                // (after each one: a long run keeps what many short ones keep)
                while self.keyframes.len() > self.keep && !self.oldest_needed() {
                    self.keyframes.pop_front();
                }
            }
        }
        for h in r["hashes"].as_array().into_iter().flatten() {
            if let (Some(t), Some(s)) = (h[0].as_i64(), h[1].as_str()) {
                self.hashes.insert(t, s.to_string());
            }
        }
        self.events = match r["events"].take() {
            Value::Array(v) => v,
            _ => Vec::new(),
        };
        self.before = std::mem::replace(&mut self.snap, r["snapshot"].take());
        self.note_players(&r["players"]);
        self.trim();
        stopped.map(|_| left_out.first().map(|i| i.0))
    }

    /// Would the recording hold too few of the player's commands without its oldest keyframe? (What
    /// the engine sends by itself, and the pause, are not counted.)
    fn oldest_needed(&self) -> bool {
        let tick = |k: &Value| k["tick"].as_i64().unwrap_or(0);
        let (Some(first), Some(next), Some(last)) = (self.keyframes.front(), self.keyframes.get(1), self.keyframes.back()) else { return false };
        let long = tick(last) - tick(first);
        if long > TICKS_KEPT {
            return false;
        }
        let own = |c: &Value| c["type"] != "pause" && !self.outside.iter().any(|o| c["type"] == o.1.as_str());
        let since = self.input_log.partition_point(|r| r["tick"].as_i64().unwrap_or(0) < tick(next));
        let moves = self.input_log[since..].iter().filter(|r| own(&r["cmd"])).take(COMMANDS_KEPT).count();
        let most = if moves < FEW_COMMANDS { REPLAY_MOST } else { REPLAY_SIZE };
        let moved = self.moved.range(tick(first)..tick(last)).map(|(_, n)| n).sum::<i64>() * KEYFRAME_INTERVAL;
        moves < COMMANDS_KEPT && long * last.to_string().len() as i64 <= most && moved * 4 <= MOST_ENTITIES * 3
    }

    /// A game left running for hours must not keep every command since it started. What is before
    /// the oldest kept keyframe is out of reach of the timeline and of a report, so it goes; that
    /// keyframe becomes where a swap replays from (new rules that read the state differently must
    /// then still read that one).
    fn trim(&mut self) {
        let held = |s: &Self| s.all_inputs.len() + s.menu_inputs.len() + s.hashes.len() + s.players.len();
        if held(self) < self.trim_at || self.look.is_some() {
            return;
        }
        let Some(first) = self.keyframes.front() else { return };
        let Some(t0) = first["tick"].as_i64() else { return };
        if self.all_inputs.first().is_some_and(|(t, _)| *t < t0) {
            self.base = Some(first.clone());
            self.all_inputs.retain(|(t, _)| *t >= t0);
        }
        self.input_log.retain(|r| r["tick"].as_i64().unwrap_or(0) >= t0);
        self.menu_inputs.retain(|(t, _)| *t >= t0);
        self.ran.retain(|(t, _)| *t >= t0);
        self.hashes = self.hashes.split_off(&t0);
        self.moved = self.moved.split_off(&t0);
        self.players.drain(..self.players.partition_point(|(t, _)| *t <= t0).saturating_sub(1)); // (who it was at t0 stays)
        // (what the keyframes still cover may itself be long: look again only after as much more)
        self.trim_at = (2 * held(self)).max(TRIM_FROM);
    }

    /// (tests) how many commands and hashes the recording holds
    pub fn recorded(&self) -> (usize, usize, usize) {
        (self.all_inputs.len(), self.input_log.len(), self.hashes.len())
    }

    /// The game's own reading of the raw input (Game::input): commands to dispatch.
    pub fn input_cmds(&mut self, input: &Value) -> Result<Vec<Value>, String> {
        let mut r = self.be.request(&json!({"op": "input", "wid": WID, "input": input}))?;
        match r["cmds"].take() {
            Value::Array(v) => Ok(v),
            _ => Ok(Vec::new()),
        }
    }

    /// A tool screen's picture of this moment (Game::tool_draw): canvas operations.
    pub fn tool_ops(&mut self, tool: &Value) -> Result<Value, String> {
        if let Some(mi) = self.mirror.as_mut() {
            if !mi.watch.contains(tool) {
                mi.watch.push(tool.clone());
            }
            if let Some((_, r)) = mi.drawn.iter().find(|(t, _)| t == tool) {
                return r.clone();
            }
            let r = mi.wire.call("tool_ops", json!({"tool": tool})).map(|mut r| r["ops"].take());
            mi.drawn.push((tool.clone(), r.clone()));
            return r;
        }
        let mut r = self.be.request(&json!({"op": "tool_draw", "wid": self.wid(), "tool": tool}))?;
        Ok(r["ops"].take())
    }

    /// (a developer window's copy) This tool screen is on show, drawn anew or not: the game's
    /// window goes on sending its picture with what it says.
    pub fn watch_tool(&mut self, tool: &Value) {
        if let Some(mi) = self.mirror.as_mut() {
            if !mi.watch.contains(tool) {
                mi.watch.push(tool.clone());
            }
        }
    }

    /// What the mouse and keys on a tool screen ask for (Game::tool_input): commands to dispatch.
    pub fn tool_cmds(&mut self, tool: &Value) -> Result<Vec<Value>, String> {
        if let Some(mi) = &self.mirror {
            return mi.wire.call("tool_cmds", json!({"tool": tool})).map(|mut r| match r["cmds"].take() {
                Value::Array(v) => v,
                _ => Vec::new(),
            });
        }
        let mut r = self.be.request(&json!({"op": "tool_input", "wid": self.wid(), "tool": tool}))?;
        match r["cmds"].take() {
            Value::Array(v) => Ok(v),
            _ => Ok(Vec::new()),
        }
    }

    /// The level's file is to be changed as a tool screen asked: the game's window does it, if it is
    /// `level` that it plays (it may have gone on to another one, and this window has not heard of it yet).
    pub fn level_call(&mut self, level: &std::path::Path, edits: &[Value]) -> Result<(), String> {
        let mi = self.mirror.as_ref().ok_or("no other window")?;
        mi.wire.call("level", json!({"level": level, "edits": edits})).map(|_| ())
    }

    /// A level's text as the rules read it.
    pub fn scene_of(&mut self, text: &str, name: &str) -> Result<Value, String> {
        self.be.request(&json!({"op": "scene", "level": text, "name": name}))
    }

    /// Can the rules start a level of this text? (A world apart from the one played.)
    pub fn can_start(&mut self, text: &str) -> Result<(), String> {
        let r = self.be.request(&json!({"op": "create", "wid": "level-check", "level": text, "name": self.level_name, "seed": self.seed}));
        let _ = self.be.request(&json!({"op": "drop", "wid": "level-check"}));
        r.map(|_| ()).map_err(|e| crate::say!("이대로는 시작할 수 없는 레벨입니다: {e}", "the level cannot start like this: {e}"))
    }

    /// The game's own sound for the ticks just run (Game::sound): mix operations.
    pub fn sound_ops(&mut self, events: &[Value]) -> Result<Value, String> {
        let mut r = self.be.request(&json!({"op": "sound", "wid": self.wid(), "events": events}))?;
        Ok(r["ops"].take())
    }

    /// The game's own drawing of this moment (Game::draw): canvas operations.
    pub fn draw_ops(&mut self, screen: [f32; 2]) -> Result<Value, String> {
        let mut r = self.be.request(&json!({"op": "draw", "wid": self.wid(), "screen": screen}))?;
        Ok(r["ops"].take())
    }

    /// Continue on new rules (a rebuilt serve process) at this same moment. On error the session
    /// is unchanged and keeps the old rules.
    pub fn swap(&mut self, be: Box<dyn Backend>) -> Result<Carried, String> {
        self.swap_with(be, false)
    }

    /// `swap`; `replay` skips the snapshot hand-over (tests check both ways give the same game).
    pub fn swap_with(&mut self, mut be: Box<dyn Backend>, replay: bool) -> Result<Carried, String> {
        self.look_end(); // the timeline's own world does not move to the new rules
        let d = be.request(&json!({"op": "describe"}))?;
        let (lv, nm) = (self.level_text.clone(), self.level_name.clone());
        let scene = be.request(&json!({"op": "scene", "level": lv, "name": nm}))?;
        let restored = if replay { Err(String::new()) }
                       else { self.full_snap().and_then(|snap| be.request(&self.restore(WID, &snap))) };
        let mut setup = None;
        let carried = match restored {
            Ok(r) => {
                self.snap = r["snapshot"].clone();
                Carried::Snapshot
            }
            Err(_) => {
                // the new rules read the state differently: play the same commands from the start
                // (after a load: from the loaded state, which the new rules must still read)
                let from = match &self.base {
                    Some(b) => {
                        be.request(&self.restore(WID, b))
                            .map_err(|e| format!("the new rules cannot read the state this play started from (a loaded save, or a long play's kept state): {e}"))?;
                        b["tick"].as_i64().unwrap_or(0)
                    }
                    None => {
                        let c = be.request(&json!({"op": "create", "wid": WID, "level": lv, "name": nm, "seed": self.seed}))?;
                        setup = Some(list(&c["events"]));
                        0
                    }
                };
                let inputs: Vec<Value> = self.all_inputs.iter().map(|(t, c)| json!([t, c])).collect();
                // (what the new rules no longer take is left out: the change may be just that)
                let r = be.request(&json!({"op": "run", "wid": WID, "ticks": self.tick() - from, "inputs": inputs, "skip_refused": true}))?;
                self.snap = r["snapshot"].clone();
                self.players.retain(|(t, _)| *t <= from); // (who it was there: maybe nobody lives since)
                self.note_players(&r["players"]);
                Carried::Replayed
            }
        };
        let mut scene = scene;
        if let Some(m) = scene.as_object_mut() {
            m.remove("ok");
        }
        self.scene = scene;
        self.decl = d["decl"].clone();
        self.custom_draw = d["custom_draw"] == Value::Bool(true);
        self.custom_input = d["custom_input"] == Value::Bool(true);
        self.custom_sound = d["custom_sound"] == Value::Bool(true);
        self.text_input = d["text_input"] == Value::Bool(true);
        self.commands_in_pause = d["commands_in_pause"] == Value::Bool(true);
        if let Some(events) = setup {
            self.setup_events = events;
        }
        self.failed = None;
        self.mismatch = None;
        // the new rules may want other outside values: send them anew
        self.outside = outside_of(&d);
        self.lean = has_many(&d);
        self.outside_due = vec![0; self.outside.len()];
        self.generation += 1;
        self.controllable_kinds = controllable_kinds(&self.decl);
        self.be = be;
        // a report replays on the build that filed it: start its recording at this moment
        self.keyframes.clear();
        self.keyframes.push_back(self.snap.clone());
        self.input_log.clear();
        self.hashes.clear();
        // (a tool's button pressed while the game stood still is still to come, if the new rules take it)
        let (next, waits) = (std::mem::take(&mut self.pending), std::mem::take(&mut self.waiting));
        if self.fails_next.take().is_some() {
            // (and so is what the old ones failed on in an opened report: do these?)
            self.pending.extend(next.iter().filter(|(n, _)| *n == 0).cloned());
        }
        for (n, c, wait) in next.into_iter().filter(|(n, _)| *n > 0).map(|(n, c)| (n, c, false)).chain(waits.into_iter().map(|(n, c)| (n, c, true))) {
            match self.check(&c) {
                Ok(()) if wait => self.waiting.push((n, c)),
                Ok(()) => self.pending.push((n, c)),
                Err(e) => self.refuse(n, e),
            }
        }
        Ok(carried)
    }

    /// This moment as a save: the level and the whole state. Small, readable JSON.
    pub fn save_data(&mut self, build_id: &str) -> Result<Value, String> {
        self.look_end();
        let snapshot = self.full_snap()?;
        // a save must load: try it now (a NaN in the state, for one, writes as null and would not)
        let check = self.be.request(&json!({"op": "restore", "wid": "save-check", "level": self.level_text, "name": self.level_name, "snapshot": snapshot, "saved": true}));
        let _ = self.be.request(&json!({"op": "drop", "wid": "save-check"}));
        check.map_err(|e| format!("this moment cannot be saved (the state would not load again): {e}"))?;
        let mut save = json!({
            "save_version": 1,
            "game": self.game,
            "build_id": build_id,
            "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            "level": {"name": self.level_name, "text": self.level_text},
            "seed": self.seed,
            "tick": self.tick(),
            "snapshot": snapshot,
        });
        if self.maker_from.is_some() {
            save["maker_before"] = json!(true); // (as in a report)
        }
        Ok(save)
    }

    /// Continue from a save. On error the session is unchanged. The recording starts anew at the
    /// loaded moment (reports made after it replay from there).
    pub fn load_data(&mut self, save: &Value) -> Result<(), String> {
        if save["game"].as_str() != Some(self.game.as_str()) {
            return Err(format!("the save is of another game ({})", save["game"]));
        }
        let (Some(lv), Some(nm)) = (save["level"]["text"].as_str(), save["level"]["name"].as_str()) else {
            return Err("the save has no level".into());
        };
        self.look_end();
        let mut scene = self.be.request(&json!({"op": "scene", "level": lv, "name": nm}))?;
        let r = self.be.request(&json!({"op": "restore", "wid": WID, "level": lv, "name": nm, "snapshot": save["snapshot"], "saved": true}))
            .map_err(|e| format!("this build cannot read the save (the game's state changed since, or the file was altered): {e}"))?;
        if let Some(m) = scene.as_object_mut() {
            m.remove("ok");
        }
        self.scene = scene;
        self.level_text = lv.to_string();
        self.level_name = nm.to_string();
        self.seed = save["seed"].as_u64().unwrap_or(self.seed);
        self.snap = r["snapshot"].clone();
        self.base = Some(self.snap.clone());
        self.setup_events.clear(); // (the loaded world was given none)
        self.players.clear();
        self.failed = None;
        self.fails_next = None;
        self.mismatch = None;
        self.maker_from = (save["maker_before"] == true).then(|| self.tick() - 1);
        self.all_inputs.clear();
        self.menu_inputs.clear();
        self.keyframes.clear();
        self.keyframes.push_back(self.snap.clone());
        self.input_log.clear();
        self.hashes.clear();
        self.pending.clear();
        self.waiting.clear();
        self.ran.clear();
        self.events.clear();
        self.outside_due = vec![0; self.outside.len()]; // the clock moved on while the save lay
        self.generation += 1;
        Ok(())
    }

    /// The hash of this moment's state.
    fn hash(&mut self) -> Result<String, String> {
        let r = self.be.request(&json!({"op": "snapshot", "wid": self.wid()}))?;
        Ok(r["hash"].as_str().unwrap_or("").to_string())
    }

    /// What a report is about when nothing was pointed at: what the player controls and lives, the
    /// one the window takes for the player first.
    fn focus(&self) -> Vec<i64> {
        let mut living: Vec<i64> = self.controlled().filter(|e| e["alive"] != Value::Bool(false)).filter_map(|e| e["id"].as_i64()).collect();
        living.sort();
        living.truncate(FOCUS);
        if living.is_empty() { self.player().and_then(|e| e["id"].as_i64()).into_iter().collect() } else { living }
    }

    /// The bug report (dive/recorder.py Session.make_report), filed by a player.
    pub fn make_report(&mut self, comment: &str, report_id: &str, build_id: &str) -> Result<Value, String> {
        // (filed while looking back: the report ends at the tick looked at)
        let end = self.tick();
        let latest = end == self.live_tick();
        self.ended_beside();
        // (when the rules failed the world is gone. That moment is the one most worth a report)
        let last = self.hash().ok().or_else(|| self.snap.get("left_out").is_none().then(|| hash_snapshot(&self.snap)));
        let kf = self.keyframes.front().ok_or("no keyframe recorded yet")?;
        let k = kf["tick"].as_i64().unwrap_or(0);
        // (nothing comes after the latest moment but the commands the rules failed on)
        let before = if latest { i64::MAX } else { end };
        let next: Vec<Value> = self.pending.iter().filter(|(n, _)| *n == 0 && latest && self.fails_next.is_some()).map(|(_, c)| json!({"tick": end, "src": "human", "cmd": c})).collect();
        let mut rep = json!({
            "schema_version": REPORT_SCHEMA,
            "id": report_id,
            "game": self.game,
            "build_id": build_id,
            "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            "user_comment": comment,
            "level": {"name": self.level_name, "text": self.level_text},
            "seed": self.seed,
            "keyframe_tick": k,
            "keyframe_state": kf,
            "input_history": self.input_log.iter().filter(|r| (k..before).contains(&r["tick"].as_i64().unwrap_or(0))).chain(&next).collect::<Vec<_>>(),
            // (the last one is of the very moment, so that a short recording has one to compare too)
            "state_hashes": self.hashes.iter().filter(|(t, _)| **t > k && (**t < end || last.is_none() && **t == end)).map(|(t, h)| json!([t, h]))
                .chain(last.iter().map(|h| json!([end, h]))).collect::<Vec<_>>(),
            "trigger_tick": end,
            "focus_entities": self.focus(),
            "status": "open",
            "notes": [],
            "source": "human",
        });
        let menus: Vec<Value> = self.menu_inputs.iter().filter(|(t, _)| (k..before).contains(t)).map(|(t, i)| json!({"tick": t, "input": i})).collect();
        if !menus.is_empty() {
            rep["menu_inputs"] = json!(menus);
        }
        if k == 0 && !self.setup_events.is_empty() {
            rep["setup_events"] = json!(self.setup_events);
        }
        if self.maker_from.is_some_and(|t| t < k) {
            rep["maker_before"] = json!(true); // (what it did is in the first state, and it is in no command here)
        }
        if let Some(why) = self.failed.as_ref().or(self.fails_next.as_ref()).filter(|_| latest) {
            rep["failed"] = json!(why);
            if let Some(n) = self.failed_ticks {
                rep["failed_ticks"] = json!(n);
            }
        }
        Ok(rep)
    }
}

/// Write a file in one piece: aside, onto the disk, then under its name. (A PC that loses its power leaves
/// a file full of zeros, renamed or not, when it was not on the disk yet.)
pub fn write_whole(path: &std::path::Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".{}.tmp", std::process::id()));
    let put = || {
        let mut f = std::fs::File::create(&aside)?;
        std::io::Write::write_all(&mut f, data.as_ref())?;
        f.sync_all()?;
        drop(f);
        for _ in 0..20 {
            match std::fs::rename(&aside, path) {
                // (Windows: somebody reads it at this very moment)
                Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32)) => std::thread::sleep(std::time::Duration::from_millis(50)),
                done => return done,
            }
        }
        std::fs::rename(&aside, path)
    };
    put().inspect_err(|_| { // (a full disk, a file that is not to be written)
        let _ = std::fs::remove_file(&aside);
    })
}

/// The id for a new report in `dir`, numbered like the gateway's dump_bug_report (r001, r002, ...). It is taken
/// by making its file: a report that a chat makes at the same moment gets another.
pub fn next_report_id(dir: &std::path::Path) -> String {
    let _ = std::fs::create_dir_all(dir);
    // (after the highest there is: with a report deleted, counting them would name one that exists)
    let mut n = 1 + std::fs::read_dir(dir).map(|it| {
        it.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json"))
            .filter_map(|p| p.file_stem()?.to_str()?.strip_prefix('r')?.parse::<u32>().ok()).max().unwrap_or(0)
    }).unwrap_or(0);
    loop {
        let id = format!("r{n:03}");
        match std::fs::File::create_new(dir.join(format!("{id}.json"))) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            _ => return id, // (where nothing can be written, writing the report tells it)
        }
    }
}

/// The id of a report a player files in an exported game: the time in milliseconds, so two
/// players' reports (each would be the first of its folder) do not share a name.
pub fn player_report_id(dir: &std::path::Path) -> String {
    let mut t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    while dir.join(format!("p{t:x}.json")).exists() {
        t += 1;
    }
    format!("p{t:x}")
}

fn has_many(d: &Value) -> bool {
    d["many"].as_array().is_some_and(|a| !a.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::InProc;
    use dive_core::{Entity, Game, Globals, JsonScene, Outside, World};
    use serde_json::Map;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A yard: two heroes, and as many as its level says of "carts", "sparks" and "rafts" that roll on (there may
    /// be very many of the last two, and a raft carries the heroes), each tick or once in "beat" ticks, of "parked"
    /// carts, and of cells on a "board", one of which changes. Every tick tells an event. Built anew (BUILD 2) its
    /// rules no longer fail when the fuse has burnt down.
    struct Yard<const BUILD: i64>;

    #[derive(Clone)]
    struct Thing {
        id: i64,
        kind: &'static str,
        up: bool,
        x: i64,
    }

    impl Entity for Thing {
        fn id(&self) -> i64 { self.id }
        fn kind(&self) -> &'static str { self.kind }
        fn alive(&self) -> bool { self.up }
        fn write_fields(&self, m: &mut Map<String, Value>) { m.insert("x".into(), json!(self.x)); }
        fn from_json(m: &Map<String, Value>) -> Result<Thing, String> {
            let kind = ["hero", "cart", "spark", "raft"].into_iter().find(|k| m["kind"] == *k).ok_or("kind")?;
            Ok(Thing { id: m["id"].as_i64().ok_or("id")?, kind, up: m["alive"] == true, x: m["x"].as_i64().ok_or("x")? })
        }
    }

    #[derive(Clone, Default)]
    struct Shed {
        coins: i64,
        /// the tick in which the rules fail
        fuse: i64,
        board: Vec<i64>,
    }

    impl Globals for Shed {
        fn write(&self, m: &mut Map<String, Value>) {
            m.extend([("coins", json!(self.coins)), ("fuse", json!(self.fuse)), ("board", json!(self.board))].map(|(k, v)| (k.to_string(), v)));
        }
        fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
            let board = m["board"].as_array().ok_or("board")?.iter().filter_map(Value::as_i64).collect();
            *self = Shed { coins: m["coins"].as_i64().ok_or("coins")?, fuse: m["fuse"].as_i64().ok_or("fuse")?, board };
            Ok(())
        }
    }

    type W = World<Thing, Shed, JsonScene>;

    impl<const BUILD: i64> Game for Yard<BUILD> {
        type E = Thing;
        type G = Shed;
        type Scene = JsonScene;
        const NAME: &'static str = "yard";
        const MANY: &'static [&'static str] = &["spark", "raft"];
        const DEV_COMMANDS: &'static [&'static str] = &["gift"];
        const OUTSIDE: &'static [Outside] = &[Outside { source: "clock", command: "clock", every: 120 }];
        fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
        fn new_globals() -> Shed { Shed { fuse: -1, ..Shed::default() } }
        fn populate(w: &mut W) -> Result<(), String> {
            let says = |k: &str| w.scene.meta.get(k).map_or(0, |n| n.as_i64().expect("how many there are"));
            let (carts, parked, sparks, rafts, cells) = (says("carts"), says("parked"), says("sparks"), says("rafts"), says("board"));
            for (kind, n, x) in [("hero", 2, -1), ("cart", carts, 0), ("cart", parked, -1), ("spark", sparks, 0), ("raft", rafts, 0)] {
                (0..n).for_each(|_| { w.spawn(|id| Thing { id, kind, up: true, x }); });
            }
            w.g.board = vec![0; cells as usize];
            w.emit("made", 0, || json!({"by": BUILD}));
            Ok(())
        }
        fn describe() -> Value {
            json!({"prefabs": [{"kind": "hero", "tags": ["controllable"]}, {"kind": "cart"}, {"kind": "spark"}, {"kind": "raft", "tags": ["carrier"]}],
                   "commands": [{"type": "go", "fields": []}, {"type": "fall", "fields": [["who", "int"]]}, {"type": "rise", "fields": [["who", "int"]]},
                                {"type": "fuse", "fields": [["ticks", "int"]]}, {"type": "gift", "fields": []}, {"type": "clock", "fields": []},
                                {"type": "sweep", "fields": []}]})
        }
        fn validate(w: &W, cmd: &Value) -> Result<(), String> {
            match cmd["type"].as_str() {
                Some("gift") if w.g.coins > 0 => Err("it is for who has nothing".into()),
                Some("go" | "gift" | "fuse" | "clock" | "sweep") => Ok(()),
                Some("fall" | "rise") => cmd["who"].as_i64().and_then(|id| w.get(id)).map(|_| ()).ok_or("nobody".into()),
                _ => Err("unknown command".into()),
            }
        }
        fn command(w: &mut W, cmd: &Value) {
            match cmd["type"].as_str().unwrap() {
                "go" => w.g.coins += 1,
                "gift" => w.g.coins += 100,
                "fuse" => w.g.fuse = w.tick + cmd["ticks"].as_i64().unwrap(),
                "clock" => {}
                "sweep" => w.g.board.clear(),
                what => w.get_mut(cmd["who"].as_i64().unwrap()).unwrap().up = what == "rise",
            }
        }
        fn systems(w: &mut W) {
            assert!(BUILD > 1 || w.tick != w.g.fuse, "the fuse has burnt down");
            let beat = w.scene.meta.get("beat").and_then(Value::as_i64).unwrap_or(1);
            if (w.tick + 1) % beat == 0 {
                // (they are where they were 300 ticks ago)
                w.ents.iter_mut().flatten().filter(|e| e.x >= 0).for_each(|e| e.x = (e.x + 1) % 100);
            }
            if let Some(cell) = w.g.board.first_mut() {
                *cell = w.tick % 10;
            }
            w.emit("tick", 0, || json!({}));
        }
    }

    fn rules() -> Box<InProc<Yard<1>>> {
        Box::new(InProc::new())
    }

    fn yard(level: Value) -> Session {
        Session::new(rules(), &level.to_string(), "l", 1).unwrap()
    }

    fn open(rep: &Value) -> Session {
        Session::from_report(rules(), rep).unwrap()
    }

    fn report(s: &mut Session) -> Value {
        s.make_report("x", "r001", "b").unwrap()
    }

    fn go() -> Value {
        json!({"type": "go"})
    }

    fn fuse(ticks: i64) -> Value {
        json!({"type": "fuse", "ticks": ticks})
    }

    fn turn(s: &mut Session, cmd: Value, ticks: i64) {
        s.dispatch(cmd).unwrap();
        s.advance(ticks, None).unwrap();
    }

    /// What a report holds: [tick, command] of each.
    fn given(rep: &Value) -> Vec<(i64, &str)> {
        rep["input_history"].as_array().unwrap().iter().map(|r| (r["tick"].as_i64().unwrap(), r["cmd"]["type"].as_str().unwrap())).collect()
    }

    /// The yard's rules in a process of their own: it ends when it is asked for what `ends` says.
    struct Far {
        rules: Box<InProc<Yard<1>>>,
        ends: fn(&Value) -> bool,
        ended: Option<(Value, String)>,
        asked: Rc<RefCell<Vec<Value>>>,
    }

    impl Backend for Far {
        fn request(&mut self, req: &Value) -> Result<Value, String> {
            if self.ended.is_none() && (self.ends)(req) {
                self.ended = Some((req.clone(), "it ended".into()));
            }
            if let Some((_, e)) = &self.ended {
                return Err(e.clone());
            }
            self.asked.borrow_mut().push(req.clone());
            self.rules.request(req)
        }
        fn label(&self) -> String {
            "far".into()
        }
        fn ended_in(&self) -> Option<&(Value, String)> {
            self.ended.as_ref()
        }
    }

    fn far(ends: fn(&Value) -> bool) -> (Session, Rc<RefCell<Vec<Value>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let be = Far { rules: rules(), ends, ended: None, asked: asked.clone() };
        (Session::new(Box::new(be), "{}", "l", 1).unwrap(), asked)
    }

    #[test]
    fn a_recording_ends_where_the_tools_can_still_look_at_what_moves_in_it() {
        // two commands in 12,000 ticks (tests/test_recordings.py: the same numbers from the tools)
        for (level, begins) in [(json!({"parked": 200}), 0), (json!({"sparks": 200}), 0), (json!({"carts": 200, "beat": 30}), 0),
                                (json!({"carts": 200}), 4200), (json!({"rafts": 200}), 4200), (json!({"carts": 200, "board": 2000}), 5100),
                                (json!({"carts": 900}), 9900),
                                // (nothing that counts moves here, but a tick is 23 KB)
                                (json!({"sparks": 500}), 5100)] {
            let mut s = yard(level.clone());
            (0..2).for_each(|_| turn(&mut s, go(), 6000));
            assert_eq!(report(&mut s)["keyframe_tick"], begins, "{level}");
        }
    }

    #[test]
    fn a_long_run_keeps_what_many_short_ones_keep() {
        // (a heavy board, swept shortly before the end: the last states tell nothing of the ones before them)
        let sweep = [json!({"tick": 10_900, "cmd": {"type": "sweep"}})];
        let kept = [12_000, 100].map(|ticks| {
            let mut s = yard(json!({"board": 10_000}));
            (0..12_000 / ticks).for_each(|_| s.advance(ticks, Some(&sweep)).unwrap());
            report(&mut s)["keyframe_tick"].clone()
        });
        assert_eq!(kept, [3600, 3600]);
    }

    #[test]
    fn what_the_window_sends_by_itself_pushes_no_move_out() {
        // a hundred clocks and pauses, with four moves of the player's and with forty
        for (moves, all) in [(4, true), (40, false)] {
            let mut s = yard(json!({}));
            for n in 0..100 {
                assert!(s.feed_outside((0, 0)).is_empty());
                if n < moves {
                    s.dispatch(go()).unwrap();
                }
                s.advance(60, None).unwrap();
                turn(&mut s, json!({"type": "pause", "on": n % 2 == 0}), 60);
            }
            let rep = report(&mut s);
            assert_eq!((rep["keyframe_tick"] == 0, given(&rep).iter().filter(|c| c.1 == "clock").count() == 100), (all, all), "{moves} moves");
        }
    }

    #[test]
    fn a_play_that_goes_on_from_an_opened_report_is_kept_like_any_other() {
        let mut s = yard(json!({}));
        turn(&mut s, go(), 3000);
        let mut again = open(&report(&mut s));
        assert_eq!(again.look_range(), Some((0, 3000)), "all of it can be looked at");
        for s in [&mut s, &mut again] {
            (0..700).for_each(|_| turn(s, go(), 60));
        }
        let (rep, of_again) = (report(&mut s), report(&mut again));
        assert_eq!((&of_again, of_again["keyframe_tick"].as_i64() > Some(40_000)), (&rep, true));
    }

    #[test]
    fn new_rules_play_a_long_play_again_from_what_is_kept_of_it() {
        // (hero 1 falls, then hero 2, before what is let go)
        let mut s = yard(json!({"carts": 3}));
        [1, 2].into_iter().for_each(|who| turn(&mut s, json!({"type": "fall", "who": who}), 5));
        let script: Vec<Value> = (10..22_000).map(|t| json!({"tick": t, "cmd": go()})).collect();
        s.advance(22_000, Some(&script)).unwrap();
        assert!(s.recorded().0 < 5000 && s.look_range().unwrap().0 > 19_000, "{:?}", s.recorded());
        let was = s.full_snap().unwrap();
        let who = |s: &Session| s.player().and_then(|e| e["id"].as_i64());
        assert_eq!(who(&s), Some(2), "who fell last");
        assert_eq!(s.swap_with(rules(), true), Ok(Carried::Replayed));
        assert_eq!((s.full_snap().unwrap(), who(&s)), (was, Some(2)));
    }

    #[test]
    fn a_step_on_the_timeline_tells_the_events_of_its_ticks() {
        let mut s = yard(json!({}));
        let told: Vec<Vec<Value>> = (0..400).map(|_| { s.advance(1, None).unwrap(); s.events.clone() }).collect();
        // (every 300th tick is kept from the play, and every 30th once it was looked over)
        for round in 0..2 {
            s.look_at(280).unwrap();
            assert!(s.events.is_empty(), "a long way is no step: all of it would sound at once");
            for t in 281..=340 {
                s.look_at(t).unwrap();
                assert_eq!(s.events, told[t as usize - 1], "round {round}, tick {t}");
            }
        }
        s.look_at(296).unwrap();
        s.look_at(303).unwrap();
        assert_eq!(s.events, told[296..303].concat());
        s.look_at(350).unwrap();
        assert!(s.events.is_empty());
    }

    #[test]
    fn looking_back_plays_no_more_than_from_the_nearest_state_that_is_kept() {
        let (mut s, asked) = far(|_| false);
        s.advance(3000, None).unwrap();
        for (tick, most) in [(2000, 300), (1990, 30), (2650, 300)] {
            asked.borrow_mut().clear();
            s.look_at(tick).unwrap();
            let ran: i64 = asked.borrow().iter().filter(|r| r["op"] == "run").map(|r| r["ticks"].as_i64().unwrap()).sum();
            assert!(ran <= most, "tick {tick}: {ran} ticks were played for it");
        }
    }

    #[test]
    fn a_report_names_the_tick_the_rules_failed_in() {
        let mut s = yard(json!({}));
        s.advance(10, None).unwrap();
        s.dispatch(fuse(47)).unwrap();
        let why = s.advance(6000, None).unwrap_err();
        let rep = report(&mut s);
        assert_eq!(rep["failed"], format!("right after this moment, within 48 tick(s), the rules failed: {why} (in tick 57: replay with extra_ticks 48 to see it)"));
        let says = |rep: &Value| (rep["trigger_tick"].clone(), rep["input_history"].clone(), rep["failed"].clone());
        s.look_at(10).unwrap();
        assert_eq!(says(&report(&mut s)), says(&rep), "filed while the last moment is looked at");
        open(&rep).advance(47, None).unwrap();
        // it opens where it ended, and what the rules failed on is still to come
        let mut again = open(&rep);
        assert_eq!((again.tick(), again.fails_next.as_deref()), (10, rep["failed"].as_str()));
        assert_eq!(says(&report(&mut again)), says(&rep));
        assert_eq!((again.advance(48, None).unwrap_err(), says(&report(&mut again))), (why, says(&rep)), "it fails as it did");
        // not when it is looked at before that moment
        let mut again = open(&rep);
        again.look_at(5).unwrap();
        let back = report(&mut again);
        assert_eq!((given(&back), back.get("failed")), (vec![], None));
        again.look_at(10).unwrap();
        assert_eq!(report(&mut again)["failed"], rep["failed"]);
        // nor when the play begins anew, from an earlier moment or from a save
        let (mut earlier, mut other) = (open(&rep), open(&rep));
        earlier.look_at(5).unwrap();
        earlier.play_from_look().unwrap();
        other.load_data(&yard(json!({})).save_data("b").unwrap()).unwrap();
        for mut s in [earlier, other] {
            let rep = report(&mut s);
            assert_eq!((given(&rep), rep.get("failed")), (vec![], None));
        }
        // rules that were mended take it, be they new or there from the beginning, and nothing is left of it
        let mended = || Box::new(InProc::<Yard<2>>::new());
        assert_eq!(again.swap(mended()), Ok(Carried::Snapshot));
        for mut s in [again, Session::from_report(mended(), &rep).unwrap()] {
            s.advance(60, None).unwrap();
            let rep = report(&mut s);
            assert_eq!((given(&rep), rep.get("failed")), (vec![(10, "fuse")], None));
        }
    }

    #[test]
    fn a_report_says_how_many_ticks_show_the_failure() {
        // up to the tick they failed in, all that were to run where nobody can tell which it was, and none beside the ticks
        let mut known = yard(json!({}));
        known.advance(10, None).unwrap();
        known.dispatch(fuse(47)).unwrap();
        known.advance(6000, None).unwrap_err();
        let mut unknown = far(|r| r["op"] == "run").0;
        unknown.advance(25, None).unwrap_err();
        let mut beside = far(|r| r["op"] == "draw").0;
        beside.draw_ops([9.0, 9.0]).unwrap_err();
        for (mut s, ticks) in [(known, 48), (unknown, 25), (beside, 0)] {
            s.advance(1, None).unwrap_err(); // (a try after that tells nothing new)
            let mut rep = report(&mut s);
            assert_eq!(rep["failed_ticks"], ticks);
            assert_eq!(report(&mut open(&rep))["failed_ticks"], ticks, "an opened report keeps it");
            rep.as_object_mut().unwrap().remove("failed_ticks");
            let old = report(&mut open(&rep));
            assert_eq!((&old["failed"], old.get("failed_ticks")), (&rep["failed"], None), "of one of before it was kept nobody knows it");
        }
    }

    #[test]
    fn the_hashes_of_a_failed_report_are_of_whole_states() {
        // (the state the window has lacks the kinds there are very many of, and the world is gone)
        for (tick, hashed) in [(70, vec![60]), (120, vec![60, 120])] {
            let mut s = yard(json!({"sparks": 5}));
            s.advance(tick, None).unwrap();
            s.dispatch(fuse(0)).unwrap();
            s.advance(1, None).unwrap_err();
            let rep = report(&mut s);
            assert_eq!((rep["state_hashes"].as_array().unwrap().iter().map(|h| h[0].as_i64().unwrap()).collect::<Vec<_>>(), open(&rep).mismatch), (hashed, None));
        }
    }

    #[test]
    fn rules_that_ended_beside_the_ticks_are_said_to_have() {
        // a drawing: no replay shows it, and no command is to blame
        let (mut s, _) = far(|r| r["op"] == "draw");
        turn(&mut s, go(), 30);
        assert_eq!(s.failed(), None);
        s.draw_ops([9.0, 9.0]).unwrap_err();
        let why = s.failed().map(str::to_string);
        for _ in 0..2 {
            let rep = report(&mut s);
            assert_eq!(rep["failed"].as_str(), why.as_deref());
            assert_eq!(rep["failed"], "right after this moment, asked for \"draw\", the rules failed: it ended (a replay of the ticks does not show it: look at Game::draw)");
            assert_eq!(given(&rep), [(0, "go")]);
            s.dispatch(go()).unwrap_err();
            s.advance(1, None).unwrap_err();
        }
        // the ticks of a look back, which ran well in the play
        let (mut s, _) = far(|r| r["op"] == "run" && r["wid"] == LOOK_WID);
        s.advance(700, None).unwrap();
        s.look_at(100).unwrap_err();
        s.advance(1, None).unwrap_err();
        assert_eq!(report(&mut s)["failed"], "right after this moment, asked for \"run\", the rules failed: it ended (a replay of the ticks does not show it)");
        // the check of a command: it is in the report with those that wait for the same tick, once
        let (mut s, _) = far(|r| r["op"] == "validate" && r["cmd"]["type"] == "fuse");
        s.advance(30, None).unwrap();
        s.dispatch(go()).unwrap();
        s.dispatch(fuse(0)).unwrap_err();
        s.dispatch(go()).unwrap_err();
        s.advance(1, None).unwrap_err();
        let rep = report(&mut s);
        assert_eq!(rep["failed"], "right after this moment, while they checked the command \"fuse\", the rules failed: it ended (replay with extra_ticks 1 to see it)");
        assert_eq!(given(&rep), [(30, "go"), (30, "fuse")]);
        open(&rep).advance(1, None).unwrap_err();
    }

    /// A play that is not its report's any more (`mismatch`), with a gift of its maker's at 10, a hero down at
    /// 20, up at 30, the other down at 40 and the first at 50; at 130 a save of it.
    fn eventful() -> (Session, Value) {
        let mut s = yard(json!({}));
        assert!(s.feed_outside((0, 0)).is_empty());
        s.advance(10, None).unwrap();
        turn(&mut s, json!({"type": "gift"}), 10);
        for (what, who) in [("fall", 1), ("rise", 1), ("fall", 2)] {
            turn(&mut s, json!({"type": what, "who": who}), 10);
        }
        turn(&mut s, json!({"type": "fall", "who": 1}), 80);
        let mut rep = report(&mut s);
        rep["state_hashes"][0][1] = json!("another");
        let mut s = open(&rep);
        assert_eq!((s.tick(), s.mismatch), (130, Some(60)));
        assert!(s.feed_outside((0, 0)).is_empty());
        let save = s.save_data("b").unwrap();
        (s, save)
    }

    #[test]
    fn a_new_beginning_takes_along_what_is_so_and_nothing_else() {
        fn fails(s: &mut Session) {
            s.dispatch(fuse(0)).unwrap();
            s.advance(1, None).unwrap_err();
        }
        fn from(s: &mut Session, tick: i64) {
            fails(s);
            s.look_at(tick).unwrap();
            s.play_from_look().unwrap();
        }
        type Way = fn(&mut Session, &Value);
        // how, the tick, who the player is then, whether what the maker did is in the state
        let ways: [(&str, Way, i64, i64, bool); 6] = [
            ("new rules", |s, _| { s.swap(rules()).unwrap(); }, 130, 1, true),
            ("new rules, all played again", |s, _| { fails(s); s.swap_with(rules(), true).unwrap(); }, 130, 1, true),
            ("a save", |s, save| { fails(s); s.load_data(save).unwrap(); }, 130, 1, true),
            ("from 45 on", |s, _| from(s, 45), 45, 1, true),
            ("from 25 on", |s, _| from(s, 25), 25, 2, true),
            ("from 5 on", |s, _| from(s, 5), 5, 1, false),
        ];
        for (how, way, tick, who, maker) in ways {
            let (mut s, save) = eventful();
            way(&mut s, &save);
            assert_eq!((s.tick(), s.mismatch, s.player().unwrap()["id"].as_i64()), (tick, None, Some(who)), "{how}");
            // the clock went on meanwhile: it is asked for at once
            assert!(s.feed_outside((0, 0)).is_empty());
            s.advance(100, None).unwrap();
            let rep = report(&mut s);
            assert_eq!((given(&rep).last(), rep.get("failed"), rep["trigger_tick"].as_i64()), (Some(&(tick, "clock")), None, Some(tick + 100)), "{how}");
            assert_eq!(rep.get("setup_events").is_some(), rep["keyframe_tick"] == 0, "{how}");
            let mut again = open(&rep);
            assert_eq!((again.mismatch, again.full_snap()), (None, s.full_snap()), "{how}");
            // (a recording that begins now says whether something of the maker's was before, and so does one of its report)
            s.swap(rules()).unwrap();
            let rep = report(&mut s);
            assert_eq!([&rep, &report(&mut open(&rep))].map(|r| r.get("maker_before").is_some()), [maker; 2], "{how}");
        }
    }

    #[test]
    fn who_lived_last_is_of_the_new_course() {
        // (in the old course hero 2 was the player for a while, from 21 on)
        let (mut s, save) = eventful();
        s.look_at(5).unwrap();
        s.play_from_look().unwrap();
        for who in [2, 1] {
            turn(&mut s, json!({"type": "fall", "who": who}), 10);
        }
        assert_eq!(s.player().unwrap()["id"], 1);
        // nobody lives in the save, and who did last is not known: the first there is
        let mut other = yard(json!({}));
        [1, 2].into_iter().for_each(|who| turn(&mut other, json!({"type": "fall", "who": who}), 10));
        assert_eq!(other.player().unwrap()["id"], 2);
        other.load_data(&save).unwrap();
        assert_eq!(other.player().unwrap()["id"], 1);
    }

    #[test]
    fn a_save_of_a_play_without_the_makers_commands_says_nothing_of_them() {
        let mut s = yard(json!({}));
        // (sent together, and the first makes the other impossible: it did not run)
        s.dispatch(go()).unwrap();
        turn(&mut s, json!({"type": "gift"}), 10);
        assert_eq!((s.snap["coins"].as_i64(), s.dropped.len()), (Some(1), 1));
        let save = s.save_data("b").unwrap();
        assert_eq!(save.get("maker_before"), None);
        s.load_data(&save).unwrap();
        assert_eq!(report(&mut s).get("maker_before"), None);
    }

    #[test]
    fn new_rules_before_the_first_tick_tell_what_their_own_making_of_the_level_told() {
        let mut s = yard(json!({}));
        assert_eq!(report(&mut s)["setup_events"][0]["by"], 1);
        s.swap_with(Box::new(InProc::<Yard<2>>::new()), true).unwrap();
        assert_eq!(report(&mut s)["setup_events"][0]["by"], 2);
    }

    #[test]
    fn a_run_says_who_the_player_is_and_from_which_tick_on() {
        let mut be = InProc::<Yard<1>>::new();
        let create = |level: &str| json!({"op": "create", "wid": "w", "level": level, "name": "l", "seed": 1});
        let run = |ticks: i64, inputs: Value| json!({"op": "run", "wid": "w", "ticks": ticks, "inputs": inputs});
        be.request(&create("{}")).unwrap();
        assert_eq!(be.request(&run(30, json!([[10, {"type": "fall", "who": 1}]]))).unwrap()["players"], json!([[0, 1], [11, 2]]));
        assert_eq!(be.request(&run(5, json!([]))).unwrap()["players"], json!([[30, 2]]));
        // a level that cannot be made leaves the one in play as it is; rules that fail take theirs along, and say when
        be.request(&create(r#"{"carts": "a few"}"#)).unwrap_err();
        assert_eq!((be.failed_in(), be.request(&run(5, json!([]))).unwrap()["tick"].as_i64()), (None, Some(40)));
        be.request(&run(9, json!([[42, fuse(3)]]))).unwrap_err();
        assert_eq!(be.failed_in(), Some(45));
        be.request(&run(1, json!([]))).unwrap_err();
        assert_eq!(be.failed_in(), None, "(there is no world any more)");
    }

    #[test]
    fn a_file_is_written_in_one_piece_over_what_was_there() {
        let dir = std::env::temp_dir().join(format!("dive_write_whole_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("r001.json");
        for text in ["{\"id\": \"r001\", \"notes\": []}", "{}"] {
            write_whole(&file, text).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        write_whole(&file, [0xff, 0u8, 7]).unwrap(); // (a picture)
        assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0, 7]);
        // where it cannot be written, it says so and leaves nothing either
        std::fs::create_dir_all(dir.join("r002.json").join("x")).unwrap();
        write_whole(&dir.join("r002.json"), "{}").unwrap_err();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing is left beside them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn a_file_somebody_reads_at_this_moment_is_written_a_moment_later() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("dive_write_while_read_{}", std::process::id()));
        let file = dir.join(format!("{}.json", super::next_report_id(&dir)));
        // (as Python opens a file: others may read it and write into it meanwhile, not put another in its place)
        let reader = std::fs::OpenOptions::new().read(true).share_mode(3).open(&file).unwrap();
        let reading = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(120));
            drop(reader);
        });
        write_whole(&file, "{}").unwrap();
        reading.join().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_report_never_takes_the_name_of_one_that_is_there() {
        let dir = std::env::temp_dir().join(format!("dive_report_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(super::next_report_id(&dir), "r001", "no folder yet");
        for name in ["r002.json", "r003.json", "r003_screen.png", "notes.json"] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        std::fs::remove_file(dir.join("r001.json")).unwrap();
        assert_eq!(super::next_report_id(&dir), "r004", "r001 was deleted: counting the files would say r003");
        std::fs::remove_file(dir.join("r002.json")).unwrap();
        // the file of r004 is there from the moment it was given: whoever asks before it is written gets another
        let ids = std::thread::scope(|s| {
            let asked: Vec<_> = (0..8).map(|_| s.spawn(|| super::next_report_id(&dir))).collect();
            asked.into_iter().map(|t| t.join().unwrap()).collect::<std::collections::BTreeSet<_>>()
        });
        assert_eq!(ids.len(), 8, "{ids:?}");
        assert_eq!(ids.first().unwrap(), "r005");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
