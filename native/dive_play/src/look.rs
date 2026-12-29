//! A game's look (games/<name>/look.json): how the window draws it, its HUD, messages, event
//! effects, the developer tools' contents and which keys send which commands. Data only: the
//! window is the fixed frame, this file is the content, so a new game (or the AI) changes all of it
//! without client code. It never reaches the rules: the window reads snapshots and sends the same
//! commands the AI does. The full reference with examples is docs/look_json.md; values that bind
//! to the game's state use the small language in expr.rs (paths, conditions, {templates}).
//!
//! {
//!   "title", "background",
//!   "tile_px": 16, "scale": 2,     game pixels per tile, screen pixels per game pixel
//!   "screen":   {"size": [960, 540], "pixel_perfect"}   the game area; the window scales it, same shape
//!   "view":     {"unit_px", "follow", "bounds", "border"}          camera and units
//!   "tiles":    {"#": {"color"}}                                    tile games: map characters
//!   "kinds":    {"enemy": {"shape", "color", "sprite", "x", "y", "w", "h", "r", "anchor", "layer",
//!                          "outline", "dir", "states": [{"if", "color", "tint", "hide"}], "bar", "label"}}
//!               sprite: {"image", "frame": [w, h], "frames", "fps", "anims": [{"if", "frames", "fps"}], "flip_x",
//!                         "smooth", "fit": "box", "size": [w, h]}
//!   "hud":      ["hp", ...] (old form) or [{"slot", "text" | "bar", "if", "of", "color", "size"}]
//!   "overlays": [{"if", "text", "sub", "color", "dim"}]           first match shows (default: 클리어!)
//!   "events":   {"enemy_killed": {"text", "color", "at", "secs", "size", "flash", "shake"}}
//!   "tools":    {"watch": [{"label", "text"}], "fields": {"kind": [...]}, "hide_events": [...], "open": "watch", "suggest": [...],
//!                "tune": [...], "tabs": [{"name", "parts": [{"part": ...}]}] (tooltabs.rs)}
//!   "input":    {"axes": [...], "buttons": [...]}
//! }
//! Unknown keys are refused (a typo is reported at once; the window keeps the previous look).

use crate::expr::{Color, Cond, Num, Template};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Look {
    /// look.json itself, as this was read from it
    #[serde(skip)]
    pub text: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "d_tile_px")]
    pub tile_px: f32,
    #[serde(default = "d_scale")]
    pub scale: f32,
    #[serde(default = "d_bg")]
    pub background: Color,
    #[serde(default)]
    pub screen: Screen,
    #[serde(default)]
    pub view: View,
    #[serde(default)]
    pub tiles: BTreeMap<String, Paint>,
    #[serde(default)]
    pub kinds: BTreeMap<String, KindLook>,
    #[serde(default)]
    pub hud: Hud,
    #[serde(default = "d_overlays")]
    pub overlays: Vec<Overlay>,
    #[serde(default)]
    pub events: BTreeMap<String, EventFx>,
    /// named sound effects for the built-in synthesizer (synth.rs), played by events' "sound"
    #[serde(default)]
    pub sounds: BTreeMap<String, crate::synth::Sound>,
    /// background music for the synthesizer
    pub music: Option<crate::synth::Music>,
    #[serde(default)]
    pub tools: Tools,
    #[serde(default)]
    pub window_keys: WindowKeys,
    #[serde(default)]
    pub input: InputMap,
    #[serde(default)]
    pub menus: BTreeMap<String, Menu>,
    /// what only an exported game uses (dive/export.py, docs/dev/exporting.md)
    #[serde(default)]
    pub export: Export,
    /// the window's own words a player reads (`TEXTS`: the key screen, the report box), in the
    /// game's language
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    /// the menu shown when the game starts
    pub start_menu: Option<String>,
    /// the menu Esc opens, and a gamepad's Start where the game does not use it; without one Esc
    /// closes the window
    pub pause_menu: Option<String>,
    #[serde(default)]
    pub auto_menus: Vec<AutoMenu>,
    /// what the look is held to; the window says what strays from it
    #[serde(default)]
    pub style: crate::style::Style,
    /// the game's own font for its text (a .ttf or .otf in the game folder)
    pub font: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Paint {
    #[serde(default = "d_grey")]
    pub color: Color,
    /// drawn instead of the colour (the colour stays while the image is missing)
    pub sprite: Option<Sprite>,
    /// tiles only: the picture where the same tile is right above (earth under the grassy top)
    pub under: Option<Sprite>,
}

/// The window's own words a player reads, by id, as they are unless look.json "texts" says otherwise.
/// (id, in Korean, in English: `lang`)
pub const TEXTS: [(&str, &str, &str); 12] = [
    ("keys_title", "키 설정", "Keys"),
    ("keys_press", "키를 누르세요…", "Press a key…"),
    ("keys_hint", "↑↓ 고르기 · Enter나 클릭 바꾸기 · Backspace 처음 값 · Esc나 바깥 클릭 돌아가기", "↑↓ choose · Enter or click change · Backspace reset · Esc or a click outside: back"),
    ("report_ask", "무슨 일이 있었나요? 적어서 보내 주시면 그 순간을 그대로 다시 볼 수 있습니다.",
     "What happened? Write it down and send it, and that moment can be played again exactly."),
    ("report_hint", "Enter 저장 · Esc 취소", "Enter save · Esc cancel"),
    ("report_saved", "리포트를 저장했습니다. 아래 파일을 개발자에게 보내 주세요.", "The report is saved. Please send the file below to the developer."),
    ("report_failed", "리포트를 저장하지 못했습니다.", "The report could not be saved."),
    ("report_open", "폴더 열기", "Open folder"),
    ("report_close", "닫기", "Close"),
    ("save_failed", "저장하지 못했습니다", "Could not save"),
    ("load_failed", "저장한 것을 읽지 못했습니다", "The save could not be read"),
    ("refused", "지금은 할 수 없습니다", "That cannot be done now"),
];

/// look.json "export": how the game is when it is exported as one executable for players.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Export {
    /// the executable's and the window's name (default: "title", else the game's name)
    pub name: Option<String>,
    /// the name of the player's data folder: letters, digits, "-" and "_" (default: the game's name)
    pub id: Option<String>,
    /// the level a player starts in (default: the only one there is)
    pub level: Option<String>,
    /// the window's icon, a PNG beside look.json
    pub icon: Option<String>,
    /// start in full screen
    #[serde(default)]
    pub fullscreen: bool,
    /// F12 lets a player file a bug report (a file they send to the developer)
    #[serde(default)]
    pub reports: bool,
}

/// A picture from an image file (PNG) next to look.json: one frame of a sheet of equal frames,
/// numbered left to right, top to bottom. Animations run on game time (60 ticks = 1 s), so a pause
/// holds them and a replay shows the same frames.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Sprite {
    /// path relative to the game folder (where look.json is), e.g. "sprites/player.png"
    pub image: String,
    /// one frame's size in image pixels; default: the whole image
    pub frame: Option<[u32; 2]>,
    /// the frames shown in turn when no anim matches; default [0]
    #[serde(default)]
    pub frames: Vec<u32>,
    /// instead of "frames": a tag of an Aseprite file (its frames, direction and speed)
    pub tag: Option<String>,
    #[serde(default = "d_fps")]
    pub fps: f32,
    /// the first whose condition holds picks the frames (e.g. walking while vx != 0)
    #[serde(default)]
    pub anims: Vec<Anim>,
    /// mirror left-right while this holds (e.g. "fx < 0")
    pub flip_x: Option<Cond>,
    /// smooth scaling for drawn art and photos; default off (pixel art stays sharp)
    #[serde(default)]
    pub smooth: bool,
    /// how big an entity's picture is: its own pixels (default, times scale), "box" (the entity's
    /// box), or "size": [w, h] in game pixels; tiles always fill their cell
    #[serde(default)]
    pub fit: Fit,
    pub size: Option<[f32; 2]>,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    #[default]
    Pixels,
    #[serde(rename = "box")]
    Box,
}

/// The game area: its size in game-screen pixels and how it grows with the window.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    #[serde(default = "d_screen")]
    pub size: [f32; 2],
    /// scale only by whole numbers (2x, 3x) so pixel art keeps even pixels; black bars fill the rest
    #[serde(default)]
    pub pixel_perfect: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Screen { size: d_screen(), pixel_perfect: false }
    }
}

fn d_screen() -> [f32; 2] {
    [960.0, 540.0]
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Anim {
    #[serde(rename = "if")]
    pub cond: Cond,
    #[serde(default)]
    pub frames: Vec<u32>,
    /// instead of "frames": a tag of an Aseprite file
    pub tag: Option<String>,
    pub fps: Option<f32>,
}

/// Camera and units.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// game pixels per entity unit; default tile_px / the game's config "tile" (tile games)
    pub unit_px: Option<f32>,
    /// "controllable" (default: the first controllable entity), "none" (fixed), or a kind
    pub follow: Option<String>,
    /// the world's extent in entity units for the camera: [w, h], [x0, y0, x1, y1] or the name of
    /// a key in the level's meta holding one of those; default: the tile map
    pub bounds: Option<Bounds>,
    /// a line drawn around the bounds
    pub border: Option<Color>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum Bounds {
    Rect(Vec<f64>),
    Meta(String),
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Rect,
    Circle,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    TopLeft,
    Center,
}

/// How one entity kind is drawn. Positions and sizes are numbers or field names (entity units).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct KindLook {
    #[serde(default = "d_grey")]
    pub color: Color,
    #[serde(default)]
    pub shape: Shape,
    #[serde(default = "d_x")]
    pub x: Num,
    #[serde(default = "d_y")]
    pub y: Num,
    #[serde(default = "d_w")]
    pub w: Num,
    #[serde(default = "d_h")]
    pub h: Num,
    /// circle radius (default: half of w)
    pub r: Option<Num>,
    /// where x, y are: default top_left for rect, center for circle
    pub anchor: Option<Anchor>,
    /// draw order: lower first; controllable entities go last within a layer
    #[serde(default)]
    pub layer: i32,
    pub outline: Option<Color>,
    /// a line from the centre along these two fields (facing, aim)
    pub dir: Option<[Num; 2]>,
    /// drawn instead of the shape, in the entity's box
    pub sprite: Option<Sprite>,
    /// later matches win
    #[serde(default)]
    pub states: Vec<State>,
    pub bar: Option<Bar>,
    pub label: Option<Template>,
    /// never drawn: something that is nowhere (a deck, a timer, a place where others appear)
    #[serde(default)]
    pub hide: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct State {
    #[serde(rename = "if")]
    pub cond: Cond,
    pub color: Option<Color>,
    /// multiplies a sprite's colours ("#ffffff80": half transparent)
    pub tint: Option<Color>,
    #[serde(default)]
    pub hide: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Bar {
    pub value: Num,
    pub max: Num,
    #[serde(default = "d_bar")]
    pub color: Color,
    #[serde(default = "d_bar_back")]
    pub back: Color,
    /// screen pixels; default: the entity's width (HUD: 160)
    pub width: Option<f32>,
    #[serde(default = "d_bar_h")]
    pub height: f32,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    TopLeft,
    #[serde(alias = "top_center")]
    Top,
    TopRight,
    #[serde(alias = "center_left")]
    Left,
    Center,
    #[serde(alias = "center_right")]
    Right,
    BottomLeft,
    #[serde(alias = "bottom_center")]
    Bottom,
    BottomRight,
}

/// One HUD widget: a text or a bar in one of 9 slots; widgets of a slot stack in file order.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    #[serde(default = "d_slot")]
    pub slot: Slot,
    pub text: Option<Template>,
    pub bar: Option<Bar>,
    /// a row of small shapes, one per point (hearts for lives, ...)
    pub icons: Option<Icons>,
    /// a rounded panel of this colour behind the widget
    pub panel: Option<Color>,
    #[serde(rename = "if")]
    pub cond: Option<Cond>,
    /// whose fields; default: the player's
    pub of: Option<Of>,
    #[serde(default = "d_white")]
    pub color: Color,
    #[serde(default = "d_hud_size")]
    pub size: f32,
}

/// Whose fields a line shows: the first living entity of a kind (`"boss"`), the first of them that
/// fits (`{"kind": "paddle", "if": "side == 2"}`: two players of one kind), the entity with this id
/// (`2`), or, in the developer tools, the one chosen there (`"$selected"`).
#[derive(Deserialize, Clone, Debug)]
#[serde(try_from = "Value")]
pub enum Of {
    Id(i64),
    Kind(String, Option<Cond>),
    Selected,
}

impl TryFrom<Value> for Of {
    type Error = String;
    fn try_from(v: Value) -> Result<Of, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Def {
            kind: String,
            #[serde(rename = "if")]
            cond: Option<Cond>,
        }
        match v {
            Value::Number(n) if n.is_i64() => Ok(Of::Id(n.as_i64().unwrap_or(0))),
            Value::String(s) if s == "$selected" => Ok(Of::Selected),
            Value::String(s) => Ok(Of::Kind(s, None)),
            v @ Value::Object(_) => serde_json::from_value::<Def>(v).map(|d| Of::Kind(d.kind, d.cond)).map_err(|e| format!("of: {e}")),
            v => Err(format!("of: {v} is not a kind, an entity's id or {{\"kind\": ..., \"if\": ...}}")),
        }
    }
}

/// A row of shapes: `count` filled ones, then empty ones up to `max` (when given).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Icons {
    pub count: Num,
    pub max: Option<Num>,
    #[serde(default)]
    pub shape: IconShape,
    #[serde(default = "d_icon_color")]
    pub color: Color,
    #[serde(default = "d_bar_back")]
    pub empty: Color,
    /// game-screen pixels
    #[serde(default = "d_icon_size")]
    pub size: f32,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum IconShape {
    #[default]
    Heart,
    Circle,
    Square,
    Diamond,
    Star,
}

fn d_icon_color() -> Color {
    Color::rgb(240, 90, 120)
}
fn d_icon_size() -> f32 {
    16.0
}

/// A menu: a title and a list of choices over the (paused) game. Up/Down and Enter, the mouse,
/// or a gamepad pick one. look.json names which menu opens at the start ("start_menu"), which
/// Esc opens ("pause_menu"), and which open when something becomes true ("auto_menus").
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    pub title: Option<Template>,
    pub sub: Option<Template>,
    pub items: Vec<MenuItem>,
    #[serde(default = "d_banner")]
    pub color: Color,
    /// what covers the game behind the menu
    #[serde(default = "d_menu_back")]
    pub background: Color,
}

fn d_menu_back() -> Color {
    Color([2, 6, 23, 200])
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MenuItem {
    pub text: Template,
    /// what choosing it does: "resume", "restart", "save", "save:SLOT", "load", "load:SLOT",
    /// "quit", "menu:NAME", "level:NAME", or {"command": {...}} (a command of the game; the menu
    /// then closes)
    #[serde(rename = "do")]
    pub action: Value,
    /// shown only while this holds
    #[serde(rename = "if")]
    pub cond: Option<Cond>,
    /// true: shown only when there is a save (the one a load names, any for another item); false: only when there is none
    pub if_saved: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Resume,
    Restart,
    Save(String),
    Load(String),
    Quit,
    /// the window's own screen where a player gives the game's actions other keys
    Keys,
    Menu(String),
    Level(String),
    Command(Value),
    /// full screen on and off (the choice stays for the next time)
    Fullscreen,
    /// the sound's volume: left and right change it (it stays for the next time)
    Volume,
}

/// A file named by look.json or by a game's draw code stays inside the game folder: relative,
/// with no "..", no root, no drive ("/x", "\\x" and "C:x" are not absolute on Windows, yet joining
/// them leaves the folder).
pub fn inside_folder(path: &str) -> bool {
    use std::path::Component;
    !path.is_empty() && !path.contains(':') && !path.starts_with(['/', '\\'])
        && std::path::Path::new(path).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// A save slot or a level name: what a file can be called on every system, and nothing that leaves its
/// folder. Letters of any language; a space or a dot only inside it. (`level_name` in dive/export.py
/// says the same.)
pub fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 100 && !s.chars().any(|c| c.is_control() || r#"/\:*?"<>|"#.contains(c))
        && !s.starts_with([' ', '.']) && !s.ends_with([' ', '.'])
}

impl MenuItem {
    pub fn action(&self) -> Result<Action, String> {
        if let Some(c) = self.action.get("command") {
            return if c["type"].is_string() { Ok(Action::Command(c.clone())) } else { Err("\"command\" needs a \"type\"".into()) };
        }
        let s = self.action.as_str().ok_or("\"do\" is a text such as \"resume\", or {\"command\": {...}}")?;
        let (head, arg) = s.split_once(':').map(|(a, b)| (a, Some(b))).unwrap_or((s, None));
        let named = |d: Option<&str>| -> Result<String, String> {
            match arg.or(d) {
                Some(a) if plain_name(a) => Ok(a.to_string()),
                _ => Err(format!("{s:?}: needs a name of letters, digits, _ or - (a space or a dot only inside it)")),
            }
        };
        Ok(match (head, arg) {
            ("resume", None) => Action::Resume,
            ("restart", None) => Action::Restart,
            ("quit", None) => Action::Quit,
            ("keys", None) => Action::Keys,
            ("fullscreen", None) => Action::Fullscreen,
            ("volume", None) => Action::Volume,
            ("save", _) => Action::Save(named(Some("save"))?),
            ("load", _) => Action::Load(named(Some("save"))?),
            ("menu", Some(_)) => Action::Menu(named(None)?),
            ("level", Some(_)) => Action::Level(named(None)?),
            _ => return Err(format!("unknown \"do\" {s:?} (resume, restart, save, load, keys, fullscreen, volume, quit, menu:NAME, level:NAME)")),
        })
    }
}

/// Opens `menu` when `cond` becomes true (a clear screen, a game over screen).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct AutoMenu {
    #[serde(rename = "if")]
    pub cond: Cond,
    pub menu: String,
}

/// The HUD. The old form, a list of field names, is one line at the top left ("hp 3   gems 2").
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(try_from = "Vec<Value>")]
pub struct Hud(pub Vec<Widget>);

impl TryFrom<Vec<Value>> for Hud {
    type Error = String;
    fn try_from(items: Vec<Value>) -> Result<Hud, String> {
        let mut names = Vec::new();
        let mut out = Vec::new();
        for (i, v) in items.into_iter().enumerate() {
            match v {
                Value::String(s) => names.push(s),
                v => out.push(serde_json::from_value::<Widget>(v).map_err(|e| format!("hud[{i}]: {e}"))?),
            }
        }
        if !names.is_empty() {
            let text = names.iter().map(|n| format!("{n} {{{n}}}")).collect::<Vec<_>>().join("   ");
            let t = Template::parse(&text).map_err(|e| format!("hud: {e}"))?;
            out.insert(0, Widget { slot: Slot::TopLeft, text: Some(t), bar: None, icons: None, panel: None, cond: None, of: None,
                                   color: d_white(), size: d_hud_size() });
        }
        for (i, w) in out.iter().enumerate() {
            if w.text.is_none() && w.bar.is_none() && w.icons.is_none() {
                return Err(format!("hud[{i}]: needs \"text\", \"bar\" or \"icons\""));
            }
            if w.bar.is_some() && w.icons.is_some() {
                return Err(format!("hud[{i}]: \"bar\" or \"icons\", not both"));
            }
            if w.icons.as_ref().is_some_and(|ic| !(4.0..=128.0).contains(&ic.size)) {
                return Err(format!("hud[{i}]: icons size must be 4 to 128"));
            }
        }
        Ok(Hud(out))
    }
}

/// A message over the game while its condition holds (the first that matches).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    #[serde(rename = "if")]
    pub cond: Cond,
    pub text: Template,
    pub sub: Option<Template>,
    #[serde(default = "d_banner")]
    pub color: Color,
    /// darken the game behind it
    #[serde(default)]
    pub dim: bool,
}

/// What an event shows for a moment: a text (rising at the event's place, or in a HUD slot) and/or
/// a flash of the whole screen. Templates see the event's fields.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct EventFx {
    pub text: Option<Template>,
    #[serde(default = "d_white")]
    pub color: Color,
    /// "entity" (default: the event's x, y fields or its entity's centre) or a HUD slot name
    #[serde(default)]
    pub at: FxAt,
    #[serde(default = "d_secs")]
    pub secs: f32,
    #[serde(default = "d_fx_size")]
    pub size: f32,
    pub flash: Option<Color>,
    /// shake the camera by up to this many screen pixels, calming down over secs
    pub shake: Option<f32>,
    /// a name from "sounds" to play
    pub sound: Option<String>,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(try_from = "String")]
pub enum FxAt {
    #[default]
    Entity,
    Slot(Slot),
}

impl TryFrom<String> for FxAt {
    type Error = String;
    fn try_from(s: String) -> Result<FxAt, String> {
        if s == "entity" {
            return Ok(FxAt::Entity);
        }
        serde_json::from_value::<Slot>(Value::String(s.clone())).map(FxAt::Slot)
            .map_err(|_| format!("at {s:?}: \"entity\" or a HUD slot (top_left, top, top_right, left, center, right, bottom_left, bottom, bottom_right)"))
    }
}

/// The window's own keys (look.json "window_keys"). A name of null turns that key off. A key the
/// game uses itself (in `input`, or chosen by the player on the key screen) is the game's: the
/// window's use of it is off without a word here.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WindowKeys {
    /// file a bug report (default F12)
    #[serde(default = "WindowKeys::f12")]
    pub report: Option<String>,
    /// open the pause menu; without one, close the window (default Escape)
    #[serde(default = "WindowKeys::escape")]
    pub pause_menu: Option<String>,
    /// start the level again (default R)
    #[serde(default = "WindowKeys::r")]
    pub restart: Option<String>,
    /// hold the game (default P)
    #[serde(default = "WindowKeys::p")]
    pub pause: Option<String>,
    /// full screen on and off (default F11; Alt+Enter too)
    #[serde(default = "WindowKeys::f11")]
    pub fullscreen: Option<String>,
    /// with the developer tools: stop the game and look one tick back (default LeftBracket)
    #[serde(default = "WindowKeys::bracket")]
    pub look_back: Option<String>,
}

impl Default for WindowKeys {
    fn default() -> Self {
        WindowKeys { report: Self::f12(), pause_menu: Self::escape(), restart: Self::r(), pause: Self::p(), fullscreen: Self::f11(), look_back: Self::bracket() }
    }
}

impl WindowKeys {
    fn f12() -> Option<String> { Some("F12".into()) }
    fn escape() -> Option<String> { Some("Escape".into()) }
    fn r() -> Option<String> { Some("R".into()) }
    fn p() -> Option<String> { Some("P".into()) }
    fn f11() -> Option<String> { Some("F11".into()) }
    fn bracket() -> Option<String> { Some("LeftBracket".into()) }

    pub fn all(&self) -> [&Option<String>; 6] {
        [&self.report, &self.pause_menu, &self.restart, &self.pause, &self.fullscreen, &self.look_back]
    }

    /// The key that does this for the window now, if any: not one the game uses (`game_keys`),
    /// and not one that types while the game takes typed text.
    pub fn active<'a>(key: &'a Option<String>, game_keys: &[String], text_input: bool) -> Option<&'a str> {
        let k = key.as_deref()?;
        let types = k.chars().count() == 1 || matches!(k, "Space" | "Enter" | "Backspace" | "Minus" | "Equals" | "LeftBracket" | "RightBracket"
            | "Backslash" | "Semicolon" | "Quote" | "Comma" | "Period" | "Slash" | "Backtick");
        (!game_keys.iter().any(|g| g == k) && !(text_input && types)).then_some(k)
    }
}

/// The developer window's game-specific contents.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    /// lines under the tick: label and a template
    #[serde(default)]
    pub watch: Vec<Watch>,
    /// fields the entity inspector shows first, per kind (the rest follow, dimmed)
    #[serde(default)]
    pub fields: BTreeMap<String, Vec<String>>,
    /// event types left out of the event list
    #[serde(default)]
    pub hide_events: Vec<String>,
    /// the part open when the developer window starts (the talk with the AI otherwise)
    #[serde(default)]
    pub open: Option<Detail>,
    /// example requests shown while the conversation is empty; a click puts one in the prompt
    #[serde(default)]
    pub suggest: Vec<String>,
    /// what the game's maker may set freely: controls in the "조정" panel
    #[serde(default)]
    pub tune: Vec<Tune>,
    /// the game's own tabs under "도구", each a list of parts (tooltabs.rs). None: the four
    /// ready-made ones (상태, 엔티티, 이벤트, 조정)
    #[serde(default)]
    pub tabs: Option<Value>,
    /// `tabs` as the window uses it (what could not be read is in it as its error)
    #[serde(skip)]
    pub made: std::sync::Arc<Vec<crate::tooltabs::ToolTab>>,
}

/// One value the maker may set: a slider (a number), a switch (true or false) or a few buttons
/// ("choices"). The window sends {"type": command, "key", "value"} to the rules.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Tune {
    pub label: String,
    pub key: String,
    #[serde(default = "d_tune")]
    pub command: String,
    /// the value the rules start with
    pub value: Value,
    #[serde(default)]
    pub min: f64,
    #[serde(default = "d_one")]
    pub max: f64,
    pub step: Option<f64>,
    #[serde(default)]
    pub choices: Vec<String>,
    pub note: Option<String>,
}

fn d_tune() -> String {
    "tune".into()
}

fn d_one() -> f64 {
    1.0
}

/// The developer window's looks at the game: one open at a time.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    Watch,
    Entities,
    Events,
    Reports,
    Review,
    Tune,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Watch {
    pub label: String,
    pub text: Template,
    /// whose fields; default: the player's
    pub of: Option<Of>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct InputMap {
    #[serde(default)]
    pub axes: Vec<Axis>,
    #[serde(default)]
    pub buttons: Vec<Button>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub command: String,
    pub field: String,
    /// what else the command always carries: {"player": 2} for the second player
    #[serde(default)]
    pub with: Map<String, Value>,
    pub neg: Vec<String>,
    pub pos: Vec<String>,
    /// what the two directions are called on the key screen, e.g. ["왼쪽", "오른쪽"]
    pub labels: Option<[String; 2]>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub command: String,
    /// the field that is true while a key is held; without one the command is sent once each time
    /// a key goes down (a card played, a turn ended)
    pub field: Option<String>,
    /// what else the command always carries: {"player": 2}, {"slot": 3}
    #[serde(default)]
    pub with: Map<String, Value>,
    pub keys: Vec<String>,
    /// what it is called on the key screen, e.g. "점프"
    pub label: Option<String>,
}

/// One thing a player can give keys to: an axis direction or a button.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot_ {
    /// "move.dir-", "move.dir+", "jump.pressed": the name in keys.json
    pub id: String,
    pub label: String,
    pub keys: Vec<String>,
}

/// A command and what it always carries, as one name: "move", "move[entity=2]".
fn who(command: &str, with: &Map<String, Value>) -> String {
    if with.is_empty() {
        return command.to_string();
    }
    let with: Vec<String> = with.iter().map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect();
    format!("{command}[{}]", with.join(","))
}

impl Axis {
    /// "move.dx": the name of the thing it sets, once in a map
    fn id(&self) -> String {
        format!("{}.{}", who(&self.command, &self.with), self.field)
    }
}

impl Button {
    fn id(&self) -> String {
        match &self.field {
            Some(f) => format!("{}.{f}", who(&self.command, &self.with)),
            None => who(&self.command, &self.with),
        }
    }
}

impl InputMap {
    /// What cannot work: one thing set by two entries (only the last would count), or by a
    /// constant and a key.
    fn check(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        let entries = self.axes.iter().map(|a| (a.id(), Some(&a.field), &a.with)).chain(self.buttons.iter().map(|b| (b.id(), b.field.as_ref(), &b.with)));
        for (id, field, with) in entries {
            if with.contains_key("type") || field.is_some_and(|f| f == "type" || with.contains_key(f)) {
                return Err(format!("look.json: input: {id}: \"with\" holds the command's other fields, not \"type\" or the field the keys set"));
            }
            if !seen.insert(id.clone()) {
                return Err(format!("look.json: input: {id} is there twice: put all its keys in one entry"));
            }
        }
        Ok(())
    }

    pub fn slots(&self) -> Vec<Slot_> {
        let mut out = Vec::new();
        for a in &self.axes {
            let name = |i: usize, sign: &str| a.labels.as_ref().map(|l| l[i].clone()).unwrap_or_else(|| format!("{} {} {sign}", who(&a.command, &a.with), a.field));
            out.push(Slot_ { id: format!("{}-", a.id()), label: name(0, "-"), keys: a.neg.clone() });
            out.push(Slot_ { id: format!("{}+", a.id()), label: name(1, "+"), keys: a.pos.clone() });
        }
        for b in &self.buttons {
            out.push(Slot_ { id: b.id(), label: b.label.clone().unwrap_or_else(|| who(&b.command, &b.with)), keys: b.keys.clone() });
        }
        out
    }

    /// The map with a player's own keys (keys.json: slot id -> keys) in place of look.json's.
    /// Unknown ids and empty lists change nothing.
    pub fn remapped(&self, user: &BTreeMap<String, Vec<String>>) -> InputMap {
        let mut m = self.clone();
        let pick = |id: String, keys: &mut Vec<String>| {
            if let Some(k) = user.get(&id).filter(|k| !k.is_empty()) {
                *keys = k.clone();
            }
        };
        for a in &mut m.axes {
            pick(format!("{}-", a.id()), &mut a.neg);
            pick(format!("{}+", a.id()), &mut a.pos);
        }
        for b in &mut m.buttons {
            pick(b.id(), &mut b.keys);
        }
        m
    }
}

fn d_tile_px() -> f32 {
    16.0
}
fn d_scale() -> f32 {
    2.0
}
fn d_bg() -> Color {
    Color::rgb(0x18, 0x1a, 0x22)
}
fn d_grey() -> Color {
    Color::rgb(128, 128, 128)
}
fn d_white() -> Color {
    Color::rgb(255, 255, 255)
}
fn d_banner() -> Color {
    Color::rgb(255, 220, 90)
}
fn d_bar() -> Color {
    Color::rgb(240, 90, 120)
}
fn d_bar_back() -> Color {
    Color([0, 0, 0, 160])
}
fn d_bar_h() -> f32 {
    4.0
}
fn d_slot() -> Slot {
    Slot::TopLeft
}
fn d_hud_size() -> f32 {
    18.0
}
fn d_fps() -> f32 {
    8.0
}
fn d_secs() -> f32 {
    0.8
}
fn d_fx_size() -> f32 {
    16.0
}
fn d_x() -> Num {
    Num::field("x")
}
fn d_y() -> Num {
    Num::field("y")
}
fn d_w() -> Num {
    Num::field("w")
}
fn d_h() -> Num {
    Num::field("h")
}
fn d_overlays() -> Vec<Overlay> {
    // (the engine's own `completed`: not a game's count of levels completed, not a player's own field)
    vec![Overlay { cond: Cond::parse("g.completed == true").unwrap(), text: Template::parse(crate::lang::t("클리어!", "Clear!")).unwrap(), sub: None,
                   color: d_banner(), dim: false }]
}

/// A text written in two languages: {"ko": "...", "en": "..."}, these two keys and no other, wherever a
/// text may stand.
fn two(v: &Value) -> Option<(&str, &str)> {
    let o = v.as_object().filter(|o| o.len() == 2)?;
    Some((o.get("ko")?.as_str()?, o.get("en")?.as_str()?))
}

/// Is any text of this look written in two languages?
fn in_two(v: &Value) -> bool {
    two(v).is_some() || match v {
        Value::Array(a) => a.iter().any(in_two),
        Value::Object(o) => o.values().any(in_two),
        _ => false,
    }
}

/// Every text written in two languages becomes the one that is spoken.
fn spoken(v: &mut Value, korean: bool) {
    if let Some((ko, en)) = two(v) {
        *v = Value::String(if korean { ko } else { en }.to_string());
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| spoken(x, korean)),
        Value::Object(o) => o.values_mut().for_each(|x| spoken(x, korean)),
        _ => {}
    }
}

impl Look {
    /// One of the window's own words for the player (`TEXTS`), as this game says it.
    pub fn text(&self, id: &str) -> &str {
        self.texts.get(id).map(String::as_str).or_else(|| TEXTS.iter().find(|t| t.0 == id).map(|t| crate::lang::t(t.1, t.2))).unwrap_or("")
    }

    pub fn parse(text: &str) -> Result<Look, String> {
        // (a look that says nothing in two languages is read as it always was: its errors name the line)
        let said_in_two = text.contains("\"ko\"").then(|| serde_json::from_str::<Value>(text).ok()).flatten().filter(|v| in_two(v));
        let mut look: Look = match said_in_two {
            Some(mut v) => {
                spoken(&mut v, !crate::lang::en());
                serde_json::from_value(v).map_err(|e| format!("look.json: {e}"))?
            }
            None => serde_json::from_str(text).map_err(|e| format!("look.json: {e}"))?,
        };
        look.text = text.to_string();
        if let Some(k) = look.texts.keys().find(|k| !TEXTS.iter().any(|t| t.0 == k.as_str())) {
            return Err(format!("look.json: texts: no text {k:?} ({})", TEXTS.map(|t| t.0).join(", ")));
        }
        if look.export.id.as_ref().is_some_and(|i| i.is_empty() || !i.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))) {
            return Err("look.json: export.id: letters, digits, '-' and '_' only (it names the player's data folder)".into());
        }
        if look.export.icon.as_ref().is_some_and(|i| !inside_folder(i)) {
            return Err("look.json: export.icon must be a path inside the game folder".into());
        }
        for c in look.tiles.keys() {
            if c.chars().count() != 1 {
                return Err(format!("look.json: tile key {c:?} must be one map character"));
            }
        }
        match &look.view.bounds {
            Some(Bounds::Rect(v)) if v.len() != 2 && v.len() != 4 => {
                return Err("look.json: view.bounds must be [w, h] or [x0, y0, x1, y1]".into());
            }
            _ => {}
        }
        let sprites = look.tiles.values().filter_map(|t| t.sprite.as_ref()).chain(look.tiles.values().filter_map(|t| t.under.as_ref())).chain(look.kinds.values().filter_map(|k| k.sprite.as_ref()));
        for s in sprites {
            if s.image.is_empty() || s.frame.is_some_and(|[w, h]| w == 0 || h == 0) || s.fps <= 0.0
                || s.anims.iter().any(|a| (a.frames.is_empty() && a.tag.is_none()) || a.fps.is_some_and(|f| f <= 0.0)) {
                return Err(format!("look.json: sprite {:?}: needs an image, frame sizes above 0, fps above 0, and frames (or a tag) in each anim", s.image));
            }
            if (s.tag.is_some() || s.anims.iter().any(|a| a.tag.is_some())) && !crate::aseprite::is_ase(&s.image) {
                return Err(format!("look.json: sprite {:?}: \"tag\" needs an Aseprite file (.aseprite or .ase)", s.image));
            }
            if s.size.is_some_and(|[w, h]| w <= 0.0 || h <= 0.0) || (s.size.is_some() && s.fit == Fit::Box) {
                return Err(format!("look.json: sprite {:?}: \"size\" must be above 0 and not with \"fit\": \"box\"", s.image));
            }
            if !inside_folder(&s.image) {
                return Err(format!("look.json: sprite image {:?} must be a path inside the game folder", s.image));
            }
        }
        look.input.check()?;
        for (name, snd) in &look.sounds {
            snd.check().map_err(|e| format!("look.json: sounds.{name}: {e}"))?;
        }
        if let Some(m) = &look.music {
            m.check().map_err(|e| format!("look.json: music: {e}"))?;
        }
        for (ev, fx) in &look.events {
            if let Some(n) = fx.sound.as_ref().filter(|n| !look.sounds.contains_key(*n)) {
                return Err(format!("look.json: events.{ev}: sound {n:?} is not in \"sounds\""));
            }
        }
        for (name, m) in &look.menus {
            if m.items.is_empty() || m.items.len() > 12 {
                return Err(format!("look.json: menus.{name}: 1 to 12 items"));
            }
            for (i, it) in m.items.iter().enumerate() {
                match it.action().map_err(|e| format!("look.json: menus.{name}.items[{i}]: {e}"))? {
                    Action::Menu(n) if !look.menus.contains_key(&n) => {
                        return Err(format!("look.json: menus.{name}.items[{i}]: menu {n:?} is not in \"menus\""));
                    }
                    _ => {}
                }
            }
        }
        let named = look.start_menu.iter().chain(&look.pause_menu).chain(look.auto_menus.iter().map(|a| &a.menu));
        if let Some(n) = named.clone().find(|n| !look.menus.contains_key(*n)) {
            return Err(format!("look.json: menu {n:?} is not in \"menus\""));
        }
        if look.hud.0.iter().any(|w| matches!(w.of, Some(Of::Selected))) {
            return Err("look.json: hud: of: \"$selected\" is the entity chosen in the developer tools: a player has none".into());
        }
        for t in look.tools.tune.iter().filter(|t| t.choices.is_empty()) {
            // (a slider cannot stand at it: it would show another number than the game has)
            if t.value.as_f64().is_some_and(|v| !(t.min..=t.max).contains(&v)) {
                return Err(format!("look.json: tools.tune {:?}: \"value\" is {}, and the slider goes from {} to {}: give \"min\" and \"max\" around it",
                                   t.key, t.value, t.min, t.max));
            }
        }
        look.tools.made = std::sync::Arc::new(crate::tooltabs::tabs(look.tools.tabs.as_ref()));
        if look.tools.suggest.len() > 6 || look.tools.suggest.iter().any(|t| t.trim().is_empty() || t.chars().count() > 80) {
            return Err("look.json: tools.suggest: up to 6 lines, each 1 to 80 characters".into());
        }
        if look.screen.size.iter().any(|&v| !(160.0..=4096.0).contains(&v)) {
            return Err("look.json: screen.size must be [width, height], each 160 to 4096".into());
        }
        if look.view.unit_px.is_some_and(|u| u <= 0.0) || look.scale <= 0.0 || look.tile_px <= 0.0 {
            return Err("look.json: unit_px, scale and tile_px must be positive".into());
        }
        Ok(look)
    }
}

/// "#rrggbb" -> (r, g, b) in 0..=255.
pub fn rgb(s: &str) -> Result<(u8, u8, u8), String> {
    let c = Color::parse(s).map_err(|e| format!("look.json: {e}"))?;
    Ok((c.0[0], c.0[1], c.0[2]))
}

/// Turns held keys into commands, sending only changes (like tileplay): the recorded inputs are
/// the same whatever the frame rate.
pub struct InputState {
    map: InputMap,
    /// what each entry (its id) last said
    sent: BTreeMap<String, Value>,
    /// what a key holds and the rules last refused, of each command and what it always carries
    refused: BTreeMap<String, Value>,
}

impl InputState {
    /// Starts as "nothing held": the world's inputs start released, so nothing is sent until a key is.
    pub fn new(map: InputMap) -> Self {
        let sent = map.axes.iter().map(|a| (a.id(), Value::from(0))).chain(map.buttons.iter().map(|b| (b.id(), Value::Bool(false)))).collect();
        InputState { map, sent, refused: BTreeMap::new() }
    }

    /// Forget what was sent: the next `commands` sends every command again (after a load, the
    /// state may hold other values than the keys say).
    pub fn forget(&mut self) {
        self.sent.clear();
    }

    /// Every key name the map uses (the window checks these).
    pub fn keys(&self) -> Vec<String> {
        let mut k: Vec<String> = self.map.axes.iter().flat_map(|a| a.neg.iter().chain(a.pos.iter()).cloned())
            .chain(self.map.buttons.iter().flat_map(|b| b.keys.iter().cloned())).collect();
        k.sort();
        k.dedup();
        k
    }

    /// Commands for this tick given which keys are held and which went down since the last call (only
    /// what changed since then). A key that went down counts as held, let go by now or not: a tap
    /// between two ticks is not lost.
    pub fn commands(&mut self, held: &dyn Fn(&str) -> bool, went: &dyn Fn(&str) -> bool) -> Vec<Value> {
        let any = |keys: &[String]| keys.iter().any(|k| held(k) || went(k));
        // (a button without a field: one of its keys went down, and none was down all the while)
        let press = |keys: &[String]| keys.iter().any(|k| went(k)) && !keys.iter().any(|k| held(k) && !went(k));
        // (the command, what it always carries, the field its keys set, what it is now, its id, pressed)
        let now: Vec<(&str, &Map<String, Value>, Option<&String>, Value, String, bool)> = self.map.axes.iter()
            .map(|a| (a.command.as_str(), &a.with, Some(&a.field), Value::from(any(&a.pos) as i64 - any(&a.neg) as i64), a.id(), false))
            .chain(self.map.buttons.iter().map(|b| {
                let down = if b.field.is_some() { any(&b.keys) } else { b.keys.iter().any(|k| held(k)) };
                (b.command.as_str(), &b.with, b.field.as_ref(), Value::Bool(down), b.id(), press(&b.keys))
            })).collect();
        // one command for all the fields of a name, in the map's order; sent when one of them changed
        let mut out: Vec<(String, Map<String, Value>, bool)> = Vec::new();
        for (command, with, field, v, id, press) in now {
            let was = self.sent.insert(id.clone(), v.clone());
            let name = if field.is_some() { who(command, with) } else { id + "!" };
            let n = out.iter().position(|o| o.0 == name).unwrap_or_else(|| {
                let mut m = with.clone();
                m.insert("type".into(), command.into());
                out.push((name, m, false));
                out.len() - 1
            });
            match field {
                Some(f) => {
                    out[n].2 |= was.as_ref() != Some(&v);
                    out[n].1.insert(f.clone(), v);
                }
                // (or down now and known to be up before: it went down while the game waited. A key held
                // while the game was started or loaded is no press)
                None => out[n].2 = press || (v == Value::Bool(true) && was == Some(Value::Bool(false))),
            }
        }
        out.into_iter().filter(|o| o.2).map(|o| Value::Object(o.1)).collect()
    }

    /// The rules refused `cmd` (one of `commands`): no player just now, say. What keys hold is said
    /// again at the next look, until it is taken; a press has had its moment. True: worth telling (a
    /// key is down, and this is not the same refusal once more).
    pub fn refused(&mut self, cmd: &Value) -> bool {
        let entries = self.map.axes.iter().map(|a| (&a.command, &a.with, Some(&a.field), a.id()))
            .chain(self.map.buttons.iter().map(|b| (&b.command, &b.with, b.field.as_ref(), b.id())));
        let mut down = false;
        // what the command always carries, in the words of the entry that says the most of it
        let mut with: Option<&Map<String, Value>> = None;
        for (_, w, field, id) in entries.filter(|(c, with, ..)| cmd["type"] == c.as_str() && with.iter().all(|(k, v)| cmd[k.as_str()] == *v)) {
            if let Some(f) = field {
                down |= cmd[f.as_str()] != 0 && cmd[f.as_str()] != false;
                self.sent.remove(&id);
                with = with.filter(|most| most.len() >= w.len()).or(Some(w));
            }
        }
        let Some(with) = with else { return true }; // (a press, told each time: it is not tried again)
        // (remembered for each command: with one for all, two of them held would both be news every time)
        let again = self.refused.insert(who(cmd["type"].as_str().unwrap_or(""), with), cmd.clone()).as_ref() == Some(cmd);
        down && !again
    }
}
