//! The developer window as a process of its own (the line between the two: wire.rs).
//!
//! The game's window is the game as it is exported: it draws the game, runs its ticks and keeps
//! its recording. With developer tools on it starts this same program again with `--devtool`
//! and from then on only talks with it. What goes each way:
//!
//! the game's window says (`far_frame`)
//!   hello        what the game is and where the developer window goes (again after a restart or
//!                new rules)
//!   seen         the moment shown and the state of the window (paused, pointing, ...), the new
//!                notices and log lines, the tool screens the developer window watches
//!   the launcher's lines that are the tools' (an AI's progress, the review list, ...), as they are
//!   ret          the answer to a call
//!   undone       the game was played on from an earlier moment: these commands of the tools are gone
//!   filed        a prompt's report is saved (and the picture of the game with it)
//!   focus_prompt, shot, close
//!
//! the developer window says (`far_after`, and the places marked `far_tools()`)
//!   set          a button changed the window's state (pause, speed, pointing, who is looked at)
//!   do           step, look at a tick, back to now, play on from here, restart, a report, a
//!                value set, the game's window to the front, sound off
//!   call         a command to the rules, a tool screen's picture or its input: answered
//!   watch        the tool screens now on screen
//!   to_launcher  a line for the launcher (the game's window passes it on)
//!   bye          its close button: where it was and what it held, for the next time
//!   shot_done
//!
//! One `App` serves both: in the developer window its `play` is a copy (`Session::mirror`), its
//! frame is `ui_tools`, and the handful of functions that move time or touch the rules ask
//! instead of doing (`far_tools()` at their top). Everything the tools draw reads that copy.

use super::own::leave_field;
use super::tools::Again;
use super::*;
use crate::wire::Wire;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

/// While the game plays on, its state goes over this often; any other change goes at once.
const SEEN_EVERY: f32 = 0.05;
/// ... and at least this often while nothing changes (the frame rate shown).
const SEEN_IDLE: f32 = 0.5;
/// The marks of the timeline, at most this often.
const MARKS_EVERY: f32 = 0.25;
/// Lines kept for a developer window that is closed.
const HELD_MAX: usize = 400;
/// A scripted run waits this long for the developer window's picture.
const SHOT_WAIT: f32 = 30.0;

/// What the developer window's buttons change by themselves: sent when they differ from what
/// the game's window last said.
#[derive(Clone, PartialEq)]
struct Flags {
    paused: bool,
    offered: bool,
    speed: f32,
    picking: bool,
    selected: Option<i64>,
    reporting: bool,
    tl_play: bool,
    pointed: bool,
}

struct Child {
    proc: std::process::Child,
    wire: Arc<Wire>,
}

struct Shot {
    tools: PathBuf,
    choices: PathBuf,
    /// frames drawn with nothing under way
    frames: u32,
    want: usize,
    saved: Arc<AtomicUsize>,
}

/// How long a developer window that is to close waits for a prompt that is on its way.
const LEAVE_WAIT: f32 = 3.0;

/// A prompt on its way: it goes on once its report is filed.
struct Sending {
    text: String,
    files: Vec<super::attach::Attached>,
    /// stop was pressed meanwhile
    stopped: bool,
}

pub(super) struct Far {
    // ---- this process is the developer window
    /// its line to the game's window
    up: Option<Arc<Wire>>,
    /// how many things it asked (the game's window says how many it has done)
    asked: u64,
    acked_in: u64,
    base: Option<Flags>,
    /// the prompts whose reports are not filed yet, in the order they were sent
    sending: std::collections::VecDeque<Sending>,
    pub muted: Option<bool>,
    /// where the game's window is, on screen
    pub game_rect: Option<Rect>,
    watching: Vec<Value>,
    shot: Option<Shot>,
    /// (scripted runs) the game's window waits to hear that all asked here is done
    sync: bool,
    pub closing: bool,
    /// since when this window is to close
    leaving: Option<Instant>,
    /// the game's process (it may be asked to bring its window up)
    pub game_pid: u32,
    /// notices are not made (what the game's window does too and tells of)
    pub hush: bool,
    // ---- this process is the game's window
    child: Option<Child>,
    /// the developer window said why it ends (its close button)
    said_bye: bool,
    /// an AI works on a prompt: the launcher was given one, and has not said that it is done
    ai: bool,
    acked: u64,
    sig: String,
    sig_still: String,
    seen_at: Instant,
    marks: (usize, i64, i64),
    marks_at: Instant,
    pub notes: Vec<(f32, String)>,
    pub log: Vec<(Color32, String)>,
    watch: Vec<Value>,
    /// (whether the tabs start over)
    pub hello: Option<bool>,
    strays_told: Option<std::collections::BTreeSet<crate::style::Stray>>,
    tune_told: Option<String>,
    /// the last one of `Queue::refused` as that was told
    refused_told: Option<Option<u64>>,
    /// what a developer window held when it was closed
    keep: Value,
    /// the launcher's last line of each kind that is a state, for a developer window opened later
    last: BTreeMap<String, Value>,
    held: Vec<Value>,
    shot_since: Option<Instant>,
    shot_asked: Option<Instant>,
    shot_done: bool,
    close_told: bool,
    /// the number of the tools' last command (`Queue::last`) before the game started over the last
    /// time: what they sent up to it is gone. In the developer window: as the game's window said it
    pub since: u64,
    /// how many times the rules have been built anew, likewise
    pub rules: u64,
    /// the tools' commands this developer window was told are gone (`far_undone`)
    undone: Vec<u64>,
    /// (scripted runs) the developer window was asked to say when it has done the script's
    /// lines, and has said so
    sync_asked: Option<Instant>,
    synced: bool,
}

impl Default for Far {
    fn default() -> Self {
        let now = Instant::now();
        Far { up: None, asked: 0, acked_in: 0, base: None, sending: Default::default(), muted: None, game_rect: None, watching: Vec::new(), shot: None, sync: false, closing: false, leaving: None, game_pid: 0, hush: false,
              child: None, said_bye: false, ai: false, acked: 0, sig: String::new(), sig_still: String::new(), seen_at: now, marks: (0, 0, 0), marks_at: now, notes: Vec::new(), log: Vec::new(),
              watch: Vec::new(), hello: None, strays_told: None, tune_told: None, refused_told: None, keep: Value::Null, last: BTreeMap::new(), held: Vec::new(), shot_since: None, shot_asked: None, shot_done: false, close_told: false, since: 0, rules: 0, undone: Vec::new(), sync_asked: None, synced: false }
    }
}

/// The launcher's lines (and the scripts' lines) that are the developer window's alone.
fn tools_line(t: &str) -> bool {
    matches!(t, "changes" | "hunt" | "reports" | "similar" | "ai" | "picked" | "choices" | "direction" | "link" | "attention" | "agent"
        | "do_menu" | "do_panel" | "do_notices" | "do_tune" | "do_choose" | "do_prompt" | "do_tab" | "do_tool" | "do_tidy" | "do_ai" | "do_hunt" | "do_candidate" | "do_change")
}

/// ... and of those, the ones that say how things are now: the last of each is kept for a
/// developer window opened later.
fn state_line(t: &str) -> bool {
    matches!(t, "changes" | "hunt" | "similar" | "ai" | "choices" | "direction" | "link" | "attention")
}

fn closed() -> &'static str {
    crate::lang::t("개발자 창을 닫았습니다", "The developer window is closed")
}

fn detail_name(d: Detail) -> &'static str {
    match d {
        Detail::Watch => "watch",
        Detail::Entities => "entities",
        Detail::Events => "events",
        Detail::Reports => "reports",
        Detail::Review => "review",
        Detail::Tune => "tune",
    }
}

pub(super) fn rect_json(r: Rect) -> Value {
    json!([r.min.x, r.min.y, r.width(), r.height()])
}

/// JSON in plain letters ("\uac00"): a script may read this window's words in any code page.
fn plain(v: &Value) -> String {
    v.to_string().chars().flat_map(|c| {
        let mut two = [0u16; 2];
        if c.is_ascii() { vec![c.to_string()] } else { c.encode_utf16(&mut two).iter().map(|u| format!("\\u{u:04x}")).collect() }
    }).collect()
}

fn num(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.0) as f32
}

impl Pointed {
    fn from_json(m: &Value) -> Option<Pointed> {
        m.as_object()?;
        Some(Pointed { entity: m["entity"].as_i64(), kind: m["kind"].as_str().unwrap_or("").to_string(), x: num(&m["x"]), y: num(&m["y"]),
                       sx: num(&m["screen"][0]), sy: num(&m["screen"][1]),
                       tile: match (m["tile"][0].as_i64(), m["tile"][1].as_i64()) {
                           (Some(x), Some(y)) => Some([x, y]),
                           _ => None,
                       },
                       tick: m["tick"].as_i64().unwrap_or(0) })
    }
}

impl Play {
    /// The developer window's copy of the play in the game's window, as its `hello` says it. It reads
    /// look.json itself. One that does not read just now keeps nothing else from it: its look is then
    /// `had`, the one before (None: the game's window's own), and what is wrong comes with it.
    fn load_far(mut args: Args, hello: &Value, wire: Arc<Wire>, had: Option<Look>) -> Result<(Self, Option<String>), String> {
        if let Some(l) = hello["level"].as_str() {
            args.level = PathBuf::from(l);
        }
        args.replay = hello["replay"].as_str().map(PathBuf::from);
        args.look_at = hello["look_at"].as_i64();
        if let Some(b) = hello["build"].as_str() {
            args.build_id = Some(b.to_string());
        }
        let be = Box::new(crate::wire::Shown { describe: hello["describe"].clone(), scene: hello["scene"].clone(), snapshot: hello["snapshot"].clone() });
        let s = Session::mirror(be, hello["level_text"].as_str().unwrap_or(""), hello["level_name"].as_str().unwrap_or(""), hello["seed"].as_u64().unwrap_or(0), wire)?;
        let mut p = Play::bare(args, s)?;
        let wrong = read_look(&p.args).and_then(|l| p.set_look(l)).err();
        if wrong.is_some() {
            if let Some(l) = had.or_else(|| Look::parse(hello["look"].as_str()?).ok()) {
                let _ = p.set_look(l); // (it does not fit the rules any more: the ready-made tabs)
            }
        }
        Ok((p, wrong))
    }
}

// ---- the game's window ----

impl App {
    /// This process is the developer window.
    pub(super) fn far_tools(&self) -> bool {
        self.far.up.is_some()
    }

    /// This is a game's window that has a developer window (open or not).
    fn far_game(&self) -> bool {
        self.tools && self.far.up.is_none() && !self.play.args.exported
    }

    /// A notice or a log line of the game's window, for the developer window too.
    pub(super) fn far_note(&mut self, m: &str) {
        if self.far_game() {
            if self.far.notes.len() == NOTICES_MAX {
                self.far.notes.remove(0);
            }
            self.far.notes.push((0.0, m.to_string()));
        }
    }

    pub(super) fn far_log(&mut self, c: Color32, s: &str) {
        if self.far_game() {
            if self.far.log.len() == LOG_MAX {
                self.far.log.remove(0);
            }
            self.far.log.push((c, s.to_string()));
        }
    }

    fn far_send(&mut self, m: &Value) {
        if let Some(c) = &self.far.child {
            c.wire.send(m);
        }
    }

    /// A line of the launcher (or of a script) that is the tools': to the developer window, or
    /// kept until there is one. True: it was theirs.
    pub(super) fn far_pass(&mut self, m: &Value) -> bool {
        let t = m["t"].as_str().unwrap_or("");
        if !self.far_game() || !tools_line(t) {
            return false;
        }
        // the chat waits for the user, or for one of its choices to be picked: the developer window is there for it
        if (t == "attention" && m["text"].is_string()) || (t == "choices" && m["items"].as_array().is_some_and(|a| !a.is_empty())) {
            self.dev_open = true;
        }
        let mut m = m.clone();
        if m["at"].is_i64() {
            m.as_object_mut().map(|o| o.remove("at")); // (its tick has come here; the copy there is a little behind)
        }
        if state_line(t) {
            self.far.last.insert(t.to_string(), m.clone());
        }
        self.far.ai &= t != "agent" || matches!(m["kind"].as_str(), Some("step" | "text"));
        if self.far.child.is_some() && !self.far.close_told {
            self.far_send(&m);
        } else if !state_line(t) {
            self.far_hold(m);
        }
        true
    }

    /// A line for the next developer window. (The last ones are kept: an AI's "done" ends what it told
    /// of before.)
    fn far_hold(&mut self, m: Value) {
        if self.far.held.len() == HELD_MAX {
            self.far.held.remove(0);
        }
        self.far.held.push(m);
    }

    /// (scripts) The developer window's close button.
    pub(super) fn far_close(&mut self) {
        if self.far_tools() || !self.dev_open {
            return;
        }
        if self.far.child.is_some() && !self.far.close_told {
            self.far.close_told = true;
            self.far_send(&json!({"t": "close"}));
        }
        self.far.held.retain(|m| m["t"] != "do_dev"); // (pressed in a window that was still to open)
        self.dev_close(closed());
    }

    /// (scripts) A button of the developer window, pressed: there it does what the button does,
    /// and what that asks of the game comes back here as from a hand.
    pub(super) fn far_press(&mut self, what: &str, m: &Value) {
        if !self.far_tools() {
            let mut m = m.clone();
            if m["at"].is_i64() {
                m.as_object_mut().map(|o| o.remove("at"));
            }
            if self.far_game() && self.far.child.is_some() && !self.far.close_told {
                self.far_send(&m);
            } else if self.far_game() {
                self.far_hold(m); // (one that is told to close takes no more presses: the next one does)
            }
            return;
        }
        match what {
            "pause" if self.reporting => {} // (as the button)
            "pause" => self.stop_pressed(),
            "step" if !self.can_step() => {}
            "step" => self.advance(1, &|_| false),
            "look" => self.look(m["tick"].as_i64().unwrap_or(0)),
            "now" => self.look_end(),
            "play" => self.play_from_look(),
            "restart" => self.restart(),
            "speed" => self.speed = m["value"].as_f64().unwrap_or(1.0) as f32,
            _ => eprintln!("do_dev: no such button {what:?}"),
        }
        self.far_set(); // (now, not after the frame: a word of the game's window from before would undo it till then)
    }

    /// ... and a line that is both windows' (look.json was read again).
    pub(super) fn far_also(&mut self, m: &Value) {
        if self.far_game() {
            self.far_send(m);
        }
    }

    /// The game started over: so does the developer window's copy of it.
    pub(super) fn far_over(&mut self) {
        self.far.hello = Some(true);
        self.far.since = self.play.s.queue().last;
    }

    /// The game was played on from an earlier moment, and these commands of the tools are gone.
    pub(super) fn far_undone(&mut self, gone: &[u64]) {
        if self.far_game() && !gone.is_empty() {
            self.far_send(&json!({"t": "undone", "n": gone}));
            self.far.undone.extend(gone);
        }
    }

    /// Scripted run, before its ticks: the developer window still has lines of the script to do
    /// (a tool's command is for these ticks, as when a hand presses the button and plays on).
    pub(super) fn far_settling(&self) -> bool {
        self.far_game() && self.dev_open && !self.far.synced && self.far.sync_asked.is_none_or(|t| t.elapsed().as_secs_f32() < SHOT_WAIT)
    }

    /// Scripted run: the developer window saves its pictures beside `path` (<name>_tools.png,
    /// <name>_choices.png) once all it was asked is done, and says so. True: still to come.
    pub(super) fn far_shot_waits(&mut self, ctx: &egui::Context, path: &std::path::Path) -> bool {
        if !self.far_game() || !self.dev_open {
            return false; // (no developer window: this window's picture alone)
        }
        if self.far.shot_since.get_or_insert_with(Instant::now).elapsed().as_secs_f32() > SHOT_WAIT {
            return false;
        }
        if self.far.child.is_none() || self.far.close_told {
            return true; // (it was closed and is opening again)
        }
        if self.far.shot_asked.is_none() {
            self.far.shot_asked = Some(Instant::now());
            // (what is shown now first: the picture is of this moment)
            (self.far.sig, self.far.sig_still) = (String::new(), String::new());
            self.far_seen(ctx);
            let name = |tail: &str| path.with_file_name(format!("{}_{tail}.png", path.file_stem().unwrap_or_default().to_string_lossy()));
            self.far_send(&json!({"t": "shot", "tools": name("tools"), "choices": name("choices")}));
        }
        !self.far.shot_done
    }

    fn far_title(&self) -> String {
        if self.play.look.title.is_empty() { self.play.s.game.clone() } else { self.play.look.title.clone() }
    }

    fn far_hello(&mut self, fresh: bool) -> Value {
        let describe = self.play.s.described().unwrap_or(Value::Null);
        // (what was set in the tools' parts is this window's own copy: it went through what happened
        // since the one before was closed)
        let mut keep = self.far.keep.clone();
        if keep.is_object() {
            keep["tools"] = self.tools_keep();
        }
        let (s, a) = (&self.play.s, &self.play.args);
        json!({"t": "hello", "describe": describe, "scene": s.scene, "snapshot": s.snap, "level_text": s.level_text, "level_name": s.level_name, "seed": s.seed,
               "level": a.level, "replay": a.replay, "look_at": a.look_at, "build": a.build_id, "fresh": fresh, "since": self.far.since, "rules": self.far.rules, "look": self.play.look.text, "busy": self.far.ai, "pid": std::process::id(),
               "at": self.dev_at.map(|p| [p.x, p.y]), "size": [self.dev_size.x, self.dev_size.y], "title": self.far_title(), "keep": keep})
    }

    fn far_spawn(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut proc = std::process::Command::new(&exe).args(std::env::args_os().skip(1)).arg("--devtool")
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let (Some(i), Some(o)) = (proc.stdin.take(), proc.stdout.take()) else { return Err("no line to it".into()) };
        let c = ctx.clone();
        let wire = Wire::new(Box::new(i), o, move || c.request_repaint());
        self.far_meet(Child { proc, wire });
        Ok(())
    }

    /// A developer window was started: it is told what the game is, and what it missed.
    fn far_meet(&mut self, child: Child) {
        let wire = &child.wire;
        let hello = self.far_hello(true);
        wire.send(&hello);
        // (what is set in its parts from now on is there alone. Should it end without a word, the parts of
        // the next one begin anew: what they held when the one before was closed is not what the game has)
        self.tool = Default::default();
        if self.far.keep.is_object() {
            self.far.keep["prompt"] = json!("");
        }
        // what it missed: the states of the tools as the launcher last said them, the lines held,
        // and this window's notices and log so far
        for m in self.far.last.values() {
            wire.send(m);
        }
        for m in std::mem::take(&mut self.far.held) {
            wire.send(&m);
        }
        self.far.notes = self.notices.iter().map(|(t, m)| (t.elapsed().as_secs_f32(), m.clone())).collect();
        self.far.log = self.log.iter().cloned().collect();
        self.far.child = Some(child);
        (self.far.said_bye, self.far.close_told, self.far.hello) = (false, false, None);
        self.far.undone.clear();
        (self.far.shot_asked, self.far.shot_done) = (None, false);
        (self.far.sig, self.far.acked, self.far.marks) = (String::new(), 0, (0, 0, 0));
        (self.far.strays_told, self.far.tune_told, self.far.refused_told) = (None, None, None);
        self.far.watch.clear();
    }

    /// Each frame of a game's window with developer tools: the developer window is started when
    /// it is wanted, heard, and told what is shown.
    pub(super) fn far_frame(&mut self, ctx: &egui::Context) {
        let scripted = self.play.args.screenshot.is_some();
        // the prompt is wanted (the report key, something pointed at): the window is there for it
        let focus = std::mem::take(&mut self.focus_prompt);
        if focus {
            self.dev_open = true;
        }
        let said: Vec<Value> = self.far.child.as_ref().map(|c| c.wire.take()).unwrap_or_default();
        for m in said {
            self.far_said(m);
        }
        if self.far.child.as_ref().is_some_and(|c| c.wire.gone()) {
            if let Some(mut c) = self.far.child.take() {
                // (its last words, said as it went)
                for m in c.wire.take() {
                    self.far_said(m);
                }
                let _ = c.proc.wait();
            }
            if !self.far.said_bye && !self.far.close_told && self.dev_open {
                self.dev_close(crate::lang::t("개발자 창이 닫혔습니다", "The developer window was closed"));
            }
            (self.far.said_bye, self.far.close_told) = (false, false);
        }
        if !self.dev_open || (self.far.child.is_some() && self.far.close_told) {
            return; // (closed; or told to close and still going: a new one opens once it is gone)
        }
        if self.far.child.is_none() {
            // once the game's window knows where it is: the developer window first opens beside it
            if !(scripted || self.dev_at.is_some() || ctx.input(|i| i.viewport().outer_rect.is_some()) || ctx.cumulative_frame_nr() > 4) {
                return;
            }
            self.dev_place(ctx);
            if let Err(e) = self.far_spawn(ctx) {
                self.dev_open = false;
                self.notice(crate::say!("개발자 창을 열지 못했습니다: {e}", "The developer window could not be opened: {e}"));
                return;
            }
        }
        if let Some(fresh) = self.far.hello.take() {
            let h = self.far_hello(fresh);
            self.far_send(&h);
            self.far.sig.clear();
            // (its copy begins empty: what is told only when it changes is told once more)
            (self.far.marks, self.far.strays_told, self.far.refused_told) = ((0, 0, 0), None, None);
        }
        if focus {
            if let Some(c) = &self.far.child {
                magnet::allow_front(c.proc.id());
            }
            self.far_send(&json!({"t": "focus_prompt"}));
        }
        self.far_seen(ctx);
        if scripted && self.far.sync_asked.is_none() {
            self.far.sync_asked = Some(Instant::now());
            self.far_send(&json!({"t": "sync"}));
        }
    }

    /// The developer window is told the tuning values once more.
    pub(super) fn far_tune_again(&mut self) {
        self.far.tune_told = None;
    }

    /// Say what is shown, when it changed.
    fn far_seen(&mut self, ctx: &egui::Context) {
        let muted = self.play.audio.as_ref().map(|a| a.mixer.lock().map(|m| m.muted).unwrap_or(false));
        let rect = ctx.input(|i| i.viewport().inner_rect);
        let f = json!({"paused": self.paused, "offered": self.offered, "speed": self.speed, "picking": self.picking, "selected": self.selected, "reporting": self.reporting, "tl_play": self.tl_play,
                       "pointed": self.pointed.as_ref().map(|p| p.json()), "game_pause": self.game_pause, "building": self.building, "build_error": self.build_error,
                       "menu": self.menu.is_some(), "muted": muted, "build": self.play.args.build_id, "game_rect": rect.map(rect_json)});
        let s = &self.play.s;
        let still = format!("{}|{}|{f}|{}|{:?}|{}", s.looking(), s.generation, self.far.acked, self.far.watch, self.play.strays.len());
        let sig = format!("{}|{}|{still}", s.tick(), s.live_tick());
        let news = !self.far.notes.is_empty() || !self.far.log.is_empty();
        let since = self.far.seen_at.elapsed().as_secs_f32();
        if sig == self.far.sig && !news && since < SEEN_IDLE {
            return;
        }
        // (the game plays on and nothing else changed: not every tick)
        if still == self.far.sig_still && since < SEEN_EVERY {
            return;
        }
        let mut m = s.show();
        m["t"] = json!("seen");
        m["f"] = f;
        m["fps"] = json!(self.fps);
        m["ack"] = json!(self.far.acked);
        let marks = s.command_ticks();
        let key = (marks.len(), marks.first().copied().unwrap_or(0), marks.last().copied().unwrap_or(0));
        if key != self.far.marks && (still != self.far.sig_still || self.far.marks_at.elapsed().as_secs_f32() >= MARKS_EVERY) {
            m["command_ticks"] = json!(marks);
            (self.far.marks, self.far.marks_at) = (key, Instant::now());
        }
        if !self.far.notes.is_empty() {
            m["notes"] = self.far.notes.drain(..).map(|(age, text)| json!([age, text])).collect();
        }
        if !self.far.log.is_empty() {
            m["log"] = self.far.log.drain(..).map(|(c, text)| json!([c.to_array(), text])).collect();
        }
        if self.far.strays_told.as_ref() != Some(&self.play.strays) {
            self.far.strays_told = Some(self.play.strays.clone());
            m["strays"] = self.play.strays.iter().map(|(a, b, c)| json!([a, b, c])).collect();
        }
        let q = s.queue();
        let refused = q.refused.last().map(|r| r.0); // (each has a number of its own: another one, another list)
        if self.far.refused_told != Some(refused) {
            m["refused"] = json!(*q.refused);
            self.far.refused_told = Some(refused);
        }
        let tune = self.tune_now().to_string();
        if self.far.tune_told.as_ref() != Some(&tune) {
            m["tune"] = self.tune_now();
            self.far.tune_told = Some(tune);
        }
        // the tool screens the developer window has on screen, of this moment
        let watch = self.far.watch.clone();
        if !watch.is_empty() {
            m["tools"] = watch.into_iter().map(|told| {
                let drawn = match self.play.s.tool_ops(&told) {
                    Ok(ops) => json!({"ops": ops}),
                    Err(e) => json!({"err": e}),
                };
                json!([told, drawn])
            }).collect();
        }
        self.far_send(&m);
        (self.far.sig, self.far.sig_still, self.far.seen_at) = (sig, still, Instant::now());
    }

    /// What the developer window said.
    fn far_said(&mut self, m: Value) {
        if let Some(k) = m["k"].as_u64() {
            self.far.acked = self.far.acked.max(k);
        }
        match m["t"].as_str() {
            Some("call") => {
                let mut over = false;
                let r = match m["op"].as_str() {
                    _ if crate::wire::late(&m) => Err("too late".into()),
                    Some("dispatch") => self.play.s.dispatch_tool(m["cmd"].clone()).map(|s| json!({"sent": s.n, "waits": s.waits})),
                    Some("tool_ops") => self.play.s.tool_ops(&m["tool"]).map(|ops| json!({"ops": ops})),
                    Some("tool_cmds") => self.play.s.tool_cmds(&m["tool"]).map(|cmds| json!({"cmds": cmds})),
                    Some("level") => self.level_write(std::path::Path::new(m["level"].as_str().unwrap_or("")), m["edits"].as_array().map_or(&[][..], |e| e)).map(|wrote| {
                        over = wrote;
                        json!({})
                    }),
                    op => Err(format!("the game's window does not know {op:?}")),
                };
                let mut a = r.unwrap_or_else(|e| json!({"err": e}));
                a["t"] = json!("ret");
                a["n"] = m["n"].clone();
                self.far_send(&a);
                if over {
                    self.restart(); // (the level as it is now written)
                }
            }
            Some("set") => {
                if let Some(x) = m["speed"].as_f64() {
                    self.speed = x as f32;
                }
                if let Some(v) = m.get("selected") {
                    self.selected = v.as_i64();
                }
                // (a window that is told to close, or has said goodbye, holds the game no more: it was let go on then,
                // and what holds it since began here)
                if !self.far.close_told {
                    if let Some(b) = m["paused"].as_bool() {
                        self.stop(b);
                    }
                    if let Some(b) = m["offered"].as_bool() {
                        self.offered = b;
                    }
                    if let Some(b) = m["picking"].as_bool() {
                        self.picking = b;
                    }
                    if let Some(b) = m["reporting"].as_bool() {
                        self.reporting = b;
                    }
                    if let Some(b) = m["tl_play"].as_bool() {
                        self.tl_play = b && self.play.s.looking();
                    }
                    if m.get("pointed").is_some_and(Value::is_null) {
                        self.pointed = None;
                    }
                }
            }
            Some("do") => match m["do"].as_str() {
                Some("step") => self.advance(m["n"].as_i64().unwrap_or(1), &|_| false),
                Some("look" | "look_end" | "play_from_look" | "play_on") if self.far.close_told => {} // (nor is a look back its own)
                Some("look") => self.look(m["tick"].as_i64().unwrap_or(0)),
                Some("look_end") => self.look_end(),
                Some("play_from_look") => self.play_from_look(),
                Some("play_on") => self.play_on(),
                Some("restart") => {
                    let args = Args { replay: m["replay"].as_str().map(PathBuf::from), look_at: m["look_at"].as_i64(), ..self.play.args.clone() };
                    self.restart_with(args);
                }
                Some("focus") => self.refocus_game = true,
                Some("mute") => {
                    if let Some(a) = &self.play.audio {
                        a.toggle_mute();
                    }
                }
                Some("tune") => self.tune_asked(&m),
                Some("report") => self.far_report(m["comment"].as_str().unwrap_or(""), m["screen"] == Value::Bool(true)),
                _ => {}
            },
            Some("to_launcher") => {
                self.far.ai |= m["m"]["t"] == "agent";
                // (an offer that has its answer is not made again by the next developer window)
                if m["m"]["t"] == "choose" && self.far.last.get("choices").is_some_and(|c| c["id"] == m["m"]["id"]) {
                    self.far.last.remove("choices");
                }
                self.ask_launcher(m["m"].clone());
            }
            Some("watch") => self.far.watch = m["tools"].as_array().cloned().unwrap_or_default(),
            Some("shot_done") => self.far.shot_done = true,
            Some("synced") => self.far.synced = true,
            Some("bye") => {
                if let (Some(x), Some(y)) = (m["at"][0].as_f64(), m["at"][1].as_f64()) {
                    self.dev_at = Some(Pos2::new(x as f32, y as f32));
                }
                if let (Some(w), Some(h)) = (m["size"][0].as_f64(), m["size"][1].as_f64()) {
                    self.dev_size = Vec2::new(w as f32, h as f32);
                }
                self.far.keep = m["keep"].clone();
                self.tools_kept(&m["keep"]["tools"]);
                // (it may not have heard of the last that happened here: that some of its commands are gone,
                // that the game started over, that the rules are new ones)
                let gone = std::mem::take(&mut self.far.undone);
                self.tools_undone(&gone);
                let of = |k: &str, now: u64| m[k].as_u64() == Some(now);
                let why = match (of("since", self.far.since), of("rules", self.far.rules)) {
                    (false, _) => Some(Again::Over),
                    (_, false) => Some(Again::Rules),
                    _ => None,
                };
                let tabs = self.play.look.tools.made.clone();
                if let Some(why) = why {
                    self.tools_again(&tabs, why);
                }
                // (its close button; a script's "close" has said so already)
                if !self.far.close_told {
                    self.far.close_told = true;
                    self.dev_close(closed());
                }
                self.far.said_bye = true;
            }
            _ => {}
        }
    }

    /// The report of a prompt was filed (or not: no "rid"), its picture taken: to the developer
    /// window, which sends the prompt on.
    pub(super) fn far_filed(&mut self, m: Value) {
        self.far_send(&m);
    }
}

// ---- the developer window ----

impl App {
    /// Ask the game's window to do something (it says in `seen` how many it has done).
    pub(super) fn far_do(&mut self, mut m: Value) {
        self.far.asked += 1;
        m["k"] = json!(self.far.asked);
        if m.get("t").is_none() {
            m["t"] = json!("do");
        }
        if let Some(w) = &self.far.up {
            w.send(&m);
        }
    }

    /// What was just asked of the game's window makes the game run. It is shown so at once: "pause"
    /// pressed before the answer is here is pressed on a game that runs.
    pub(super) fn far_runs(&mut self) {
        self.stop(false);
        if let Some(b) = &mut self.far.base {
            (b.paused, b.offered) = (false, false);
        }
    }

    /// A line for the launcher, by way of the game's window. False: this is no developer window.
    pub(super) fn far_launcher(&mut self, msg: &Value) -> bool {
        match &self.far.up {
            Some(w) => {
                w.send(&json!({"t": "to_launcher", "m": msg}));
                true
            }
            None => false,
        }
    }

    pub(super) fn far_lines(&self) -> Option<Vec<Value>> {
        self.far.up.as_ref().map(|w| w.take())
    }

    /// A prompt: the game's window files its report (it has the recording and the picture) and
    /// answers with `filed`.
    pub(super) fn far_send_report(&mut self, c: String) {
        self.far_do(json!({"do": "report", "comment": c, "screen": self.attach.screen}));
        let files = std::mem::take(&mut self.attach.files);
        self.far.sending.push_back(Sending { text: c, files, stopped: false });
    }

    /// Stop, pressed before the prompt left. True: there was one on its way.
    pub(super) fn far_stop(&mut self) -> bool {
        self.far.sending.iter_mut().for_each(|s| s.stopped = true);
        !self.far.sending.is_empty()
    }

    fn far_filed_in(&mut self, m: &Value) {
        let Some(Sending { text: c, files, stopped }) = self.far.sending.pop_front() else { return };
        let Some(rid) = m["rid"].as_str() else {
            // not saved: what was written comes back, before what has been written since
            self.prompt = [c, std::mem::take(&mut self.prompt)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
            self.attach.files.splice(..0, files);
            return;
        };
        let about = m["about"].as_str().map(|a| format!("  ◎ {a}")).unwrap_or_default();
        let with = match files.len() {
            0 => String::new(),
            n => crate::say!("  + 파일 {n}", "  + {n} file(s)"),
        };
        self.ai_step(BLUE, crate::say!("나: {c}{about}{with}", "Me: {c}{about}{with}"));
        self.save_attached(rid, files);
        self.load_reports();
        if stopped {
            self.ai_step(MUTED, crate::lang::t("· 보내기 전에 멈춤", "· stopped before it was sent").into());
        } else if self.agent && self.mode == Mode::Ai {
            self.ai_busy = true;
            let text = match m["note"].as_str() {
                Some(n) => format!("{c}\n{n}"),
                None => c,
            };
            self.ask_launcher(json!({"t": "agent", "text": text, "report": rid}));
        } else {
            self.ai_step(MUTED, crate::say!("· 리포트 {rid} 저장됨 (틱 {})", "· report {rid} saved (tick {})", m["tick"]));
        }
    }

    /// This window does not show yet how the game is: its first word is still to come, or the answer to what was asked
    /// here, or an offer (or what becomes of it) is not taken up.
    pub(super) fn far_unsure(&self) -> bool {
        self.far_tools() && (self.far.base.is_none() || self.far.acked_in < self.far.asked || self.choices_new.is_some() || self.choose_new.is_some())
    }

    fn far_flags(&self) -> Flags {
        Flags { paused: self.paused, offered: self.offered, speed: self.speed, picking: self.picking, selected: self.selected, reporting: self.reporting, tl_play: self.tl_play, pointed: self.pointed.is_some() }
    }

    /// The game's window says what it is (the first time: `run_tools`; again: restarted, a
    /// report opened, new rules).
    fn far_hello_in(&mut self, m: &Value) {
        let Some(wire) = self.far.up.clone() else { return };
        // (a look.json that does not read has been told of by the game's window)
        match Play::load_far(self.play.args.clone(), m, wire, Some(self.play.look.clone())) {
            Ok((p, _)) => {
                let before = std::mem::replace(&mut self.play, p).look.tools.made;
                let fresh = m["fresh"] == Value::Bool(true);
                (self.far.since, self.far.rules) = (m["since"].as_u64().unwrap_or(0), m["rules"].as_u64().unwrap_or(0));
                self.tools_again(&before, if fresh { Again::Over } else { Again::Rules });
                if fresh {
                    self.look_new = true;
                }
            }
            Err(e) => self.notice(crate::say!("게임 창이 보낸 것을 읽지 못했습니다: {e}", "What the game window sent could not be read: {e}")),
        }
    }

    fn far_seen_in(&mut self, mut m: Value) {
        self.play.s.seen(&mut m);
        for n in m["notes"].as_array().into_iter().flatten() {
            let at = Instant::now().checked_sub(std::time::Duration::from_secs_f32(num(&n[0]).max(0.0))).unwrap_or_else(Instant::now);
            self.note_in(at, n[1].as_str().unwrap_or("").to_string());
        }
        for l in m["log"].as_array().into_iter().flatten() {
            let c = |n: usize| l[0][n].as_u64().unwrap_or(0) as u8;
            self.push_log(Color32::from_rgba_premultiplied(c(0), c(1), c(2), c(3)), l[1].as_str().unwrap_or("").to_string());
        }
        if let Some(s) = m["strays"].as_array() {
            let text = |v: &Value| v.as_str().unwrap_or("").to_string();
            self.play.strays = s.iter().map(|x| (text(&x[0]), text(&x[1]), text(&x[2]))).collect();
        }
        if m.get("tune").is_some() {
            self.tune_seen(&m["tune"]);
        }
        let f = &m["f"];
        self.game_pause = f["game_pause"] == Value::Bool(true);
        self.building = f["building"] == Value::Bool(true);
        self.build_error = f["build_error"].as_str().map(str::to_string);
        self.menu = (f["menu"] == Value::Bool(true)).then(|| (String::new(), 0));
        self.far.muted = f["muted"].as_bool();
        self.far.game_rect = f["game_rect"].as_array().filter(|r| r.len() == 4).map(|r| Rect::from_min_size(Pos2::new(num(&r[0]), num(&r[1])), Vec2::new(num(&r[2]), num(&r[3]))));
        if let Some(b) = f["build"].as_str() {
            self.play.args.build_id = Some(b.to_string());
        }
        self.fps = num(&m["fps"]);
        // what this window's buttons change: the game's word, unless something asked here is
        // still on its way there (its answer would undo the press for a moment)
        self.far.acked_in = m["ack"].as_u64().unwrap_or(0);
        if self.far.acked_in >= self.far.asked {
            self.paused = f["paused"] == Value::Bool(true);
            self.offered = f["offered"] == Value::Bool(true);
            self.speed = f["speed"].as_f64().map_or(1.0, |x| x as f32);
            self.picking = f["picking"] == Value::Bool(true);
            self.selected = f["selected"].as_i64();
            self.reporting = f["reporting"] == Value::Bool(true);
            self.tl_play = f["tl_play"] == Value::Bool(true);
            self.pointed = Pointed::from_json(&f["pointed"]);
            self.far.base = Some(self.far_flags());
        }
    }

    /// The lines of the game's window that only a developer window gets. False: not one of them.
    pub(super) fn far_heard(&mut self, m: &Value) -> bool {
        match m["t"].as_str() {
            Some("hello") => self.far_hello_in(m),
            Some("undone") => self.tools_undone(&m["n"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect::<Vec<_>>()),
            Some("seen") => self.far_seen_in(m.clone()),
            Some("filed") => self.far_filed_in(m),
            Some("focus_prompt") => self.focus_prompt = true,
            Some("close") => self.far.closing = true,
            Some("sync") => self.far.sync = true,
            Some("shot") => {
                let path = |k: &str| PathBuf::from(m[k].as_str().unwrap_or(""));
                self.far.shot = Some(Shot { tools: path("tools"), choices: path("choices"), frames: 0, want: 0, saved: Default::default() });
            }
            _ => return false,
        }
        true
    }

    /// What this window holds that a new one should have again.
    fn far_keep(&self) -> Value {
        // (what was sent and did not get through is still to be sent)
        let prompt = self.far.sending.iter().map(|s| s.text.as_str()).chain([self.prompt.as_str()]).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        json!({"steps": self.ai_steps.iter().map(|(c, s)| json!([c.to_array(), s])).collect::<Vec<_>>(), "prompt": prompt, "ai_mode": self.mode == Mode::Ai,
               "detail": self.detail.map(detail_name), "look_tab": self.tab_shown(), "tools": self.tools_keep(),
               "attention_closed": self.attention_closed.as_ref().map(|(sure, t)| json!([sure, t])), "link_who": self.link_who, "link_fallback": self.link_fallback, "detached": self.detached_keep(), "panels": self.magnet.as_ref().map(|m| m.keep())})
    }

    fn far_kept(&mut self, k: &Value) {
        if !k.is_object() {
            return;
        }
        for s in k["steps"].as_array().into_iter().flatten() {
            let c = |n: usize| s[0][n].as_u64().unwrap_or(0) as u8;
            self.ai_step(Color32::from_rgba_premultiplied(c(0), c(1), c(2), c(3)), s[1].as_str().unwrap_or("").to_string());
        }
        self.prompt = k["prompt"].as_str().unwrap_or("").to_string();
        self.mode = if k["ai_mode"] == Value::Bool(true) { Mode::Ai } else { Mode::Report };
        self.detail = serde_json::from_value::<Detail>(k["detail"].clone()).ok();
        self.tools_kept(&k["tools"]);
        self.look_tab = k["look_tab"].as_str().and_then(|name| self.play.look.tools.made.iter().position(|t| t.name == name)).unwrap_or(0);
        self.attention_closed = k["attention_closed"].as_array().map(|a| (a[0] == Value::Bool(true), a[1].as_str().unwrap_or("").to_string()));
        self.link_who = k["link_who"].as_str().map(str::to_string);
        self.link_fallback = k["link_fallback"].as_str().map(str::to_string);
        self.detached_kept(&k["detached"]);
        if let Some(m) = &self.magnet {
            m.restore(&k["panels"]);
        }
    }

    /// The close button: the window goes, the game plays on. What it held goes to the game's
    /// window, for the next one.
    fn far_bye(&mut self, ctx: &egui::Context) {
        let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
        let mut m = json!({"t": "bye", "keep": self.far_keep(), "since": self.far.since, "rules": self.far.rules});
        if let (Some(o), Some(i)) = (outer, inner) {
            m["at"] = json!([o.min.x, o.min.y]);
            m["size"] = json!([i.width(), i.height()]);
        }
        if let Some(w) = &self.far.up {
            w.send(&m);
        }
    }

    /// This window is to close. False: not yet. A prompt on its way is seen off first: its words and its
    /// files are here. (Not for long: the game's window may be one that draws no frames now.)
    fn far_leaves(&mut self) -> bool {
        let since = *self.far.leaving.get_or_insert_with(Instant::now);
        self.far.sending.is_empty() || since.elapsed().as_secs_f32() > LEAVE_WAIT
    }

    /// Before each frame of either window, and in place of it while the window cannot be seen
    /// (minimized, or another window over it: eframe draws none then, and closes it all the same).
    pub(super) fn far_before(&mut self, ctx: &egui::Context) {
        // (a scripted run counts its frames, and its pictures are of them: it draws under other windows too)
        if self.play.args.screenshot.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
        if self.far_tools() {
            // (what the game's window says is taken in a window that nobody sees, too: twenty states a second would
            // pile up. And a report that is asked for there brings this window back. A scripted run draws every
            // frame, and takes its lines there alone: taken here too, what a script presses while the game stands
            // came a frame early, and the game went on)
            if self.play.args.screenshot.is_none() {
                self.control();
                // (what becomes of an offer that is open. A new one is taken up once it can be seen: nothing would say
                // what the game stands for)
                if self.choosing() {
                    self.offers(ctx);
                    self.far_set();
                }
            }
            if self.focus_prompt && self.play.args.screenshot.is_none() {
                self.prompt_front(ctx);
            }
            self.far_closes(ctx);
        }
    }

    fn far_closes(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.far.closing) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close); // (asked for in the next frame, as by its button)
            ctx.request_repaint();
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            // (a number half written goes in with the frame that is drawn before the window goes)
            let writes = self.far.leaving.is_none() && leave_field(ctx);
            if self.far_leaves() && !writes {
                self.far_bye(ctx);
            } else {
                self.far.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.request_repaint();
            }
        }
    }

    /// What a look.json that was read brings with it, in the developer window.
    pub(super) fn far_look(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.look_new) {
            // (the game's window tells of what is wrong with a look.json: once is enough. It tells
            // what strays from the style too, and which values are set and not taken, and has done so
            // if that is as it was)
            let (strays, tune) = (self.play.strays.clone(), self.tune_now());
            self.far.hush = true;
            self.own_look(ctx);
            self.far.hush = false;
            self.play.strays = strays;
            self.tune_seen(&tune);
        }
    }

    /// The developer window's frame.
    pub(super) fn ui_tools(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let scripted = self.play.args.screenshot.is_some();
        self.tool.drawn = scripted.then(Vec::new);
        self.control();
        self.far_look(&ctx);
        self.offers(&ctx);
        self.run_script();
        self.take_files(&ctx);
        let at_screen = std::mem::take(&mut self.tool.at_screen);
        self.dev_keys(&ctx, at_screen);
        let name = self.far_title();
        let (title, pick) = (format!("{name} · DevTool"), crate::say!("{name} · AI 제안", "{name} · AI proposals"));
        self.glass.follow(&ctx, &title);
        let (float, mut moved) = (self.magnet.is_some(), false);
        let tall = self.bar_h();
        if let Some(m) = &self.magnet {
            m.add(magnet::TOOLS, &title);
            m.want(ctx.pixels_per_point(), tall);
            moved = scripted && m.step();
        }
        // (a menu in a window of its own: a press here is elsewhere. In one window the menu lies
        // over this one, and the prompt sees to it)
        if float && ctx.input(|i| i.pointer.any_pressed()) {
            self.attach_menu_open(false);
        }
        if self.focus_prompt && !scripted {
            self.prompt_front(&ctx);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.dev_window(ui));
        // the pictures a scripted run asked for: once all that was asked here is done and drawn
        let waits = !self.far.sending.is_empty() || !self.control_held.is_empty() || self.choices_new.is_some() || self.far.acked_in < self.far.asked
            || self.far.base.is_none() || self.far.base.as_ref() != Some(&self.far_flags())
            || moved || self.magnet.as_ref().is_some_and(|m| !m.settled());
        // (a scripted prompt waits for the first tick: there is nothing to report before it)
        let busy = waits || self.attach.script.is_some();
        if self.far.sync && !waits {
            self.far.sync = false;
            self.far_do(json!({"t": "synced"}));
        }
        let (mut shoot, choosing) = (None, self.choosing());
        // (beside the game's window the prompt, and its menu, are windows of their own)
        let beside_game = float as usize + (float && self.attach_menu_is_open()) as usize;
        let state = if self.play.s.looking() { "looking" } else if self.stopped() { "paused" } else { "running" };
        let said = (state, self.play.s.tick(), self.play.s.live_tick(), self.ai_steps.len());
        if let Some(s) = self.far.shot.as_mut() {
            s.frames = if busy { 0 } else { s.frames + 1 };
            if s.frames == 6 {
                // (scripts read what the window shows of the game: it is the game's word, come over the line)
                // (plain letters: a script may read this window's words in any code page)
                eprintln!("shown: {} tick {}/{} talk {}", said.0, said.1, said.2, said.3);
                s.want = 1 + choosing as usize + self.detached.len() + beside_game;
                if let Some(m) = &self.magnet {
                    eprintln!("panels: {}", m.sides());
                }
                shoot = Some((s.tools.clone(), s.choices.clone(), s.saved.clone()));
            }
            if s.want > 0 && s.saved.load(Ordering::SeqCst) >= s.want {
                self.far.shot = None;
                self.far_do(json!({"t": "shot_done"}));
            }
        }
        // the tabs that are in windows of their own
        let beside = shoot.as_ref().map(|(tools, _, saved)| (tools.clone(), saved.clone()));
        self.detached_windows(&ctx, &title, at_screen, beside.as_ref().map(|(p, s)| (p.as_path(), s)));
        self.tool_stroke_done(&ctx);
        if let Some(drawn) = self.tool.drawn.take().filter(|_| shoot.is_some()) {
            // (what the tabs in the pictures say, for the script to read)
            let tabs: Vec<Value> = self.play.look.tools.made.iter().map(|t| json!([t.name, t.error])).collect();
            eprintln!("tools: {}", plain(&json!({"shown": self.tab_shown(), "tabs": tabs, "drawn": drawn})));
        }
        self.magnet_windows(&ctx, &name, beside.as_ref().map(|(p, s)| (p.as_path(), s)));
        let asking = self.attention.is_some() && self.attention != self.attention_closed;
        if let Some(m) = &mut self.magnet {
            m.ask(asking);
            m.tidy();
        }
        // what an AI offers to choose from: a window of its own
        if self.choosing() {
            let w = ToolWindow { id: choices_id(), builder: self.choices_builder(&ctx, &pick), title: pick, draw: App::choices_popup, closed: App::choices_closed };
            let save = shoot.as_ref().map(|(_, choices, saved)| (choices.clone(), saved.clone()));
            self.tool_window(&ctx, w, save);
        } else {
            self.glass.close(choices_id());
            self.choices_at = None;
        }
        if let Some((tools, _, saved)) = shoot {
            ctx.request_screenshot(move |img| {
                save_png(&tools, &img);
                saved.fetch_add(1, Ordering::SeqCst);
            });
        }
        self.far_after(scripted);
        // drawn again when the game's window says something (`run_tools`) or a hand moves here;
        // else a few times a second (a scripted run counts frames: every one)
        if scripted {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// A script chose an entity in the tools. (A hand does it in a frame, and `far_after` tells the
    /// game's window; between two frames that one's next word would undo it.)
    pub(super) fn far_choose(&mut self, id: Option<i64>) {
        self.selected = id;
        if self.far.up.is_some() {
            self.far_do(json!({"t": "set", "selected": id}));
        }
        if let Some(b) = &mut self.far.base {
            b.selected = id;
        }
    }

    /// What this window's buttons changed, to the game's window.
    fn far_set(&mut self) {
        let now = self.far_flags();
        if let Some(base) = self.far.base.clone().filter(|b| *b != now) {
            let mut m = json!({"t": "set"});
            if now.paused != base.paused {
                m["paused"] = json!(now.paused);
            }
            if now.offered != base.offered {
                m["offered"] = json!(now.offered);
            }
            if now.speed != base.speed {
                m["speed"] = json!(now.speed);
            }
            if now.picking != base.picking {
                m["picking"] = json!(now.picking);
            }
            if now.selected != base.selected {
                m["selected"] = json!(now.selected);
            }
            if now.reporting != base.reporting {
                m["reporting"] = json!(now.reporting);
            }
            if now.tl_play != base.tl_play {
                m["tl_play"] = json!(now.tl_play);
            }
            if base.pointed && !now.pointed {
                m["pointed"] = Value::Null;
            }
            self.far_do(m);
            self.far.base = Some(now);
        }
    }

    /// After the frame: what its buttons changed and which tool screens it showed, to the
    /// game's window.
    pub(super) fn far_after(&mut self, scripted: bool) {
        self.far_set();
        if std::mem::take(&mut self.refocus_game) && !scripted {
            magnet::allow_front(self.far.game_pid);
            self.far_do(json!({"do": "focus"}));
        }
        if let Some(w) = self.play.s.watched() {
            if w != self.far.watching {
                self.far_do(json!({"t": "watch", "tools": w}));
                self.far.watching = w;
            }
        }
    }
}

/// The developer window of the game's window at the other end of `wire`, whose first word was `hello`.
fn tools_app(args: Args, hello: &Value, wire: Arc<Wire>) -> Result<App, String> {
    let (play, wrong) = Play::load_far(args, hello, wire.clone(), None)?;
    let mut app = App::new(play, Box::new(|| Err("the developer window does not run the rules".to_string())), None);
    app.far.up = Some(wire);
    app.tools = true;
    (app.far.since, app.far.rules) = (hello["since"].as_u64().unwrap_or(0), hello["rules"].as_u64().unwrap_or(0));
    app.far.game_pid = hello["pid"].as_u64().unwrap_or(0) as u32;
    app.ai_busy = hello["busy"] == Value::Bool(true);
    if let Some(e) = wrong {
        app.notice(crate::say!("look.json 오류, 이전 모습 유지: {e}", "look.json error, the old look is kept: {e}"));
    }
    if let Some(d) = app.detail {
        app.open_look(d); // (look.json tools.open: the tab that has it)
    }
    Ok(app)
}

/// `--devtool`: this process is the developer window of the game's window that started it.
pub fn run_tools(args: Args) {
    use std::io::BufRead;
    let fail = |e: String| -> ! {
        eprintln!("error: developer window: {e}");
        std::process::exit(2)
    };
    // the game's first word: what it is, and where this window goes
    let mut first = String::new();
    if std::io::stdin().lock().read_line(&mut first).unwrap_or(0) == 0 {
        fail("it is started by a game's window, not by hand".into());
    }
    let hello: Value = serde_json::from_str(&first).unwrap_or_else(|e| fail(format!("the game's first line: {e}")));
    // (the game's window is gone: so is this one)
    let wire = Wire::new(Box::new(std::io::stdout()), std::io::stdin(), || std::process::exit(0));
    let mut app = tools_app(args, &hello, wire).unwrap_or_else(|e| fail(e));
    // panels that stick to the game's window, where the system lets a window be placed (a
    // scripted run has the one ordinary window unless it asks: its pictures are the same anywhere)
    let scripted = app.play.args.screenshot.is_some();
    if cfg!(windows) && (!scripted || app.play.args.float) {
        app.magnet = Some(magnet::Magnet::new(app.far.game_pid, scripted));
        app.glass.flat = true;
    }
    if app.play.args.replay.is_some() {
        app.open_look(Detail::Entities);
    }
    app.far_kept(&hello["keep"]);
    let title = format!("{} · DevTool", hello["title"].as_str().unwrap_or("Dive"));
    let size = match (hello["size"][0].as_f64(), hello["size"][1].as_f64()) {
        (Some(w), Some(h)) => Vec2::new(w as f32, h as f32),
        _ => app.dev_size,
    };
    // (a panel nobody has sized yet is as wide as the design's)
    let size = if app.magnet.is_some() && size.x == DEV_W { Vec2::new(magnet::WIDE, size.y) } else { size };
    let float = app.magnet.is_some();
    let least = if float { Vec2::new(300.0, 240.0) } else { DEV_MIN };
    let mut vp = egui::ViewportBuilder::default().with_title(title).with_inner_size(size).with_min_inner_size(least).with_resizable(true)
        .with_decorations(!float);
    if float {
        vp = vp.with_taskbar(false);
    }
    if float || scripted {
        vp = vp.with_active(false); // the game keeps the keyboard when the panel comes up, or a picture is made of it
    }
    if let (Some(x), Some(y)) = (hello["at"][0].as_f64(), hello["at"][1].as_f64()) {
        vp = vp.with_position([x as f32, y as f32]);
    }
    let options = eframe::NativeOptions { viewport: vp, wgpu_options: gpu::options(), ..Default::default() };
    let r = eframe::run_native("dive_play", options, Box::new(move |cc| {
        if app.magnet.is_some() {
            cc.egui_ctx.data_mut(|d| d.insert_temp(own::panel_face(), true));
        }
        style(&cc.egui_ctx);
        cc.egui_ctx.add_plugin(Taps::default());
        if scripted {
            cc.egui_ctx.add_plugin(NoHands);
        }
        if let Some(w) = &app.far.up {
            let ctx = cc.egui_ctx.clone();
            w.on_line(move || ctx.request_repaint());
        }
        Ok(Box::new(app))
    }));
    if let Err(e) = r {
        fail(e.to_string());
    }
}

#[cfg(test)]
mod two;
