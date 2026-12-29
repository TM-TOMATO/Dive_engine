//! Tests: what hands do at the game's window, frame by frame in the order of `App::ui`. Keys and pads that are held over
//! a pause, a menu, a report or a new look.json, and the window's own keys in each of them.

use super::keys::plain_keys_with;
use super::testing::{self, frame, Stage, Thing, Vals, Win};
use super::*;
use crate::backend::InProc;
use crate::pad::PadNow;
use dive_core::{Game, JsonScene, World};
use egui::Event;

type W = World<Thing, Vals, JsonScene>;

/// The stage, with rules that fail ({"type": "boom"}) and that refuse ("buy").
/// PICKS: at tick 20 the rules pause by themselves (a level-up screen) until {"type": "pick"}.
/// HOOK: an input hook that says what it is told, in a pause too.
struct Hero<const PICKS: bool, const HOOK: bool>;

impl<const PICKS: bool, const HOOK: bool> Game for Hero<PICKS, HOOK> {
    type E = Thing;
    type G = Vals;
    type Scene = JsonScene;
    const NAME: &'static str = "stage";
    const COMMANDS_IN_PAUSE: bool = PICKS || HOOK;
    const CUSTOM_INPUT: bool = HOOK;
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Stage::scene(text, name) }
    fn new_globals() -> Vals { Stage::new_globals() }
    fn populate(w: &mut W) -> Result<(), String> { Stage::populate(w) }
    fn describe() -> Value { Stage::describe() }
    fn input(_: &W, i: &dive_core::Input) -> Vec<Value> {
        vec![set("told", json!([i.keys_held, i.mouse.as_ref().map(|m| m.left.down)])),
             set("hit", json!([i.keys_pressed, i.mouse.as_ref().map(|m| m.left.pressed)])),
             set("pad", json!(i.pads.first().map(|p| (&p.held, &p.pressed, p.left[0]))))]
    }
    fn validate(w: &W, c: &Value) -> Result<(), String> {
        match c["type"].as_str() {
            Some("pick" | "boom") => Ok(()),
            Some("buy") => Err("not enough gold".into()),
            _ => Stage::validate(w, c),
        }
    }
    fn command(w: &mut W, c: &Value) {
        match c["type"].as_str() {
            Some("pick") => {}
            Some("boom") => panic!("boom"),
            _ => Stage::command(w, c),
        }
    }
    fn paused(w: &mut W, all: &[Value]) {
        for c in all {
            if PICKS && c["type"] == "pick" {
                w.paused = false;
            }
            if HOOK && ["told", "hit", "pad"].iter().any(|w| c["what"] == *w) {
                Stage::command(w, c);
            }
        }
    }
    fn systems(w: &mut W) {
        w.paused |= PICKS && w.tick == 20;
    }
}

type Plain = Hero<false, false>;

/// Rules with a mistake that shows as soon as they are more than paused.
struct Broken;

impl Game for Broken {
    type E = Thing;
    type G = Vals;
    type Scene = JsonScene;
    const NAME: &'static str = "stage";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Stage::scene(text, name) }
    fn new_globals() -> Vals { Stage::new_globals() }
    fn populate(w: &mut W) -> Result<(), String> { Stage::populate(w) }
    fn describe() -> Value { Stage::describe() }
    fn validate(w: &W, c: &Value) -> Result<(), String> { Stage::validate(w, c) }
    fn command(w: &mut W, c: &Value) { Stage::command(w, c) }
    fn systems(_: &mut W) { panic!("a mistake") }
}

/// Rules whose process ends while they draw.
struct EndsDrawing(InProc<Plain>, Option<(Value, String)>);

impl Backend for EndsDrawing {
    fn request(&mut self, r: &Value) -> Result<Value, String> {
        if r["op"] == "draw" && self.1.is_none() {
            self.1 = Some((r.clone(), "it ended".into()));
        }
        self.1.as_ref().map_or_else(|| self.0.request(r), |(_, e)| Err(e.clone()))
    }

    fn ended_in(&self) -> Option<&(Value, String)> {
        self.1.as_ref()
    }

    fn label(&self) -> String {
        self.0.label()
    }
}

fn set(what: &str, to: Value) -> Value {
    json!({"type": "set", "what": what, "to": to})
}

/// Left and Right move, Space jumps while it is held, E ends the turn at each press, O and I begin and end a pause.
fn look() -> Value {
    json!({"view": {"unit_px": 1}, "screen": {"size": [640, 360]},
        "input": {"axes": [{"command": "set", "field": "to", "with": {"what": "dx"}, "neg": ["Left"], "pos": ["Right"]}],
                  "buttons": [{"command": "set", "field": "to", "with": {"what": "jump"}, "keys": ["Space"], "label": "jump"},
                              {"command": "set", "with": {"what": "turn", "to": "over"}, "keys": ["E"]},
                              {"command": "pause", "with": {"on": true}, "keys": ["O"]}, {"command": "pause", "with": {"on": false}, "keys": ["I"]}]},
        "pause_menu": "stop",
        "menus": {"stop": {"items": [{"text": "go on", "do": "resume"}, {"text": "hard", "do": {"command": set("level", json!("hard"))}}, {"text": "load", "do": "load"},
                                     {"text": "buy", "do": {"command": {"type": "buy"}}}, {"text": "more", "do": "menu:more"}, {"text": "keys", "do": "keys"}]},
                  "more": {"items": [{"text": "one", "do": "level:one"}, {"text": "back", "do": "menu:stop"}]}}})
}

struct Hands {
    w: Win,
    pads: Vec<PadNow>,
    focused: bool,
    out: egui::FullOutput,
    /// the system's word on the two Shift keys: what is really down
    shifts: Vec<Key>,
}

fn key(k: Key, pressed: bool) -> Event {
    Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers: Default::default() }
}

fn button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

fn pad(held: &[&str], hit: &[&str]) -> Vec<PadNow> {
    let all = |s: &[&str]| s.iter().map(|b| b.to_string()).collect();
    vec![PadNow { held: all(held), hit: all(hit), ..Default::default() }]
}

impl Hands {
    fn at(look: Value) -> Hands {
        Hands::on::<Plain>(look)
    }

    fn on<GM: Game + 'static>(look: Value) -> Hands {
        let mut w = Win::on::<GM>(json!({"entities": [{"kind": "hero", "x": 0, "y": 0, "w": 10, "h": 10}]}), json!([{"name": "t", "parts": []}]));
        std::fs::write(w.file("look.json"), look.to_string()).unwrap();
        w.app.play.set_look(Look::parse(&look.to_string()).unwrap()).unwrap();
        (w.app.tools, w.app.speed) = (true, 0.0); // (no tick comes by the clock)
        own::fonts(&w.ctx, None, "");
        let mut h = Hands { w, pads: Vec::new(), focused: true, out: Default::default(), shifts: vec![Key::ShiftLeft, Key::ShiftRight] };
        h.go(vec![], 1);
        h
    }

    /// One frame, with time for so many ticks.
    fn go(&mut self, events: Vec<Event>, ticks: i64) {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::from(self.w.app.play.look.screen.size));
        let Hands { w, pads, focused, shifts, .. } = self;
        let Win { app, ctx, .. } = &mut *w;
        app.pads.given.clear();
        app.pads.given.push_back(pads.clone());
        self.out = frame(ctx, egui::RawInput { events, focused: *focused, screen_rect: Some(area), ..Default::default() }, |ui| {
            let ctx = ui.ctx().clone();
            plain_keys_with(&ctx, &|k| shifts.contains(&k));
            app.control();
            app.out_frame(&ctx);
            let held = app.keys(&ctx);
            app.last = Instant::now();
            app.acc = ticks as f32 * TICK + 0.0002;
            app.run_ticks(held);
            app.acc = 0.0;
            app.play.zoom = 1.0;
            let _ = app.play.refresh_canvas();
            app.play.draw_game(&ui.painter_at(area), area);
            if app.menu.is_some() {
                app.draw_menu(&ui.painter_at(area), area);
            }
            if app.player_reporting() {
                app.player_report_ui(ui, area);
            }
            app.shoot_out(&ctx);
            app.dev_open |= app.tools && std::mem::take(&mut app.focus_prompt); // (`far_frame`)
        });
    }

    fn down(&mut self, k: Key) {
        self.go(vec![key(k, true)], 1);
    }

    fn up(&mut self, k: Key) {
        self.go(vec![key(k, false)], 1);
    }

    fn tap(&mut self, k: Key) {
        self.go(vec![key(k, true), key(k, false)], 1);
    }

    fn wait(&mut self, frames: i64) {
        (0..frames).for_each(|_| self.go(vec![], 1));
    }

    /// The menu's item with this text is chosen.
    fn choose(&mut self, item: &str) {
        self.select(item);
        self.tap(Key::Enter);
    }

    fn select(&mut self, item: &str) {
        let n = self.w.app.menu_items().into_iter().find(|i| i.1 == item).unwrap().0;
        self.w.app.menu.as_mut().unwrap().1 = n;
    }

    /// An AI offers two things to choose from.
    fn offer(&mut self) {
        let ctx = self.w.ctx.clone();
        self.w.app.choices_set(&ctx, &json!({"t": "choices", "id": "c1", "title": "which", "items": [{"label": "a"}, {"label": "b"}]}));
    }

    fn is(&self, what: &str) -> Value {
        self.w.app.play.s.snap[what].clone()
    }

    fn menu(&self) -> Option<&str> {
        self.w.app.menu.as_ref().map(|m| m.0.as_str())
    }

    /// What this frame asked of the system.
    fn asked(&self) -> Vec<String> {
        self.out.viewport_output.values().flat_map(|v| v.commands.iter().map(|c| format!("{c:?}"))).filter(|c| !c.starts_with("Screenshot")).collect()
    }

    /// An AI writes look.json.
    fn new_look(&mut self, background: &str) {
        let mut l = look();
        l["background"] = json!(background);
        std::fs::write(self.w.file("look.json"), l.to_string()).unwrap();
        self.w.say(json!({"t": "look"}));
    }

    fn words(&self) -> Vec<(String, Rect)> {
        testing::words(&self.out)
    }
}

#[test]
fn a_level_that_is_written_while_a_report_is_waits_for_it() {
    for sent in [true, false] {
        let mut h = Hands::at(look());
        h.wait(30);
        h.tap(Key::F12);
        let at = h.w.app.play.s.tick();
        assert!(h.w.app.reporting && at > 30);
        for _ in 0..2 {
            h.w.say(json!({"t": "level", "name": h.w.app.play.s.level_name.clone()}));
            h.wait(5); // (the person writes)
        }
        assert_eq!((h.w.app.reporting, h.w.app.play.s.tick()), (true, at));
        assert_eq!(h.w.app.control_held.len(), 1, "it begins again once, however often it was written");
        if sent {
            h.w.app.far_report("he falls through the floor", true);
            h.go(vec![], 1);
            assert!(h.w.app.out_holds() && h.w.app.play.s.tick() == at, "its picture is of that moment too");
        } else {
            h.tap(Key::Escape);
        }
        h.wait(4);
        assert!(!h.w.app.reporting && h.w.app.play.s.tick() < 10, "then the new level: tick {}", h.w.app.play.s.tick());
        assert!(h.w.app.control_held.is_empty());
        let report = h.w.app.play.args.home.join("bug_reports").join("r001.json");
        assert_eq!(report.is_file(), sent);
        if sent {
            let r: Value = serde_json::from_str(&std::fs::read_to_string(report).unwrap()).unwrap();
            assert_eq!(r["trigger_tick"], json!(at));
        }
    }
}

#[test]
fn esc_gives_a_report_up_wherever_the_keyboard_is() {
    for menu in [true, false] {
        let mut l = look();
        if !menu {
            l.as_object_mut().unwrap().remove("pause_menu");
        }
        let mut h = Hands::at(l);
        h.tap(Key::F12);
        assert!(h.w.app.reporting);
        h.pads = pad(&["PadStart"], &["PadStart"]);
        h.go(vec![], 1);
        assert_eq!((h.w.app.reporting, h.menu(), h.asked().len()), (true, None, 0), "a pad's Start means nothing here");
        h.pads.clear();
        h.go(vec![], 1);
        let at = h.w.app.play.s.tick();
        h.tap(Key::Escape);
        assert_eq!((h.w.app.reporting, h.menu(), h.asked().len()), (false, None, 0), "given up; no menu, and the window stays");
        h.wait(3);
        assert!(h.w.app.play.s.tick() > at, "and the game goes on");
        h.tap(Key::Escape);
        assert_eq!((h.menu(), h.asked().len()), if menu { (Some("stop"), 0) } else { (None, 1) }, "the next Esc is as ever");
    }
}

#[test]
fn keys_let_go_while_the_game_stood_are_up_whatever_was_written_meanwhile() {
    for how in ["a report", "the tools' stop", "looking back"] {
        let mut h = Hands::at(look());
        h.down(Key::ArrowRight);
        h.down(Key::Space);
        h.wait(9);
        assert_eq!((h.is("dx"), h.is("jump")), (json!(1), json!(true)));
        match how {
            "a report" => h.tap(Key::F12),
            "looking back" => h.w.app.look(h.w.app.play.s.tick() - 3),
            _ => h.w.app.paused = true,
        }
        h.go(vec![key(Key::ArrowRight, false), key(Key::Space, false)], 1);
        h.new_look("#112233");
        h.wait(3);
        match how {
            "a report" => h.w.app.cancel_report(),
            "looking back" => h.tap(Key::Escape),
            _ => {}
        }
        h.w.app.paused = false;
        h.wait(5);
        assert_eq!((h.is("dx"), h.is("jump")), (json!(0), json!(false)), "{how}");
    }
    // ... and a key that is held is not pressed again by it
    let mut h = Hands::at(look());
    let from = h.w.app.play.s.live_tick();
    h.down(Key::E);
    h.down(Key::ArrowRight);
    for c in ["#000001", "#000002", "#000003"] {
        h.new_look(c);
        h.wait(3);
    }
    let s = &h.w.app.play.s;
    let turns = (from..s.live_tick()).flat_map(|t| s.commands_at(t)).filter(|c| c["what"] == "turn").count();
    assert_eq!((turns, h.is("dx")), (1, json!(1)));
}

#[test]
fn keys_let_go_in_a_pause_are_up_after_it_whoever_paused() {
    for how in ["the pause key", "a menu", "keys of look.json", "a button of the tools", "the pause key, ended by a button of the tools", "the rules"] {
        let mut h = if how == "the rules" { Hands::on::<Hero<true, false>>(look()) } else { Hands::at(look()) };
        let tool = |h: &mut Hands, on: bool| {
            h.w.app.play.s.dispatch_tool(json!({"type": "pause", "on": on})).unwrap();
        };
        h.down(Key::ArrowRight);
        h.wait(3);
        match how {
            "a menu" => h.tap(Key::Escape),
            "keys of look.json" => h.tap(Key::O),
            "a button of the tools" => tool(&mut h, true),
            "the rules" => h.wait(20),
            _ => h.tap(Key::P),
        }
        h.wait(2);
        assert!(h.w.app.play.game_paused(), "{how}");
        h.up(Key::ArrowRight);
        h.wait(2);
        match how {
            "the pause key" => h.tap(Key::P),
            "a menu" => h.choose("go on"),
            "keys of look.json" => h.tap(Key::I),
            "the rules" => h.w.app.play.s.dispatch(json!({"type": "pick"})).unwrap(),
            _ => tool(&mut h, false),
        }
        h.wait(3);
        assert_eq!((h.w.app.play.game_paused(), h.is("dx")), (false, json!(0)), "{how}");
    }
    // (a pause of one tick, begun by a key of the game: what another key said in that tick was dropped)
    let mut h = Hands::at(look());
    h.go(vec![key(Key::ArrowRight, true), key(Key::O, true), key(Key::O, false)], 1);
    assert!(h.w.app.play.game_paused() && h.is("dx") != json!(1));
    h.w.app.play.s.dispatch_tool(json!({"type": "pause", "on": false})).unwrap();
    h.wait(3);
    assert_eq!((h.w.app.play.game_paused(), h.is("dx")), (false, json!(1)));
}

#[test]
fn a_loaded_save_and_a_new_start_hear_what_is_held_now() {
    let mut h = Hands::at(look());
    h.down(Key::ArrowRight);
    h.wait(3);
    assert!(h.w.app.save_game("save"));
    h.up(Key::ArrowRight);
    assert!(h.w.app.load_game("save"), "its hero runs");
    h.wait(3);
    assert_eq!(h.is("dx"), json!(0));
    h.down(Key::ArrowRight);
    h.tap(Key::R);
    h.wait(3);
    assert_eq!(h.is("dx"), json!(1), "Right is held on");
    h.tap(Key::P);
    h.wait(1);
    h.tap(Key::R);
    h.wait(2);
    assert!(!h.w.app.play.game_paused(), "a new start is not paused");
}

#[test]
fn a_shift_that_goes_up_unsaid_and_a_key_held_as_the_keyboard_goes_are_up() {
    let mut l = look();
    l["input"]["buttons"] = json!([{"command": "set", "field": "to", "with": {"what": "jump"}, "keys": ["RightShift"]}]);
    let mut h = Hands::at(l);
    h.go(vec![key(Key::ShiftRight, true)], 1);
    assert_eq!(h.is("jump"), json!(true));
    h.go(vec![key(Key::ShiftRight, false)], 1);
    // (both down and one up in one frame; Windows says nothing of the other one)
    h.shifts.clear();
    h.go(vec![key(Key::ShiftRight, true), key(Key::ShiftLeft, true), key(Key::ShiftLeft, false)], 1);
    h.wait(3);
    assert_ne!(h.is("jump"), json!(true));
    // Wayland says that the keyboard is gone and nothing of the keys, here with a repeat in the same frame
    let mut h = Hands::at(look());
    h.down(Key::ArrowRight);
    h.wait(3);
    h.focused = false;
    let again = Event::Key { key: Key::ArrowRight, physical_key: Some(Key::ArrowRight), pressed: true, repeat: true, modifiers: Default::default() };
    h.go(vec![again, Event::WindowFocused(false)], 1);
    h.wait(3);
    assert_eq!(h.is("dx"), json!(0), "away");
    h.focused = true;
    h.go(vec![Event::WindowFocused(true)], 1);
    h.wait(3);
    assert_eq!(h.is("dx"), json!(0), "and back");
}

#[test]
fn a_menu_goes_on_with_a_game_that_the_pause_key_had_stopped() {
    for item in ["go on", "hard", "load", "Esc"] {
        let mut h = Hands::at(look());
        assert!(h.w.app.save_game("save"));
        h.tap(Key::P);
        h.wait(2);
        h.tap(Key::Escape);
        assert_eq!(h.menu(), Some("stop"));
        if item == "Esc" { h.tap(Key::Escape) } else { h.choose(item) }
        h.wait(3);
        assert_eq!((h.menu(), h.w.app.game_pause, h.w.app.play.game_paused()), (None, false, false), "{item}");
        assert_eq!(h.is("level") == "hard", item == "hard", "{item}: its command came, and not in a paused tick");
    }
}

#[test]
fn a_menu_says_that_the_rules_refused_its_command() {
    let mut h = Hands::at(look());
    h.w.app.tools = false;
    h.w.app.play.args.exported = true;
    h.tap(Key::Escape);
    h.choose("buy");
    h.wait(1);
    let said = h.w.app.play.look.text("refused").to_string();
    assert!(h.menu() == Some("stop") && h.words().iter().any(|w| w.0 == said), "{:?}", h.words());
    assert!(h.w.app.notices.iter().any(|n| n.1.contains("not enough gold")), "the rules' own words are for the maker");
    h.tap(Key::ArrowDown);
    h.wait(1);
    assert!(!h.words().iter().any(|w| w.0 == said));
}

#[test]
fn esc_goes_back_to_the_menu_that_led_here() {
    let b = |h: &mut Hands| {
        h.pads = pad(&["PadB"], &["PadB"]);
        h.go(vec![], 1);
        h.pads = pad(&[], &[]);
        h.go(vec![], 1);
    };
    for with_a_pad in [false, true] {
        let mut h = Hands::at(look());
        h.tap(Key::Escape);
        h.choose("more");
        assert_eq!(h.menu(), Some("more"));
        if with_a_pad { b(&mut h) } else { h.tap(Key::Escape) }
        assert_eq!(h.menu(), Some("stop"));
        if with_a_pad { b(&mut h) } else { h.tap(Key::Escape) }
        assert_eq!(h.menu(), None);
    }
    // ("leave this play?", asked from the pause menu: Esc is no, whichever of the two comes first; and one asked
    // from the title goes back there)
    for (yes_first, from) in [(true, "stop"), (false, "stop"), (true, "title"), (false, "title")] {
        let mut l = look();
        let mut items = [json!({"text": "yes", "do": "menu:title"}), json!({"text": "no", "do": "menu:stop"})];
        if !yes_first {
            items.reverse();
        }
        l["menus"]["more"]["items"] = json!(items);
        l["menus"]["title"] = json!({"items": [{"text": "start", "do": "resume"}, {"text": "more", "do": "menu:more"}]});
        l["start_menu"] = json!("title");
        let mut h = Hands::at(l);
        h.w.app.open_menu(if from == "stop" { "title" } else { "stop" });
        h.w.app.open_menu(from);
        h.wait(1);
        h.choose("more");
        h.tap(Key::Escape);
        assert_eq!(h.menu(), Some(from), "yes first: {yes_first}");
    }
    // (one that leads nowhere is left by its items alone)
    let mut l = look();
    l["menus"]["more"]["items"] = json!([{"text": "one", "do": "level:one"}]);
    let mut h = Hands::at(l);
    h.tap(Key::Escape);
    h.choose("more");
    h.tap(Key::Escape);
    assert_eq!(h.menu(), Some("more"));
    // (in a menu that opened by itself that item is a choice)
    let mut l = look();
    l["auto_menus"] = json!([{"if": "over", "menu": "more"}]);
    let mut h = Hands::at(l);
    h.w.app.play.s.dispatch(set("over", json!(true))).unwrap();
    for _ in 0..3 {
        h.w.app.auto_menus();
        h.wait(1);
    }
    assert_eq!(h.menu(), Some("more"));
    h.wait(40); // (it takes keys by now)
    h.tap(Key::Escape);
    assert_eq!(h.menu(), Some("more"));
}

/// A game that is over at a word, with a menu for that ("again" is its first item) and one that comes right after it.
fn over() -> Hands {
    let mut l = look();
    l["auto_menus"] = json!([{"if": "over", "menu": "lost"}, {"if": "next", "menu": "day"}]);
    l["menus"]["lost"] = json!({"items": [{"text": "again", "do": {"command": set("next", json!(true))}}, {"text": "go on", "do": "resume"}, {"text": "quit", "do": "quit"}]});
    l["menus"]["day"] = json!({"items": [{"text": "day 2", "do": {"command": set("began", json!(true))}}]});
    let mut h = Hands::at(l);
    h.wait(60);
    h.w.app.play.s.dispatch(set("over", json!(true))).unwrap();
    h.wait(1);
    assert_eq!(h.menu(), Some("lost"));
    h
}

#[test]
fn a_menu_that_opens_by_itself_takes_nothing_that_was_meant_for_the_game() {
    // (one fights with Space, with the mouse or a pad's A as the last life goes)
    let on_first = |h: &Hands| h.w.app.menu_rects.first().map(|r| r.1.center()).unwrap();
    for how in ["Space", "Enter", "Esc", "Down", "click", "pad A", "pad B"] {
        let mut h = over();
        h.wait(1);
        let at = on_first(&h);
        let press = |h: &mut Hands| {
            let b = match how { "pad A" => "PadA", _ => "PadB" };
            match how {
                "Space" => h.tap(Key::Space),
                "Enter" => h.tap(Key::Enter),
                "Esc" => h.tap(Key::Escape),
                "Down" => h.tap(Key::ArrowDown),
                "click" => h.go(vec![Event::PointerMoved(at), button(at, true), button(at, false)], 1),
                _ => {
                    h.pads = pad(&[b], &[b]);
                    h.go(vec![], 1);
                    h.pads = pad(&[], &[]);
                }
            }
        };
        for _ in 0..5 {
            press(&mut h);
            h.wait(9);
        }
        assert_eq!((h.menu(), h.w.app.menu.clone().unwrap().1, h.is("next")), (Some("lost"), 0, Value::Null), "{how}, five times in 0.8 s");
        h.wait(20);
        press(&mut h);
        h.wait(2);
        let now = (h.menu(), h.w.app.menu.clone().map(|m| m.1));
        assert_eq!(now, match how {
            "Down" => (Some("lost"), Some(1)),
            "Esc" | "pad B" => (None, None),
            _ => (Some("day"), Some(0)),
        }, "{how}, after a third of a second without one");
    }
    // (whoever goes on pressing is heard after a second and a half)
    let mut h = over();
    let n = (0..60).find(|_| {
        h.tap(Key::Enter);
        h.wait(3);
        h.menu() != Some("lost")
    });
    assert!((21..=24).contains(&n.unwrap()), "{n:?}: one press in four frames");
}

#[test]
fn what_goes_down_before_a_menu_takes_keys_and_is_held_on_is_no_step_in_it() {
    let mut h = over();
    h.wait(10);
    for _ in 0..80 {
        h.go(vec![key(Key::ArrowDown, true)], 1); // (the system says it again and again)
        assert_eq!(h.w.app.menu.clone(), Some(("lost".into(), 0))); // (each time: after some rounds it is on the first item again)
    }
    h.up(Key::ArrowDown);
    h.down(Key::ArrowDown);
    assert_eq!(h.w.app.menu.clone(), Some(("lost".into(), 1)));
}

#[test]
fn a_menu_that_comes_right_after_another_takes_keys_at_once() {
    let mut h = over();
    h.wait(40);
    h.tap(Key::Enter); // "again"
    h.wait(1);
    assert_eq!(h.menu(), Some("day"));
    h.tap(Key::Enter);
    assert_eq!((h.menu(), h.is("began")), (None, json!(true)));
}

#[test]
fn no_row_is_lit_until_one_can_be_chosen() {
    let lit = |h: &Hands| {
        let n = h.out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.width > 0.0)).count();
        n
    };
    let mut h = over();
    assert_eq!(lit(&h), 0);
    h.wait(10);
    assert_eq!(lit(&h), 0);
    h.wait(30);
    assert_eq!(lit(&h), 1);
}

#[test]
fn the_key_screen_is_worked_with_the_mouse_alone() {
    let mut h = Hands::at(look());
    h.tap(Key::Escape);
    let row = |h: &Hands, n: usize| h.w.app.menu_rects.iter().find(|r| r.0 == n).unwrap().1.center();
    let click = |h: &mut Hands, at: Pos2| {
        h.go(vec![Event::PointerMoved(at), button(at, true), button(at, false)], 1);
        h.wait(3); // (it goes up two frames later: keys.rs `Taps`)
    };
    let keys = h.w.app.play.look.menus["stop"].items.len() - 1;
    let at = row(&h, keys);
    click(&mut h, at);
    assert_eq!(h.w.app.remap, Some((0, false)));
    // (the row under the mouse is the chosen one)
    let at = row(&h, 2);
    h.go(vec![Event::PointerMoved(at)], 1);
    assert_eq!(h.w.app.remap, Some((2, false)));
    // a click on a row, then the key; a click instead of the key leaves it as it was
    click(&mut h, at);
    assert_eq!(h.w.app.remap, Some((2, true)));
    click(&mut h, at);
    assert_eq!((h.w.app.remap, h.w.app.play.user_keys.len()), (Some((2, false)), 0));
    click(&mut h, at);
    h.tap(Key::K);
    assert_eq!((h.w.app.remap, h.w.app.play.user_keys.len()), (Some((2, false)), 1));
    assert!(h.w.app.play.keys.iter().any(|k| k == "K"));
    // one between two rows does nothing, as in a menu
    let [above, below] = [2, 3].map(|n| h.w.app.menu_rects.iter().find(|r| r.0 == n).unwrap().1);
    click(&mut h, Pos2::new(at.x, (above.bottom() + below.top()) / 2.0));
    assert_eq!(h.w.app.remap, Some((2, false)));
    // and one beside the rows goes back to the menu, which stays open
    click(&mut h, Pos2::new(5.0, 5.0));
    assert_eq!((h.w.app.remap, h.menu()), (None, Some("stop")));
    h.wait(2);
    assert_eq!(h.menu(), Some("stop"));
}

#[test]
fn the_key_screen_is_as_dark_behind_its_words_as_the_menu_it_is_opened_from() {
    // (a thin light veil over a dark game is easily read; as thick as this screen has it, it would be as white as the words)
    for veil in ["#020617c8", "#ffffff30", "#fff4d640", "#00000000", "#241a22f2"] {
        let mut l = look();
        l["background"] = json!("#181a22");
        l["menus"]["stop"]["background"] = json!(veil);
        let mut h = Hands::at(l);
        let behind = |h: &mut Hands| {
            h.wait(1);
            h.w.out = std::mem::take(&mut h.out);
            h.w.boxes().into_iter().filter(|b| b.0.contains(Pos2::new(5.0, 5.0))).fold(Color32::BLACK, |all, b| all.blend(b.1)).intensity()
        };
        h.tap(Key::Escape);
        let menu = behind(&mut h);
        h.choose("keys");
        let keys = behind(&mut h);
        assert!(h.w.app.remap.is_some() && keys <= menu, "{veil}: {keys} here, {menu} in the menu");
    }
}

#[test]
fn a_click_on_the_key_screen_is_recorded_with_the_row_it_was_on() {
    let mut h = Hands::at(look());
    h.tap(Key::Escape);
    h.choose("keys");
    h.wait(1);
    let at = |h: &Hands, n: usize| h.w.app.menu_rects.iter().find(|r| r.0 == n).unwrap().1.center();
    // (the mouse comes there in the very frame, and the choice stands on the first row until then)
    let to = at(&h, 3);
    h.go(vec![Event::PointerMoved(to), button(to, true), button(to, false)], 1);
    assert_eq!(h.w.app.remap, Some((3, true)));
    let slots = h.w.app.play.look.input.slots();
    let s = &h.w.app.play.s;
    let told: Vec<&Value> = (0..=s.tick()).flat_map(|t| s.told_at(t)).filter(|i| i["key"] == "MouseLeft").collect();
    assert_eq!(told.iter().map(|i| &i["on"]).collect::<Vec<_>>(), [&json!(slots[3].label)], "{told:?}");
    // (a look.json with fewer keys comes in: the mouse is on a row that is gone)
    h.wait(3); // (the button is let go two frames after)
    h.tap(Key::Escape);
    assert_eq!(h.w.app.remap, Some((3, false)));
    let mut l = look();
    l["input"] = json!({"buttons": [l["input"]["buttons"][0]]});
    h.w.app.play.set_look(Look::parse(&l.to_string()).unwrap()).unwrap();
    h.go(vec![Event::PointerMoved(to - Vec2::new(0.0, 2.0))], 1);
    assert_eq!(h.w.app.remap, Some((0, false)));
}

#[test]
fn the_key_screen_that_a_picture_asks_for_stands_over_the_menu_that_leads_to_it() {
    // (it is drawn in that menu's colours, and the first one by name is another)
    let mut l = look();
    l["menus"]["clear"] = json!({"color": "#a8f08a", "items": [{"text": "again", "do": "restart"}]});
    let mut h = Hands::at(l);
    h.w.app.open_keys(); // (`--menu keys`)
    h.wait(1);
    assert_eq!((h.menu(), h.w.app.remap), (Some("stop"), Some((0, false))));
    // (no menu leads to it, or there is none at all: it opens all the same)
    for menus in [json!({"clear": {"items": [{"text": "again", "do": "restart"}]}}), json!({})] {
        let mut l = look();
        (l["menus"], l["pause_menu"]) = (menus, Value::Null);
        let mut h = Hands::at(l);
        h.w.app.open_keys();
        h.wait(1);
        assert_eq!(h.w.app.remap, Some((0, false)));
    }
}

#[test]
fn a_mouse_that_rests_on_a_row_leaves_the_choice_to_the_keys() {
    let mut h = Hands::at(look());
    h.tap(Key::Escape);
    for keys in [false, true] {
        if keys {
            h.choose("keys");
        }
        h.wait(1);
        let sel = |h: &Hands| h.w.app.remap.map_or(h.w.app.menu.as_ref().unwrap().1, |r| r.0);
        let at = |h: &Hands, n: usize| h.w.app.menu_rects.iter().find(|r| r.0 == n).unwrap().1.center();
        for (n, then) in [(0, 1), (2, 3)] {
            let to = at(&h, n);
            h.go(vec![Event::PointerMoved(to - Vec2::new(0.0, 3.0))], 1);
            h.go(vec![Event::PointerMoved(to)], 1);
            assert_eq!(sel(&h), n);
            h.tap(Key::ArrowDown);
            h.wait(3);
            assert_eq!(sel(&h), then, "the key screen: {keys}");
        }
    }
}

#[test]
fn a_start_menu_can_ask_before_a_save_is_written_over() {
    let mut l = look();
    l["menus"]["title"] = json!({"items": [
        {"text": "go on", "do": "load", "if_saved": true}, {"text": "new", "do": "resume", "if_saved": false}, {"text": "new?", "do": "menu:sure", "if_saved": true},
        {"text": "to two", "do": "save:two", "if_saved": false}, {"text": "from two", "do": "load:two", "if_saved": true}, {"text": "leave", "do": "quit"}]});
    l["menus"]["sure"] = json!({"items": [{"text": "no", "do": "menu:title"}, {"text": "yes", "do": "resume"}]});
    let mut h = Hands::at(l);
    let shown = |h: &Hands| h.w.app.menu_items().into_iter().map(|i| i.1).collect::<Vec<_>>();
    h.w.app.open_menu("title");
    assert_eq!(shown(&h), ["new", "to two", "leave"]);
    // (an item that saves or loads asks for its own save, any other for one of whatever name)
    h.choose("to two");
    assert_eq!(h.menu(), None);
    h.w.app.open_menu("title");
    assert_eq!(shown(&h), ["new?", "from two", "leave"]);
    std::fs::copy(h.w.app.save_path("two"), h.w.app.save_path("save")).unwrap();
    assert_eq!(shown(&h), ["go on", "new?", "from two", "leave"]);
    // no: back where it was asked
    h.choose("new?");
    assert_eq!((h.menu(), shown(&h)), (Some("sure"), vec!["no".into(), "yes".into()]));
    h.choose("no");
    assert_eq!((h.menu(), h.w.app.menu.as_ref().unwrap().1), (Some("title"), 2));
    // (Esc and a pad's B are "no" too)
    for with_a_pad in [false, true] {
        h.choose("new?");
        if with_a_pad {
            h.pads = pad(&["PadB"], &["PadB"]);
            h.go(vec![], 1);
            h.pads = pad(&[], &[]);
            h.wait(1);
        } else {
            h.tap(Key::Escape);
        }
        assert_eq!((h.menu(), h.w.app.menu.as_ref().map(|m| m.1)), (Some("title"), Some(2)), "with a pad: {with_a_pad}");
    }
    h.choose("new?");
    h.choose("yes");
    assert_eq!(h.menu(), None);
}

#[test]
fn the_question_that_the_documents_show_is_no_at_esc_and_yes_is_a_new_game() {
    for (page, start, yes) in [(include_str!("../../../../docs/dev/look_json.md"), "New game", "Yes"),
                               (include_str!("../../../../docs/dev/ko/look_json.md"), "새로 시작", "예")] {
        let block = page.split("```").find(|b| b.contains("\"menu:sure\"")).unwrap();
        let shown: Value = serde_json::from_str(&format!("{{{}}}", block.trim_start_matches("json"))).unwrap();
        let mut l = look();
        l["start_menu"] = json!("title");
        for (name, menu) in shown.as_object().unwrap() {
            l["menus"][name] = menu.clone();
        }
        let mut h = Hands::at(l);
        h.w.app.open_menu("title");
        h.choose(start); // (there is no save: a game begins)
        assert_eq!(h.menu(), None);
        h.wait(30);
        assert!(h.w.app.save_game("save"));
        h.w.app.open_menu("title");
        for no in ["Escape", "PadB", "PadStart"] {
            h.choose(start);
            assert_eq!(h.menu(), Some("sure"));
            if no == "Escape" {
                h.tap(Key::Escape);
            } else {
                h.pads = pad(&[no], &[no]);
                h.go(vec![], 1);
                h.pads = pad(&[], &[]);
                h.wait(1);
            }
            assert_eq!(h.menu(), Some("title"), "{no}");
        }
        // (the title over a game that went on for a while: a new one, and not that)
        let was = h.w.app.play.s.tick();
        assert!(was > 30);
        h.choose(start);
        h.choose(yes);
        assert!(h.menu().is_none() && h.w.app.play.s.tick() < 10, "{was} {}", h.w.app.play.s.tick());
    }
}

#[test]
fn the_end_screen_that_the_documents_show_saves_and_then_offers_a_new_game() {
    for page in [include_str!("../../../../docs/dev/making_a_game.md"), include_str!("../../../../docs/dev/ko/making_a_game.md")] {
        let opens = page.split('`').find(|t| t.starts_with("\"auto_menus\"")).expect("it says how");
        let mut l = look();
        l["auto_menus"] = serde_json::from_str::<Value>(&format!("{{{opens}}}")).unwrap()["auto_menus"].clone();
        let new = json!({"text": "new game", "do": {"command": set("over", json!(false))}});
        l["menus"]["end"] = json!({"items": [{"text": "save", "do": "save"}, new]});
        l["menus"]["again"] = json!({"items": [new]});
        let mut h = Hands::at(l);
        for saves in [true, false] {
            h.wait(30);
            h.w.app.play.s.dispatch(set("over", json!(true))).unwrap();
            h.wait(40);
            assert_eq!(h.menu(), Some("end"));
            if saves {
                h.choose("save");
                h.wait(2);
                assert_eq!(h.menu(), Some("again"));
            }
            h.choose("new game");
            h.wait(40);
            assert_eq!((h.menu(), h.is("over")), (None, json!(false)));
        }
    }
}

#[test]
fn the_best_score_that_the_documents_keep_is_there_in_the_new_game_of_another_day() {
    for page in [include_str!("../../../../docs/dev/making_a_game.md"), include_str!("../../../../docs/dev/ko/making_a_game.md")] {
        let row = page.lines().find(|l| l.contains("\"menu\": \"again\"")).unwrap();
        assert!(row.contains("`\"if_saved\": false`") && row.contains("(`load`)"), "(what this title does)");
    }
    let mut l = look();
    let begin = json!({"command": set("over", json!(false))}); // (it clears all but the best score)
    l["menus"]["title"] = json!({"items": [{"text": "continue", "do": "load", "if_saved": true}, {"text": "new game", "do": begin, "if_saved": false}]});
    l["menus"]["end"] = json!({"items": [{"text": "save", "do": "save"}, {"text": "new game", "do": begin}]});
    l["auto_menus"] = json!([{"if": "over", "menu": "end"}]);
    let mut h = Hands::at(l);
    for best in [None, Some(99)] {
        h.w.app.restart(); // (the game is opened: the level's first state)
        h.w.app.open_menu("title");
        let first = h.w.app.menu_items()[0].1.clone();
        h.choose(&first);
        h.wait(40);
        if best.is_some() {
            h.choose("new game"); // (the save is of the end of a game)
            h.wait(40);
        }
        assert_eq!((h.menu(), h.is("over"), h.is("best")), (None, json!(false), json!(best)));
        for (what, to) in [("best", json!(99)), ("over", json!(true))] {
            h.w.app.play.s.dispatch(set(what, to)).unwrap();
        }
        h.wait(40);
        h.choose("save");
    }
}

#[test]
fn the_way_back_through_the_menus_is_the_one_that_was_gone() {
    let mut l = look();
    l["start_menu"] = json!("title");
    l["menus"]["title"] = json!({"items": [{"text": "go on", "do": "load", "if_saved": true}, {"text": "start", "do": "resume"}, {"text": "options", "do": "menu:options"}]});
    l["menus"]["options"] = json!({"items": [{"text": "sound", "do": "volume"}, {"text": "controls", "do": "menu:controls"}, {"text": "back", "do": "menu:title"}, {"text": "play", "do": "resume"}]});
    l["menus"]["controls"] = json!({"items": [{"text": "keys", "do": "keys"}, {"text": "back", "do": "menu:options"}]});
    l["menus"]["stop"] = json!({"items": [{"text": "go on", "do": "resume"}, {"text": "leave", "do": "menu:title"}]});
    let mut h = Hands::at(l);
    let at = |h: &Hands| h.w.app.menu.clone().unwrap();
    h.w.app.open_menu("title");
    h.wait(1);
    h.choose("options");
    h.choose("controls");
    h.choose("back");
    assert_eq!(at(&h), ("options".into(), 1));
    h.tap(Key::Escape);
    assert_eq!(at(&h), ("title".into(), 2));
    // (gone into anew, a menu stands on its first item)
    h.choose("options");
    assert_eq!(at(&h), ("options".into(), 0));
    h.choose("back");
    // and one that opens again after a play, too
    h.choose("start");
    h.wait(5);
    h.w.app.open_menu("title");
    h.wait(1);
    assert_eq!(at(&h).0, "title");
    assert_eq!(h.w.app.menu_items().iter().position(|i| i.0 == at(&h).1).unwrap_or(0), 0);
    // (into the game from a menu that another one led to: the menu that is opened next has none behind it)
    h.choose("options");
    h.choose("play");
    h.wait(5);
    h.tap(Key::Escape);
    assert_eq!(h.menu(), Some("stop"));
    h.tap(Key::Escape);
    assert_eq!(h.menu(), None);
}

#[test]
fn a_menu_that_opens_by_itself_soon_after_another_waits_once_the_game_had_its_keys() {
    for frames in [4, 12, 25] {
        let mut l = look();
        l["auto_menus"] = json!([{"if": "over", "menu": "lost"}]);
        l["menus"]["lost"] = json!({"items": [{"text": "again", "do": {"command": set("next", json!(true))}}]});
        let mut h = Hands::at(l);
        h.wait(60);
        (0..2).for_each(|_| h.tap(Key::Escape)); // (a pause, and out of it)
        h.wait(frames);
        h.w.app.play.s.dispatch(set("over", json!(true))).unwrap();
        h.wait(2);
        h.tap(Key::Space);
        h.wait(1);
        assert_eq!((h.menu(), h.is("next")), (Some("lost"), Value::Null), "{frames} frames after the pause");
    }
}

#[test]
fn the_wheel_turns_a_key_screen_that_does_not_fit() {
    let mut l = look();
    l["screen"] = json!({"size": [320, 180]});
    l["input"]["buttons"] = (0..14).map(|n| json!({"command": "set", "field": "to", "with": {"what": format!("b{n}")}, "keys": [format!("F{}", n % 9 + 1)], "label": format!("b{n}")})).collect();
    let mut h = Hands::at(l);
    h.tap(Key::Escape);
    h.choose("keys");
    h.wait(1);
    // (the first row shown, the last, the chosen one)
    let list = |h: &Hands| (h.w.app.menu_rects[0].0, h.w.app.menu_rects.last().unwrap().0, h.w.app.remap.unwrap().0);
    let turn = |h: &mut Hands, by: f32| {
        h.go(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, by), phase: egui::TouchPhase::Move,
                                       source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }], 1);
        list(h)
    };
    let (_, last, _) = list(&h);
    assert_eq!(list(&h), (0, last, 0));
    assert!(last < 15, "16 rows do not fit: {last}");
    assert_eq!([turn(&mut h, -1.0), turn(&mut h, -1.0), turn(&mut h, 1.0)], [(1, last + 1, 1), (2, last + 2, 2), (1, last + 1, 2)]);
    assert_eq!(turn(&mut h, -99.0), (15 - last, 15, 15 - last));
    // (nor does it choose another row while a key is waited for)
    h.tap(Key::Enter);
    turn(&mut h, 3.0);
    assert_eq!(h.w.app.remap, Some((15 - last, true)));
}

#[test]
fn a_menu_takes_a_short_press_and_its_game_hears_of_nothing_held() {
    let mut h = Hands::on::<Hero<false, true>>(look());
    let at = Pos2::new(300.0, 100.0);
    h.go(vec![Event::PointerMoved(at)], 1);
    h.go(vec![key(Key::W, true), button(at, true)], 1);
    h.wait(2);
    assert_eq!(h.is("told"), json!([["W"], true]));
    h.tap(Key::Escape);
    h.wait(3);
    assert!(h.is("told")[0].as_array().unwrap().is_empty() && h.is("told")[1] != json!(true), "{}", h.is("told"));
    h.go(vec![key(Key::W, false), button(at, false)], 1);
    // (pressed and let go between two frames)
    let before = h.w.app.menu.clone().unwrap().1;
    h.pads = pad(&[], &["PadDown"]);
    h.go(vec![], 1);
    h.pads = pad(&[], &[]);
    h.wait(2);
    assert_eq!(h.w.app.menu.clone().unwrap().1, before + 1);
}

#[test]
fn after_a_menu_the_input_hook_hears_no_pad_until_all_is_let_go_of() {
    let mut h = Hands::on::<Hero<false, true>>(look());
    let stick = |h: &mut Hands, held: &[&str], hit: &[&str], x: f32| {
        h.pads = pad(held, hit);
        h.pads[0].left = [x, 0.0];
        h.go(vec![], 1);
        h.is("pad")
    };
    let (nothing, right) = (json!([[], [], 0.0]), json!([["PadRight"], [], 1.0]));
    stick(&mut h, &["PadRight"], &["PadRight"], 1.0);
    assert_eq!(stick(&mut h, &["PadRight"], &[], 1.0), right);
    h.tap(Key::Escape);
    assert_eq!(h.menu(), Some("stop"));
    assert_eq!(stick(&mut h, &["PadRight"], &[], 1.0), nothing);
    h.w.app.menu.as_mut().unwrap().1 = 0; // ("go on")
    stick(&mut h, &["PadRight", "PadA"], &["PadA"], 1.0);
    assert_eq!(h.menu(), None);
    for (held, x) in [(&["PadRight", "PadA"][..], 1.0), (&["PadRight"], 1.0), (&["PadRight", "PadX"], 1.0), (&[], 0.0), (&[], 0.0)] {
        assert_eq!(stick(&mut h, held, &[], x), nothing, "{held:?}");
        h.w.app.advance(1, &|_| false); // (a tick before the next look at the pads)
        assert_eq!(h.is("pad"), nothing, "{held:?}");
    }
    assert_eq!(stick(&mut h, &["PadRight"], &["PadRight"], 1.0), json!([["PadRight"], ["PadRight"], 1.0]));
}

#[test]
fn a_pads_button_pressed_while_something_else_has_the_pads_is_not_told_later() {
    let press = |h: &mut Hands, b: &str| {
        h.pads = pad(&[b], &[b]);
        h.go(vec![], 1);
        h.pads = pad(&[b], &[]);
    };
    // while an earlier moment is looked at. (The pause menu came as the game went on)
    let mut h = Hands::at(look());
    h.wait(5);
    h.w.app.look(2);
    press(&mut h, "PadStart");
    h.w.app.dev_close("closed");
    h.wait(3);
    assert_eq!((h.w.app.play.s.looking(), h.menu()), (false, None));
    // and until all is let go of after a player's report. (The menu opened then was closed in the next frame)
    let mut l = look();
    l["export"] = json!({"reports": true});
    let mut h = Hands::at(l);
    (h.w.app.tools, h.w.app.dev_open, h.w.app.play.args.exported) = (false, false, true);
    h.tap(Key::F12);
    h.tap(Key::Escape);
    press(&mut h, "PadB");
    h.tap(Key::Escape);
    h.wait(3);
    assert_eq!((h.w.app.player_reporting(), h.menu()), (false, Some("stop")));
    // ... or while one is written over a menu
    h.pads = pad(&[], &[]);
    h.tap(Key::F12);
    assert!(h.w.app.player_reporting());
    press(&mut h, "PadB");
    h.tap(Key::Escape);
    h.wait(3);
    assert_eq!((h.w.app.player_reporting(), h.menu()), (false, Some("stop")));
}

#[test]
fn with_nothing_to_look_back_at_its_key_takes_no_other_from_the_game() {
    let mut h = Hands::at(look());
    h.down(Key::ArrowRight);
    h.go(vec![key(Key::R, true), key(Key::R, false)], 0); // (a new start, and no tick yet)
    h.tap(Key::OpenBracket);
    assert_eq!((h.w.app.play.s.looking(), h.is("dx"), h.w.app.dev_open), (false, json!(1), true));
}

#[test]
fn a_new_key_chosen_while_the_tools_hold_the_game_leaves_nothing_held() {
    let mut h = Hands::at(look());
    h.down(Key::ArrowRight);
    assert_eq!(h.is("dx"), json!(1));
    h.w.app.paused = true;
    h.tap(Key::Escape);
    h.choose("keys");
    h.w.app.remap = Some((2, false));
    h.tap(Key::Enter);
    h.tap(Key::J);
    assert!(h.w.app.play.keys.iter().any(|k| k == "J"));
    h.tap(Key::Escape);
    h.tap(Key::Escape);
    assert!(h.menu().is_none() && h.w.app.paused);
    h.up(Key::ArrowRight);
    h.w.app.paused = false;
    h.wait(5);
    assert_eq!(h.is("dx"), json!(0));
}

#[test]
fn a_key_screen_that_waits_for_a_key_takes_every_key() {
    for exported in [false, true] {
        // (Alt+Enter is full screen too)
        for (k, name, with) in [(Key::F11, "F11", egui::Modifiers::NONE), (Key::F12, "F12", egui::Modifiers::NONE), (Key::Enter, "Enter", egui::Modifiers::ALT)] {
            let mut l = look();
            l["export"] = json!({"reports": true});
            let mut h = Hands::at(l);
            (h.w.app.play.args.exported, h.w.app.tools) = (exported, !exported);
            h.tap(Key::Escape);
            h.choose("keys");
            h.w.app.remap = Some((2, false));
            h.tap(Key::Enter);
            assert_eq!(h.w.app.remap, Some((2, true)));
            h.go(vec![Event::ModifiersChanged(with)], 1);
            h.tap(k);
            assert!(h.w.app.play.keys.iter().any(|x| x == name), "{name}, exported {exported}");
            assert_eq!((h.asked().len(), h.w.app.reporting, h.w.app.player_reporting()), (0, false, false), "{name}, exported {exported}: and nothing else");
        }
    }
}

#[test]
fn on_the_key_screen_a_long_name_leaves_its_keys_their_room() {
    for (label, keys) in [("무기를 바꾸고 바로 쏘기", ["LeftShift", "RightShift", "PadR1"]), ("Switch to the last weapon", ["LeftShift", "RightShift", "PadR1"]), ("점프", ["Space", "Up", "PadA"])] {
        for size in [[960, 540], [640, 360], [320, 180]] {
            let mut l = look();
            l["screen"] = json!({"size": size});
            l["input"]["buttons"] = json!([{"command": "set", "field": "to", "with": {"what": "jump"}, "keys": keys, "label": label}]);
            let mut h = Hands::at(l);
            h.tap(Key::Escape);
            h.choose("keys");
            h.wait(1);
            let place = |what: &str| h.words().into_iter().find(|w| w.0 == what).unwrap_or_else(|| panic!("{what}: {:?}", h.words())).1;
            assert!(place(label).max.x <= place(&keys.join("  ")).min.x + 0.5, "{label} at {size:?}");
        }
    }
}

#[test]
fn the_windows_own_keys_work_while_the_menus_are_still_let_go_of() {
    for k in [Key::Escape, Key::F12, Key::P, Key::R] {
        let mut h = Hands::at(look());
        h.wait(20);
        h.tap(Key::Escape);
        h.down(Key::ArrowRight); // (in the menu)
        h.tap(Key::Enter); // "go on"
        h.wait(5);
        assert!(h.w.app.let_go && h.menu().is_none() && h.is("dx") != json!(1), "the game has no key yet");
        h.tap(k);
        h.wait(1);
        let app = &h.w.app;
        assert_eq!([app.menu.is_some(), app.reporting, app.game_pause, app.play.s.tick() < 10], [Key::Escape, Key::F12, Key::P, Key::R].map(|x| x == k), "{k:?}");
    }
}

#[test]
fn what_was_said_in_the_tick_the_rules_failed_in_is_said_again() {
    let mended = |h: &mut Hands| {
        assert!(h.w.app.paused && h.w.app.play.s.failed().is_some());
        h.w.app.new_rules(Box::new(InProc::<Plain>::new()), None).unwrap();
    };
    // a direction and a jump that are let go of just then, and one that is taken up
    let mut h = Hands::at(look());
    h.go(vec![key(Key::ArrowRight, true), key(Key::Space, true)], 1);
    h.wait(3);
    assert_eq!((h.is("dx"), h.is("jump")), (json!(1), json!(true)));
    h.w.app.play.s.dispatch(json!({"type": "boom"})).unwrap();
    h.go(vec![key(Key::ArrowRight, false), key(Key::Space, false), key(Key::ArrowLeft, true)], 1);
    mended(&mut h);
    h.wait(3);
    assert_eq!((h.is("dx"), h.is("jump")), (json!(-1), json!(false)));
    // the end of the game's own pause: rules with a mistake come in while its menu is open, and "go on" shows it
    let mut h = Hands::at(look());
    h.tap(Key::Escape);
    h.wait(3);
    h.w.app.new_rules(Box::new(InProc::<Broken>::new()), None).unwrap();
    h.wait(3);
    assert!(!h.w.app.paused && h.w.app.play.game_paused());
    h.choose("go on");
    h.wait(1);
    mended(&mut h);
    h.wait(3);
    h.down(Key::ArrowRight);
    assert_eq!((h.w.app.play.game_paused(), h.is("dx")), (false, json!(1)));
}

#[test]
fn a_game_looked_back_at_waits_for_play_though_its_rules_are_mended() {
    for back in [false, true] {
        let mut h = Hands::at(look());
        h.wait(10);
        h.w.app.play.s.dispatch(json!({"type": "boom"})).unwrap();
        h.wait(1);
        h.w.app.look(5);
        if back {
            h.w.app.look_end();
        }
        let at = h.w.app.play.s.live_tick();
        h.w.app.new_rules(Box::new(InProc::<Plain>::new()), None).unwrap();
        h.wait(3);
        assert_eq!((h.w.app.paused, h.w.app.play.s.looking(), h.w.app.play.s.tick()), (true, false, at));
    }
    // (nor does it go on under an AI's offer, which is over the game where there are no tools: it does after the answer)
    let mut h = Hands::at(look());
    h.w.app.play.s.dispatch(json!({"type": "boom"})).unwrap();
    h.wait(1);
    h.offer();
    h.w.app.new_rules(Box::new(InProc::<Plain>::new()), None).unwrap();
    let at = h.w.app.play.s.tick();
    h.wait(3);
    assert_eq!((h.w.app.stopped(), h.w.app.play.s.tick()), (true, at));
    h.w.app.choose(Some(0));
    h.wait(3);
    assert_eq!((h.w.app.stopped(), h.w.app.play.s.tick()), (false, at + 3));
}

#[test]
fn new_rules_wait_for_a_report_that_is_written() {
    let mut h = Hands::at(look());
    h.wait(30);
    h.tap(Key::F12);
    h.w.app.building = true;
    let swap = |h: &Hands, n: i64| h.w.say(json!({"t": "swap", "exe": h.w.file("no such rules"), "build_id": n}));
    let said = |h: &Hands, what: &str| h.w.app.notices.iter().filter(|n| n.1.starts_with(what)).count();
    let tried = |h: &Hands| said(h, "새 규칙 적용 실패");
    h.w.say(json!({"t": "swap", "at": 100_000, "exe": "", "build_id": 0})); // (a script's, of later)
    for n in 1..3 {
        swap(&h, n);
        h.wait(3);
    }
    // (the last of them alone; and one that is built meanwhile, and one that does not build, are said)
    assert_eq!((h.w.app.building, tried(&h), said(&h, "새 규칙은 리포트를 마치면")), (false, 0, 2));
    assert_eq!(h.w.app.control_held.iter().map(|m| m["build_id"].clone()).collect::<Vec<_>>(), [json!(0), json!(2)]);
    h.w.say(json!({"t": "building"}));
    h.wait(3);
    assert!(h.w.app.building);
    h.w.say(json!({"t": "build_failed", "error": "error: no"}));
    h.wait(3);
    assert!(!h.w.app.building && h.w.app.build_error.is_some());
    h.w.app.far_report("he falls through the floor", true);
    h.wait(4);
    assert!(tried(&h) == 1 && h.w.app.control_held.len() == 1 && h.w.app.build_error.is_some());
    let r = std::fs::read_to_string(h.w.app.play.args.home.join("bug_reports").join("r001.json")).unwrap();
    let r: Value = serde_json::from_str(&r).unwrap();
    assert!(r["trigger_tick"].as_i64().unwrap() - r["keyframe"]["tick"].as_i64().unwrap_or(0) >= 30, "{}", r["trigger_tick"]);
    // (without a report they come in at once, and what did not build is forgotten)
    swap(&h, 3);
    h.wait(1);
    assert!(tried(&h) == 2 && h.w.app.build_error.is_none());
}

#[test]
fn what_makes_the_game_stand_opens_the_developer_window_that_says_so() {
    // the look-back key
    let mut h = Hands::at(look());
    h.wait(10);
    h.w.app.dev_open = false;
    h.tap(Key::OpenBracket);
    assert!(h.w.app.play.s.looking() && h.w.app.dev_open);
    // rules that fail; they go on when they are mended, and when the level begins again or a save is loaded
    for how in ["mended", "R", "a save"] {
        for tools in [true, false] {
            let mut h = Hands::at(look());
            assert!(h.w.app.save_game("save"));
            (h.w.app.dev_open, h.w.app.tools) = (false, tools);
            h.w.app.play.s.dispatch(json!({"type": "boom"})).unwrap();
            h.wait(2);
            assert_eq!((h.w.app.paused, h.w.app.dev_open), (true, tools));
            match how {
                "mended" => h.w.app.new_rules(Box::new(InProc::<Plain>::new()), None).unwrap(),
                "R" => h.w.app.restart(),
                _ => assert!(h.w.app.load_game("save")),
            }
            let at = h.w.app.play.s.tick();
            h.wait(3);
            assert!(!h.w.app.paused && h.w.app.play.s.tick() == at + 3, "{how}, tools {tools}");
        }
    }
    // closed while they fail, it stays closed; and it names the reason when it is opened again
    let mut h = Hands::at(look());
    let fail = |h: &mut Hands| {
        h.w.app.play.s.dispatch(json!({"type": "boom"})).unwrap();
        h.w.app.paused = false;
        h.wait(2);
        assert!(h.w.app.paused && h.w.app.dev_open);
    };
    let said = |h: &Hands| h.w.app.notices.back().unwrap().1.clone();
    fail(&mut h);
    let why = said(&h);
    assert!(why.contains("boom"), "{why}");
    for _ in 0..2 {
        h.w.app.dev_close("닫음");
        h.wait(3);
        assert_eq!((h.w.app.paused, h.w.app.dev_open, said(&h)), (true, false, why.clone()));
    }
    // (one more tick, by its button, changes nothing: the reason is the same, and mended, they go on)
    h.w.app.advance(1, &|_| false);
    assert_eq!(said(&h), why);
    h.w.app.new_rules(Box::new(InProc::<Plain>::new()), None).unwrap();
    h.wait(3);
    assert!(!h.w.app.paused && !h.w.app.dev_open);
    fail(&mut h);
    // (played on from a moment before that, the game is well, and the window may be closed at once)
    let mut h = Hands::at(look());
    h.wait(10);
    fail(&mut h);
    h.w.app.look(5);
    h.w.app.play_from_look();
    h.w.app.dev_close("닫음");
    h.wait(3);
    assert_eq!((h.w.app.paused, h.w.app.play.s.tick(), said(&h).contains("boom")), (false, 8, false));
    // rules that refuse a command of a replay are well, but no tick goes by with it: each refusal is told once
    let mut h = Hands::at(look());
    let refuses = |h: &mut Hands, what: &str, why: &str| {
        h.w.app.play.script = Some(vec![json!({"tick": h.w.app.play.s.tick(), "cmd": {"type": what}})]);
        (h.w.app.dev_open, h.w.app.paused) = (false, false);
        h.wait(1);
        assert!(h.w.app.paused && h.w.app.dev_open && said(h).contains(why), "{}", said(h));
        h.w.app.dev_close("닫음");
        h.wait(3);
        assert!(h.w.app.paused && !h.w.app.dev_open && said(h).contains(why), "{}", said(h));
    };
    refuses(&mut h, "buy", "not enough gold");
    refuses(&mut h, "nothing", "unknown command");
    (h.w.app.play.script, h.w.app.paused) = (None, false);
    let at = h.w.app.play.s.tick();
    h.wait(3);
    assert_eq!((h.w.app.paused, h.w.app.dev_open, h.w.app.play.s.tick()), (false, false, at + 3));
    refuses(&mut h, "nothing", "unknown command");
    h.w.app.play.script = None;
    fail(&mut h);
    // (rules that end beside the ticks, after they refused something: the next tick says that)
    let mut h = Hands::at(look());
    h.w.app.new_rules(Box::new(EndsDrawing(InProc::new(), None)), None).unwrap();
    refuses(&mut h, "nothing", "unknown command");
    (h.w.app.play.script, h.w.app.paused) = (None, false);
    h.wait(3);
    h.w.app.play.s.draw_ops([9.0, 9.0]).unwrap_err();
    h.wait(1);
    assert!(h.w.app.paused && h.w.app.dev_open && said(&h).contains("it ended"), "{}", said(&h));
    // (a stop of the person's own stays through new rules, be it that they failed in the one tick that was let go by)
    for fails in [false, true] {
        let mut h = Hands::at(look());
        h.w.app.paused = true;
        if fails {
            h.w.app.play.s.dispatch(json!({"type": "boom"})).unwrap();
            h.w.app.advance(1, &|_| false);
            assert!(h.w.app.play.s.failed().is_some());
        }
        h.w.app.new_rules(Box::new(InProc::<Plain>::new()), None).unwrap();
        assert!(h.w.app.paused, "failed {fails}");
    }
}

#[test]
fn control_held_and_another_key_are_two_keys_of_the_game_and_nothing_else() {
    // (look_json.md: the window has six keys of its own, and what the game names in `input` is the game's)
    let mut l = look();
    l["input"]["axes"][0]["pos"] = json!(["LeftControl"]);
    l["input"]["buttons"][0]["keys"] = json!(["Q", "Minus"]);
    let control = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    let say = |k: Key, pressed: bool| Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers: control };
    let seen = [Key::Q, Key::Minus].map(|k| {
        let mut h = Hands::at(l.clone());
        h.go(vec![Event::ModifiersChanged(control), say(Key::ControlLeft, true)], 1);
        h.go(vec![say(k, true)], 1);
        let now = (k, h.is("dx"), h.is("jump"), h.asked());
        h.go(vec![say(k, false)], 1);
        (now, h.w.ctx.zoom_factor())
    });
    let right = |k: Key| ((k, json!(1), json!(true), Vec::<String>::new()), 1.0);
    assert_eq!(seen, [right(Key::Q), right(Key::Minus)], "((the key, he sneaks, he jumps, what is asked of the system), the window's scale)");
}

#[test]
fn escape_does_not_go_on_without_saving_when_that_item_is_the_one_the_documents_show() {
    for page in [include_str!("../../../../docs/dev/look_json.md"), include_str!("../../../../docs/dev/ko/look_json.md")] {
        let goes_on: Value = serde_json::from_str(page.split('`').find(|t| t.starts_with("{\"command\": {\"type\": \"pause\"")).expect("it says which")).unwrap();
        let mut l = look();
        l["auto_menus"] = json!([{"if": "over", "menu": "night"}]);
        l["menus"]["night"] = json!({"items": [{"text": "save", "do": "save"}, {"text": "go on without saving", "do": goes_on}]});
        let mut h = Hands::at(l);
        h.w.app.play.s.dispatch(set("over", json!(true))).unwrap();
        h.wait(40);
        h.tap(Key::Escape);
        h.wait(2);
        assert_eq!(h.menu(), Some("night"));
        h.choose("go on without saving");
        h.wait(2);
        assert_eq!((h.menu(), h.w.app.play.game_paused(), h.w.app.save_path("save").is_file()), (None, false, false));
    }
}

#[test]
fn a_menu_that_opens_by_itself_stands_on_its_first_item_though_down_is_held_from_the_game() {
    // (as the "clear" menu of Delve, where one walks down with that key)
    let mut l = look();
    l["auto_menus"] = json!([{"if": "over", "menu": "clear"}]);
    l["menus"]["clear"] = json!({"items": [{"text": "again", "do": "restart"}, {"text": "quit", "do": "quit"}]});
    let over = |by_pad: bool| {
        let mut h = Hands::at(l.clone());
        (0..2).for_each(|_| h.tap(Key::Escape)); // (one was open before)
        // (a key that is held is said again and again by the system)
        let hold = |h: &mut Hands, frames: i64| for _ in 0..frames {
            h.pads = if by_pad { pad(&["PadDown"], &[]) } else { vec![] };
            h.go(if by_pad { vec![] } else { vec![key(Key::ArrowDown, true)] }, 1);
        };
        hold(&mut h, 10);
        h.w.app.play.s.dispatch(set("over", json!(true))).unwrap();
        hold(&mut h, 1);
        assert_eq!(h.menu(), Some("clear"));
        hold(&mut h, 40); // (it takes keys by now)
        // (nor is it one on the key screen, opened from there with the mouse)
        h.w.app.remap = Some((0, false));
        hold(&mut h, 3);
        let row = h.w.app.remap.take();
        h.pads = pad(&[], &[]);
        h.go(if by_pad { vec![] } else { vec![key(Key::ArrowDown, false)] }, 1);
        let on = h.w.app.menu_items()[h.w.app.menu.clone().unwrap().1].1.clone();
        h.wait(40); // (it takes keys by now)
        h.tap(Key::Enter);
        assert_eq!(h.menu(), None);
        (on, row, h.asked())
    };
    let again = ("again".to_string(), Some((0, false)), Vec::<String>::new());
    assert_eq!([over(true), over(false)], [again.clone(), again], "the pad's Down is held, and the keyboard's");
}

/// The rules that the documents give a menu which the mouse opens (input_hook.md) and a title screen with a bell (sound_hook.md).
struct Recipes;

impl Game for Recipes {
    type E = Thing;
    type G = Vals;
    type Scene = JsonScene;
    const NAME: &'static str = "stage";
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Stage::scene(text, name) }
    fn new_globals() -> Vals { Stage::new_globals() }
    fn populate(w: &mut W) -> Result<(), String> { Stage::populate(w) }
    fn describe() -> Value { Stage::describe() }
    fn validate(w: &W, c: &Value) -> Result<(), String> { Stage::validate(w, c) }
    fn command(w: &mut W, c: &Value) { Stage::command(w, c) }
    fn paused(w: &mut W, _: &[Value]) {
        Stage::command(w, &set("asked", json!(false)));
        if !w.g.is("begun") && w.tick % 180 == 0 {
            w.emit("bell", 0, || json!({}));
        }
    }
    fn systems(w: &mut W) { Stage::command(w, &set("begun", json!(true))) }
}

#[test]
fn the_bell_that_the_documents_show_rings_on_the_title_screen_and_in_no_other_menu() {
    for page in [include_str!("../../../../docs/dev/sound_hook.md"), include_str!("../../../../docs/dev/ko/sound_hook.md")] {
        assert!(page.contains(r#"`fn paused(w: &mut W, _: &[Value]) { if !w.g.begun && w.tick % 180 == 0 { w.emit("bell", 0, || json!({})); } }`"#), "(what `Recipes` does)");
    }
    let mut l = look();
    l["menus"]["title"] = json!({"items": [{"text": "start", "do": "resume"}]});
    l["menus"]["stop"] = json!({"items": [{"text": "to the title", "do": "menu:title"}]});
    let mut h = Hands::on::<Recipes>(l);
    let bells = |h: &mut Hands| {
        h.w.app.log.clear();
        (0..100).for_each(|_| h.go(vec![], 4)); // (a slow computer: four ticks a frame)
        h.w.app.log.iter().filter(|(_, line)| line.contains("  bell  ")).count()
    };
    h.w.app.restart();
    h.w.app.open_menu("title"); // (the window opens it before the first tick)
    assert_eq!(bells(&mut h), 3, "at once, and then every three seconds");
    h.choose("start");
    h.wait(5);
    h.tap(Key::Escape);
    assert_eq!(h.menu(), Some("stop"));
    assert_eq!(bells(&mut h), 0);
    h.choose("to the title");
    assert_eq!((bells(&mut h), h.menu()), (0, Some("title")), "(the pages say so: the rules do not know which menu is open)");
}

#[test]
fn the_menu_for_the_mouse_that_the_documents_show_opens_at_each_click_and_not_after_a_load() {
    for page in [include_str!("../../../../docs/dev/input_hook.md"), include_str!("../../../../docs/dev/ko/input_hook.md")] {
        assert!(page.contains("`fn paused(w: &mut W, _: &[Value]) { w.g.asked = false; }`"), "(what `Recipes` does)");
        let opens = page.split('`').find(|t| t.starts_with("\"auto_menus\"")).unwrap();
        let mut l = look();
        l["auto_menus"] = serde_json::from_str::<Value>(&format!("{{{opens}}}")).unwrap()["auto_menus"].clone();
        l["menus"]["pause"] = json!({"items": [{"text": "go on", "do": "resume"}, {"text": "save", "do": "save"}]});
        let mut h = Hands::on::<Recipes>(l);
        h.wait(30);
        for item in ["go on", "go on", "save"] {
            h.w.app.play.s.dispatch(set("asked", json!(true))).unwrap(); // (the click; the next one comes at once)
            h.wait(40);
            assert_eq!(h.menu(), Some("pause"));
            h.choose(item);
            h.wait(1);
            assert_eq!(h.menu(), None);
        }
        assert!(h.w.app.load_game("save"));
        h.wait(40);
        assert_eq!(h.menu(), None);
    }
}

#[test]
fn a_condition_of_one_tick_passes_its_menu_by_on_a_slow_computer_and_one_kept_as_the_documents_say_does_not() {
    for page in [include_str!("../../../../docs/dev/look_json.md"), include_str!("../../../../docs/dev/ko/look_json.md")] {
        let row = page.lines().find(|l| l.starts_with("| `auto_menus` |")).unwrap();
        assert!(row.contains("`Game::paused`") && row.contains("`asked`"), "(what `Recipes` does)");
    }
    let mut l = look();
    l["auto_menus"] = json!([{"if": "tick == 30", "menu": "more"}, {"if": "asked", "menu": "stop"}]);
    let opens = |ticks: i64, asked: bool| {
        let mut h = Hands::on::<Recipes>(l.clone());
        if asked {
            h.w.app.play.s.dispatch(set("asked", json!(true))).unwrap();
        }
        (0..40).find_map(|_| {
            h.go(vec![], ticks);
            h.menu().map(String::from)
        })
    };
    assert_eq!([opens(1, false), opens(4, false), opens(4, true)], [Some("more".into()), None, Some("stop".into())]);
}

#[test]
fn what_goes_down_after_a_menu_closed_is_the_games_once_what_was_held_then_is_up() {
    let mut l = look();
    l["input"]["axes"][0]["pos"] = json!(["Right", "PadRight"]);
    // Enter on "go on", and the other hand is on Right before Enter is up
    let mut h = Hands::at(l.clone());
    h.tap(Key::Escape);
    h.down(Key::Enter);
    assert_eq!(h.menu(), None);
    h.down(Key::ArrowRight);
    h.up(Key::Enter);
    h.wait(60);
    let keys = h.is("dx");
    // the same with a pad: A on "go on", and the thumb is on the stick before A is up
    let mut h = Hands::at(l);
    h.tap(Key::Escape);
    for (held, hit, frames) in [(&["PadA"][..], &["PadA"][..], 1), (&["PadA", "PadRight"], &[], 1), (&["PadRight"], &[], 60)] {
        h.pads = pad(held, hit);
        h.go(vec![], 1);
        h.pads = pad(held, &[]);
        h.wait(frames - 1);
    }
    assert_eq!(h.menu(), None);
    assert_eq!((keys, h.is("dx")), (json!(1), json!(1)), "Right, and the stick, are held for a second");
    // Right goes down in a look back that began as the menu had just closed, and the game goes on out of it
    let closed = || {
        let mut h = Hands::at(look());
        h.wait(5);
        h.tap(Key::Escape);
        h.tap(Key::Escape);
        assert_eq!(h.menu(), None);
        h
    };
    let mut h = closed();
    h.w.app.look(2);
    h.down(Key::ArrowRight);
    h.w.app.play_on();
    h.wait(2);
    assert_eq!(h.is("dx"), json!(1), "nothing was held as the menu closed");
    // Right is held as the game hears again, and up before its next tick
    let mut h = closed();
    h.down(Key::ArrowRight);
    h.go(vec![], 0);
    h.up(Key::ArrowRight);
    assert_eq!(h.is("dx"), json!(1), "however short it was");
    // the input hook is told of all that is held then as of what goes down now, and once
    let mut h = Hands::on::<Hero<false, true>>(look());
    h.tap(Key::Escape);
    h.down(Key::Enter);
    h.pads = pad(&["PadX"], &["PadX"]);
    let at = Pos2::new(5.0, 5.0);
    h.go(vec![key(Key::ArrowRight, true), Event::PointerMoved(at), button(at, true)], 1);
    h.pads = pad(&["PadX"], &[]);
    h.up(Key::Enter);
    let hit = [(); 2].map(|_| {
        h.wait(1);
        (h.is("hit"), h.is("pad")[1].clone())
    });
    assert_eq!(hit, [(json!([["Right"], true]), json!(["PadX"])), (json!([[], false]), json!([]))]);
}

#[test]
fn a_pads_start_opens_the_menu_as_esc_does_though_the_stick_is_held_since_the_last_one() {
    for start in [false, true] {
        let mut h = Hands::at(look());
        let press = |h: &mut Hands, b: &str| {
            h.pads = pad(&["PadRight", b], &[b]);
            h.go(vec![], 1);
            h.pads = pad(&["PadRight"], &[]); // (the stick stays where it is)
            h.wait(3);
        };
        press(&mut h, "PadStart");
        assert_eq!(h.menu(), Some("stop"));
        press(&mut h, "PadB");
        assert_eq!(h.menu(), None);
        if start { press(&mut h, "PadStart") } else { h.tap(Key::Escape) }
        assert_eq!(h.menu(), Some("stop"), "{}", if start { "a pad's Start" } else { "Esc" });
    }
}

#[test]
fn an_input_hook_that_comes_with_new_rules_is_told_of_no_press_of_before() {
    let mut h = Hands::at(look()); // (rules without one)
    for b in ["PadA", "PadX", "PadB"] {
        h.pads = pad(&[b], &[b]);
        h.go(vec![], 1);
        h.pads = pad(&[], &[]);
        h.wait(1);
    }
    h.wait(300);
    h.w.app.new_rules(Box::new(InProc::<Hero<false, true>>::new()), None).unwrap();
    h.wait(1);
    assert_eq!(h.is("pad"), json!([[], [], 0.0]), "[held, pressed since the last call, the stick]");
}

#[path = "courses.rs"]
mod courses;
