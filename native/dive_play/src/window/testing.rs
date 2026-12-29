//! For the tests: the window's state with no window, over the shop of turns (dive_core/tests/shop)
//! and with the tabs a test writes in its look.json. A frame draws the tab shown as the developer
//! window does; the mouse and the keys are the test's. (Both windows at once: far/two.rs.)

use super::*;
use crate::backend::InProc;
use dive_core::{Entity, Game, Globals, JsonScene, World};
pub(super) use shop::Shop;
use shop::{Door, Table, W};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

#[path = "../../../dive_core/tests/shop/mod.rs"]
mod shop;

/// The shop rebuilt with three commands more: {"type": "dev_gold", "n": a whole number, "by": the last
/// tick it may come in} and {"type": "dev_shut", "id"} (that door is gone), which are the maker's own,
/// and {"type": "tune", "key", "value": a number}, the weight.
pub(super) struct Rebuilt;

/// A level may say "doors": false. (The shop as it was does not know that and has one all the same.)
fn no_doors(w: &W) -> bool {
    w.scene.meta.get("doors") == Some(&json!(false))
}

impl Game for Rebuilt {
    type E = Door;
    type G = Table;
    type Scene = JsonScene;
    const NAME: &'static str = "shop";
    const DEV_COMMANDS: &'static [&'static str] = &["dev_gold", "dev_shut"];
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Shop::scene(text, name) }
    fn new_globals() -> Table { Shop::new_globals() }
    fn populate(w: &mut W) -> Result<(), String> {
        Shop::populate(w)?;
        if no_doors(w) {
            w.despawn(1);
        }
        Ok(())
    }
    /// (where there are to be none, a state that has one cannot be read: the play starts over)
    fn after_load(w: &mut W) {
        assert!(!no_doors(w) || w.ents.iter().flatten().next().is_none(), "a door");
    }
    fn describe() -> Value {
        let mut d = Shop::describe();
        let all = d["commands"].as_array_mut().unwrap();
        all.push(json!({"type": "dev_gold", "fields": [["n", "int"]], "doc": "developer tools: gold"}));
        all.push(json!({"type": "dev_shut", "fields": [["id", "int"]], "doc": "developer tools: a door is gone"}));
        all.push(json!({"type": "tune", "fields": [["key", "str"], ["value", "float"]], "doc": "a value its maker sets"}));
        d
    }
    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        match cmd["type"].as_str() {
            Some("dev_gold") if cmd["by"].as_i64().is_some_and(|t| w.tick > t) => Err("too late".into()),
            Some("dev_gold") if cmd["n"].is_i64() => Ok(()),
            Some("dev_gold") => Err(format!("n: a whole number, not {}", cmd["n"])),
            Some("dev_shut") => cmd["id"].as_i64().and_then(|id| w.get(id)).map(|_| ()).ok_or_else(|| format!("no door {}", cmd["id"])),
            Some("tune") if cmd["value"].is_number() => Ok(()),
            _ => Shop::validate(w, cmd),
        }
    }
    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some("dev_gold") => w.g.gold = cmd["n"].as_i64().unwrap(),
            Some("dev_shut") => w.despawn(cmd["id"].as_i64().unwrap()),
            Some("tune") => w.g.weight = cmd["value"].as_f64().unwrap(),
            _ => Shop::command(w, cmd),
        }
    }
    fn systems(w: &mut W) { Shop::systems(w) }
    /// A tool screen shows a white box as wide as there is gold, and wider by the level's "wide".
    /// "broken" cannot be drawn, "odd" has a line that is nowhere, "shaded" a shader.
    fn tool_draw(w: &W, t: &dive_core::Tool, c: &mut dive_core::Canvas) {
        assert!(t.name != "broken", "the maker's own mistake");
        let more = w.scene.meta.get("wide").and_then(Value::as_i64).unwrap_or(0);
        c.rect(0.0, 0.0, (w.g.gold + more) as f64, 10.0, "#ffffff");
        if t.name == "odd" {
            c.text(f64::NAN, 0.0, "a", 8.0, "#ffffff");
        }
        if t.name == "shaded" {
            c.shader("dim", "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv); }");
        }
    }
    /// A tool screen's code says what it was told: `look` at the first letter of a key that went down, at
    /// 1000 * x + y for a press, at -1 for a wheel turned down. The right button chooses the first door.
    /// "deaf" fails at a press. "drags" says 1, 2 and 3 for a press, and 4 where it is let go.
    fn tool_input(_: &W, t: &dive_core::Tool) -> Vec<Value> {
        assert!(t.name != "deaf", "the maker's other mistake");
        let look = |at: i64| json!({"type": "look", "at": at});
        if let Some(m) = t.input.mouse.as_ref().filter(|_| t.name == "drags") {
            let says: &[i64] = if m.left.pressed { &[1, 2, 3] } else if m.left.released { &[4] } else { &[] };
            return says.iter().map(|n| look(*n)).collect();
        }
        let mut all: Vec<Value> = t.input.keys_pressed.iter().map(|k| look(k.as_bytes()[0] as i64)).collect();
        if let Some(m) = &t.input.mouse {
            all.extend(m.left.pressed.then(|| look(1000 * m.x.round() as i64 + m.y.round() as i64)));
            all.extend(m.right.pressed.then(|| dive_core::Tool::select(1)));
            all.extend((m.wheel < 0.0).then(|| look(-1)));
        }
        all
    }
}

/// A game that is its level: {"entities": [...], and its globals}, as they are written. One of the kind
/// "hero" is the player, and of the kind "star" there may be many. It takes commands in its own pause.
pub(super) struct Stage;

#[derive(Clone)]
pub(super) struct Thing {
    id: i64,
    kind: &'static str,
    alive: bool,
    fields: Map<String, Value>,
}

impl Entity for Thing {
    fn id(&self) -> i64 { self.id }
    fn kind(&self) -> &'static str { self.kind }
    fn alive(&self) -> bool { self.alive }
    fn write_fields(&self, m: &mut Map<String, Value>) { m.extend(self.fields.clone()) }
    fn from_json(m: &Map<String, Value>) -> Result<Thing, String> {
        let kind = ["hero", "crate", "coin", "star"].into_iter().find(|k| m["kind"] == *k).ok_or("kind")?;
        Ok(Thing { id: m["id"].as_i64().ok_or("id")?, kind, alive: m.get("alive") != Some(&json!(false)), fields: without(m, &["id", "kind", "alive"]) })
    }
}

fn without(m: &Map<String, Value>, names: &[&str]) -> Map<String, Value> {
    m.iter().filter(|(k, _)| !names.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[derive(Clone, Default)]
pub(super) struct Vals(Map<String, Value>);

impl Vals {
    pub(super) fn is(&self, what: &str) -> bool { self.0.get(what) == Some(&json!(true)) }
}

impl Globals for Vals {
    fn write(&self, m: &mut Map<String, Value>) { m.extend(self.0.clone()) }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        self.0 = without(m, &["tick", "seed", "rng", "next_id", "paused", "entities"]);
        Ok(())
    }
}

impl Game for Stage {
    type E = Thing;
    type G = Vals;
    type Scene = JsonScene;
    const NAME: &'static str = "stage";
    const MANY: &'static [&'static str] = &["star"];
    const COMMANDS_IN_PAUSE: bool = true;
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> Vals { Vals::default() }
    fn populate(w: &mut World<Thing, Vals, JsonScene>) -> Result<(), String> {
        w.g.0 = w.scene.meta.clone();
        for mut e in w.scene.entities.clone() {
            w.spawn(|id| {
                e.insert("id".into(), json!(id));
                Thing::from_json(&e).unwrap()
            });
        }
        Ok(())
    }
    /// {"type": "set", "what", "to"}: one of the globals
    fn command(w: &mut World<Thing, Vals, JsonScene>, c: &Value) {
        w.g.0.insert(c["what"].as_str().unwrap().into(), c["to"].clone());
    }
    fn paused(w: &mut World<Thing, Vals, JsonScene>, all: &[Value]) {
        all.iter().filter(|c| c["type"] == "set").for_each(|c| Stage::command(w, c));
    }
    fn validate(_: &World<Thing, Vals, JsonScene>, c: &Value) -> Result<(), String> {
        if c["type"] == "set" && c["what"].is_string() { Ok(()) } else { Err("unknown command".into()) }
    }
    fn systems(_: &mut World<Thing, Vals, JsonScene>) {}
    fn describe() -> Value {
        json!({"commands": [{"type": "set", "fields": [["what", "str"], ["to", "any"]], "doc": "a global"}],
               "prefabs": [{"kind": "hero", "tags": ["controllable"], "fields": {}}]})
    }
}

/// The words in what was drawn, and where they stand.
pub(super) fn words(out: &egui::FullOutput) -> Vec<(String, Rect)> {
    fn of(s: &egui::Shape, all: &mut Vec<(String, Rect)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| of(s, all)),
            egui::Shape::Text(t) => all.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => {}
        }
    }
    let mut all = Vec::new();
    out.shapes.iter().for_each(|s| of(&s.shape, &mut all));
    all
}

/// A frame of egui that is shown nowhere (a debug build of it wants that said).
pub(super) fn frame(ctx: &egui::Context, input: egui::RawInput, ui: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut out = ctx.run_ui(input, ui);
    out.textures_delta.clear();
    out
}

/// A folder of its own, gone with the last window that has it.
pub(super) struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Win {
    pub(super) app: App,
    pub(super) ctx: egui::Context,
    pub(super) dir: Arc<Dir>,
    say: Sender<Value>,
    /// how large the tab is
    pub(super) wide: f32,
    pub(super) tall: f32,
    /// the window has the keyboard
    pub(super) focused: bool,
    /// the tab as it was last drawn (tools.rs, `ToolState::drawn`)
    pub(super) tab: Value,
    /// all that was last drawn
    pub(super) out: egui::FullOutput,
    /// a frame draws the whole developer window (`ui_tools`), not the tab alone (`tab` stays as it is)
    pub(super) whole: bool,
}

impl Win {
    /// The shop's window with these tabs (look.json tools.tabs).
    pub(super) fn new(tabs: Value) -> Win {
        Win::over::<Shop>(tabs)
    }

    pub(super) fn over<GM: Game + 'static>(tabs: Value) -> Win {
        Win::on::<GM>(json!({"entities": []}), tabs)
    }

    /// ... in this level.
    pub(super) fn on<GM: Game + 'static>(level: Value, tabs: Value) -> Win {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("dive_win_{}_{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("level.json"), level.to_string()).unwrap();
        std::fs::write(dir.join("look.json"), look(&tabs)).unwrap();
        let at = |name: &str| dir.join(name).to_str().unwrap().to_string();
        let args = crate::parse_args(&["test".into(), at("level.json"), "--look".into(), at("look.json"), "--home".into(), at("home"), "--seed".into(), "1".into()]).unwrap();
        let (say, heard) = channel();
        let make: MakeBackend = Box::new(|| Ok(Box::new(InProc::<GM>::new())));
        let app = App::new(Play::load(args, Box::new(InProc::<GM>::new())).unwrap(), make, Some(heard));
        Win::of(app, Arc::new(Dir(dir)), say)
    }

    pub(super) fn of(app: App, dir: Arc<Dir>, say: Sender<Value>) -> Win {
        let mut w = Win { app, ctx: Default::default(), dir, say, wide: 420.0, tall: 460.0, focused: true, tab: Value::Null, out: Default::default(), whole: false };
        w.ctx.add_plugin(Taps::default());
        w.frame(Vec::new());
        w
    }

    /// The launcher says this (it is heard with the next frame).
    pub(super) fn say(&self, line: Value) {
        self.say.send(line).unwrap();
    }

    /// A file beside look.json.
    pub(super) fn file(&self, name: &str) -> PathBuf {
        self.dir.0.join(name)
    }

    /// look.json is written again, and the launcher says so.
    pub(super) fn write(&mut self, tabs: Value) {
        std::fs::write(self.file("look.json"), look(&tabs)).unwrap();
        self.say(json!({"t": "look"}));
        self.frame(Vec::new());
    }

    /// A frame with these events.
    pub(super) fn frame(&mut self, events: Vec<egui::Event>) {
        if self.whole {
            let (screen, app) = (Rect::from_min_size(Pos2::ZERO, Vec2::new(392.0, 760.0)), &mut self.app);
            self.out = frame(&self.ctx, egui::RawInput { events, focused: self.focused, screen_rect: Some(screen), ..Default::default() }, |ui| app.ui_tools(ui));
            return;
        }
        self.app.control();
        if self.app.far_tools() {
            self.app.far_look(&self.ctx);
        }
        self.app.tool.drawn = Some(Vec::new());
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(self.wide, self.tall));
        let (n, app) = (self.app.look_tab, &mut self.app);
        self.out = frame(&self.ctx, egui::RawInput { events, focused: self.focused, screen_rect: Some(screen), ..Default::default() }, |ui| app.tool_tab(ui, n));
        self.app.tool_stroke_done(&self.ctx);
        self.tab = self.app.tool.drawn.take().unwrap().pop().unwrap();
        if self.app.far_tools() {
            self.app.far_after(false);
        }
    }

    /// The words in all that was last drawn, and where they stand.
    pub(super) fn words(&self) -> Vec<(String, Rect)> {
        words(&self.out)
    }

    /// The filled boxes in it, with their colours.
    pub(super) fn boxes(&self) -> Vec<(Rect, Color32)> {
        fn of(s: &egui::Shape, all: &mut Vec<(Rect, Color32)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| of(s, all)),
                egui::Shape::Rect(r) => all.push((r.rect, r.fill)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        self.out.shapes.iter().for_each(|s| of(&s.shape, &mut all));
        all
    }

    /// The colour of the words at this place.
    pub(super) fn colour(&self, at: Pos2) -> Color32 {
        fn of(s: &egui::Shape, at: Pos2) -> Option<Color32> {
            match s {
                egui::Shape::Vec(v) => v.iter().find_map(|s| of(s, at)),
                egui::Shape::Text(t) if t.visual_bounding_rect().expand(2.0).contains(at) => {
                    let own = t.galley.job.sections.first().map_or(Color32::PLACEHOLDER, |s| s.format.color);
                    Some(t.override_text_color.unwrap_or(if own == Color32::PLACEHOLDER { t.fallback_color } else { own }))
                }
                _ => None,
            }
        }
        self.out.shapes.iter().find_map(|s| of(&s.shape, at)).expect("no words there")
    }

    /// Where these words stand.
    pub(super) fn word(&self, what: &str) -> Pos2 {
        let all = self.words();
        all.iter().find(|w| w.0 == what).unwrap_or_else(|| panic!("no {what:?} in {:?}", all.iter().map(|w| &w.0).collect::<Vec<_>>())).1.center()
    }

    /// The part with this label, as it is drawn: {"id", "label", "value", "says", "rect", "places"}.
    pub(super) fn part(&self, label: &str) -> &Value {
        self.tab["parts"].as_array().unwrap().iter().find(|p| p["label"] == label).unwrap_or_else(|| panic!("no part {label:?} in {}", self.tab))
    }

    /// What stands under it.
    pub(super) fn says(&self, label: &str) -> Vec<&str> {
        self.part(label)["says"].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect()
    }

    /// Where something in it can be pressed (a choice; "" an input's field).
    pub(super) fn place(&self, label: &str, what: &str) -> Rect {
        let p = self.part(label);
        rect(&p["places"].as_array().unwrap().iter().find(|x| x[0] == what).unwrap_or_else(|| panic!("no {what:?} in {p}"))[1])
    }

    /// The mouse goes there, and its left button down (or up).
    pub(super) fn mouse(&mut self, at: Pos2, down: Option<bool>) {
        let mut events = vec![egui::Event::PointerMoved(at)];
        events.extend(down.map(|pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }));
        self.frame(events);
        self.frame(Vec::new()); // (what came of it is drawn)
    }

    pub(super) fn click(&mut self, at: Pos2) {
        self.mouse(at, None);
        self.mouse(at, Some(true));
        self.mouse(at, Some(false));
    }

    /// ... with a touchpad: it goes down and up at once.
    pub(super) fn tap(&mut self, at: Pos2) {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame([true, false].map(|pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }).into());
        for _ in 0..3 {
            self.frame(Vec::new());
        }
    }

    /// The button with this label is pressed.
    pub(super) fn press(&mut self, label: &str) {
        self.click(rect(&self.part(label)["rect"]).center());
    }

    pub(super) fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Default::default() }]);
        }
    }

    pub(super) fn type_in(&mut self, text: &str) {
        self.frame(vec![egui::Event::Text(text.into())]);
        self.frame(Vec::new());
    }

    /// So many ticks of the game, and a frame.
    pub(super) fn ticks(&mut self, n: i64) {
        self.app.advance(n, &|_| false);
        self.frame(Vec::new());
    }

    /// The shop's state ("gold", "played").
    pub(super) fn state(&self, what: &str) -> &Value {
        &self.app.play.s.snap[what]
    }
}

/// A look.json with these tabs.
pub(super) fn look(tabs: &Value) -> String {
    json!({"view": {"unit_px": 1}, "tools": {"tabs": tabs}}).to_string()
}

/// (as the window writes them: x, y, width, height)
pub(super) fn rect(v: &Value) -> Rect {
    let n = |k: usize| v[k].as_f64().unwrap() as f32;
    Rect::from_min_size(Pos2::new(n(0), n(1)), Vec2::new(n(2), n(3)))
}
