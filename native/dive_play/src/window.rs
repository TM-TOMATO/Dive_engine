//! The game window (eframe/egui) and, apart from it, the developer window.
//!
//!   +----------------------------+   +- DevTool ---------+   game window: the game and its own HUD
//!   |            game            |   | state, tick ▶ ↺   |   only, as the exported game has it
//!   |                            |   | timeline          |   developer window (panel.rs): an ordinary
//!   |                            |   | AI / bugs / look  |   window of its own, placed and sized by
//!   +----------------------------+   | notices           |   the user; the game window does not move
//!                                    | + Prompt        ↑ |   it. Its prompt and + menu: prompt.rs
//!                                    +-------------------+
//!
//! Over the game the tools draw two things only: the mark on what was pointed at, and the
//! crosshair while pointing. Stopping, stepping and looking back are asked for in the developer
//! window and shown in the game's. The developer window's background is dark glass (glass.rs).
//!
//! Two processes. The game's window is the game as it is exported, with its recording; with the
//! tools on it starts this program again with `--devtool`, and that process is the developer
//! window. It has a copy of the moment shown and asks the game's window for what its buttons do,
//! all over one line of messages (far.rs, wire.rs). Closing it leaves the game playing.
//! The panel, top to bottom:
//!   status      state, game and level, tick; one row of small controls (stop, step, restart,
//!               pointing, sound, speed)
//!   details     five panels folded by default, one open at a time: watch lines, entity fields,
//!               events, saved reports, changes to review (contents from look.json "tools")
//!   conversation  who takes the prompt, what was sent and what the agent did; fills the rest
//! Pointing: Alt+click in the game window (a plain click while the game is paused, or after the
//! pointer chip) marks the entity under the pointer, or else the place; it goes in the report as
//! "pointed". F12 in the game stops it at this moment and puts the cursor in the prompt; after
//! sending (or Esc) the keyboard goes back to the game. With --no-tools (what a player gets) there
//! is no popup and no pointing.
//!
//! Fixed 60 ticks per second; keys -> commands via look.json, read from the game window only.
//! Keys: F12 bug report, R restart (re-reads the level and look.json), P pause, Esc quit. Drawing
//! only reads the world; nothing here changes what the rules see except the commands.

use crate::expr::{Color, Ctx, Num};
use crate::look::{Action, Anchor, Bar, Bounds, Detail, Fit, FxAt, IconShape, InputState, Look, Of, Shape, Slot, Sprite};
use std::cell::RefCell;
mod control;
mod detach;
mod draw;
mod far;
use draw::*;
mod attach;
mod glass;
mod gpu;
mod hunt;
mod keys;
mod magnet;
mod level;
pub use keys::{key_held, key_known};
use keys::*;
mod menu;
mod ops;
mod own;
mod panel;
use panel::*;
use own::gfont;
mod picture;
mod player;
mod prompt;
mod review;
mod tab;
#[cfg(test)]
mod hands;
#[cfg(test)]
mod testing;
mod time;
mod tools;
use control::*;
use std::collections::HashMap;
use crate::session::{next_report_id, Session};
use crate::backend::{Backend, Remote};
use crate::{build_id, read_inputs, Args, MakeBackend};
use eframe::egui::{self, Color32, CornerRadius, FontId, Id, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

pub use far::run_tools;

const TICK: f32 = 1.0 / 60.0;
const GAP: f32 = 12.0;
/// the developer window as it first opens, and the least it can be made
const DEV_W: f32 = 392.0;
const DEV_MIN: Vec2 = Vec2::new(340.0, 440.0);
const LOG_MAX: usize = 400;
const NOTICES_MAX: usize = 300;
const SPEEDS: [f32; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

// white on dark glass (the design drawn for it): greys without a hue, darker wells for what is read
const BG: Color32 = Color32::from_rgb(24, 24, 24); // what must not be seen through: lists, tooltips
const WELL: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 77); // black 30%
const LINE: Color32 = Color32::from_rgba_premultiplied(32, 32, 32, 128); // #404040 50%
const LINE_SOFT: Color32 = Color32::from_rgba_premultiplied(30, 30, 30, 30); // white 12%
const CHIP: Color32 = Color32::from_rgba_premultiplied(51, 51, 51, 51); // white 20%
const TEXT: Color32 = Color32::WHITE;
const MUTED: Color32 = Color32::from_rgb(212, 212, 212);
const FAINT: Color32 = Color32::from_rgb(170, 170, 170);
const FOCUS: Color32 = Color32::from_rgb(37, 99, 235); // blue-600
const AMBER: Color32 = Color32::from_rgb(251, 191, 36); // amber-400
const GREEN: Color32 = Color32::from_rgb(52, 211, 153); // emerald-400
const RED: Color32 = Color32::from_rgb(248, 113, 113); // red-400
const BLUE: Color32 = Color32::from_rgb(96, 165, 250); // blue-400

/// Raw input since the last advance, for the input hook (edges must not be lost on frames
/// that run no tick).
#[derive(Default)]
struct Raw {
    /// look.json's keys and the pads' buttons that went down (these are not the hook's)
    went: Vec<String>,
    held: Vec<String>,
    pressed: Vec<String>,
    /// left, right, middle: (down, pressed, released)
    buttons: [(bool, bool, bool); 3],
    wheel: f32,
    pos: Option<Pos2>,
    /// typed text (games with TEXT_INPUT): what the hook is told next, and what it is told the time after
    text: [String; 2],
    /// ... and the letters still being composed, as they are now
    composing: String,
    /// the gamepads now (`untouched`: something else has them, or had them and they are not let go of yet: the hook
    /// hears of nothing held), and for each the buttons that went down since the last advance
    pads: Vec<crate::pad::PadNow>,
    untouched: bool,
    pad_pressed: Vec<Vec<String>>,
}

/// What the user pointed at in the game window: goes with the next prompt (report "pointed").
#[derive(Clone, Debug)]
struct Pointed {
    entity: Option<i64>,
    kind: String,
    /// the place, in entity units and in game-screen pixels
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
    tile: Option<[i64; 2]>,
    tick: i64,
}

impl Pointed {
    fn json(&self) -> Value {
        let r = |v: f32| (v as f64 * 100.0).round() / 100.0;
        let mut m = json!({"x": r(self.x), "y": r(self.y), "screen": [r(self.sx), r(self.sy)], "tick": self.tick});
        if let Some(id) = self.entity {
            m["entity"] = json!(id);
            m["kind"] = json!(self.kind);
        }
        if let Some(t) = self.tile {
            m["tile"] = json!(t);
        }
        m
    }

    fn label(&self) -> String {
        match (self.entity, self.tile) {
            (Some(id), _) => format!("#{id} {}", self.kind),
            (None, Some([tx, ty])) => crate::say!("칸 ({tx}, {ty})", "tile ({tx}, {ty})"),
            (None, None) => crate::say!("위치 ({:.0}, {:.0})", "place ({:.0}, {:.0})", self.x, self.y),
        }
    }
}

const DETAIL_H: f32 = 150.0;

/// The prompt's target (--agent only): the AI agent, or a bug report alone.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ai,
    Report,
}

struct Report {
    path: PathBuf,
    id: String,
    tick: i64,
    comment: String,
    /// the report tidied (dive/tidy.py): the window where the problem shows, and it said precisely
    tidy: Option<(i64, i64, String)>,
    /// may be tidied on request: a person's open report (the hunt's own words need none)
    can_tidy: bool,
}

/// The running game: rules (through the serve protocol), recording, look and the keyboard map.
/// Rebuilt on restart; its rules can be swapped without that (Session::swap).
struct Play {
    args: Args,
    look: Look,
    s: Session,
    /// what the level's file held when it was read (`s.level_text` is a save's once one is loaded)
    level_read: String,
    /// ticks the game spent paused (and since when it is): look.json's frame animations, the event
    /// effects and the shaders' time stand still then
    still: i64,
    still_from: Option<i64>,
    input: InputState,
    keys: Vec<String>,
    /// the player's own keys (home/keys.json: slot id -> key names), over look.json's
    user_keys: std::collections::BTreeMap<String, Vec<String>>,
    unit: f32, // screen points per entity unit
    tile: Option<f32>, // entity units per tile (tile games)
    script: Option<Vec<Value>>,
    fx: Vec<Fx>,
    /// screen pixels per game-screen pixel this frame: the game area (look.json "screen") scaled
    /// to fit the window, keeping its shape
    zoom: f32,
    /// this frame's camera, for the input hook's mouse: (world origin on screen, screen points per
    /// entity unit, the game area)
    cam: std::cell::Cell<Option<(Pos2, f32, Rect)>>,
    /// the middle of what the camera follows, as last seen (in entity units)
    last_centre: std::cell::Cell<Option<(f32, f32)>>,
    /// the game's own drawing (Game::draw) of the moment `canvas_for` names: (tick, rules
    /// generation, screen size). Empty while the hook fails; look.json then draws everything.
    canvas: Vec<crate::canvas::Op>,
    canvas_for: Option<(i64, u64, [u32; 2])>,
    /// the camera the game's draw code asked for at that moment
    cam_code: Option<crate::canvas::Camera>,
    /// pictures made by the game's draw code, by name; the texture is made when first drawn
    code_pics: RefCell<std::collections::HashMap<String, (crate::canvas::Picture, Option<egui::TextureHandle>)>>,
    canvas_ok: bool,
    /// the window's own drawing on the graphics card (pictures drawn into, multiply, shaders)
    gpu: RefCell<Option<gpu::Gpu>>,
    /// the pictures the game's draw code draws into at that moment, and whether they are drawn
    targets: Vec<crate::canvas::Target>,
    targets_drawn: std::cell::Cell<bool>,
    screen_shader: Option<(String, [f32; 4])>,
    /// (scripts: a drawing given by a control message, in place of the game's)
    canvas_script: Option<Value>,
    /// what is off look.json's style, as found so far (style.rs)
    strays: std::collections::BTreeSet<crate::style::Stray>,
    canvas_error: Option<String>,
    /// the speakers; None with --mute, screenshots, scripted runs, or no device
    audio: Option<crate::audio::Audio>,
    /// sprite images by look.json path, loaded when first drawn (cleared when look.json reloads)
    textures: RefCell<HashMap<String, Result<Tex, String>>>,
    /// image errors not yet shown
    tex_errors: RefCell<Vec<String>>,
    /// what was said of look.json while drawing (cleared with the textures on a reload)
    tag_errors: RefCell<Vec<String>>,
}

/// the picture the whole game screen is drawn into for a screen shader (no game's picture has this name)
const SCREEN: &str = "screen shader";

/// Where and how large the operations of a drawing go: the origin, screen points per unit, per
/// game-screen pixel (line widths, text) and per picture pixel.
#[derive(Clone, Copy)]
struct Place {
    org: Pos2,
    k: f32,
    z: f32,
    pic: f32,
}

struct Tex {
    tex: egui::TextureHandle,
    size: [usize; 2],
    /// an Aseprite file: one frame's size and its tags
    ase: Option<std::rc::Rc<AseMeta>>,
}

struct AseMeta {
    frame: [u32; 2],
    tags: std::collections::BTreeMap<String, crate::aseprite::Tag>,
    /// the whole file as one animation: what a sprite without "frames" or "tag" plays
    all: crate::aseprite::Tag,
}

fn look_path(a: &Args) -> PathBuf {
    a.look.clone().unwrap_or_else(|| a.level.parent().and_then(|d| d.parent()).unwrap_or(std::path::Path::new("."))
        .join("look.json"))
}

/// `--sound NAME=out.wav`: one look.json sound, or "music" (one pass), as a 48 kHz WAV.
pub fn write_sound(a: &Args, name: &str, out: &std::path::Path) -> Result<(), String> {
    let look = read_look(a)?;
    let dir = look_path(a).parent().map(PathBuf::from).unwrap_or_default();
    let samples = match (name, look.sounds.get(name), &look.music) {
        (_, Some(s), _) => match &s.file {
            Some(f) => crate::audiofile::load(&dir.join(f), 48000.0, s.gain, crate::synth::MAX_SECS * 3.0)?,
            None => crate::synth::render(s, 48000.0),
        },
        ("music", None, Some(m)) => match &m.file {
            Some(f) => crate::audiofile::load(&dir.join(f), 48000.0, m.gain, crate::synth::MAX_MUSIC_SECS)?,
            None => crate::synth::render_music(m, 48000.0),
        },
        _ => return Err(format!("look.json has no sound {name:?} (sounds: {:?})", look.sounds.keys().collect::<Vec<_>>())),
    };
    std::fs::write(out, crate::synth::wav(&samples, 48000)).map_err(|e| format!("{}: {e}", out.display()))
}

fn read_look(a: &Args) -> Result<Look, String> {
    let p = look_path(a);
    let text = crate::pack::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut look = Look::parse(&text)?;
    if a.exported {
        // a player's game: the keys that are the developer's convenience (start again, hold the
        // game) are off unless look.json itself names them, and F12 only where the game allows it
        let raw: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if raw["window_keys"].get("restart").is_none() {
            look.window_keys.restart = None;
        }
        if raw["window_keys"].get("pause").is_none() {
            look.window_keys.pause = None;
        }
        if !look.export.reports {
            look.window_keys.report = None;
        }
    }
    Ok(look)
}

/// What only the game's rules and this window together can say of a look.json: how large the
/// game's unit is, and that every key in it is one. Returns (game pixels per entity unit, entity
/// units per tile).
pub fn look_fits(look: &Look, decl: &Value) -> Result<(f32, Option<f32>), String> {
    let tile = decl["config"]["tile"].as_f64().map(|t| t as f32);
    let unit_px = match (look.view.unit_px, tile) {
        (Some(u), _) => u,
        (None, Some(t)) => look.tile_px / t,
        (None, None) => return Err("look.json: view.unit_px is needed (this game has no tile grid: \
                                    game pixels per entity unit)".into()),
    };
    if let Some(k) = InputState::new(look.input.clone()).keys().iter().find(|k| !key_known(k)) {
        return Err(format!("look.json: unknown key {k:?}"));
    }
    if let Some(k) = look.window_keys.all().into_iter().flatten().find(|k| key_of(k).is_none()) {
        return Err(format!("look.json: window_keys: unknown key {k:?} (a keyboard key name, or null for none)"));
    }
    Ok((unit_px, tile))
}

impl Play {
    fn load(args: Args, be: Box<dyn Backend>) -> Result<Self, String> {
        let text = crate::pack::read_to_string(&args.level).map_err(|e| format!("{}: {e}", args.level.display()))?;
        let name = args.level.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let s = match &args.replay {
            Some(p) => {
                let rep: Value = serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)
                    .map_err(|e| format!("{}: {e}", p.display()))?;
                Session::from_report(be, &rep)?
            }
            None => Session::new(be, &text, &name, args.seed())?,
        };
        let mut p = Play::with(args, s)?;
        p.level_read = text;
        if p.s.fails_next.is_some() {
            p.tex_errors.get_mut().push(crate::lang::t("이 플레이는 마지막 틱 바로 다음에 규칙 오류로 멈췄습니다", "This play stopped on an error in the rules right after its last tick").into());
        }
        Ok(p)
    }

    /// A play of this session, with the look its level's game has.
    fn with(args: Args, s: Session) -> Result<Self, String> {
        let mut p = Play::bare(args, s)?;
        p.set_look(read_look(&p.args)?)?;
        Ok(p)
    }

    /// ... with no look yet.
    fn bare(args: Args, s: Session) -> Result<Self, String> {
        let script = if args.inputs.is_some() { Some(read_inputs(&args)?) } else { None };
        Ok(Play { look: Look::parse("{}")?, s, still: 0, still_from: None, input: InputState::new(Default::default()), keys: Vec::new(), user_keys: Default::default(),
                           unit: 1.0, tile: None, script, args, fx: Vec::new(), zoom: 1.0, audio: None,
                           cam: std::cell::Cell::new(None), last_centre: std::cell::Cell::new(None), canvas: Vec::new(), canvas_for: None, cam_code: None, code_pics: Default::default(), canvas_ok: false, gpu: RefCell::new(None), targets: Vec::new(), targets_drawn: Default::default(), screen_shader: None, canvas_script: None, strays: Default::default(), canvas_error: None,
                           textures: Default::default(), tex_errors: Default::default(), tag_errors: Default::default(), level_read: String::new() })
    }

    /// A new look.json: drawing, HUD, effects and keys change at once, the game goes on.
    fn set_look(&mut self, look: Look) -> Result<(), String> {
        let (unit_px, tile) = look_fits(&look, &self.s.decl)?;
        // the player's own keys, if they chose any (unknown names in the file are dropped)
        self.user_keys = std::fs::read_to_string(self.args.home.join("keys").join(format!("{}.json", self.s.game))).ok()
            .and_then(|t| serde_json::from_str::<std::collections::BTreeMap<String, Vec<String>>>(&t).ok()).unwrap_or_default();
        for keys in self.user_keys.values_mut() {
            keys.retain(|k| key_known(k));
        }
        let input = InputState::new(look.input.remapped(&self.user_keys));
        let keys = input.keys();
        self.textures.borrow_mut().clear(); // images may have changed too
        self.tag_errors.borrow_mut().clear();
        if let Some(a) = &mut self.audio {
            let dir = look_path(&self.args).parent().map(PathBuf::from).unwrap_or_default();
            let errs = a.set_look(&look, &dir);
            self.tex_errors.borrow_mut().extend(errs.into_iter().map(|e| crate::say!("소리 파일 오류: {e}", "Sound file error: {e}")));
        }
        self.unit = unit_px * look.scale;
        self.tile = tile;
        self.input = input;
        self.keys = keys;
        self.look = look;
        Ok(())
    }

    /// An entity's own fields (the snapshot object without id, kind and alive).
    fn fields(e: &Value) -> Map<String, Value> {
        let mut m = e.as_object().cloned().unwrap_or_default();
        for k in ["id", "kind", "alive"] {
            m.remove(k);
        }
        m
    }

    fn completed(&self) -> bool {
        self.s.snap["completed"] == Value::Bool(true)
    }

    /// The game's own pause is on (World::paused, in the snapshot only while it is).
    fn game_paused(&self) -> bool {
        self.s.snap["paused"] == Value::Bool(true)
    }

    /// The tick that look.json's frame animations and the shaders' time go by: it stands still while
    /// the game is paused. (A moment looked back at has the tick alone: the pauses counted are those
    /// of the game in play, up to now.)
    fn anim_tick(&self) -> i64 {
        let t = self.s.tick();
        if self.s.looking() { t } else { self.unpaused(t).max(0) }
    }

    /// Tick `t`, one of those just run, without the ticks of the game's pauses.
    fn unpaused(&self, t: i64) -> i64 {
        t - self.still - self.still_from.filter(|_| self.game_paused()).map_or(0, |f| (t - f).max(0))
    }

    /// What the event effects go by (Fx::age): the tick without those of the pauses, and the tick.
    fn fx_now(&self) -> (i64, i64) {
        (self.unpaused(self.s.tick()), self.s.tick())
    }

}

/// An entity's box in entity units (top-left corner).
struct EBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shape: Shape,
}

impl EBox {
    fn centre(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// An event effect on screen (display only; game time, 60 ticks = 1 s).
struct Fx {
    text: Option<String>,
    color: Color32,
    size: f32,
    at: FxPlace,
    /// when it began, in `Play::unpaused`'s time: it waits while the game is paused. What a paused tick
    /// itself brought (`in_pause`) goes on with the ticks, or it would stand there until the pause ends
    born: i64,
    in_pause: bool,
    secs: f32,
    flash: Option<Color32>,
    shake: Option<f32>,
}

impl Fx {
    /// How far through its time it is (1: over). `now`: `Play::fx_now`.
    fn age(&self, now: (i64, i64)) -> f32 {
        let now = if self.in_pause { now.1 } else { now.0 };
        (now - self.born) as f32 / 60.0 / self.secs
    }
}

#[derive(Clone, Copy)]
enum FxPlace {
    World(f32, f32),
    Slot(Slot),
}

/// One thing in a HUD slot.
enum Item {
    Text(String, f32, Color32),
    /// label, size, label colour, the bar, its fill 0..1
    Bar(Option<String>, f32, Color32, Bar, f32),
    /// label, label size, label colour, filled, of how many, shape, icon size, fill, empty
    Icons(Option<String>, f32, Color32, usize, usize, IconShape, f32, Color32, Color32),
}

struct App {
    play: Play,
    make: MakeBackend,
    /// the latest rebuilt rules (live mode): restarts use them
    live_exe: Option<PathBuf>,
    /// the level the launcher was last told of
    level_told: Option<PathBuf>,
    /// the changes made to levels with the tools, newest last, and what was written last
    level_was: Vec<level::Change>,
    level_wrote: Option<String>,
    control: Option<Receiver<Value>>,
    /// (scripts: control lines with "at": a tick they wait for)
    control_held: Vec<Value>,
    /// (DIVE_TRACE: the game's keys as last written there)
    trace_held: Vec<String>,
    building: bool,
    build_error: Option<String>,
    /// the window's words for a level file, and for rebuilt rules, that it could not take: what was there before plays on
    level_refused: Option<String>,
    rules_refused: Option<String>,
    tools: bool,
    /// the developer tools' stop: no tick runs (not the game's own pause, see `game_pause`)
    paused: bool,
    /// an AI's offer holds the game: until it has its answer, or somebody lets the game go on
    offered: bool,
    /// the game's own pause, asked with the pause key; and the open menu is one the pause key
    /// opened. While either holds the rules are told {"type": "pause", "on": true} and ticks go on
    /// (Game::paused decides what a paused tick does). `pause_told`: what the rules were last told.
    game_pause: bool,
    pause_told: bool,
    /// the last tick was a paused one, whoever paused it
    was_paused: bool,
    /// the game was running when its rules failed: it stands (`paused`) for that alone
    failed_run: bool,
    /// what was said when a tick failed last, and whether the rules are gone since then: until they are mended
    failed_said: Option<(String, bool)>,
    speed: f32,
    /// F12 pressed: the game waits for the description in the prompt
    reporting: bool,
    focus_prompt: bool,
    prompt: String,
    /// the prompt's window and its + menu
    bar: prompt::Prompt,
    /// the developer window is there (its close button takes it away; the report key brings it
    /// back), where it first opened and how large
    dev_open: bool,
    dev_at: Option<Pos2>,
    dev_size: Vec2,
    /// where the window of an AI's choices opened
    choices_at: Option<Pos2>,
    /// the blur behind the tools' windows
    glass: glass::Glass,
    /// give the keyboard back to the game window (after a tools button or a sent report)
    refocus_game: bool,
    /// what the panel shows: None (or Review) the talk with the AI, Reports the bugs, the others
    /// one of the looks at the game (starts from look.json tools.open)
    detail: Option<Detail>,
    /// which of the game's own tabs "도구" shows (look.json tools.tabs), and what their
    /// controls hold
    look_tab: usize,
    /// the tabs that are in windows of their own (detach.rs)
    detached: Vec<detach::Detached>,
    tool: tools::ToolState,
    /// what the next prompt points at (a click in the game window)
    pointed: Option<Pointed>,
    /// the pointer chip was pressed: the next click in the game window points
    picking: bool,
    /// the pointing click's button is still down: the game does not see it
    pick_hold: bool,
    selected: Option<i64>,
    /// ... and the state has had it (a kind the window is not sent, Game::MANY, never does)
    selected_seen: Option<i64>,
    log: VecDeque<(Color32, String)>,
    /// what the window told the user, oldest first: the developer window shows the last and, on a
    /// click, all of them
    notices: VecDeque<(Instant, String)>,
    notices_open: bool,
    last_notice: Option<(Instant, String)>,
    reports: Vec<Report>,
    /// --agent: the launcher runs an AI agent for the prompt (dive/agent.py)
    agent: bool,
    mode: Mode,
    ai_busy: bool,
    ai_steps: VecDeque<(Color32, String)>,
    /// the chat waits for the user there (launcher's "attention"): (it said so itself, what it
    /// asks); and the one the user closed, not shown again while it stands
    attention: Option<(bool, String)>,
    attention_closed: Option<(bool, String)>,
    /// who takes the prompt (launcher's "link"): the user's chat agent, else the fallback
    link_who: Option<String>,
    link_fallback: Option<String>,
    acc: f32,
    last: Instant,
    fps: f32,
    // --screenshot: frames drawn after the scripted ticks; pictures saved so far
    shot_frames: u32,
    /// ... and this window's picture has come
    shot_saved: Arc<std::sync::atomic::AtomicBool>,
    /// ... why it could not be written
    shot_lost: Arc<std::sync::Mutex<Option<String>>>,
    /// ... and why the play that it is of went wrong, and in which tick
    shot_error: Option<(String, i64)>,
    raw: Raw,
    input_error: Option<String>,
    sound_error: Option<String>,
    /// the open look.json menu and the chosen item (the game waits behind it)
    menu: Option<(String, usize)>,
    /// the pause menu or the start menu, whichever was open last: the way back out of one opened from it
    menu_first: Option<String>,
    /// the menus that led to the open one, and the item the choice stood on in each
    menu_back: Vec<(String, usize)>,
    /// a menu has just opened by itself; the one that did takes no keys yet: when it was first seen, and until when
    /// (egui's time); and when one last took keys, unless the game has had them since (see `menu_waits`)
    menu_own: bool,
    menu_wait: Option<(f64, f64)>,
    menu_last: f64,
    /// what the player's last choice in the menu came to (a save that failed)
    menu_said: Option<String>,
    /// the first row shown of a menu that is longer than the screen, and how far the wheel was turned
    /// since (in rows); the first row shown of the key screen
    menu_from: usize,
    menu_roll: f32,
    remap_from: usize,
    /// where this frame's menu items are on screen: (item index, its rectangle)
    menu_rects: Vec<(usize, Rect)>,
    /// a menu, a report or a look back closed: the game gets no keys or buttons until all that was held then
    /// is let go (the Space that chose "resume" is not a jump). `held_over`: that (None: it has just closed)
    let_go: bool,
    held_over: Option<Vec<String>>,
    /// a menu is open, and this is held since before it: the system repeats a held key, which is no step there
    menu_over: Option<Vec<String>>,
    /// the key screen (menu item "keys"): the chosen row, and whether it waits for a key
    remap: Option<(usize, bool)>,
    /// look.json auto_menus: whether each condition held at the last look (a menu opens when one turns true)
    auto_on: Vec<bool>,
    pads: crate::pad::Pads,
    /// the game area size the window was last sized for (look.json "screen" may change while open)
    screen: [f32; 2],
    /// what requests to the AI changed and waits to be kept or undone
    review: review::Review,
    hunt: hunt::Hunt,
    /// the pictures that go with the next prompt
    attach: attach::Attach,
    /// the pictures an AI has asked for (the gateway's look_at_game)
    pictures: Vec<picture::Picture>,
    own: own::Own,
    player: player::Player,
    /// the game window is in full screen (as the last frame saw it)
    fullscreen_on: bool,
    /// a look.json was read: its font and style are taken up in the next frame
    look_new: bool,
    choices_new: Option<Value>,
    /// (scripts: the pick, made once the choices are up)
    choose_new: Option<Option<usize>>,
    /// the launcher says the game has no direction file yet
    no_direction: bool,
    /// the timeline plays forward by itself (while looking back)
    tl_play: bool,
    tl_acc: f32,
    /// the developer window is another process: the line between the two (far.rs)
    far: far::Far,
    /// ... and its panels stick to the game's window (magnet.rs); None: one ordinary window
    magnet: Option<magnet::Magnet>,
}

fn prompt_id() -> Id {
    Id::unique("dive_prompt")
}

fn choices_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("dive_choices")
}

impl App {
    fn new(play: Play, make: MakeBackend, control: Option<Receiver<Value>>) -> Self {
        let tools = play.args.tools;
        let dev_size = Vec2::new(DEV_W, (play.look.screen.size[1] + 40.0).clamp(620.0, 860.0));
        let detail = play.look.tools.open;
        let mut glass = glass::Glass::default();
        glass.off = play.args.screenshot.is_some();
        let mut a = App { play, make, live_exe: None, level_told: None, level_was: Vec::new(), level_wrote: None, control, control_held: Vec::new(), trace_held: Vec::new(), building: false, build_error: None, tools, paused: false, offered: false, game_pause: false, pause_told: false, was_paused: false, failed_run: false, failed_said: None, speed: 1.0, reporting: false, focus_prompt: false, prompt: String::new(),
                          menu_from: 0, menu_roll: 0.0, remap_from: 0, pictures: Vec::new(), level_refused: None, rules_refused: None,
                          bar: Default::default(), dev_open: true, dev_at: None, dev_size, choices_at: None, glass, refocus_game: false, detail, look_tab: 0, detached: Vec::new(), tool: Default::default(), pointed: None, picking: false, pick_hold: false,
                          selected: None, selected_seen: None, log: VecDeque::new(), notices: VecDeque::new(), notices_open: false, last_notice: None, reports: Vec::new(), agent: false, mode: Mode::Report,
                          ai_busy: false, ai_steps: VecDeque::new(), attention: None, attention_closed: None, link_who: None, link_fallback: None, acc: 0.0,
                          last: Instant::now(), fps: 60.0, shot_frames: 0, shot_saved: Default::default(), shot_lost: Default::default(), shot_error: None, raw: Raw::default(), input_error: None, sound_error: None, menu: None, menu_first: None, menu_back: Vec::new(), menu_own: false, menu_wait: None, menu_last: f64::NEG_INFINITY, menu_said: None, menu_rects: Vec::new(), let_go: false, held_over: None, menu_over: None, review: Default::default(), hunt: Default::default(), attach: Default::default(), own: Default::default(), player: Default::default(), fullscreen_on: false, look_new: true, choices_new: None, choose_new: None, no_direction: false, tl_play: false, tl_acc: 0.0, remap: None, auto_on: Vec::new(), pads: crate::pad::Pads::none(), screen: [0.0; 2], far: Default::default(), magnet: None };
        a.agent = a.play.args.agent;
        if a.agent {
            a.mode = Mode::Ai;
        }
        a.load_reports();
        a
    }

    fn ai_step(&mut self, c: Color32, s: String) {
        if self.ai_steps.len() == 200 {
            self.ai_steps.pop_front();
        }
        self.ai_steps.push_back((c, s));
    }

    /// The launcher is told which level is played, at the start and when a menu or a save opened
    /// another: that is the file whose changes start the level again.
    fn tell_level(&mut self) {
        if self.play.args.live && self.level_told.as_ref() != Some(&self.play.args.level) {
            self.level_told = Some(self.play.args.level.clone());
            self.ask_launcher(serde_json::json!({"t": "playing", "level": self.play.s.level_name, "path": self.play.args.level.to_string_lossy()}));
        }
    }

    /// A request to the launcher (stdout carries only these JSON lines).
    fn ask_launcher(&mut self, msg: Value) {
        use std::io::Write;
        if self.far_launcher(&msg) {
            return; // (the developer window: by way of the game's window)
        }
        let mut out = std::io::stdout().lock();
        let told = writeln!(out, "{msg}").and_then(|_| out.flush());
        drop(out);
        if told.is_err() {
            self.launcher_gone();
        }
    }

    /// Nobody takes what is asked any more: no AI is at work, and the tools say so where they are.
    fn launcher_gone(&mut self) {
        self.ai_busy = false;
        if !self.far_pass(&serde_json::json!({"t": "agent", "kind": "error", "text": control::launcher_gone()})) {
            self.notice(control::launcher_gone());
        }
    }

    fn push_log(&mut self, c: Color32, s: String) {
        self.far_log(c, &s);
        if self.log.len() == LOG_MAX {
            self.log.pop_front();
        }
        self.log.push_back((c, s));
    }

    fn notice(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if self.far.hush {
            return;
        }
        eprintln!("{m}");
        self.far_note(&m);
        self.note_in(Instant::now(), m);
    }

    /// A notice into the record (`at`: when it was made).
    fn note_in(&mut self, at: Instant, m: String) {
        if self.notices.len() == NOTICES_MAX {
            self.notices.pop_front();
        }
        self.notices.push_back((at, m.clone()));
        self.last_notice = Some((at, m));
    }

    fn load_reports(&mut self) {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.play.args.home.join("bug_reports")) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "json") {
                    let v: Value = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
                    // (a home can hold the reports of several games: another game's are not this window's)
                    if v["game"].as_str().is_some_and(|g| g != self.play.s.game) {
                        continue;
                    }
                    out.push(Report {
                        path: p.clone(),
                        id: v["id"].as_str().unwrap_or("?").to_string(),
                        tick: v["trigger_tick"].as_i64().unwrap_or(0),
                        comment: v["user_comment"].as_str().unwrap_or("").to_string(),
                        tidy: v["tidy"]["start"].as_i64().zip(v["tidy"]["end"].as_i64())
                            .map(|(a, b)| (a, b, v["tidy"]["summary"].as_str().unwrap_or("").to_string())),
                        can_tidy: v["source"] != "hunt" && v["status"].as_str().unwrap_or("open") == "open",
                    });
                }
            }
        }
        out.sort_by(|a, b| b.id.cmp(&a.id));
        self.reports = out;
        self.load_candidates();
        self.far_also(&json!({"t": "reports"})); // (the developer window lists them)
    }

    fn file_report(&mut self, comment: &str, pointed: Option<&Pointed>) -> Option<String> {
        let dir = self.play.args.home.join("bug_reports");
        // (a player's report gets a name no other player's has: the developer collects them in one folder)
        let rid = if self.play.args.exported { crate::session::player_report_id(&dir) } else { next_report_id(&dir) };
        let r = self.play.s.make_report(comment, &rid, &build_id(&self.play.args)).and_then(|mut rep| {
            if let Some(p) = pointed {
                rep["pointed"] = p.json();
            }
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            crate::session::write_whole(&dir.join(format!("{rid}.json")), &rep.to_string()).map_err(|e| e.to_string())
        });
        let saved = match r {
            Ok(()) => {
                self.notice(crate::say!("버그 리포트 {rid} 저장됨 (틱 {})", "Bug report {rid} saved (tick {})", self.play.s.tick()));
                Some(rid)
            }
            Err(e) => {
                let empty = dir.join(format!("{rid}.json"));
                if empty.metadata().is_ok_and(|m| m.len() == 0) { // (that held its number)
                    let _ = std::fs::remove_file(empty);
                }
                self.notice(crate::say!("리포트 저장 실패: {e}", "The report could not be saved: {e}"));
                None
            }
        };
        self.load_reports();
        saved
    }

    // ---- the timeline: looking back ----

    // ---- menus (look.json "menus"), save and load ----

    fn send_report(&mut self) {
        let c = std::mem::take(&mut self.prompt).trim().to_string();
        if c.is_empty() {
            return;
        }
        if self.far_tools() {
            return self.far_send_report(c); // (the game's window has the recording: it files the report)
        }
        self.reporting = false;
        self.picking = false;
        let pointed = self.pointed.take();
        let Some(rid) = self.file_report(&c, pointed.as_ref()) else {
            self.prompt = c; // not saved: keep what was written
            self.pointed = pointed;
            return;
        };
        let about = pointed.as_ref().map(|p| format!("  ◎ {}", p.label())).unwrap_or_default();
        let files = match self.attach.files.len() {
            0 => String::new(),
            n => crate::say!("  + 파일 {n}", "  + {n} files"),
        };
        self.ai_step(BLUE, crate::say!("나: {c}{about}{files}", "Me: {c}{about}{files}"));
        if self.agent && self.mode == Mode::Ai {
            self.ai_busy = true;
            // the agent reads the rest (place, tick) in the report's "pointed"
            let text = match &pointed {
                Some(p) => crate::say!("{c}\n(화면에서 가리킨 것: {}, 틱 {}. 리포트의 pointed 참고)", "{c}\n(pointed at on the screen: {}, tick {}. See pointed in the report)", p.label(), p.tick),
                None => c,
            };
            self.send_with_files(&rid, Some(serde_json::json!({"t": "agent", "text": text, "report": rid})), pointed);
        } else {
            self.send_with_files(&rid, None, pointed);
            self.ai_step(MUTED, crate::say!("· 리포트 {rid} 저장됨 (틱 {})", "· report {rid} saved (tick {})", self.play.s.tick()));
        }
    }

    /// The next prompt is about this.
    fn point_at(&mut self, pt: Pointed) {
        if pt.entity.is_some() {
            self.selected = pt.entity;
        }
        self.pointed = Some(pt);
        self.picking = false;
        self.focus_prompt = true;
    }

    fn stop_agent(&mut self) {
        if self.far_stop() {
            self.ai_busy = false;
            return; // (its report is being filed: the prompt does not go on from there)
        }
        if self.drop_out() {
            self.ai_busy = false;
            self.ai_step(MUTED, crate::lang::t("· 보내기 전에 멈춤", "· stopped before sending").into());
            return;
        }
        self.ask_launcher(serde_json::json!({"t": "agent_stop"}));
        self.notice(crate::lang::t("AI 멈추는 중", "Stopping the AI"));
    }

    fn cancel_report(&mut self) {
        if self.reporting {
            self.reporting = false;
            self.notice(crate::lang::t("신고 취소", "Report cancelled"));
        }
    }

    /// The report key (F12), in the game and over its menus.
    fn report_key(&mut self) {
        if self.tools {
            self.reporting = true; // the game waits; the description goes in the prompt
            self.focus_prompt = true;
        } else if self.play.args.exported {
            self.player_report_open(); // (only where look.json export.reports allows it)
        } else {
            self.file_report(crate::lang::t("(설명 없이 F12)", "(F12 without a description)"), None);
        }
    }

    /// Something that had the keys closed: what is held now is not the game's until it is let go.
    fn wait_let_go(&mut self) {
        (self.let_go, self.held_over) = (true, None);
    }

    /// The keys and buttons that are held now, without those that went down in this very frame. (`hits`: the pads' of them.)
    fn held_on(&self, ctx: &egui::Context, hits: &[Vec<String>]) -> Vec<String> {
        use egui::PointerButton as B;
        let mut held: Vec<String> = ctx.input(|i| {
            let mouse = [B::Primary, B::Secondary, B::Middle, B::Extra1, B::Extra2].into_iter().filter(|b| i.pointer.button_down(*b) && !i.pointer.button_pressed(*b));
            // (one that repeats in the very frame it goes up in was held in it, too: that is no new press)
            let again = i.events.iter().filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, repeat: true, .. } => Some(key),
                _ => None,
            });
            i.keys_down.iter().filter(|k| !key_hit(i, **k)).chain(again).map(|k| format!("{k:?}")).chain(mouse.map(|b| format!("{b:?}"))).collect()
        });
        for (n, p) in self.raw.pads.iter().enumerate() {
            held.extend(p.held.iter().filter(|b| !hits[n].contains(b)).map(|b| format!("{n} {b}")));
        }
        held
    }

    /// Keys for the game and the window. Game keys only while no text box has the keyboard.
    fn keys(&mut self, ctx: &egui::Context) -> Vec<String> {
        // (egui closes a window at Control+Q, and scales it at Control with -, = or 0: here they are keys of the game's)
        ctx.options_mut(|o| (o.quit_shortcuts, o.zoom_with_keyboard) = (Vec::new(), false));
        let typing = ctx.memory(|m| m.focused() == Some(prompt_id()));
        // the window's own keys (look.json window_keys): each only while the game does not use it
        let wk = self.play.look.window_keys.clone();
        let hit = |k: &Option<String>| crate::look::WindowKeys::active(k, &self.play.keys, self.play.s.text_input)
            .and_then(key_of).is_some_and(|key| ctx.input(|i| key_hit(i, key)));
        let (menu_key, f12, r, p, back) = (hit(&wk.pause_menu), hit(&wk.report), hit(&wk.restart), hit(&wk.pause), hit(&wk.look_back));
        // (the key screen that waits for a key takes these too: they do nothing else then)
        let waits = matches!(self.remap, Some((_, true)));
        // Alt+Enter is the full screen key's other form: off where that key is off, and where the
        // game has Enter. Its Enter is nobody else's (a menu would take it as "choose this").
        let alt_enter = !waits && crate::look::WindowKeys::active(&wk.fullscreen, &self.play.keys, self.play.s.text_input).is_some()
            && !self.play.keys.iter().any(|g| g == "Enter") && !self.player_reporting()
            && ctx.input(|i| i.modifiers.alt) && take_key(ctx, Key::Enter);
        let full_key = (hit(&wk.fullscreen) && !waits) || alt_enter;
        self.fullscreen_on = self.fullscreen(ctx);
        if let Some(on) = self.player.want_fullscreen.take() {
            self.set_fullscreen(ctx, on);
        }
        // (in every frame: what is pressed while something else has them is not told later)
        let before = std::mem::replace(&mut self.raw.pads, self.pads.poll());
        let hits: Vec<Vec<String>> = self.raw.pads.iter().enumerate().map(|(n, p)| p.went_down(before.get(n))).collect();
        // a pad's Start opens the pause menu, like Esc, and like it only while the game does not use it
        let start = self.play.script.is_none() && !self.play.keys.iter().any(|g| g == "PadStart") && hits.iter().flatten().any(|b| b == "PadStart");
        if self.let_go {
            self.held_over = held_since(self.held_over.take(), self.held_on(ctx, &hits));
        }
        if self.player_reporting() {
            return self.no_keys(); // the report box has the keyboard; the game and the window's keys wait
        }
        if full_key {
            let on = !self.fullscreen_on;
            self.set_fullscreen(ctx, on);
        }
        // Esc itself still leaves the window's own things (the prompt, pointing, looking back)
        let esc = ctx.input(|i| key_hit(i, Key::Escape));
        if typing {
            if esc {
                self.cancel_report();
                ctx.memory_mut(|m| m.surrender_focus(prompt_id()));
            }
            return self.no_keys();
        }
        if self.play.s.looking() && !f12 {
            self.look_keys(ctx);
            return self.no_keys();
        }
        if self.tools && self.menu.is_none() && self.play.script.is_none() && back {
            self.dev_open = true; // (what says that the game stands now, and lets it go on, is there)
            self.look(self.play.s.tick() - 1);
            if self.play.s.looking() {
                return self.no_keys();
            }
        }
        if f12 && self.player_reports() && !waits {
            // an exported game's F12 works over a menu too (a start menu, "game over")
            self.player_report_open();
            return self.no_keys();
        }
        if self.menu.is_some() {
            // (nor does the input hook of a game that takes commands in a pause go on hearing of what was held)
            self.wait_let_go();
            let pad = hits.concat();
            let waits_yet = self.menu_waits(ctx, &pad);
            // (what goes down before it takes keys, and is held on, is as old as what was held before the menu)
            self.menu_over = if waits_yet { None } else { held_since(self.menu_over.take(), self.held_on(ctx, &hits)) };
            if self.reporting {
                // (the report is of this moment: the menu stands with the game until it is sent or given up)
                if esc {
                    self.cancel_report();
                }
            } else if f12 && !waits {
                self.report_key();
            } else {
                self.menu_keys(ctx, &pad);
            }
            return self.no_keys();
        }
        (self.menu_over, self.menu_own, self.menu_wait) = (None, false, None);
        if self.let_go {
            // (the frame it goes up in too: a click on "start" is not also a click in the game)
            self.let_go = self.held_over.as_ref().is_some_and(|h| !h.is_empty());
            self.own_keys(ctx, [esc, menu_key, f12, r, p], start);
            return self.no_keys();
        }
        self.menu_last = f64::NEG_INFINITY; // (the game has the keys again: a menu that opens by itself now waits)
        self.own_keys(ctx, [esc, menu_key, f12, r, p], start);
        // pointing for the prompt: Alt+click, a plain click while the game waits, or after the chip
        let (alt, click, down, pos) = ctx.input(|i| (i.modifiers.alt, i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos()));
        let was_pick = self.pick_hold;
        if !down {
            self.pick_hold = false;
        }
        if self.tools && self.menu.is_none() && !self.choosing() && self.play.script.is_none() && click && (self.picking || alt || self.stopped() || self.reporting) {
            if let Some(pt) = pos.and_then(|p| self.play.pick(p)) {
                self.point_at(pt);
                self.pick_hold = true;
            }
        }
        // gamepads: their buttons are key names for look.json; the input hook gets the sticks too
        self.raw.pad_pressed.resize(hits.len(), Vec::new());
        // (heard again after something else had them: what is held by now is pressed now, as a key of the keyboard is)
        let again = std::mem::take(&mut self.raw.untouched);
        for (n, hits) in hits.into_iter().enumerate() {
            let held = if again { self.raw.pads[n].held.clone() } else { Vec::new() };
            for b in held.into_iter().chain(hits) {
                // (rules without the hook never take them, and new ones may bring it)
                if self.play.s.custom_input && !self.raw.pad_pressed[n].contains(&b) {
                    self.raw.pad_pressed[n].push(b.clone());
                }
                self.raw.went.push(b);
            }
        }
        let pad_held: Vec<String> = self.raw.pads.iter().flat_map(|p| p.held.iter().cloned()).collect();
        if self.play.s.text_input {
            // let the system's text input compose here (Hangul and others), and take what it commits
            if let Some((_, _, area)) = self.play.cam.get() {
                let at = Rect::from_min_size(area.left_bottom() - Vec2::new(0.0, 24.0), Vec2::new(1.0, 20.0));
                ctx.output_mut(|o| o.ime = Some(egui::output::IMEOutput { purpose: Default::default(), rect: area, cursor_rect: at, should_interrupt_composition: false }));
            }
            // (a letter typed after one of look.json's keys went down waits until that key's command is
            // given. A syllable does not: it may come a moment later than the Enter that ended it)
            let mut after = !self.raw.went.is_empty();
            ctx.input(|i| {
                for e in &i.events {
                    match e {
                        egui::Event::Key { key, pressed: true, repeat: false, .. } => after |= self.play.keys.iter().any(|k| key_of(k) == Some(*key)),
                        egui::Event::Text(t) => self.raw.text[after as usize].push_str(t),
                        egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => self.raw.composing.clone_from(text),
                        egui::Event::Ime(egui::ImeEvent::Commit(t)) => {
                            self.raw.text[0].push_str(t);
                            self.raw.composing.clear();
                        }
                        _ => {}
                    }
                }
                // (not every system says that a syllable ended when the window lost the keyboard)
                if !i.focused {
                    self.raw.composing.clear();
                }
            });
            // keep the newest 256 bytes or so, cut between characters
            for text in &mut self.raw.text {
                while text.len() > 256 {
                    let first = text.chars().next().map(char::len_utf8).unwrap_or(1);
                    text.drain(..first);
                }
            }
        }
        let hit_now = |i: &egui::InputState, k: &String| key_of(k).is_some_and(|key| key_hit(i, key));
        if self.play.s.custom_input {
            ctx.input(|i| {
                let all = all_keys();
                let held: Vec<String> = all.iter().filter(|k| key_held(i, k) == Some(true)).cloned().collect();
                for k in all {
                    // (by its event too: a tap may begin and end within this frame)
                    if ((held.contains(&k) && !self.raw.held.contains(&k)) || hit_now(i, &k)) && !self.raw.pressed.contains(&k) {
                        self.raw.pressed.push(k);
                    }
                }
                self.raw.held = held;
                use egui::PointerButton as B;
                for (n, b) in [B::Primary, B::Secondary, B::Middle].into_iter().enumerate() {
                    let s = &mut self.raw.buttons[n];
                    if n == 0 && (self.pick_hold || was_pick) {
                        *s = (false, false, false);
                        continue;
                    }
                    s.0 = i.pointer.button_down(b);
                    s.1 |= i.pointer.button_pressed(b) || (again && s.0);
                    s.2 |= i.pointer.button_released(b);
                }
                self.raw.wheel += wheel(i);
                self.raw.pos = i.pointer.latest_pos();
            });
        }
        ctx.input(|i| {
            self.raw.went.extend(self.play.keys.iter().filter(|k| hit_now(i, k) || (again && key_held(i, k) == Some(true))).cloned());
            self.play.keys.iter().filter(|k| key_held(i, k) == Some(true) || pad_held.contains(k)).cloned().collect()
        })
    }

    /// The window's own keys, pressed over the game: what is pressed now, of [Esc, the pause menu's, the report's,
    /// restart, the pause key], and a pad's Start.
    fn own_keys(&mut self, ctx: &egui::Context, [esc, menu_key, f12, r, p]: [bool; 5], start: bool) {
        let menu = self.play.look.pause_menu.clone().filter(|_| self.play.script.is_none());
        if esc && self.picking {
            self.picking = false;
        } else if self.reporting {
            // (the keyboard can be here while the words are waited for: only Esc means something then)
            if esc {
                self.cancel_report();
            }
        } else if let (true, Some(m)) = (menu_key || start, &menu) {
            self.open_menu(m);
        } else if menu_key {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if f12 {
            self.report_key();
        } else if r {
            self.restart();
        } else if p && !self.play.s.looking() {
            self.pause_key(); // the game's own pause: the rules are told, ticks go on
        }
    }

    /// Something else has the keys, the mouse and the pads now: the game gets nothing of them, nor what went down just
    /// before, nor half a syllable that would stand there until the next one.
    fn no_keys(&mut self) -> Vec<String> {
        self.raw = Raw { pads: std::mem::take(&mut self.raw.pads), untouched: true, ..Raw::default() };
        Vec::new()
    }

    // ---- tools popup ----

}

/// Of what was held when something began (`then`, None: it begins now), what still is.
fn held_since(then: Option<Vec<String>>, now: Vec<String>) -> Option<Vec<String>> {
    Some(match then {
        Some(held) => held.into_iter().filter(|k| now.contains(k)).collect(),
        None => now,
    })
}

/// One of the tools' windows, to be shown this frame.
struct ToolWindow {
    id: egui::ViewportId,
    title: String,
    builder: egui::ViewportBuilder,
    draw: fn(&mut App, &mut egui::Ui),
    /// its close button was pressed
    closed: fn(&mut App),
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.far_before(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.far_tools() {
            return self.ui_tools(ui); // (this process is the developer window)
        }
        let ctx = ui.ctx().clone();
        plain_keys(&ctx);
        if self.play.gpu.borrow().is_none() {
            if let Some(rs) = frame.wgpu_render_state() {
                *self.play.gpu.borrow_mut() = Some(gpu::Gpu::new(rs.clone()));
                self.play.canvas_for = None; // its shaders and pictures are made with the next drawing
            }
        }
        // a clicked widget must not keep Space or Enter from the game
        // (the player's report box is a text box of this window: it keeps the keyboard)
        if !self.player_reporting() {
            if let Some(f) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(f));
            }
        }
        self.control();
        self.tell_level();
        if std::mem::take(&mut self.look_new) {
            self.own_look(&ctx);
        }
        self.offers(&ctx);
        self.own_frame();
        self.out_frame(&ctx);
        self.finish_out(false);
        self.run_script();
        if self.tools {
            self.far_files(&ctx);
        }
        let shot = self.play.args.screenshot.clone();
        // (scripted run: the developer window first does the script's lines that are its own)
        let hold = shot.is_some() && self.shot_frames == 0 && self.far_settling();
        if shot.is_none() {
            let held = self.keys(&ctx);
            if crate::trace::on() && held != self.trace_held {
                crate::trace::note(json!({"t": "keys", "held": held, "tick": self.play.s.tick()}));
                self.trace_held = held.clone();
            }
            let before = self.play.s.tick();
            self.run_ticks(held);
            let now = self.play.s.tick();
            if crate::trace::on() && now / 5 != before / 5 {
                crate::trace::note(json!({"t": "tick", "tick": now}));
            }
        } else if self.shot_frames == 0 && self.play.args.replay.is_none() && !hold {
            self.run_for_picture(self.play.args.ticks);
            // (a picture of another moment than the one asked for would pass for that one)
            let went = match (self.shot_error.take(), self.play.args.look_at) {
                (Some((e, at)), _) => Err(format!("{e}\nno picture was made: the play got as far as tick {at} of {}", self.play.args.ticks)),
                (None, Some(t)) => self.look_for_picture(t),
                _ => Ok(()),
            };
            went.unwrap_or_else(|e| if self.play.args.exported { crate::fail_export(&e, true) } else { crate::fail(&e) });
        }
        let mut canvas_err = None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
            // the game area keeps its shape (look.json "screen"); black bars fill the rest
            let win = ui.max_rect();
            let [sw, sh] = self.play.look.screen.size;
            let mut z = (win.width() / sw).min(win.height() / sh);
            if self.play.look.screen.pixel_perfect && z >= 1.0 {
                z = z.floor();
            }
            self.play.zoom = z.max(0.05);
            if let Some(e) = self.play.refresh_canvas() {
                canvas_err = Some(e);
            }
            let game = Rect::from_center_size(win.center(), Vec2::new(sw, sh) * self.play.zoom);
            self.play.draw(&ui.painter_at(game), game);
            if self.tools {
                if let Some(pt) = self.pointed.as_ref().or(self.out_pointed()) {
                    self.play.draw_pointed(&ui.painter_at(game), pt);
                }
                // (no words over the game: that it looks back is said in the tools' status line,
                // how to point in the prompt window)
                if self.picking && ui.rect_contains_pointer(game) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                }
            }
            if self.menu.is_some() {
                self.draw_menu(&ui.painter_at(game), game);
            }
            if self.choosing() && !self.tools {
                self.choices_overlay(ui, game);
            }
            if self.player_reporting() {
                self.player_report_ui(ui, game);
            }
            // --point: as a pointing click there, once the first frame has placed the camera
            if let (Some([x, y]), 2, true) = (self.play.args.point, self.shot_frames, shot.is_some()) {
                let at = game.min + Vec2::new(x, y) * self.play.zoom;
                match self.play.pick(at) {
                    Some(pt) => {
                        eprintln!("pointed {}", pt.json());
                        self.point_at(pt);
                    }
                    None => eprintln!("pointed null"),
                }
            }
        });
        if self.play.look.screen.size != self.screen {
            if self.screen != [0.0; 2] {
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::InnerSize(self.play.look.screen.size.into()));
            }
            self.screen = self.play.look.screen.size;
        }
        if let Some(e) = canvas_err {
            self.notice(e);
        }
        let errs: Vec<String> = self.play.tex_errors.borrow_mut().drain(..).collect();
        for e in errs {
            self.notice(e);
        }
        self.shoot_out(&ctx);
        for m in self.take_pictures(&ctx) {
            self.ask_launcher(m);
        }
        if self.tools {
            // the developer tools are a window of another process: started, heard and told here
            self.far_frame(&ctx);
            if self.refocus_game {
                self.refocus_game = false;
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            }
        }
        if let Some(path) = shot {
            // scripted run: draw a few frames (fonts, window places), let the developer window
            // save its picture, then save this window's and stop
            if !hold {
                self.shot_frames += 1;
            }
            if self.shot_frames == 5 && self.far_shot_waits(&ctx, &path) {
                self.shot_frames = 4;
            }
            self.save_window(&ctx, path);
        }
        ctx.request_repaint();
    }
}

fn encode_png(img: &egui::ColorImage) -> Option<Vec<u8>> {
    let [w, h] = img.resolution();
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    let mut wr = enc.write_header().ok()?;
    wr.write_image_data(&bytes).ok()?;
    wr.finish().ok()?;
    Some(out)
}

fn write_png(path: &std::path::Path, img: &egui::ColorImage) -> Result<(), String> {
    let b = encode_png(img).ok_or("no picture").map_err(String::from);
    b.and_then(|b| std::fs::write(path, b).map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", path.display()))
}

/// (one that cannot be written is told: whoever asked for it would take one of that name from before for it)
fn save_png(path: &std::path::Path, img: &egui::ColorImage) {
    write_png(path, img).unwrap_or_else(|e| eprintln!("error: {e}"));
}

/// Hangul for the Korean UI and HUD: the system font (egui's own fonts have none).
fn style(ctx: &egui::Context) {
    own::fonts(ctx, None, "");
    ctx.set_visuals(egui::Visuals::dark());
    ctx.global_style_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles.insert(Body, FontId::proportional(14.0));
        s.text_styles.insert(Button, FontId::proportional(13.0));
        s.text_styles.insert(Small, FontId::proportional(11.0));
        s.text_styles.insert(Monospace, FontId::monospace(13.0));
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.extreme_bg_color = BG;
        v.widgets.inactive.weak_bg_fill = LINE_SOFT;
        v.widgets.inactive.corner_radius = CornerRadius::same(8);
        v.widgets.hovered.weak_bg_fill = CHIP;
        v.window_fill = BG;
        v.widgets.hovered.corner_radius = CornerRadius::same(8);
        v.widgets.active.corner_radius = CornerRadius::same(8);
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.selection.bg_fill = FOCUS;
    });
}

pub fn run(args: Args, make: MakeBackend) {
    let fail = |e: String| -> ! {
        if args.exported {
            // (a player sees no terminal: a message box, unless the run is a scripted one)
            crate::fail_export(&e, args.screenshot.is_some() || args.inputs.is_some());
        }
        eprintln!("error: {e}");
        std::process::exit(2)
    };
    if args.devtool {
        return run_tools(args);
    }
    let mut play = make().and_then(|be| Play::load(args.clone(), be)).unwrap_or_else(|e| fail(e));
    let mut sound_note = None;
    if !args.mute && args.screenshot.is_none() && args.inputs.is_none() {
        match crate::audio::Audio::open() {
            Ok(mut a) => {
                let dir = look_path(&args).parent().map(PathBuf::from).unwrap_or_default();
                let errs = a.set_look(&play.look, &dir);
                play.tex_errors.borrow_mut().extend(errs.into_iter().map(|e| crate::say!("소리 파일 오류: {e}", "Sound file error: {e}")));
                play.audio = Some(a);
            }
            Err(e) => sound_note = Some(crate::say!("소리 없음: {e}", "No sound: {e}")),
        }
    }
    let title = play.look.export.name.clone().filter(|_| args.exported).unwrap_or_else(|| if play.look.title.is_empty() { play.s.game.clone() } else { play.look.title.clone() });
    let control = match &args.control {
        // (tests and screenshots: the launcher's lines from a file)
        Some(p) => {
            let (tx, rx) = std::sync::mpsc::channel();
            let text = std::fs::read_to_string(p).unwrap_or_else(|e| fail(format!("{}: {e}", p.display())));
            for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
                let _ = tx.send(v);
            }
            Some(rx)
        }
        None if args.live => Some(control_lines()),
        None => None,
    };
    let mut app = App::new(play, make, control);
    crate::trace::note(json!({"t": "start", "game": app.play.s.game, "level": app.play.s.level_name, "exported": args.exported}));
    app.settings_load();
    match (&args.menu, &app.play.look.start_menu) {
        (Some(m), _) if m == "keys" => app.open_keys(),
        // (a picture without the menu would pass for the game without it)
        (Some(m), _) if args.screenshot.is_some() && !app.play.look.menus.contains_key(m) => {
            let there = app.play.look.menus.keys().cloned().collect::<Vec<_>>().join(", ");
            let there = if there.is_empty() { crate::lang::t("없음", "none") } else { &there };
            fail(crate::say!("--menu {m}: look.json에 그런 메뉴가 없습니다 (있는 것: {there})\n그림을 만들지 않았습니다", "--menu {m}: look.json has no such menu (it has: {there})\nno picture was made"))
        }
        (Some(m), _) => app.open_menu(&m.clone()),
        (None, Some(m)) if !args.skip_menu && args.screenshot.is_none() && args.inputs.is_none() => app.open_menu(&m.clone()),
        _ => {}
    }
    if args.screenshot.is_none() && args.inputs.is_none() {
        app.pads = crate::pad::Pads::open().0; // no pads, or no support for them here: none
    }
    if let Some(n) = sound_note {
        app.notice(n);
    }
    if let Some(d) = app.detail {
        app.open_look(d); // (look.json tools.open: the tab that has it)
    }
    if app.play.args.replay.is_some() {
        if let Some(m) = app.play.s.mismatch {
            eprintln!("replay: the states differ from the report's from tick {m}");
        }
        match app.play.args.look_at.filter(|_| args.screenshot.is_some()) {
            Some(t) => app.look_for_picture(t).unwrap_or_else(|e| fail(e)),
            None => app.look(app.play.args.look_at.unwrap_or(i64::MIN / 2)),
        }
        app.open_look(Detail::Entities);
    }
    // the game window is the same with the developer tools as without: as the exported game opens
    let size = args.window.unwrap_or(app.play.look.screen.size);
    let mut vp = egui::ViewportBuilder::default().with_title(title).with_inner_size(size).with_resizable(true)
        .with_min_inner_size([160.0, 90.0]);
    if app.starts_fullscreen() && args.screenshot.is_none() {
        vp = vp.with_fullscreen(true);
    }
    if args.screenshot.is_some() {
        vp = vp.with_active(false); // (it makes its picture and is gone: the game being played keeps the keyboard)
    }
    if let Some(icon) = player::icon(&args, &app.play.look) {
        vp = vp.with_icon(Arc::new(icon));
    }
    let (exported, quiet) = (app.play.args.exported, app.play.args.screenshot.is_some() || app.play.args.inputs.is_some());
    let options = eframe::NativeOptions {
        viewport: vp,
        wgpu_options: gpu::options(),
        // (a game may have Control held to sneak and C, X or V to do something: they are its keys.
        // The one text box of this window asks for the clipboard itself, player.rs)
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let lost = app.shot_lost.clone();
    let r = eframe::run_native("dive_play", options, Box::new(move |cc| {
        style(&cc.egui_ctx);
        if app.play.args.screenshot.is_some() {
            cc.egui_ctx.add_plugin(NoHands);
        }
        Ok(Box::new(app))
    }));
    if let Err(e) = r {
        if exported {
            // (no graphics this window can use, most likely: a player must be told)
            crate::fail_export(&crate::say!("게임 창을 열지 못했습니다.\n\n{e}", "The game's window could not be opened.\n\n{e}"), quiet);
        }
        eprintln!("error: {e}");
        std::process::exit(1);
    }
    let lost = lost.lock().unwrap().take();
    if let Some(e) = lost {
        fail(format!("--screenshot {e}\nno picture was made")); // (one of that name from before would pass for it)
    }
}
