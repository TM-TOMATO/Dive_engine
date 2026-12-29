//! `<game> serve`: the game as a long-running process for the Python gateway (dive/remote.py).
//! One JSON request per stdin line, one JSON response per stdout line. A process holds any
//! number of worlds by id. Requests:
//!   {"op": "describe"}                                       -> {game, built_for, decl (Game::describe)}
//!   {"op": "scene", "level", "name"}                         -> the parsed scene (rows, spawns, meta)
//!   {"op": "create", "wid", "level", "name", "seed"}            -> {"snapshot", "hash", "events"}
//!       (the events of the level's making; they are handed out again with the first tick)
//!   {"op": "restore", "wid", "level", "name", "snapshot"}       -> {"snapshot", "hash"}
//!       "events": those of `create`, for a state of tick 0, which does not hold them: the first tick
//!       then tells them as it did in the play the state is from
//!       "saved": true for a state kept outside the program (a save): refused unless the rules
//!       can go on from it (Game::check_state)
//!   {"op": "validate", "wid", "cmd"}                            -> {} or error
//!   {"op": "run", "wid", "ticks", "inputs": [[tick, cmd], ...], "hash_every", "keyframe_every",
//!    "until": {"event", "where"} | null, "frames": bool, "frames_without": [kinds left out of the
//!    frames' snapshots], "final_hash": bool (default true)}
//!       -> {"ticks_run", "stop_reason", "tick", "events", "hashes": [[t, h]], "keyframes",
//!           "frames": [{"snapshot", "events"}] (if asked), "snapshot": final, "hash": its state hash
//!           (null with "final_hash": false)}
//!       An input's tick is the world's, not counted from where the run begins. One for a tick that
//!       has passed, or that this run does not reach, is not given, and the answer does not name it.
//!       A command the game refuses stops the run before its tick: "stop_reason": "refused",
//!       "refused": "tick T: why". The ticks before it ran and the answer holds the state they
//!       left, so whoever asked knows where the world is. With "skip_refused": true it is left out
//!       and the run goes on, as a player's refused command is in the window: "skipped":
//!       [[tick, cmd, why, n]] (a recording played on rules that changed since; random play), n its
//!       place among that tick's commands. One that the commands before it in the same tick made
//!       impossible (see world::step) is left out, and named there, either way.
//!       "players": [[tick, id]], who the player is (the first living entity whose kind has the tag
//!       "controllable"): at the start of the run, and from which tick on it is another. A state in
//!       which nobody lives does not say who did last.
//!       "moved": [[tick, n]] (with "hash_every" and "keyframe_every", as a recording asks): how much
//!       changed in one tick of each keyframe's interval, in entities, without the kinds a replay leaves
//!       out. By this the recording knows how long it may get (dive/recorder.py).
//!   {"op": "snapshot" | "drop", "wid"}
//!   {"op": "draw", "wid", "screen": [w, h]}                  -> {"ops": [...]} (Game::draw's canvas;
//!       display only; a panic here is an error but keeps the world, which draw cannot change)
//!   {"op": "tool_draw", "wid", "tool": {name, size, input, values, selected}} -> {"ops": [...]}
//!   {"op": "tool_input", "wid", "tool": {...}} -> {"cmds": [...]}   (Game::tool_draw, tool_input:
//!       a screen of the developer tools that the game draws itself)
//!   {"op": "input", "wid", "input": {mouse, keys_held, keys_pressed, screen, text, composing, pads}}
//!       -> {"cmds": [...]} (Game::input: raw input -> commands; read-only, keeps the world too)
//! Errors: {"ok": false, "error": message}. A panic in game code is reported as an error and
//! drops that world (its state may be half-updated): "world_dropped": true, "tick": the one the
//! rules failed in.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::panic::{self, AssertUnwindSafe};
use std::cell::{Cell, RefCell};
use std::sync::Once;

use crate::scene::SceneData;
use crate::world::{check, hash_snapshot, step, Entity, Game, World};

type Worlds<GM> = HashMap<String, World<<GM as Game>::E, <GM as Game>::G, <GM as Game>::Scene>>;

/// The serve protocol without the pipes: `request` answers one request like a `serve` process
/// would. The game window (dive_play) talks to the rules through this in-process, or through a
/// `serve` process when it swaps rules live; both give the same answers.
pub struct Server<GM: Game> {
    worlds: Worlds<GM>,
    /// the kinds the player controls (asked for once: the declarations are the same for every world)
    controllable: Vec<String>,
    /// the kinds a replay leaves out of its frames: Game::MANY without what the player is or stands on
    crowd: Vec<&'static str>,
}

thread_local! {
    /// A request is being handled on this thread: a panic now is the game's code failing.
    static IN_REQUEST: Cell<bool> = const { Cell::new(false) };
    /// What the last panic inside a request on this thread said.
    static LAST_PANIC: RefCell<String> = const { RefCell::new(String::new()) };
}
static HOOK: Once = Once::new();

/// One panic hook for the process, however many servers it holds (tests hold several at once,
/// on several threads): a panic inside a request leaves its message for the thread that was
/// handling it; any other panic is reported as it always was.
fn catch_panics() {
    HOOK.call_once(|| {
        let prev = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if !IN_REQUEST.with(|c| c.get()) {
                return prev(info);
            }
            let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".into());
            let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
            LAST_PANIC.with(|p| *p.borrow_mut() = format!("{msg}{at}"));
            if std::env::var_os("DIVE_QUIET_PANIC").is_none() {
                prev(info);
            }
        }));
    });
}

/// Run the game's code: a panic in it is an error, with what it said and where.
pub(crate) fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_panics();
    let within = IN_REQUEST.with(|c| c.replace(true));
    let done = panic::catch_unwind(AssertUnwindSafe(f));
    IN_REQUEST.with(|c| c.set(within));
    done.map_err(|_| LAST_PANIC.with(|p| p.borrow().clone()))
}

impl<GM: Game> Default for Server<GM> {
    fn default() -> Self {
        Self::new()
    }
}

impl<GM: Game> Server<GM> {
    pub fn new() -> Self {
        let decl = guarded(GM::describe).unwrap_or(Value::Null); // (an error in it is told at "describe")
        let tagged = |tag: &str| -> Vec<String> {
            decl["prefabs"].as_array().into_iter().flatten()
                .filter(|p| p["tags"].as_array().is_some_and(|t| t.iter().any(|t| t == tag)))
                .filter_map(|p| p["kind"].as_str().map(String::from)).collect()
        };
        let (controllable, carriers) = (tagged("controllable"), tagged("carrier"));
        let crowd = GM::MANY.iter().copied().filter(|k| !controllable.iter().chain(&carriers).any(|s| s == k)).collect();
        Server { worlds: HashMap::new(), controllable, crowd }
    }

    pub fn request(&mut self, req: &Value) -> Value {
        let wid = req["wid"].as_str().unwrap_or("").to_string();
        match guarded(|| handle::<GM>(&mut self.worlds, &self.controllable, &self.crowd, req)) {
            Ok(Ok(Value::Object(mut m))) => {
                m.insert("ok".into(), json!(true));
                Value::Object(m)
            }
            Ok(Ok(_)) => json!({"ok": true}),
            Ok(Err(e)) => json!({"ok": false, "error": e}),
            // (these only look: the world is as it was)
            Err(msg) if matches!(req["op"].as_str(), Some("draw" | "input" | "sound" | "tool_draw" | "tool_input" | "validate" | "snapshot")) => {
                json!({"ok": false, "error": format!("{} error (panic): {msg}", req["op"].as_str().unwrap_or(""))})
            }
            // nothing was put in place yet: the world in play, if any, is as it was
            Err(msg) if req["op"] == "create" || req["op"] == "restore" => json!({"ok": false, "error": format!("runtime error (panic): {msg}")}),
            Err(msg) => {
                let at = self.worlds.remove(&wid).map(|w| w.tick);
                json!({"ok": false, "error": format!("runtime error (panic): {msg}"), "world_dropped": true, "tick": at})
            }
        }
    }
}

pub fn serve<GM: Game>() {
    std::env::set_var("DIVE_QUIET_PANIC", "1"); // errors go back in the response, not to stderr
    let mut server = Server::<GM>::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Err(e) => json!({"ok": false, "error": format!("bad request: {e}")}),
            Ok(req) => server.request(&req),
        };
        let mut out = stdout.lock();
        let _ = writeln!(out, "{resp}");
        let _ = out.flush();
    }
}

fn str_of<'a>(req: &'a Value, k: &str) -> Result<&'a str, String> {
    req[k].as_str().ok_or_else(|| format!("request needs string {k:?}"))
}

fn until_met(until: &Value, events: &[Value]) -> bool {
    let Some(etype) = until["event"].as_str() else { return false };
    let empty = Map::new();
    let wh = until["where"].as_object().unwrap_or(&empty);
    events.iter().any(|e| e["type"].as_str() == Some(etype) && wh.iter().all(|(k, v)| same(&e[k], v)))
}

/// Equal, as Python has it: 3 and 3.0 are.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.is_f64() != y.is_f64() => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        _ => a == b,
    }
}

fn handle<GM: Game>(worlds: &mut Worlds<GM>, controllable: &[String], crowd: &[&str], req: &Value) -> Result<Value, String> {
    let op = str_of(req, "op")?;
    if op == "describe" {
        let decl = crate::world::describe::<GM>();
        crate::world::check_names::<GM>(&decl)?;
        return Ok(json!({"game": GM::NAME, "built_for": crate::BUILT_FOR, "decl": decl,
                         "custom_draw": GM::CUSTOM_DRAW, "custom_input": GM::CUSTOM_INPUT, "custom_sound": GM::CUSTOM_SOUND, "many": GM::MANY, "text_input": GM::TEXT_INPUT,
                         "commands_in_pause": GM::COMMANDS_IN_PAUSE,
                         "outside": crate::outside::describe(GM::OUTSIDE)}));
    }
    if op == "scene" {
        // the level as this game's Rust code reads it (the gateway shows and asserts on this map)
        let sc = GM::scene(str_of(req, "level")?, str_of(req, "name")?)?;
        return Ok(sc.describe());
    }
    let wid = str_of(req, "wid")?.to_string();
    match op {
        "create" => {
            let seed = req["seed"].as_u64().ok_or("create needs seed >= 0")?;
            let w = GM::new_world(str_of(req, "level")?, str_of(req, "name")?, seed)?;
            let (snap, events) = (w.snapshot(), w.events.clone());
            worlds.insert(wid, w);
            Ok(json!({"hash": hash_snapshot(&snap), "snapshot": snap, "events": events}))
        }
        "restore" => {
            // ("saved": a state kept outside the program, checked before it is taken)
            let restore = if req["saved"] == Value::Bool(true) { GM::restore_saved } else { GM::restore };
            let mut w = restore(str_of(req, "level")?, str_of(req, "name")?, &req["snapshot"])?;
            if let Some(events) = req["events"].as_array() {
                w.events = events.clone();
            }
            let snap = w.snapshot();
            worlds.insert(wid, w);
            Ok(json!({"hash": hash_snapshot(&snap), "snapshot": snap}))
        }
        "drop" => {
            worlds.remove(&wid);
            Ok(json!({}))
        }
        _ => {
            let w = worlds.get_mut(&wid).ok_or_else(|| format!("no world {wid:?}"))?;
            match op {
                "validate" => check::<GM>(w, &req["cmd"]).map(|_| json!({})),
                "snapshot" => {
                    let snap = w.snapshot();
                    Ok(json!({"hash": hash_snapshot(&snap), "snapshot": snap}))
                }
                "run" => run::<GM>(w, controllable, crowd, req),
                "input" => Ok(json!({"cmds": GM::input(w, &crate::input::Input::from_json(&req["input"]))})),
                "sound" => {
                    let mut m = crate::sound::Mix::new();
                    let none = Vec::new();
                    GM::sound(w, req["events"].as_array().unwrap_or(&none), &mut m);
                    Ok(json!({"ops": m.into_json()}))
                }
                "tool_draw" => {
                    let t = crate::input::Tool::from_json(&req["tool"]);
                    let mut c = crate::canvas::Canvas::new(t.size);
                    GM::tool_draw(w, &t, &mut c);
                    Ok(json!({"ops": c.into_ops()}))
                }
                "tool_input" => Ok(json!({"cmds": GM::tool_input(w, &crate::input::Tool::from_json(&req["tool"]))})),
                "draw" => {
                    let side = |i: usize| req["screen"][i].as_f64().unwrap_or(0.0);
                    let mut c = crate::canvas::Canvas::new([side(0), side(1)]);
                    GM::draw(w, &mut c);
                    Ok(json!({"ops": c.into_ops()}))
                }
                _ => Err(format!("unknown op {op:?}")),
            }
        }
    }
}

/// Who the player is: the first living entity of the kinds the player controls.
fn player<GM: Game>(w: &World<GM::E, GM::G, GM::Scene>, controllable: &[String]) -> Option<i64> {
    if controllable.is_empty() {
        return None;
    }
    w.ents.iter().flatten().find(|e| e.alive() && controllable.iter().any(|k| k == e.kind())).map(|e| e.id())
}

/// So many new values in the lists and objects of a state count as one entity (dive/recorder.py, ENTITY_VALUES).
const ENTITY_VALUES: usize = 100;

/// How many values of a list or an object are new beside the one in its place a tick before.
fn fresh(was: &Value, now: &Value) -> usize {
    match now {
        _ if was == now => 0,
        Value::Array(a) => a.len() + a.iter().enumerate().map(|(n, v)| fresh(&was[n], v)).sum::<usize>(),
        Value::Object(m) => m.len() + m.iter().map(|(k, v)| fresh(&was[k.as_str()], v)).sum::<usize>(),
        _ => 0,
    }
}

/// How much of a state is new beside the one a tick before, in entities, as a tool counts it that looks at every
/// tick (dive/recorder.py, _Frames).
fn moved_in(was: &Value, now: &Value) -> usize {
    let old: HashMap<Option<i64>, &Value> = was["entities"].as_array().into_iter().flatten().map(|e| (e["id"].as_i64(), e)).collect();
    let mut values: usize = now.as_object().into_iter().flatten().filter(|(k, _)| *k != "entities").map(|(k, v)| fresh(&was[k.as_str()], v)).sum();
    let mut ents = 0;
    for e in now["entities"].as_array().into_iter().flatten() {
        let new = fresh(old.get(&e["id"].as_i64()).copied().unwrap_or(&Value::Null), e);
        if new > 0 {
            ents += 1;
            values += new - e.as_object().map_or(0, Map::len);
        }
    }
    ents + values / ENTITY_VALUES
}

fn run<GM: Game>(w: &mut World<GM::E, GM::G, GM::Scene>, controllable: &[String], crowd: &[&str], req: &Value) -> Result<Value, String> {
    let ticks = req["ticks"].as_i64().ok_or("run needs ticks")?;
    let hash_every = req["hash_every"].as_i64().unwrap_or(0);
    let kf_every = req["keyframe_every"].as_i64().unwrap_or(0);
    let want_frames = req["frames"].as_bool().unwrap_or(false);
    let without: Vec<&str> = req["frames_without"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let skip_refused = req["skip_refused"] == Value::Bool(true);
    let until = &req["until"];
    let mut by_tick: HashMap<i64, Vec<Value>> = HashMap::new();
    for r in req["inputs"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let t = r[0].as_i64().ok_or("inputs: [tick, cmd] pairs")?;
        by_tick.entry(t).or_default().push(r[1].clone());
    }
    w.keep_events = true;
    let (mut events, mut hashes, mut keyframes, mut moved, mut frames) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut ran = 0;
    let mut reason = "ticks_done";
    let mut refused = None;
    let mut skipped = Vec::new();
    let mut who = player::<GM>(w, controllable);
    let mut players: Vec<Value> = who.iter().map(|id| json!([w.tick, id])).collect();
    for _ in 0..ticks.max(0) {
        let t = w.tick;
        let mut cmds = by_tick.remove(&t).unwrap_or_default();
        // (a tick's commands are all checked before any is done: a refused tick changed nothing)
        // where each stood among the tick's commands: the same one can be there twice
        let mut place: Vec<usize> = (0..cmds.len()).collect();
        if skip_refused {
            place.retain(|&n| match check::<GM>(w, &cmds[n]) {
                Ok(()) => true,
                Err(e) => {
                    skipped.push(json!([t, cmds[n], e, n]));
                    false
                }
            });
            if place.len() < cmds.len() {
                cmds = place.iter().map(|&n| cmds[n].take()).collect();
            }
        } else if let Err(e) = cmds.iter().try_for_each(|c| check::<GM>(w, c)) {
            refused = Some(format!("tick {t}: {e}"));
            reason = "refused";
            break;
        }
        if kf_every > 0 && t % kf_every == 0 {
            keyframes.push(w.snapshot());
        }
        // (a tick no beat falls on: what happens once a second, by the clock or a countdown, would all be in it)
        let before = (hash_every > 0 && kf_every > 0 && (t + 7) % kf_every == 0).then(|| w.snapshot_without(crowd));
        for (n, e) in step::<GM>(w, &cmds).map_err(|e| format!("tick {t}: {e}"))? {
            skipped.push(json!([t, cmds[n], e, place[n]]));
        }
        if let Some(b) = before {
            moved.push(json!([w.tick, moved_in(&b, &w.snapshot_without(crowd))]));
        }
        ran += 1;
        if let Some(id) = player::<GM>(w, controllable).filter(|id| Some(*id) != who) {
            who = Some(id);
            players.push(json!([w.tick, id]));
        }
        let hash_now = hash_every > 0 && w.tick % hash_every == 0;
        let whole = if hash_now || (want_frames && without.is_empty()) { Some(w.snapshot()) } else { None };
        if hash_now {
            hashes.push(json!([w.tick, hash_snapshot(whole.as_ref().unwrap())]));
        }
        let met = !until.is_null() && until_met(until, &w.events);
        if want_frames {
            // (moved in: json!() would copy the snapshot once more)
            let mut f = Map::new();
            f.insert("snapshot".into(), whole.filter(|_| without.is_empty()).unwrap_or_else(|| w.snapshot_without(&without)));
            f.insert("events".into(), Value::Array(w.events.clone()));
            frames.push(Value::Object(f));
        }
        events.extend(w.events.drain(..));
        if met {
            reason = "condition_met";
            break;
        }
    }
    // "lean": the window's every-frame look, without the kinds the game draws itself
    let lean = req["lean"] == Value::Bool(true) && !GM::MANY.is_empty();
    let last = if lean { w.snapshot_without(GM::MANY) } else { w.snapshot() };
    // the window asks every frame and needs no hash of the final state ("final_hash": false)
    // (and never a hash of the lean look: it would not be the state's hash)
    let hash = if req["final_hash"] == Value::Bool(false) || lean { Value::Null } else { json!(hash_snapshot(&last)) };
    // built by moving the values in: json!() would copy every snapshot once more
    let mut out = Map::new();
    out.insert("ticks_run".into(), json!(ran));
    out.insert("stop_reason".into(), json!(reason));
    if let Some(e) = refused {
        out.insert("refused".into(), json!(e));
    }
    if !skipped.is_empty() {
        out.insert("skipped".into(), Value::Array(skipped));
    }
    if !players.is_empty() {
        out.insert("players".into(), Value::Array(players));
    }
    out.insert("tick".into(), json!(w.tick));
    out.insert("events".into(), Value::Array(events));
    out.insert("hashes".into(), Value::Array(hashes));
    out.insert("keyframes".into(), Value::Array(keyframes));
    if !moved.is_empty() {
        out.insert("moved".into(), Value::Array(moved));
    }
    out.insert("hash".into(), hash);
    out.insert("snapshot".into(), last);
    if want_frames {
        out.insert("frames".into(), Value::Array(frames));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_moves_in_a_tick_is_counted_as_the_tools_count_it() {
        // (tests/test_recordings.py: the same two states and the same number)
        let [was, now] = [0, 1].map(|n| {
            let row = |v: i64, long: usize| vec![v; long];
            json!({"tick": n, "cells": [row(n, 250), row(0, 250)], "bag": {"a": row(n, 40), "b": 1},
                   "entities": [{"id": 1, "kind": "a", "path": [row(n, 100), row(0, 100)]}, {"id": 2, "kind": "a"}, {"id": 3 + n, "kind": "a"}]})
        });
        // two entities, and 252, 42 and 102 values
        assert_eq!((moved_in(&was, &now), moved_in(&now, &now)), (5, 0));
    }
}
