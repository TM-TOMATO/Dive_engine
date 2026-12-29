//! Both windows in a test, with no window: the game's on a thread of its own, the developer's here,
//! and their real line between them. What one of them does when the other closes, waits, starts over
//! or gets new rules.

use super::super::testing::{look, rect, Rebuilt, Shop, Win};
use super::*;
use crate::backend::InProc;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

const NEXT: &str = "다음 틱에 실행됩니다";
const BACK: &str = "되감아 보는 중에는 보낼 수 없습니다 (Esc로 지금으로)";

type Job = Box<dyn FnOnce(&mut Win) + Send>;

/// The game's window: its thread does what a frame of it does with the launcher and the developer
/// window. No tick goes by but those a test asks for.
struct Game {
    jobs: Sender<Job>,
}

impl Game {
    fn new(tabs: Value) -> Game {
        Game::over::<Shop>(tabs)
    }

    fn over<GM: dive_core::Game + 'static>(tabs: Value) -> Game {
        let (jobs, todo) = channel::<Job>();
        std::thread::spawn(move || {
            let mut w = Win::over::<GM>(tabs);
            w.app.tools = true;
            loop {
                match todo.recv_timeout(Duration::from_millis(1)) {
                    Ok(job) => job(&mut w),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                w.app.control();
                if std::mem::take(&mut w.app.look_new) {
                    w.app.own_look(&w.ctx);
                }
                if w.app.far.child.is_some() {
                    w.app.far_frame(&w.ctx);
                }
            }
        });
        Game { jobs }
    }

    /// Done in the game's window, before its next frame.
    fn ask<T: Send + 'static>(&self, job: impl FnOnce(&mut Win) -> T + Send + 'static) -> T {
        let (tell, told) = channel();
        self.jobs.send(Box::new(move |w| drop(tell.send(job(w))))).unwrap();
        told.recv().unwrap()
    }

    /// The game's window has done all that was asked of it here and waits, until the sender is dropped; and
    /// all it had said by then.
    fn held(&self, d: &Win) -> (Sender<()>, Vec<Value>) {
        let ((go, wait), asked) = (channel::<()>(), d.app.far.asked);
        self.jobs.send(Box::new(move |w| {
            while w.app.far.acked < asked {
                std::thread::sleep(Duration::from_millis(1));
                w.app.far_frame(&w.ctx);
            }
            w.app.far_send(&json!({"t": "held"}));
            let _ = wait.recv();
        })).unwrap();
        let (mut said, since) = (Vec::new(), Instant::now());
        while said.last().is_none_or(|m: &Value| m["t"] != "held") {
            assert!(since.elapsed() < Duration::from_secs(20), "the game's window does not come round");
            std::thread::sleep(Duration::from_millis(1));
            said.extend(d.app.far_lines().unwrap());
        }
        said.pop();
        (go, said)
    }

    /// A developer window is opened (`far_spawn` and `run_tools`, with pipes for a process). Its first
    /// frame comes before the game's window has said more than what the game is.
    fn open(&self) -> Win {
        let (from_tools, to_game) = std::io::pipe().unwrap();
        let (from_game, to_tools) = std::io::pipe().unwrap();
        let (here, there) = (Wire::new(Box::new(to_game), from_game, || {}), Wire::new(Box::new(to_tools), from_tools, || {}));
        let ((tell, told), (go, wait)) = (channel(), channel::<()>());
        self.jobs.send(Box::new(move |w| {
            // (a process that ends by itself)
            let proc = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
            w.app.dev_open = true;
            w.app.far_meet(Child { proc, wire: there });
            tell.send((w.app.play.args.clone(), w.dir.clone())).unwrap();
            while wait.recv_timeout(Duration::from_millis(1)) == Err(RecvTimeoutError::Timeout) {
                // (it answers what it is asked)
                let said = w.app.far.child.as_ref().unwrap().wire.take();
                said.into_iter().for_each(|m| w.app.far_said(m));
            }
        })).unwrap();
        let (args, dir) = told.recv().unwrap();
        let (mut said, since) = (here.take(), Instant::now());
        while said.is_empty() {
            assert!(since.elapsed() < Duration::from_secs(20), "the game's window says no word to the one opened");
            std::thread::sleep(Duration::from_millis(1));
            said = here.take();
        }
        let hello = said.remove(0);
        let mut app = tools_app(args, &hello, here).unwrap();
        app.far_kept(&hello["keep"]);
        app.control_held = said;
        let mut d = Win::of(app, dir, channel().0);
        drop(go);
        settle(&mut d);
        d
    }

    /// Its close button.
    fn close(&self, d: Win) {
        let mut d = d;
        d.app.far_bye(&egui::Context::default());
        drop(d);
        self.gone();
    }

    /// The game's window has seen that the developer window is gone.
    fn gone(&self) {
        let since = Instant::now();
        while self.ask(|w| w.app.far.child.is_some()) {
            assert!(since.elapsed() < Duration::from_secs(20), "the game's window does not see that the other is gone");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// look.json is written, and the launcher says so.
    fn write(&self, text: String) {
        self.ask(move |w| {
            std::fs::write(w.file("look.json"), text).unwrap();
            w.say(json!({"t": "look"}));
        });
    }

    fn tabs(&self, tabs: Value) {
        self.write(look(&tabs));
    }

    fn ticks(&self, n: i64) {
        self.ask(move |w| w.app.advance(n, &|_| false));
    }

    fn queue(&self) -> crate::session::Queue {
        self.ask(|w| w.app.play.s.queue())
    }

    /// The rules are rebuilt, with a command more ("dev_gold").
    fn rebuilt(&self) {
        self.ask(|w| w.app.new_rules(Box::new(InProc::<Rebuilt>::new()), None)).unwrap();
    }
}

/// Frames of the developer window until the game's window has done all that was asked of it here, and
/// what it said meanwhile is in.
fn settle(d: &mut Win) {
    d.app.far_do(json!({"do": "answer"}));
    let since = Instant::now();
    while d.app.far.acked_in < d.app.far.asked {
        assert!(since.elapsed() < Duration::from_secs(20), "the game's window says nothing");
        d.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(1));
    }
    d.frame(Vec::new());
}

fn paused(d: &mut Win, on: bool) {
    d.app.stop(on);
    d.app.far_after(false); // (told in the frame it is pressed in: the game's word of before does not undo it)
    settle(d);
    assert_eq!(d.app.paused, on);
}

fn press(d: &mut Win, label: &str) {
    d.press(label);
    settle(d);
}

fn set(d: &mut Win, part: &str, value: Value) {
    d.app.tool_script(&json!({"tab": "가게", "part": part, "value": value}));
    settle(d);
}

/// What the part with this label shows, and what is said under it.
fn shows(d: &Win, label: &str) -> (Value, Vec<String>) {
    (d.part(label)["value"].clone(), d.says(label).iter().map(|s| s.to_string()).collect())
}

fn notices(d: &Win) -> Vec<String> {
    d.app.notices.iter().map(|n| n.1.clone()).collect()
}

fn none() -> Vec<String> {
    Vec::new()
}

fn buy(price: i64) -> Value {
    json!({"part": "button", "label": format!("{price}에 사기"), "command": {"type": "buy", "price": price}})
}

fn slider(label: &str, command: Value) -> Value {
    json!({"part": "slider", "label": label, "min": 0, "max": 9, "step": 1, "value": 1, "command": command})
}

/// A slider that sends something the rules take, whatever it is, and one that buys.
fn tab() -> Value {
    json!([{"name": "가게", "parts": [buy(1), buy(3), slider("보기", json!({"type": "look", "at": "$value"})), slider("값", json!({"type": "buy", "price": "$value"})),
        {"part": "slider", "label": "금", "min": 0, "max": 9, "step": 1, "shows": "gold", "command": {"type": "look", "at": "$value"}},
        {"part": "slider", "label": "이름만", "name": "n", "min": 0, "max": 9, "step": 1, "value": 1}]}])
}

#[test]
fn a_level_changed_in_the_developer_window_is_written_by_the_game_which_starts_it_again() {
    let g = Game::over::<Rebuilt>(tab());
    let mut d = g.open();
    g.ticks(3);
    settle(&mut d);
    let (text, level) = (r#"{"entities": [], "wide": 30}"#, d.app.play.args.level.clone());
    assert_eq!(d.app.level_change(&level, vec![dive_core::Tool::level(text)]), Ok(()));
    settle(&mut d);
    assert_eq!(g.ask(|w| (std::fs::read_to_string(&w.app.play.args.level).unwrap(), w.app.play.s.tick(), w.app.play.s.level_text.clone())), (text.to_string(), 0, text.to_string()));
    assert_eq!((d.app.play.s.tick(), d.app.play.s.level_text.as_str()), (0, text));
    // what the rules cannot read stays unwritten, and the developer window is told why
    let no = d.app.level_change(&level, vec![dive_core::Tool::level("[")]).unwrap_err();
    assert!(no.contains("시작할 수 없는 레벨"), "{no}");
    assert_eq!(d.app.level_change(&level, vec![dive_core::Tool::undo()]), Ok(()));
    settle(&mut d);
    assert_eq!(g.ask(|w| std::fs::read_to_string(&w.app.play.args.level).unwrap()), r#"{"entities":[]}"#);
}

#[test]
fn what_is_pressed_in_the_developer_window_goes_to_the_game_and_comes_back() {
    let g = Game::new(tab());
    let mut d = g.open();
    paused(&mut d, true);
    assert!(g.ask(|w| w.app.paused));
    press(&mut d, "1에 사기");
    assert_eq!((shows(&d, "1에 사기").1, g.queue().next), (vec![format!("1에 사기: {NEXT}")], vec![1]));
    d.app.advance(1, &|_| false); // (its "a tick" button)
    settle(&mut d);
    assert_eq!((shows(&d, "1에 사기").1, d.state("gold"), g.queue().next), (none(), &json!(4), vec![]));
}

/// (a prompt sent then would be at work for ever in the window it was written in)
#[test]
fn the_developer_window_hears_that_the_launcher_is_gone() {
    let g = Game::new(tab());
    let mut d = g.open();
    d.app.ai_busy = true;
    g.ask(|w| w.app.launcher_gone());
    settle(&mut d);
    assert_eq!((d.app.ai_busy, d.app.ai_steps.back().unwrap().1.as_str()), (false, control::launcher_gone()));
}

#[test]
fn the_developer_window_opened_again_has_all_the_last_one_held() {
    let g = Game::new(tab());
    let mut d = g.open();
    set(&mut d, "값", json!(9)); // (the rules refuse it)
    set(&mut d, "이름만", json!(7));
    paused(&mut d, true);
    press(&mut d, "1에 사기");
    press(&mut d, "3에 사기");
    press(&mut d, "3에 사기");
    set(&mut d, "금", json!(8));
    let all = |d: &Win| ["1에 사기", "3에 사기", "보기", "값", "금", "이름만"].map(|l| shows(d, l));
    let before = all(&d);
    let line = |l: &str, of: &str| vec![format!("{l}: {of}")];
    assert_eq!(before, [(Value::Null, line("1에 사기", NEXT)), (Value::Null, line("3에 사기", &format!("{NEXT} (2번)"))), (json!(1), none()),
        (json!(9), vec!["보내지 못했습니다: only 5 gold is left".into()]), (json!(8), vec![NEXT.into()]), (json!(7), none())]);
    g.close(d);
    let mut d = g.open();
    paused(&mut d, true); // (the game played on, though no tick has gone by here)
    assert_eq!(all(&d), before);
    // a tick goes by while nobody looks: what ran has run, what was refused is told
    g.close(d);
    g.ticks(1);
    d = g.open();
    assert_eq!(d.state("gold"), 1);
    assert_eq!(all(&d), [(Value::Null, none()), (Value::Null, line("3에 사기", "규칙이 받지 않았습니다: only 1 gold is left")), (json!(1), none()),
        (json!(9), vec!["보내지 못했습니다: only 5 gold is left".into()]), (json!(1), none()), (json!(7), none())]);
}

#[test]
fn a_window_closed_while_it_cannot_be_seen_hands_on_what_it_held() {
    let g = Game::new(json!([{"name": "상태", "parts": [{"part": "watch"}]}, tab()[0]]));
    let mut d = g.open();
    d.app.look_tab = 1;
    d.frame(Vec::new());
    set(&mut d, "이름만", json!(7));
    // (eframe draws no frame of a window that is minimized or covered: `App::logic` is all there is)
    let mut raw = egui::RawInput::default();
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let ctx = d.ctx.clone();
    let _ = ctx.run_logic(&raw, |ctx| d.app.far_before(ctx));
    drop(d);
    g.gone();
    let d = g.open();
    assert_eq!((d.app.tab_shown(), d.app.far_keep()["look_tab"].as_str()), (Some("가게"), Some("가게")));
    assert_eq!(shows(&d, "이름만").0, json!(7));
}

#[test]
fn a_scripted_run_draws_while_it_cannot_be_seen() {
    let mut w = Win::new(tab());
    for scripted in [false, true] {
        w.app.play.args.screenshot = scripted.then(|| w.file("out.png"));
        let ctx = w.ctx.clone();
        let out = ctx.run_logic(&egui::RawInput::default(), |ctx| w.app.far_before(ctx));
        assert_eq!(out.viewport_commands.values().flatten().any(|c| *c == egui::ViewportCommand::RequestPaintWhileHidden), scripted);
    }
}

#[test]
fn a_refused_value_and_its_reason_stay_and_go_together() {
    let tabs = |text: &str, command: &str| json!([{"name": "가게", "parts": [{"part": "text", "text": text}, slider("값", json!({"type": command, "price": "$value"}))]}]);
    let g = Game::new(tabs("a", "buy"));
    let mut d = g.open();
    let refused = |n: i64| (json!(n), vec!["보내지 못했습니다: only 5 gold is left".to_string()]);
    set(&mut d, "값", json!(9));
    assert_eq!(shows(&d, "값"), refused(9));
    // look.json is written, for something else; the launcher says so for a changed picture too
    g.tabs(tabs("b", "buy"));
    settle(&mut d);
    assert_eq!((shows(&d, "값"), &d.tab["parts"][0]["value"]), (refused(9), &json!("b")));
    // what was refused was another command: neither is of use any more
    g.tabs(tabs("b", "look"));
    settle(&mut d);
    assert_eq!(shows(&d, "값"), (json!(1), none()));
    // one that was taken, then one that is refused; new rules may take it, so nothing says they do not:
    // it is back at what they took
    g.tabs(tabs("c", "buy"));
    settle(&mut d);
    set(&mut d, "값", json!(2));
    g.ticks(1);
    set(&mut d, "값", json!(8));
    assert_eq!(shows(&d, "값").1, ["보내지 못했습니다: only 3 gold is left"]);
    g.rebuilt();
    settle(&mut d);
    assert_eq!(shows(&d, "값"), (json!(2), none()));
    // ... in the game's window too, while no developer window is there
    set(&mut d, "값", json!(8));
    g.close(d);
    g.rebuilt();
    let d = g.open();
    assert_eq!(shows(&d, "값"), (json!(2), none()));
}

#[test]
fn new_rules_are_heard_of_while_look_json_does_not_read() {
    let tabs = json!([{"name": "가게", "parts": [{"part": "button", "label": "금 50", "command": {"type": "dev_gold", "n": 50}}]}]);
    let g = Game::new(tabs.clone());
    let mut d = g.open();
    let unknown = "규칙에 없는 명령입니다: \"dev_gold\" (규칙에 있다면 describe에도 적어 주세요)";
    assert_eq!(shows(&d, "금 50").1, [unknown]);
    g.write("{ \"view\": ".into());
    settle(&mut d);
    g.rebuilt();
    settle(&mut d);
    assert_eq!(shows(&d, "금 50").1, none(), "the tabs are those from before, the rules the new ones");
    let told = notices(&d);
    assert!(told.iter().any(|n| n.starts_with("look.json 오류, 이전 모습 유지")) && !told.iter().any(|n| n.contains("읽지 못했습니다")), "{told:?}");
    g.tabs(tabs);
    settle(&mut d);
    press(&mut d, "금 50");
    g.ticks(1);
    settle(&mut d);
    assert_eq!((shows(&d, "금 50").1, d.state("gold")), (none(), &json!(50)));
}

#[test]
fn the_developer_window_opens_though_look_json_does_not_read() {
    let g = Game::new(tab());
    g.write("{ \"view\": ".into());
    let mut d = g.open();
    // (as the game's window has it still)
    let told = notices(&d);
    assert!(told.iter().any(|n| n.starts_with("look.json 오류, 이전 모습 유지: look.json: EOF")), "{told:?}");
    assert_eq!(d.app.tool_tab_names(), [("가게".to_string(), false)]);
    g.tabs(tab());
    settle(&mut d);
    press(&mut d, "1에 사기");
    g.ticks(1);
    settle(&mut d);
    assert_eq!(d.state("gold"), 4);
}

/// The developer window's frames until this holds of it.
fn until(d: &mut Win, what: &str, holds: impl Fn(&Win) -> bool) {
    let since = Instant::now();
    while !holds(d) {
        assert!(since.elapsed() < Duration::from_secs(20), "{what}");
        d.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// An AI's offer of two things to choose from.
fn offer(id: &str) -> Value {
    json!({"t": "choices", "id": id, "title": "어느 것", "items": [{"label": "a", "note": "x"}, {"label": "b", "note": "y"}]})
}

/// The rules fail.
fn fails(g: &Game) {
    g.ask(|w| w.app.play.s.dispatch(json!({"type": "sell", "slot": 9})).unwrap());
    g.ticks(1);
}

/// One of these things is done, or this button of the developer window (drawn whole) is pressed.
fn does(g: &Game, d: &mut Win, what: &str) {
    match what {
        "offer" => {
            g.ask(|w| w.say(offer("c1")));
            until(d, "the offer", |d| d.app.choosing());
            settle(d);
        }
        "answer" => d.app.choose(Some(0)),
        "look back" => d.app.look(10), // (a click on the timeline)
        "Enter" => g.ask(|w| w.app.play_from_look()), // (at the game's window: on from the moment that is looked at)
        "report" => {
            g.ask(|w| w.app.report_key());
            until(d, "the report", |d| d.app.reporting);
        }
        "fails" => fails(g),
        "mended" => {
            let before = d.app.far.rules;
            g.rebuilt();
            until(d, "the new rules", |d| d.app.far.rules > before);
        }
        button => {
            let at = d.word(button);
            d.click(at);
        }
    }
}

/// How the game is, in its own window: (the tools hold it, an earlier moment is looked at, its tick)
fn so(g: &Game) -> (bool, bool, i64) {
    g.ask(|w| (w.app.stopped(), w.app.play.s.looking(), w.app.play.s.tick()))
}

/// A developer window drawn whole, on its first tab.
fn whole(g: &Game) -> Win {
    let mut d = g.open();
    d.app.detail = Some(Detail::Watch);
    d.whole = true;
    settle(&mut d);
    d
}

#[test]
fn the_keys_the_tools_name_work_in_the_developer_window_too() {
    let g = Game::new(tab());
    g.ticks(30);
    let mut d = whole(&g);
    let at = |d: &Win| (d.app.play.s.looking(), d.app.play.s.tick());
    d.app.look(10);
    settle(&mut d);
    // pressed here while an earlier moment is looked at: the line under it names Esc
    let buy = d.word("1에 사기");
    d.click(buy);
    settle(&mut d);
    assert!(d.words().iter().any(|w| w.0 == format!("1에 사기: {BACK}")));
    for (key, then) in [(Key::ArrowLeft, (true, 9)), (Key::CloseBracket, (true, 10)), (Key::Escape, (false, 30)), (Key::OpenBracket, (true, 29)), (Key::Escape, (false, 30))] {
        d.key(key);
        settle(&mut d);
        assert_eq!((at(&d), g.ask(|w| w.app.play.s.looking())), (then, then.0), "{key:?}");
    }
    d.app.picking = true;
    settle(&mut d);
    d.key(Key::Escape);
    settle(&mut d);
    assert!(!g.ask(|w| w.app.picking));
    // a button that Tab went to has Space and Esc, not these two
    d.key(Key::Tab);
    settle(&mut d);
    assert!(d.ctx.memory(|m| m.focused().is_some()) && !d.ctx.text_edit_focused());
    for (key, then) in [(Key::CloseBracket, (false, 30)), (Key::OpenBracket, (true, 29)), (Key::OpenBracket, (true, 28)), (Key::CloseBracket, (true, 29))] {
        d.key(key);
        settle(&mut d);
        assert_eq!(at(&d), then, "{key:?}, a button focused");
    }
    // (and they end a look back that plays, as they do with nothing focused)
    g.ask(|w| w.app.tl_play = true);
    until(&mut d, "the look back plays", |d| d.app.tl_play);
    d.key(Key::OpenBracket);
    settle(&mut d);
    assert!(!g.ask(|w| w.app.tl_play) && !d.app.tl_play);
    d.app.look_end();
    settle(&mut d);
    // what is written in the prompt is the prompt's
    d.app.focus_prompt = true;
    d.frame(Vec::new());
    d.frame(Vec::new());
    d.key(Key::OpenBracket);
    settle(&mut d);
    assert_eq!(at(&d), (false, 30));
}

#[test]
fn esc_gives_a_report_up_in_the_developer_window_too() {
    let g = Game::new(tab());
    g.ticks(30);
    let mut d = whole(&g);
    let writes = |d: &Win| d.ctx.memory(|m| m.focused() == Some(prompt_id()));
    for (how, twice) in [("the prompt", false), ("the prompt, its menu open", true), ("a button", false), ("nowhere", false), ("nowhere, the prompt's menu open", true), ("the pointer on", true)] {
        g.ask(|w| w.app.report_key());
        until(&mut d, "the report", |d| d.app.reporting && writes(d));
        d.app.prompt = "너무 빨라요".into();
        d.frame(Vec::new());
        match how {
            "the prompt" => {}
            "the prompt, its menu open" => d.app.attach_menu_open(true),
            "a button" => {
                let at = d.word("1에 사기");
                d.click(at);
            }
            "nowhere" => d.ctx.memory_mut(|m| m.surrender_focus(prompt_id())),
            "nowhere, the prompt's menu open" => {
                d.ctx.memory_mut(|m| m.surrender_focus(prompt_id()));
                d.app.attach_menu_open(true);
            }
            _ => {
                d.ctx.memory_mut(|m| m.surrender_focus(prompt_id()));
                d.app.picking = true;
            }
        }
        settle(&mut d);
        g.ask(|w| w.app.refocus_game = false);
        for more in [twice, false].into_iter().take(1 + twice as usize) {
            assert!(d.app.reporting && g.ask(|w| w.app.reporting), "{how}");
            d.key(Key::Escape);
            settle(&mut d);
            assert_eq!((d.app.reporting, g.ask(|w| w.app.reporting)), (more, more), "{how}: Esc");
        }
        assert!(g.ask(|w| std::mem::take(&mut w.app.refocus_game)) && !writes(&d), "{how}: the game has the keyboard");
        assert_eq!(d.app.prompt, "너무 빨라요", "{how}: what was written stays");
    }
}

/// Whatever window opens within the developer window gets frames of its own there, as eframe gives them. Returns
/// what the one with this id is to hear in the next one, what is focused in it, and what was last drawn in it.
fn own_frames(d: &Win, id: egui::ViewportId, size: Vec2) -> std::rc::Rc<std::cell::RefCell<(Vec<egui::Event>, Option<Id>, egui::FullOutput)>> {
    let told = std::rc::Rc::new(std::cell::RefCell::new((Vec::new(), None, Default::default())));
    d.ctx.set_embed_viewports(false);
    let mine = told.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut v| {
        let events = if v.ids.this == id { std::mem::take(&mut mine.borrow_mut().0) } else { Vec::new() };
        let mut raw = egui::RawInput { viewport_id: v.ids.this, events, focused: v.ids.this == id, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
        raw.viewports.entry(v.ids.this).or_default();
        let out = super::super::testing::frame(ctx, raw, |ui| {
            (v.viewport_ui_cb)(ui);
            if v.ids.this == id {
                mine.borrow_mut().1 = ui.memory(|m| m.focused());
            }
        });
        if v.ids.this == id {
            mine.borrow_mut().2 = out;
        }
    });
    told
}

/// The game of window/level.rs in the level one.txt, with its map in the developer window.
fn maps() -> (Game, Win) {
    let g = Game::over::<Shop>(level::tests::tabs());
    g.ask(|w| level::tests::go(w, "one.txt", ONE));
    let d = whole(&g);
    (g, d)
}

const ONE: &str = "P...\n....\n####\n";
const TWO: &str = "...P\n.cc.\n####\n";

/// Where the map stands in what was last drawn (None: another page is shown).
fn map_at(d: &Win) -> Option<Rect> {
    d.boxes().into_iter().find(|b| b.1 == BG && b.0.width() > 300.0).map(|b| b.0)
}

fn text_of(g: &Game, level: &'static str) -> String {
    g.ask(move |w| std::fs::read_to_string(w.file(level)).unwrap())
}

#[test]
fn a_stroke_goes_into_the_level_that_was_painted_or_nowhere() {
    for (what, one, said) in [("the AI is done", "P...\n##..\n####\n", "레벨 파일에 저장했습니다 (one.txt)"),
                              ("another level begins", ONE, "다른 레벨로 넘어가서 레벨 수정을 저장하지 않았습니다 (one.txt)")] {
        let (g, mut d) = maps();
        let at = [0.0, 1.0, 2.0].map(|x| level::tests::cell_on(map_at(&d).unwrap(), x, 1.0));
        d.mouse(at[0], Some(true));
        d.mouse(at[1], None);
        if what == "the AI is done" {
            // (the list of changes comes up by itself)
            g.ask(|w| w.say(json!({"t": "changes", "new": "c001", "items": [{"id": "c001", "at": "", "by": "AI", "request": "faster", "report": "r001", "diff": [],
                                   "files": [{"path": "native/games/g/src/lib.rs", "kind": "modified", "added": 1, "removed": 1, "text": true}]}]})));
        } else {
            g.ask(|w| level::tests::go(w, "two.txt", TWO));
        }
        settle(&mut d);
        assert_eq!(map_at(&d).is_none(), what == "the AI is done", "{what}");
        d.mouse(at[2], None);
        d.mouse(at[2], Some(false));
        settle(&mut d);
        assert_eq!(text_of(&g, "one.txt"), one, "{what}");
        assert!(notices(&d).iter().any(|n| n == said), "{what}: {:?}", notices(&d));
        // nor does it come into a level that is painted later
        g.ask(|w| level::tests::go(w, "two.txt", TWO));
        d.app.detail = Some(Detail::Watch);
        settle(&mut d);
        assert!(map_at(&d).is_some(), "{what}");
        assert_eq!(text_of(&g, "two.txt"), TWO, "{what}");
        d.mouse(at[1], Some(true));
        d.mouse(at[1], Some(false));
        settle(&mut d);
        assert_eq!(text_of(&g, "two.txt"), TWO.replace(".cc.", ".#c."), "{what}");
    }
    // (nor when this window has not heard yet that another level began)
    let (g, mut d) = maps();
    let one = d.app.play.args.level.clone();
    g.ask(|w| level::tests::go(w, "two.txt", TWO));
    assert_eq!(d.app.level_change(&one, vec![dive_core::Tool::tile((1, 1), '#')]), Ok(()));
    settle(&mut d);
    assert_eq!((text_of(&g, "one.txt").as_str(), text_of(&g, "two.txt").as_str()), (ONE, TWO));
    assert!(notices(&d).iter().any(|n| n.ends_with("저장하지 않았습니다 (one.txt)")), "{:?}", notices(&d));
}

#[test]
fn a_map_in_a_window_of_its_own_is_written_when_the_button_is_let_go_there() {
    let (g, mut d) = maps();
    let own = own_frames(&d, egui::ViewportId::from_hash_of(("dive_tool_tab", "맵")), Vec2::new(420.0, 400.0));
    d.app.detach("맵");
    settle(&mut d);
    d.out = std::mem::take(&mut own.borrow_mut().2);
    let map = map_at(&d).unwrap();
    let mut hears = |x: f32, down: Option<bool>| {
        let pos = level::tests::cell_on(map, x, 1.0);
        own.borrow_mut().0 = vec![egui::Event::PointerMoved(pos)];
        own.borrow_mut().0.extend(down.map(|pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }));
        d.frame(Vec::new());
        settle(&mut d);
        text_of(&g, "one.txt")
    };
    assert_eq!([hears(0.0, Some(true)), hears(1.0, None), hears(2.0, None)], [ONE; 3], "still being painted");
    assert_eq!(hears(2.0, Some(false)), "P...\n###.\n####\n");
}

/// (what an AI does meanwhile is listed without that file: dive/play.py, `Router.by_hand`)
#[test]
fn the_launcher_hears_which_level_file_was_changed() {
    let mut w = Win::new(level::tests::tabs());
    level::tests::go(&mut w, "one.txt", ONE);
    // (as from a developer window: over this line, and not to the standard output)
    let (from, to) = std::io::pipe().unwrap();
    w.app.far.up = Some(Wire::new(Box::new(to), std::io::empty(), || {}));
    w.app.play.args.live = true;
    let level = w.file("one.txt");
    for e in [dive_core::Tool::tile((1, 1), '#'), dive_core::Tool::undo()] {
        assert_eq!(w.app.level_write(&level, &[e]), Ok(true));
    }
    drop(w);
    let said = std::io::BufRead::lines(std::io::BufReader::new(from)).map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap());
    assert_eq!(said.filter(|m| m["t"] == "to_launcher").map(|m| m["m"].clone()).collect::<Vec<_>>(),
               ["level", "level_undo"].map(|what| json!({"t": "by_hand", "what": what, "name": "one.txt", "path": level})));
}

#[test]
fn esc_gives_a_report_up_in_the_prompts_own_window_too() {
    let g = Game::new(tab());
    g.ticks(30);
    let mut d = whole(&g);
    d.app.magnet = Some(magnet::Magnet::new(0, true));
    let prompt = own_frames(&d, magnet::prompt_window(), Vec2::new(640.0, 63.0));
    let hears = |d: &mut Win, events: Vec<egui::Event>| {
        prompt.borrow_mut().0 = events;
        d.frame(Vec::new());
        d.frame(Vec::new());
    };
    let key = |pressed| egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    let beside = Pos2::new(3.0, 40.0);
    let press = |pressed| egui::Event::PointerButton { pos: beside, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    for (how, twice) in [("the text", false), ("beside it", false), ("beside it, the menu open", true), ("beside it, the pointer on", true)] {
        g.ask(|w| w.app.report_key());
        until(&mut d, "the report", |d| d.app.reporting && prompt.borrow().1 == Some(prompt_id()));
        if how != "the text" {
            hears(&mut d, vec![egui::Event::PointerMoved(beside), press(true)]);
            hears(&mut d, vec![press(false)]);
            assert_eq!(prompt.borrow().1, None, "{how}");
        }
        d.app.attach_menu_open(how.ends_with("the menu open"));
        d.app.picking = how.ends_with("the pointer on");
        for more in [twice, false].into_iter().take(1 + twice as usize) {
            assert!(d.app.reporting, "{how}");
            hears(&mut d, vec![key(true)]);
            hears(&mut d, vec![key(false)]);
            assert_eq!((d.app.reporting, d.app.attach_menu_is_open(), d.app.picking), (more, false, false), "{how}: Esc");
        }
        settle(&mut d);
        assert!(!g.ask(|w| w.app.reporting), "{how}");
    }
}

#[test]
fn a_bracket_over_a_tools_screen_is_the_screens() {
    let g = Game::over::<Rebuilt>(json!([{"name": "t", "parts": [{"part": "screen", "name": "map", "size": [200, 60]}]}]));
    g.ticks(30);
    let mut d = whole(&g);
    let map = d.boxes().into_iter().map(|b| b.0).find(|r| r.width() > 150.0 && (r.width() / r.height() - 200.0 / 60.0).abs() < 0.05).unwrap();
    for (at, looks) in [(map.center(), false), (Pos2::new(40.0, 20.0), true)] {
        d.mouse(at, None);
        d.key(Key::OpenBracket);
        settle(&mut d);
        assert_eq!(g.ask(|w| w.app.play.s.looking()), looks, "{at:?}");
    }
}

#[test]
fn pressed_in_the_developer_window_the_game_has_the_keyboard_again() {
    let g = Game::new(tab());
    g.ticks(30);
    let mut d = whole(&g);
    let given = |g: &Game| g.ask(|w| std::mem::take(&mut w.app.refocus_game));
    given(&g);
    let track = d.ctx.viewport(|v| v.prev_pass.widgets.get_layer(egui::LayerId::background())
        .find(|x| (x.rect.height() - 20.0).abs() < 0.1 && x.rect.width() > 300.0 && x.sense.senses_drag()).unwrap().rect);
    let (press, past) = (d.word("1에 사기"), track.center());
    for name in ["버그 0", "도구", "가게"] {
        let at = d.word(name);
        d.click(at);
        settle(&mut d);
        assert!(given(&g), "the name of a tab: {name}");
    }
    for (what, at) in [("a button of a tab", press), ("the timeline", past)] {
        d.click(at);
        settle(&mut d);
        assert!(given(&g), "{what}");
    }
    assert!(d.app.play.s.looking());
    for what in ["◂", "▶", "지금으로"] {
        let at = d.word(what);
        d.click(at);
        settle(&mut d);
        assert!(given(&g), "{what}");
    }
}

#[test]
fn a_number_half_typed_is_written_whatever_is_pressed_next() {
    let slider = json!({"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "value": 10, "command": {"type": "look", "at": "$value"}});
    let tabs = json!([{"name": "하나", "parts": [{"part": "group", "title": "묶음", "open": true, "parts": [slider]}]}, {"name": "둘", "parts": [{"part": "text", "text": "글"}]}]);
    for next in ["둘", "버그 0", "AI 대화", "▸ 한 틱", "묶음"] {
        for press in [Win::click, Win::tap] {
            let g = Game::new(tabs.clone());
            let mut d = whole(&g);
            paused(&mut d, true);
            let number = d.word("10");
            d.click(number);
            d.type_in("42");
            let at = d.word(next);
            press(&mut d, at);
            settle(&mut d);
            let step = next == "▸ 한 틱";
            assert_eq!(g.ask(|w| w.app.play.s.tick()), step as i64);
            g.ticks(!step as i64);
            let ran = g.ask(|w| w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].as_array().unwrap().iter().map(|r| r["cmd"]["at"].clone()).collect::<Vec<_>>());
            assert_eq!(ran, [42], "{next}");
        }
    }
}

#[test]
fn a_number_half_typed_is_the_old_games_when_the_game_is_started_over() {
    let slider = json!({"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "value": 10, "command": {"type": "look", "at": "$value"}});
    for press in [Win::click, Win::tap] {
        let g = Game::new(json!([{"name": "하나", "parts": [slider]}]));
        g.ticks(5);
        let mut d = whole(&g);
        paused(&mut d, true);
        let number = d.word("10");
        d.click(number);
        d.type_in("42");
        let at = d.word("↺ 다시 시작");
        press(&mut d, at);
        settle(&mut d);
        assert_eq!(g.ask(|w| w.app.play.s.tick()), 0);
        g.ticks(3);
        settle(&mut d);
        assert_eq!(g.ask(|w| w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].clone()), json!([]), "the new game got it");
        d.word("10");
    }
}

/// New rules are no new game.
#[test]
fn what_is_being_written_stays_when_new_rules_come() {
    let g = Game::new(json!([{"name": "가게", "parts": [{"part": "input", "label": "글", "number": true, "command": {"type": "look", "at": "$value"}}]}]));
    let mut d = g.open();
    let field = d.place("글", "").center();
    d.click(field);
    d.type_in("12");
    g.rebuilt();
    settle(&mut d);
    d.type_in("3");
    assert_eq!(shows(&d, "글"), (json!("123"), none()));
}

#[test]
fn closed_by_its_button_the_game_plays_on_whatever_it_was_held_for() {
    let g = Game::new(tab());
    g.ticks(20);
    let holds: [(&str, fn(&mut App)); 4] = [("F12", |a| a.reporting = true), ("멈춤", |a| a.paused = true), ("되감기", |a| a.look(5)), ("가리키기", |a| a.picking = true)];
    for (what, hold) in holds {
        let mut d = g.open();
        g.ask(move |w| hold(&mut w.app));
        settle(&mut d);
        g.close(d);
        let after = g.ask(|w| (w.app.stands(), w.app.picking, w.app.dev_open, w.app.play.s.tick()));
        assert_eq!(after, (false, false, false, 20), "{what}");
        assert!(g.ask(|w| w.app.notices.back().unwrap().1.starts_with("개발자 창을 닫았습니다")));
    }
}

#[test]
fn a_press_right_after_the_game_started_over_is_not_lost() {
    for what in ["다시 시작", "look.json", "새 규칙"] {
        let g = Game::new(tab());
        let mut d = g.open();
        g.ticks(5);
        paused(&mut d, true);
        match what {
            "다시 시작" => {
                d.app.restart();
                until(&mut d, what, |d| d.app.play.s.tick() == 0);
                d.app.paused = true;
            }
            "look.json" => {
                g.tabs(tab());
                until(&mut d, what, |d| notices(d).iter().any(|n| n == "look.json 적용"));
            }
            _ => {
                g.rebuilt();
                until(&mut d, what, |d| d.app.far.rules == 1);
            }
        }
        d.frame(Vec::new());
        // (the game stands, so its window has nothing new to say)
        (d.app.paused, d.app.speed) = (false, 2.0);
        d.frame(Vec::new());
        settle(&mut d);
        assert_eq!((d.app.paused, d.app.speed, g.ask(|w| (w.app.paused, w.app.speed))), (false, 2.0, (false, 2.0)), "{what}");
    }
}

#[test]
fn what_waited_for_the_end_of_the_pause_goes_in_before_what_was_sent_after_it() {
    let pause = |label: &str, on: bool| json!({"part": "button", "label": label, "command": {"type": "pause", "on": on}});
    let g = Game::new(json!([{"name": "가게", "parts": [slider("값", json!({"type": "dev_gold", "n": "$value"})), pause("일시정지", true), pause("이어서", false)]}]));
    g.rebuilt();
    let mut d = g.open();
    press(&mut d, "일시정지");
    g.ticks(1);
    settle(&mut d);
    paused(&mut d, true); // (no tick runs by itself)
    set(&mut d, "값", json!(5)); // (waits)
    press(&mut d, "이어서");
    set(&mut d, "값", json!(6)); // (does not)
    press(&mut d, "일시정지");
    set(&mut d, "값", json!(7)); // (waits)
    press(&mut d, "이어서");
    set(&mut d, "값", json!(8));
    g.ticks(1);
    settle(&mut d);
    assert_eq!((shows(&d, "값"), d.state("gold")), ((json!(8), none()), &json!(8)));
    let ran = g.ask(|w| w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].as_array().unwrap().iter().filter_map(|r| r["cmd"]["n"].as_i64()).collect::<Vec<_>>());
    assert_eq!(ran, [5, 6, 7, 8]);
}

/// The list of what was refused goes to the developer window when it is another one. (It may be long,
/// and a line goes there with nearly every tick.)
#[test]
fn what_was_refused_is_told_when_it_is_news() {
    let known = |d: &Win| d.app.play.s.queue().refused.iter().map(|r| r.0).collect::<Vec<_>>();
    let g = Game::new(tab());
    let mut d = g.open();
    g.ticks(2);
    settle(&mut d);
    assert_eq!(known(&d), [0; 0]);
    // (5 gold, then 2: each is taken as it is sent, and the last one refused as it runs)
    for (part, times, all) in [("3에 사기", 2, &[2][..]), ("1에 사기", 3, &[2, 5])] {
        for _ in 0..times { press(&mut d, part); }
        g.ticks(1);
        settle(&mut d);
        assert_eq!(known(&d), all);
        // ticks that refuse nothing say nothing of it
        g.ticks(3);
        settle(&mut d);
        assert_eq!(known(&d), all);
    }
    // another window hears of all of them, and a game that started over has refused nothing
    g.close(d);
    let mut d = g.open();
    settle(&mut d);
    assert_eq!(known(&d), [2, 5]);
    d.app.restart();
    settle(&mut d);
    assert_eq!(known(&d), [0; 0]);
}

#[test]
fn all_that_is_refused_in_one_tick_is_said() {
    let g = Game::new(json!([{"name": "가게", "parts": [buy(3), slider("값", json!({"type": "buy", "price": "$value"}))]}]));
    let mut d = g.open();
    paused(&mut d, true);
    press(&mut d, "3에 사기");
    press(&mut d, "3에 사기"); // (this one will be refused: 2 gold is left)
    for n in 0..60 {
        set(&mut d, "값", json!(3 + n % 2)); // (dragged to and fro)
    }
    g.ticks(1);
    settle(&mut d);
    assert_eq!(d.state("gold"), 2);
    for (part, value) in [("3에 사기", Value::Null), ("값", json!(4))] {
        assert_eq!(shows(&d, part), (value, vec!["규칙이 받지 않았습니다: only 2 gold is left".to_string()]));
    }
    // (none of the slider's was taken: new rules find it where it began)
    g.rebuilt();
    settle(&mut d);
    assert_eq!(shows(&d, "값"), (json!(1), none()));
}

/// A control that was set again since has another value in it: why the one before was refused is no
/// news of that one.
#[test]
fn a_refusal_is_not_said_of_a_control_that_was_set_again_since() {
    let g = Game::new(json!([{"name": "가게", "parts": [buy(3), slider("값", json!({"type": "buy", "price": "$value"}))]}]));
    let mut d = g.open();
    paused(&mut d, true);
    press(&mut d, "3에 사기"); // (2 gold is left then)
    set(&mut d, "값", json!(3));
    set(&mut d, "값", json!(2));
    g.ticks(1);
    settle(&mut d);
    assert_eq!((shows(&d, "값"), d.state("gold")), ((json!(2), none()), &json!(0)));
    g.rebuilt();
    settle(&mut d);
    assert_eq!(shows(&d, "값"), (json!(2), none()), "what the rules took");
}

#[test]
fn a_tuning_value_the_game_does_not_take_is_marked_in_the_developer_window_too() {
    let text = json!({"view": {"unit_px": 1}, "tools": {"tabs": [{"name": "조정", "parts": [{"part": "tune"}]}], "tune": [{"label": "무게", "key": "weight", "value": 1.0, "min": 0, "max": 9}]}}).to_string();
    let g = Game::new(tab()); // (the shop has no command "tune")
    g.write(text.clone());
    g.ticks(1);
    let mut d = g.open();
    let has = |g: &Game| g.ask(|w| w.app.tune_now());
    assert_eq!(has(&g), json!([{}, {"weight": "unknown command"}]));
    assert_eq!(d.app.tune_now(), has(&g), "opened");
    for (what, line) in [("look.json", json!({"t": "look"})), ("다시 시작", json!({"t": "level"}))] {
        // (the order of a frame of the game's window, with a tick in it)
        g.ask(move |w| {
            w.say(line);
            w.app.control();
            if std::mem::take(&mut w.app.look_new) {
                w.app.own_look(&w.ctx);
            }
            w.app.advance(1, &|_| false);
            w.app.far_frame(&w.ctx);
        });
        settle(&mut d);
        assert_eq!((d.app.tune_now(), has(&g)), (has(&g), json!([{}, {"weight": "unknown command"}])), "{what}");
    }
}

#[test]
fn an_offer_to_choose_from_opens_a_developer_window_that_was_closed() {
    let g = Game::new(tab());
    let d = g.open();
    g.close(d);
    g.ask(|w| w.say(offer("c1")));
    assert!(g.ask(|w| w.app.dev_open));
    let d = whole(&g);
    assert!(d.app.choosing());
    g.close(d);
    // (one that is taken back opens nothing)
    g.ask(|w| w.say(json!({"t": "choices", "id": "c1", "items": []})));
    assert!(!g.ask(|w| w.app.dev_open));
    // once it has its answer, no window that is opened later makes it again; one that came meanwhile stays
    for (n, next) in [(Some(0), false), (None, false), (Some(1), true)] {
        let g = Game::new(tab());
        g.ask(|w| w.app.play.args.live = true);
        g.ask(|w| w.say(offer("c1")));
        let mut d = whole(&g);
        assert!(d.app.choosing());
        if next {
            g.ask(|w| w.say(offer("c2")));
        }
        d.app.choose(n);
        settle(&mut d);
        g.close(d);
        let d = whole(&g);
        assert_eq!((d.app.choosing(), d.app.stopped()), (next, next), "{n:?}");
    }
}

#[test]
fn a_stop_of_a_persons_own_stays_though_the_rules_had_failed_before_it() {
    let g = Game::new(tab());
    let mut d = g.open();
    fails(&g);
    settle(&mut d);
    assert!(d.app.paused && g.ask(|w| w.app.play.s.failed().is_some()));
    // "go on", and "stop" before a tick came by
    paused(&mut d, false);
    paused(&mut d, true);
    g.rebuilt();
    settle(&mut d);
    assert!(d.app.paused && g.ask(|w| w.app.paused && w.app.play.s.failed().is_none()));
}

#[test]
fn a_scripts_stop_is_not_undone_by_the_games_word_of_before() {
    let g = Game::new(tab());
    let mut d = g.open();
    g.ask(|w| (w.app.far.sig, w.app.far.sig_still) = Default::default()); // (how it is now is said once more)
    let (go, said) = g.held(&d);
    let seen = said.into_iter().rfind(|m| m["t"] == "seen").unwrap();
    assert_eq!(seen["f"]["paused"], json!(false));
    d.app.control_held = vec![json!({"t": "do_dev", "do": "pause"}), seen];
    d.frame(Vec::new());
    assert!(d.app.paused);
    drop(go);
    settle(&mut d);
    assert!(d.app.paused && g.ask(|w| w.app.paused));
}

#[test]
fn a_developer_window_that_nobody_sees_takes_what_it_is_told() {
    let g = Game::new(tab());
    let mut d = g.open();
    let ctx = d.ctx.clone();
    // (all that eframe runs of a minimized window: `App::logic`)
    let hidden = |d: &mut Win| {
        let mut asked = Vec::new();
        let out = ctx.run_logic(&egui::RawInput::default(), |ctx| d.app.far_before(ctx));
        asked.extend(out.viewport_commands.values().flatten().map(|c| format!("{c:?}")));
        asked
    };
    let since = Instant::now();
    while d.app.play.s.tick() < 200 {
        assert!(since.elapsed() < Duration::from_secs(20), "it stays at tick {}", d.app.play.s.tick());
        g.ask(|w| w.app.far.seen_at = Instant::now() - Duration::from_secs(1)); // (the next state is due)
        g.ticks(1);
        assert!(!hidden(&mut d).iter().any(|c| c.contains("Focus")));
    }
    // F12 in the game's window: a report is waited for, and this window comes back for its words
    g.ask(|w| w.app.report_key());
    let since = Instant::now();
    loop {
        let asked = hidden(&mut d);
        if ["Minimized(false)", "Focus"].iter().all(|c| asked.iter().any(|a| a == c)) {
            break;
        }
        assert!(since.elapsed() < Duration::from_secs(20), "{asked:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_number_half_written_goes_in_when_the_window_is_closed_by_the_system() {
    let g = Game::new(json!([{"name": "하나", "parts": [{"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "value": 10, "command": {"type": "look", "at": "$value"}}]}]));
    let mut d = whole(&g);
    let number = d.word("10");
    d.click(number);
    d.type_in("42");
    // frames as eframe makes them, `App::logic` first; the system asks it to close until it does
    let (mut close, mut frames) = (true, 0);
    loop {
        frames += 1;
        assert!(frames < 10, "it does not close");
        let mut raw = egui::RawInput { focused: true, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(392.0, 760.0))), ..Default::default() };
        if close {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        }
        let (mut first, app) = (true, &mut d.app);
        let out = super::super::testing::frame(&d.ctx, raw, |ui| {
            if std::mem::take(&mut first) {
                app.far_before(&ui.ctx().clone());
            }
            app.ui_tools(ui);
        });
        let asked = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        if close && !asked.contains(&egui::ViewportCommand::CancelClose) {
            break; // (it goes)
        }
        close = asked.contains(&egui::ViewportCommand::Close);
    }
    drop(d);
    g.gone();
    g.ticks(1);
    let ran = g.ask(|w| w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].as_array().unwrap().iter().map(|r| r["cmd"]["at"].clone()).collect::<Vec<_>>());
    assert_eq!(ran, [42]);
}

#[test]
fn a_number_half_written_goes_in_when_the_window_of_its_tab_is_closed() {
    use std::{cell::RefCell, rc::Rc};
    let g = Game::new(json!([{"name": "하나", "parts": []}, {"name": "둘", "parts": [{"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "value": 10, "command": {"type": "look", "at": "$value"}}]}]));
    let mut d = whole(&g);
    // (the tab's window as eframe makes it: a frame of its own in that of the developer window)
    let told = Rc::new(RefCell::new((Vec::<egui::Event>::new(), false)));
    let shown = Rc::new(RefCell::new(egui::FullOutput::default()));
    d.ctx.set_embed_viewports(false);
    let (events, out) = (told.clone(), shown.clone());
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut v| {
        let (events, close) = std::mem::take(&mut *events.borrow_mut());
        let mut raw = egui::RawInput { viewport_id: v.ids.this, events, focused: true, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 300.0))), ..Default::default() };
        raw.viewports.entry(v.ids.this).or_default().events.extend(close.then_some(egui::ViewportEvent::Close));
        *out.borrow_mut() = super::super::testing::frame(ctx, raw, |ui| (v.viewport_ui_cb)(ui));
    });
    d.app.detach("둘");
    settle(&mut d);
    let turn = |d: &mut Win, events: Vec<egui::Event>, close: bool| {
        *told.borrow_mut() = (events, close);
        d.frame(Vec::new());
    };
    let number = super::super::testing::words(&shown.borrow()).into_iter().find(|w| w.0 == "10").unwrap().1.center();
    let press = |pressed| egui::Event::PointerButton { pos: number, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    for events in [vec![egui::Event::PointerMoved(number)], vec![press(true)], vec![press(false)], vec![], vec![egui::Event::Text("42".into())]] {
        turn(&mut d, events, false);
    }
    turn(&mut d, vec![], true);
    assert!(!d.app.is_detached("둘"));
    settle(&mut d);
    g.ticks(1);
    let ran = g.ask(|w| w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].as_array().unwrap().iter().map(|r| r["cmd"]["at"].clone()).collect::<Vec<_>>());
    assert_eq!(ran, [42]);
}

#[test]
fn a_prompt_whose_report_cannot_be_saved_comes_back_with_its_files() {
    let g = Game::new(tab());
    let mut d = g.open();
    g.ticks(1);
    d.app.attach.screen = false;
    let p = d.file("one.png");
    save_png(&p, &egui::ColorImage::filled([2, 2], Color32::WHITE));
    d.app.add_file(&p);
    let at = d.app.play.args.home.join("bug_reports");
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, "a file where the folder should be").unwrap();
    d.app.prompt = "하나".into();
    d.app.send_report();
    until(&mut d, "the prompt does not come back", |d| d.app.prompt == "하나");
    assert_eq!(d.app.attach.files.len(), 1);
}

#[test]
fn an_ai_that_was_done_while_no_developer_window_was_there_is_done() {
    let g = Game::new(tab());
    let asked = |d: &mut Win| {
        d.app.ask_launcher(json!({"t": "agent", "text": "더 높이", "report": "r001"}));
        settle(d);
    };
    let mut d = g.open();
    assert!(!d.app.ai_busy);
    asked(&mut d);
    g.close(d);
    let d = g.open();
    assert!(d.app.ai_busy, "it works still");
    g.close(d);
    g.ask(|w| {
        for n in 0..HELD_MAX + 50 {
            w.say(json!({"t": "agent", "kind": "step", "text": format!("일 {n}")}));
        }
        w.say(json!({"t": "agent", "kind": "text", "text": "다 고쳤습니다"}));
        w.say(json!({"t": "agent", "kind": "done", "text": "끝"}));
    });
    let mut d = g.open();
    settle(&mut d);
    assert!(!d.app.ai_busy);
    assert!(d.app.ai_steps.iter().any(|s| s.1.contains("다 고쳤습니다")), "what it said last is there, however much came before");
    // a window that ended by itself had no time to say so
    for over in [false, true] {
        asked(&mut d);
        if over {
            g.ask(|w| w.say(json!({"t": "agent", "kind": "error", "text": "멈춤"})));
            settle(&mut d);
        }
        drop(d);
        g.gone();
        d = g.open();
        settle(&mut d);
        assert_eq!(d.app.ai_busy, !over);
    }
}

#[test]
fn a_developer_window_that_ended_by_itself_leaves_nothing_old_behind() {
    let g = Game::new(tab());
    let mut d = g.open();
    set(&mut d, "보기", json!(3));
    d.app.prompt = "더 높이".into();
    g.close(d);
    let mut d = g.open();
    assert_eq!((shows(&d, "보기").0, d.app.prompt.as_str()), (json!(3), "더 높이"));
    d.app.prompt.clear();
    set(&mut d, "보기", json!(7));
    g.ticks(2);
    settle(&mut d);
    drop(d);
    g.gone();
    // the game has the 7: a 3 would be a lie, and the words went out long ago
    let d = g.open();
    assert_eq!((shows(&d, "보기").0, d.app.prompt.as_str()), (json!(1), ""));
}

#[test]
fn a_look_back_stands_still_until_it_is_told_to_play() {
    let g = Game::new(tab());
    g.ticks(30);
    let mut d = g.open();
    d.app.look(5);
    settle(&mut d);
    d.app.tl_play = true;
    settle(&mut d);
    assert!(g.ask(|w| w.app.tl_play));
    g.rebuilt(); // (that ends it, and the recording begins anew)
    g.ticks(30);
    settle(&mut d);
    d.app.look(40);
    settle(&mut d);
    let at = g.ask(|w| {
        w.app.last = Instant::now() - Duration::from_millis(100);
        w.app.run_ticks(Vec::new());
        (w.app.tl_play, w.app.play.s.looking(), w.app.play.s.tick())
    });
    settle(&mut d);
    assert_eq!((at, d.app.tl_play), ((false, true, 40), false));
}

#[test]
fn what_was_set_goes_along_though_the_tabs_changed_as_the_window_closed() {
    let at = |inside: bool, max: i64| {
        let one = |label: &str, max: i64| json!({"part": "slider", "label": label, "min": 1, "max": max, "step": 1, "command": {"type": "look", "at": "$value"}});
        let parts = json!([one("보기", 9), one("짧은", max)]);
        let shop = if inside { json!({"name": "가게", "parts": [{"part": "group", "title": "묶음", "open": true, "parts": parts}]}) } else { json!({"name": "가게", "parts": parts}) };
        json!([shop, {"name": "지도", "parts": [buy(1)]}])
    };
    let g = Game::new(at(false, 9));
    let mut d = g.open();
    set(&mut d, "보기", json!(6));
    set(&mut d, "짧은", json!(8));
    d.app.look_tab = 0;
    // it closes before it has read of the change
    g.tabs(at(true, 5));
    g.close(d);
    let mut d = g.open();
    assert_eq!((shows(&d, "보기"), shows(&d, "짧은").0), ((json!(6), none()), json!(1)), "the one stands in a group now, the other is no more than 5");
    // look.json is written as the next one opens: that one reads it, the game's window has not yet
    set(&mut d, "보기", json!(7));
    g.close(d);
    let path = g.ask(|w| w.file("look.json"));
    std::fs::write(&path, look(&json!([{"name": "앞", "parts": []}, {"name": "가게", "parts": at(false, 9)[0]["parts"]}]))).unwrap();
    let mut d = g.open();
    assert_eq!(d.app.tab_shown(), Some("가게"));
    assert_eq!(shows(&d, "보기"), (json!(7), none()));
    g.ask(|w| w.say(json!({"t": "look"})));
    settle(&mut d);
    assert_eq!(shows(&d, "보기"), (json!(7), none()));
}

#[test]
fn what_happened_as_the_window_closed_holds_for_the_next_one() {
    let g = Game::new(json!([{"name": "가게", "parts": [slider("보기", json!({"type": "look", "at": "$value"})), slider("값", json!({"type": "buy", "price": "$value"}))]}]));
    // played on from before what it sent
    let mut d = g.open();
    g.ticks(5);
    set(&mut d, "보기", json!(4));
    g.ticks(5);
    g.ask(|w| {
        w.app.look(3);
        w.app.play_from_look();
    });
    g.close(d);
    let mut d = g.open();
    assert_eq!(shows(&d, "보기"), (json!(1), none()));
    // new rules, which may take what these refused
    set(&mut d, "값", json!(9));
    assert_eq!(shows(&d, "값").1, ["보내지 못했습니다: only 5 gold is left"]);
    g.rebuilt();
    g.close(d);
    let mut d = g.open();
    assert_eq!(shows(&d, "값"), (json!(1), none()));
    // started over
    set(&mut d, "보기", json!(4));
    g.ticks(1);
    settle(&mut d);
    g.ask(|w| w.say(json!({"t": "level"})));
    g.close(d);
    assert_eq!(shows(&g.open(), "보기"), (json!(1), none()));
}

#[test]
fn a_prompt_on_its_way_is_seen_off_before_the_window_closes() {
    let g = Game::new(tab());
    let mut d = g.open();
    g.ticks(1);
    (d.app.attach.screen, d.app.agent, d.app.mode) = (false, true, Mode::Ai);
    d.app.prompt = "더 높이".into();
    d.app.send_report();
    assert!(!d.app.far_leaves(), "its report is not filed yet");
    assert_eq!(d.app.far_keep()["prompt"], "더 높이", "(if it never is)");
    until(&mut d, "the prompt does not leave", |d| d.app.far.sending.is_empty());
    assert!(d.app.far_leaves() && d.app.ai_busy);
    assert_eq!(d.app.far_keep()["prompt"], "");
    g.close(d);
    let d = g.open();
    assert!(d.app.ai_busy && d.app.ai_steps.iter().any(|s| s.1 == "나: 더 높이"));
}

#[test]
fn prompts_sent_one_right_after_the_other_all_go_on_each_with_its_own_files() {
    let g = Game::new(json!([{"name": "가게", "parts": [buy(1)]}]));
    let mut d = g.open();
    g.ticks(1);
    d.app.attach.screen = false;
    let picture = |d: &mut Win, name: &str| {
        let p = d.file(name);
        save_png(&p, &egui::ColorImage::filled([2, 2], Color32::WHITE));
        d.app.add_file(&p);
        assert_eq!(d.app.attach.files.len(), 1, "{:?}", d.app.notices);
    };
    picture(&mut d, "one.png");
    d.app.prompt = "하나".into();
    d.app.send_report();
    assert!(d.app.attach.files.is_empty(), "they went with it");
    d.app.prompt = "둘".into();
    d.app.send_report();
    picture(&mut d, "three.png");
    d.app.prompt = "셋".into();
    d.app.send_report();
    settle(&mut d);
    let talk: Vec<&str> = d.app.ai_steps.iter().map(|s| s.1.as_str()).filter(|s| s.starts_with("나: ")).collect();
    assert_eq!(talk, ["나: 하나  + 파일 1", "나: 둘", "나: 셋  + 파일 1"]);
    let at = d.app.play.args.home.join("bug_reports");
    let mut there: Vec<String> = std::fs::read_dir(&at).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    there.sort();
    assert_eq!(there, ["r001.json", "r001_1_one.png", "r002.json", "r003.json", "r003_1_three.png"]);
    // stop is for all that are still on their way
    for text in ["넷", "다섯"] {
        d.app.prompt = text.into();
        d.app.send_report();
    }
    assert!(d.app.far_stop());
    settle(&mut d);
    assert_eq!(d.app.ai_steps.iter().filter(|s| s.1.contains("보내기 전에 멈춤")).count(), 2);
    assert!(!d.app.far_stop());
}

#[test]
fn a_game_that_waits_for_a_prompt_goes_on_when_the_window_it_was_written_in_is_gone() {
    let g = Game::new(tab());
    let d = g.open();
    g.ask(|w| w.app.reporting = true); // (F12)
    drop(d); // (no close button: the process ended)
    g.gone();
    assert_eq!(g.ask(|w| (w.app.reporting, w.app.stands(), w.app.dev_open)), (false, false, false));
    let d = g.open();
    assert_eq!(shows(&d, "보기").0, 1);
}

#[test]
fn a_game_that_started_over_and_got_new_rules_in_one_go_starts_over_in_the_tools_too() {
    let g = Game::new(tab());
    let mut d = g.open();
    set(&mut d, "보기", json!(5));
    set(&mut d, "이름만", json!(7));
    paused(&mut d, true);
    press(&mut d, "1에 사기");
    // (a minimized window runs no frame: it takes the launcher's lines all at once)
    g.ask(|w| {
        w.say(json!({"t": "level"}));
        w.app.control();
        w.app.new_rules(Box::new(InProc::<Rebuilt>::new()), None).unwrap();
    });
    settle(&mut d);
    assert_eq!([shows(&d, "1에 사기"), shows(&d, "보기"), shows(&d, "이름만")], [(Value::Null, none()), (json!(1), none()), (json!(7), none())]);
    assert!(d.app.play.s.decl["commands"].as_array().unwrap().iter().any(|c| c["type"] == "dev_gold"));
}

#[test]
fn what_was_sent_to_the_new_game_already_is_the_new_games() {
    let g = Game::new(tab());
    let mut d = g.open();
    paused(&mut d, true);
    set(&mut d, "보기", json!(3));
    press(&mut d, "1에 사기");
    // restarted and set at once: the word of the new game comes after it
    d.app.restart();
    d.app.tool_script(&json!({"tab": "가게", "part": "보기", "value": 6}));
    settle(&mut d);
    assert_eq!((shows(&d, "보기"), shows(&d, "1에 사기").1, g.queue().next.len()), ((json!(6), vec![NEXT.into()]), none(), 1));
    // restarted and closed at once: what it held was of the game before
    d.app.restart();
    g.close(d);
    let d = g.open();
    assert_eq!((shows(&d, "보기"), g.queue().next.len()), ((json!(1), none()), 0));
}

/// A frame of the developer window before these lines of the game's window come in, and one after each: on
/// a slow PC a frame falls between any two of them.
fn hear(d: &mut Win, lines: Vec<Value>, look: impl Fn(&Win, &str)) {
    d.frame(Vec::new());
    look(d, "nothing yet");
    for m in lines {
        let what = m["t"].as_str().unwrap().to_string();
        d.app.control_held.push(m);
        d.frame(Vec::new());
        look(d, &what);
    }
}

#[test]
fn what_is_still_to_run_is_said_in_every_frame_however_late_the_word_of_it_comes() {
    let g = Game::new(tab());
    let mut d = g.open();
    paused(&mut d, true);
    press(&mut d, "1에 사기");
    let set_to = |d: &mut Win, n: i64| d.app.tool_script(&json!({"tab": "가게", "part": "보기", "value": n}));
    let waits = |n: i64| move |d: &Win, line: &str| assert_eq!(shows(d, "보기"), (json!(n), vec![NEXT.into()]), "{n}, after: {line}");
    let words = |lines: &[Value]| lines.iter().map(|m| m["t"].as_str().unwrap().to_string()).filter(|t| t != "ret").collect::<Vec<_>>();
    // restarted and set at once: the word of the new game, then that of what waits in it
    d.app.restart();
    set_to(&mut d, 6);
    let (go, said) = g.held(&d);
    assert_eq!(words(&said)[..2], ["hello", "seen"]);
    hear(&mut d, said, waits(6));
    drop(go);
    settle(&mut d);
    assert_eq!((shows(&d, "1에 사기").1, g.queue().next.len()), (none(), 1), "what was sent to the game before is not");
    // set when both words are on their way here: the second one says that nothing waits
    d.app.restart();
    let (go, mut said) = g.held(&d);
    assert_eq!((words(&said), &said[1]["queue"]["next"]), (vec!["hello".to_string(), "seen".into()], &json!([])));
    drop(go);
    set_to(&mut d, 5);
    let (go, more) = g.held(&d);
    said.extend(more);
    hear(&mut d, said, waits(5));
    drop(go);
    settle(&mut d);
    // the rules are rebuilt while it waits
    g.rebuilt();
    let (go, said) = g.held(&d);
    assert!(words(&said).contains(&"hello".into()));
    hear(&mut d, said, waits(5));
    drop(go);
    // it runs: said no more
    g.ticks(1);
    settle(&mut d);
    assert_eq!((shows(&d, "보기"), g.queue().next.len()), ((json!(5), none()), 0));
}

#[test]
fn a_press_said_not_to_have_been_sent_is_not_done_later() {
    let g = Game::new(tab());
    let mut d = g.open();
    paused(&mut d, true);
    let (go, wait) = channel::<()>();
    g.jobs.send(Box::new(move |_| wait.recv().unwrap())).unwrap(); // (the game's window does not come round)
    d.press("1에 사기");
    assert_eq!(shows(&d, "1에 사기").1, ["1에 사기: 보내지 못했습니다: 게임 창이 답하지 않습니다 (최소화했다면 다시 띄워 주세요)"]);
    go.send(()).unwrap();
    settle(&mut d);
    assert_eq!((g.queue().last, g.queue().next.len()), (0, 0));
    press(&mut d, "1에 사기");
    assert_eq!((shows(&d, "1에 사기").1, g.queue().next.len()), (vec![format!("1에 사기: {NEXT}")], 1));
}

#[test]
fn looking_back_nothing_is_sent_and_the_controls_show_that_moment() {
    let g = Game::new(tab());
    let mut d = g.open();
    g.ticks(30);
    set(&mut d, "보기", json!(4));
    g.ticks(5);
    paused(&mut d, true);
    set(&mut d, "금", json!(8));
    assert_eq!(shows(&d, "금"), (json!(8), vec![NEXT.into()]));
    d.app.look(10);
    settle(&mut d);
    assert_eq!((d.app.play.s.tick(), shows(&d, "금").0), (10, json!(5)), "the gold of that moment, not what waits");
    press(&mut d, "1에 사기");
    set(&mut d, "보기", json!(6));
    assert_eq!((shows(&d, "1에 사기").1, shows(&d, "보기")), (vec![format!("1에 사기: {BACK}")], (json!(4), vec![BACK.into()])));
    d.app.look_end();
    settle(&mut d);
    assert_eq!((shows(&d, "1에 사기").1, shows(&d, "보기"), shows(&d, "금")), (none(), (json!(4), none()), (json!(8), vec![NEXT.into()])));
    assert_eq!(g.queue().next.len(), 1);
}

#[test]
fn a_loaded_save_and_a_moment_played_on_from_take_back_what_the_tools_did_after_it() {
    let g = Game::new(tab());
    g.ask(|w| std::fs::write(w.file("cellar.json"), r#"{"entities": []}"#).unwrap());
    let mut d = g.open();
    g.ticks(10);
    assert!(g.ask(|w| w.app.save_game("1")));
    // three values, one after another; then on from between the first and the second
    set(&mut d, "보기", json!(2));
    g.ticks(10);
    set(&mut d, "보기", json!(4));
    set(&mut d, "이름만", json!(7));
    g.ticks(10);
    set(&mut d, "보기", json!(6));
    press(&mut d, "1에 사기");
    d.app.look(20); // (the second one was sent then: that moment does not have it yet)
    settle(&mut d);
    d.app.play_from_look();
    settle(&mut d);
    assert_eq!((d.app.play.s.tick(), shows(&d, "보기"), shows(&d, "1에 사기").1, shows(&d, "이름만").0), (20, (json!(2), none()), none(), json!(7)));
    assert_eq!(g.queue().next.len(), 0);
    d.app.look(5);
    settle(&mut d);
    d.app.play_from_look();
    settle(&mut d);
    assert_eq!(shows(&d, "보기"), (json!(1), none()), "none of them is left");
    // another level is played, and the save of the first one loaded
    let cellar = g.ask(|w| Args { level: w.file("cellar.json"), ..w.app.play.args.clone() });
    assert!(g.ask(move |w| w.app.restart_with(cellar)));
    settle(&mut d);
    assert_eq!(d.app.play.s.level_name, "cellar");
    set(&mut d, "보기", json!(6));
    assert!(g.ask(|w| w.app.load_game("1")));
    settle(&mut d);
    assert_eq!((d.app.play.s.level_name.as_str(), d.app.play.s.tick(), shows(&d, "보기"), shows(&d, "이름만").0), ("level", 10, (json!(1), none()), json!(7)));
}

/// Why the rules did not take a control's value goes with what they took of it, where that is taken back.
#[test]
fn a_reason_goes_with_what_is_taken_back() {
    let g = Game::new(tab());
    let mut d = g.open();
    g.ticks(5);
    set(&mut d, "값", json!(2));
    g.ticks(5);
    set(&mut d, "값", json!(4));
    assert_eq!((d.state("gold"), shows(&d, "값")), (&json!(3), (json!(4), vec!["보내지 못했습니다: only 3 gold is left".into()])));
    d.app.look(3);
    settle(&mut d);
    d.app.play_from_look();
    settle(&mut d);
    assert_eq!((d.state("gold"), shows(&d, "값")), (&json!(5), (json!(1), none())));
}

/// A word of the game's window that it said before it heard of a press does not say that the press ran.
#[test]
fn what_was_sent_since_the_games_last_word_is_still_to_come() {
    let g = Game::new(tab());
    let mut d = g.open();
    paused(&mut d, true);
    for games_own in [false, true] {
        if games_own {
            g.ask(|w| w.app.play.s.dispatch(json!({"type": "pause", "on": true}))).unwrap();
            g.ticks(1);
            settle(&mut d);
        }
        let mut word = g.ask(|w| w.app.play.s.show());
        press(&mut d, "1에 사기");
        d.app.play.s.seen(&mut word);
        let q = d.app.play.s.queue();
        assert_eq!((q.next.len(), q.waits.len()), if games_own { (0, 1) } else { (1, 0) });
        g.ticks(1);
    }
}

#[test]
fn pause_pressed_before_the_game_has_said_that_it_plays_on_holds_it() {
    let g = Game::new(tab());
    let mut d = g.open();
    g.ticks(20);
    for held in [true, false] {
        d.app.look(10);
        settle(&mut d);
        assert!(d.app.paused && d.app.play.s.looking());
        d.app.play_from_look();
        if held {
            d.app.far_press("pause", &json!({}));
        }
        settle(&mut d);
        assert_eq!((d.app.paused, g.ask(|w| (w.app.paused, w.app.play.s.looking(), w.app.play.s.tick()))), (held, (held, false, 10)));
        g.ask(|w| w.app.paused = false);
        g.ticks(10);
        settle(&mut d);
    }
}

#[test]
fn a_command_refused_when_it_is_to_run_is_said_under_its_part() {
    let g = Game::new(tab());
    let mut d = g.open();
    paused(&mut d, true);
    press(&mut d, "3에 사기");
    press(&mut d, "3에 사기");
    set(&mut d, "값", json!(2));
    d.app.advance(1, &|_| false);
    settle(&mut d);
    let no = |of: &str, left: i64| vec![format!("{of}규칙이 받지 않았습니다: only {left} gold is left")];
    assert_eq!((d.state("gold"), shows(&d, "3에 사기").1, shows(&d, "값")), (&json!(0), no("3에 사기: ", 2), (json!(2), none())));
    // a control's: under it as long as that value stands there
    set(&mut d, "보기", json!(5));
    press(&mut d, "3에 사기");
    assert_eq!(shows(&d, "3에 사기").1, ["3에 사기: 보내지 못했습니다: only 0 gold is left"]);
}

#[test]
fn a_game_played_from_a_report_begins_with_its_marks_and_what_strays_from_the_style() {
    let g = Game::new(tab());
    let mut styled: Value = serde_json::from_str(&look(&tab())).unwrap();
    styled["style"] = json!({"palette": ["#ffffff"]});
    styled["kinds"] = json!({"door": {"shape": "rect", "color": "#ff0000"}});
    g.write(styled.to_string());
    let mut d = g.open();
    settle(&mut d);
    let strays = g.ask(|w| w.app.play.strays.clone());
    assert_eq!((strays.len(), &d.app.play.strays), (1, &strays));
    g.ticks(5);
    press(&mut d, "1에 사기");
    g.ticks(5);
    press(&mut d, "1에 사기");
    g.ticks(5);
    settle(&mut d);
    let marks = g.ask(|w| w.app.play.s.command_ticks());
    assert_eq!((marks.len(), d.app.play.s.command_ticks()), (2, marks.clone()));
    // the report of this play is opened: the copy in the developer window is another one then, and it
    // is told again what is as it was
    assert!(g.ask(|w| {
        let rep = w.app.play.s.make_report("x", "r001", "b").unwrap();
        std::fs::write(w.file("r001.json"), rep.to_string()).unwrap();
        w.app.restart_with(Args { replay: Some(w.file("r001.json")), ..w.app.play.args.clone() })
    }));
    settle(&mut d);
    assert_eq!((g.ask(|w| w.app.play.s.command_ticks()), d.app.play.s.command_ticks(), &d.app.play.strays), (marks.clone(), marks, &strays));
}

#[test]
fn who_is_chosen_is_chosen_in_both_windows() {
    let g = Game::over::<Rebuilt>(json!([{"name": "가게", "parts": [{"part": "table", "columns": ["id"]}, {"part": "screen", "name": "map", "size": [100, 40]}]}]));
    let mut d = g.open();
    let both = |d: &Win| (d.app.selected, g.ask(|w| w.app.selected));
    let row = rect(&d.tab["parts"][0]["places"][0][1]).center();
    d.click(row);
    settle(&mut d);
    assert_eq!(both(&d), (Some(1), Some(1)));
    g.ask(|w| w.app.selected = None);
    settle(&mut d);
    assert_eq!(both(&d), (None, None));
    // by a script, on the screen
    d.app.tool_script(&json!({"tab": "가게", "part": "map", "click": [5, 5], "button": "right"}));
    settle(&mut d);
    assert_eq!(both(&d), (Some(1), Some(1)));
    // what the game said before it was asked does not undo it
    g.ask(|w| w.app.selected = None);
    settle(&mut d);
    let ((go, wait), (tell, told)) = (channel::<()>(), channel::<()>());
    g.jobs.send(Box::new(move |w| {
        w.app.speed = 0.5;
        w.app.far_seen(&w.ctx);
        tell.send(()).unwrap();
        wait.recv().unwrap(); // (and does not come round)
    })).unwrap();
    told.recv().unwrap();
    d.app.far_choose(Some(1));
    for _ in 0..20 {
        d.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(d.app.selected, Some(1));
    go.send(()).unwrap();
    settle(&mut d);
    assert_eq!((both(&d), d.app.speed), ((Some(1), Some(1)), 0.5));
}

#[test]
fn the_developer_window_opens_on_the_tab_it_was_closed_on() {
    let tabs = json!([{"name": "가", "parts": [{"part": "text", "text": "가"}]}, {"name": "나", "parts": [{"part": "events"}]}, {"name": "다", "parts": [{"part": "tune"}]}]);
    let g = Game::new(tabs.clone());
    let mut d = g.open();
    assert_eq!(d.app.look_tab, 0);
    d.app.look_tab = 1;
    d.app.tool.state = true; // (the entity list shows the game's own state)
    settle(&mut d);
    g.close(d);
    let d = g.open();
    assert_eq!((d.app.look_tab, d.app.tool.state), (1, true));
    // the first time it is as look.json says
    let mut look: Value = serde_json::from_str(&look(&tabs)).unwrap();
    look["tools"]["open"] = json!("tune");
    let g = Game::new(tabs);
    g.write(look.to_string());
    assert_eq!(g.open().app.look_tab, 2, "the tab that has it");
}

#[test]
fn a_tools_screen_goes_on_with_the_game() {
    let g = Game::over::<Rebuilt>(json!([{"name": "가게", "parts": [{"part": "screen", "name": "map", "size": [100, 40]}]}]));
    let mut d = g.open();
    // (a white box, as wide as there is gold)
    let wide = |d: &Win| d.boxes().into_iter().find(|b| b.1 == Color32::WHITE).map_or(0.0, |b| b.0.width());
    until(&mut d, "no picture", |d| wide(d) > 0.0);
    let first = wide(&d);
    g.ask(|w| w.app.play.s.dispatch(json!({"type": "dev_gold", "n": 50}))).unwrap();
    g.ticks(1);
    until(&mut d, "the picture stays that of the moment before", |d| wide(d) > 5.0 * first);
    assert_eq!(g.ask(|w| w.app.far.watch.len()), 1, "it comes with each moment, and is not asked for each time");
}

#[test]
fn a_screen_that_got_no_picture_gets_it_when_the_games_window_answers_again() {
    let screen = json!({"part": "screen", "name": "map", "size": [100, 40]});
    let g = Game::over::<Rebuilt>(json!([{"name": "가게", "parts": [buy(1)]}, {"name": "지도", "parts": [screen]}]));
    let mut d = g.open();
    paused(&mut d, true);
    // the tab is opened while the game's window is busy
    let (go, _) = g.held(&d);
    d.app.look_tab = 1;
    d.frame(Vec::new());
    let says = |d: &Win| d.words().iter().any(|w| w.0.starts_with("이 화면을 그리지 못했습니다: 게임 창이 답하지 않습니다"));
    let drawn = |d: &Win| d.boxes().iter().any(|b| b.1 == Color32::WHITE);
    assert!(says(&d) && !drawn(&d));
    drop(go);
    until(&mut d, "no picture, though no tick goes by", drawn);
    assert!(!says(&d));
}

#[test]
fn a_value_waits_for_its_part_that_cannot_be_read_just_now() {
    let part = |max: Value| json!([{"name": "가게", "parts": [slider("보기", json!({"type": "look", "at": "$value"})), {"part": "slider", "label": "이름만", "name": "n", "min": 0, "max": max, "value": 1}]}]);
    let g = Game::new(part(json!(9)));
    let mut d = g.open();
    set(&mut d, "이름만", json!(7));
    set(&mut d, "보기", json!(7));
    // a slip in one of them, and in both; the game starts over meanwhile
    let mut both = part(json!("9"));
    both[0]["parts"][0]["min"] = json!("0");
    for slip in [part(json!("9")), both] {
        g.tabs(slip);
        settle(&mut d);
        assert!(d.tab["parts"][1]["value"].as_str().unwrap().starts_with("이 부품을 읽지 못했습니다"));
        d.app.restart();
        settle(&mut d);
        g.tabs(part(json!(9)));
        settle(&mut d);
        assert_eq!((shows(&d, "이름만").0, shows(&d, "보기").0), (json!(7), json!(1)));
        set(&mut d, "보기", json!(7));
    }
}

#[test]
fn an_offer_holds_the_game_and_leaves_a_persons_own_stop_and_look_back_to_them() {
    let (plays, stands, past) = ((false, false, 30), (true, false, 30), (true, true, 10));
    for (done, comes_to) in [
        (&["offer"][..], stands), (&["offer", "answer"], plays), (&["▮▮ 멈춤", "offer", "answer"], stands),
        // (a hand may let the game go on under it, and stop it)
        (&["offer", "▶ 계속"], plays), (&["▮▮ 멈춤", "offer", "▶ 계속", "answer"], plays), (&["offer", "▶ 계속", "▮▮ 멈춤", "answer"], stands),
        (&["look back", "offer", "여기서 이어 하기"], (false, false, 10)), (&["look back", "offer", "여기서 이어 하기", "answer"], (false, false, 10)),
        (&["look back", "offer", "Enter"], (false, false, 10)), (&["look back", "offer", "Enter", "▮▮ 멈춤", "answer"], (true, false, 10)),
        // (back in the present the game waits for "go on", as after every look back)
        (&["offer", "look back", "answer"], past), (&["offer", "look back", "answer", "지금으로"], stands), (&["offer", "look back", "지금으로", "answer"], stands),
        // (rules that are mended under it let the game go on after the answer)
        (&["fails", "offer", "mended"], stands), (&["fails", "offer", "mended", "answer"], plays), (&["offer", "answer", "fails", "mended"], plays),
    ] {
        let g = Game::new(tab());
        g.ticks(30);
        let mut d = whole(&g);
        let _offer = own_frames(&d, choices_id(), Vec2::new(640.0, 400.0)); // (in a window of its own: it lies over no button)
        for what in done {
            does(&g, &mut d, what);
            settle(&mut d);
        }
        let shown = (d.app.stopped(), d.app.play.s.looking(), d.app.play.s.tick());
        assert_eq!((so(&g), shown), (comes_to, comes_to), "{done:?} (it stands, it looks back, its tick)");
    }
}

#[test]
fn the_stop_button_does_what_it_says_before_the_games_window_has_answered_too() {
    for (before, quickly, comes_to) in [("look back", ["▶ 계속", "▮▮ 멈춤"], (true, false, 30)), ("▮▮ 멈춤", ["look back", "▶ 계속"], (false, false, 30))] {
        let g = Game::new(tab());
        g.ticks(30);
        let mut d = whole(&g);
        does(&g, &mut d, before);
        settle(&mut d);
        let (go, _) = g.held(&d); // (the game's window is busy, with new rules or a level that begins, or it is minimized)
        quickly.iter().for_each(|what| does(&g, &mut d, what));
        drop(go);
        settle(&mut d);
        assert_eq!(so(&g), comes_to, "{before}, and then {quickly:?}");
    }
    // (and where no earlier moment is looked at, going on leaves what was pointed at for the prompt)
    let g = Game::new(tab());
    let mut d = whole(&g);
    does(&g, &mut d, "▮▮ 멈춤");
    g.ask(|w| w.app.pointed = Some(Pointed { entity: None, kind: String::new(), x: 3.0, y: 4.0, sx: 3.0, sy: 4.0, tile: None, tick: 0 }));
    until(&mut d, "what is pointed at", |d| d.app.pointed.is_some());
    does(&g, &mut d, "▶ 계속");
    settle(&mut d);
    assert_eq!(g.ask(|w| (w.app.stopped(), w.app.pointed.is_some())), (false, true));
}

/// A script says these lines, all at once, and what comes of them has come.
fn script(g: &Game, d: &mut Win, lines: &[Value]) {
    let lines = lines.to_vec();
    g.ask(move |w| lines.into_iter().for_each(|m| w.say(m)));
    g.ask(|_| ()); // (the game's window passes them on)
    (0..6).for_each(|_| settle(d)); // (one may wait for what comes of the one before it)
}

#[test]
fn a_scripts_press_does_what_the_button_does() {
    let press = |what: &str| json!({"t": "do_dev", "do": what, "tick": 10});
    for (before, button, says) in [("look back", "▶ 계속", "pause"), ("report", "▮▮ 멈춤", "pause"), ("report", "▸ 한 틱", "step")] {
        let after = [false, true].map(|scripted| {
            let g = Game::new(tab());
            g.ticks(30);
            let mut d = whole(&g);
            does(&g, &mut d, before);
            settle(&mut d);
            if scripted { script(&g, &mut d, &[press(says)]) } else { does(&g, &mut d, button) }
            settle(&mut d);
            so(&g)
        });
        assert_eq!(after[1], after[0], "{before}, and then {button}");
    }
    // and several in one go do what they do one by one
    for (before, lines) in [("offer", vec![json!({"t": "do_choose", "n": 0}), press("pause")]), ("", vec![offer("c1"), press("pause")]),
                            ("fails", vec![press("restart"), press("pause")]), ("", vec![press("look"), press("now"), press("pause")]),
                            ("offer", vec![json!({"t": "do_choose", "n": 0}), offer("c2")]), ("", vec![press("restart"), press("pause"), offer("c1")])] {
        let after = [1, lines.len()].map(|at_once| {
            let g = Game::new(tab());
            g.ticks(30);
            let mut d = whole(&g);
            if !before.is_empty() {
                does(&g, &mut d, before);
                settle(&mut d);
            }
            lines.chunks(at_once).for_each(|some| script(&g, &mut d, some));
            so(&g)
        });
        assert_eq!(after[1], after[0], "{before}, and then {lines:?}");
    }
    // ... in a developer window, too, that is still to come
    for scripted in [false, true] {
        let g = Game::new(tab());
        g.ask(move |w| {
            w.app.play.args.screenshot = scripted.then(|| w.file("a.png"));
            w.say(json!({"t": "do_dev", "do": "speed", "value": 2.0}));
            w.say(json!({"t": "do_dev", "do": "pause"}));
        });
        g.ask(|_| ()); // (a frame of the game's window: they are kept)
        let mut d = g.open();
        script(&g, &mut d, &[]);
        assert_eq!((d.app.speed, d.app.paused, g.ask(|w| (w.app.speed, w.app.paused))), (2.0, true, (2.0, true)), "a scripted run: {scripted}");
    }
}

#[test]
fn what_becomes_of_an_offer_while_nobody_sees_the_developer_window_is_told_to_the_game() {
    // (all that eframe runs of a window that is out of sight with its own windows: `App::logic`)
    let unseen = |d: &mut Win| for _ in 0..100 {
        let ctx = d.ctx.clone();
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| d.app.far_before(ctx));
        std::thread::sleep(Duration::from_millis(3));
    };
    for mended in [true, false] {
        let g = Game::new(tab());
        let mut d = whole(&g);
        if mended {
            fails(&g);
        }
        does(&g, &mut d, "offer");
        assert!(g.ask(|w| w.app.stands()));
        // the rules that had failed are mended (it waits for the answer), or the AI takes its offer back (it plays on)
        if mended { g.rebuilt() } else { g.ask(|w| w.say(json!({"t": "choices", "id": "c1", "items": []}))) }
        unseen(&mut d);
        assert_eq!((g.ask(|w| w.app.stands()), d.app.choosing()), (mended, mended));
    }
    // a new one waits until it can be seen, and so does the game's stop for it
    let g = Game::new(tab());
    let mut d = whole(&g);
    g.ask(|w| w.say(offer("c1")));
    unseen(&mut d);
    assert_eq!((g.ask(|w| w.app.stands()), d.app.choosing()), (false, false));
    settle(&mut d);
    assert_eq!((g.ask(|w| w.app.stands()), d.app.choosing()), (true, true), "it is seen again");
}

#[test]
fn a_developer_window_that_closes_leaves_no_game_that_stands() {
    // a script stops the game, or looks back, and closes the window in the same go
    for what in ["pause", "look"] {
        let g = Game::new(tab());
        g.ticks(20);
        let mut d = g.open();
        g.ask(move |w| {
            w.say(json!({"t": "do_dev", "do": what, "tick": 5}));
            w.say(json!({"t": "do_dev", "do": "close"}));
        });
        until(&mut d, "it is told to close", |d| d.app.far.closing);
        g.close(d);
        assert!(!g.ask(|w| w.app.stands()), "{what}");
    }
    // ... before there is one: what was pressed in that is not for the next one
    let g = Game::new(tab());
    g.ticks(20);
    g.ask(|w| ["pause", "close"].iter().for_each(|what| w.say(json!({"t": "do_dev", "do": what}))));
    g.ask(|_| ());
    let mut d = g.open();
    (0..3).for_each(|_| settle(&mut d));
    assert!(!g.ask(|w| w.app.stands()), "it was closed before it opened");
    // ... and what comes between "close" and "open" is for the one that opens: a press, and a word of the AI's
    g.ask(|w| {
        w.say(json!({"t": "do_dev", "do": "close"}));
        w.say(json!({"t": "do_dev", "do": "pause"}));
        w.say(json!({"t": "agent", "kind": "step", "text": "a word"}));
        w.say(json!({"t": "do_dev", "do": "open"}));
    });
    until(&mut d, "it is told to close", |d| d.app.far.closing);
    g.close(d);
    let mut d = g.open();
    (0..3).for_each(|_| settle(&mut d));
    assert_eq!((g.ask(|w| w.app.stands()), d.app.ai_steps.len()), (true, 1), "closed, and opened again");
    // (and what the AI says after the goodbye of one that is still on its way out)
    d.app.far_bye(&egui::Context::default());
    let since = Instant::now();
    while !g.ask(|w| w.app.far.close_told) {
        assert!(since.elapsed() < Duration::from_secs(20), "the goodbye is not heard");
    }
    g.ask(|w| w.say(json!({"t": "agent", "kind": "step", "text": "one more"})));
    g.ask(|_| ());
    drop(d);
    g.gone();
    let mut d = g.open();
    (0..3).for_each(|_| settle(&mut d));
    assert!(d.app.ai_steps.iter().any(|s| s.1.contains("one more")), "{:?}", d.app.ai_steps);
    // (nor does what was pressed there, before it heard that it is to close, end what began at the game's window since)
    for press in [App::play_on, App::look_end, App::play_from_look] {
        let g = Game::new(tab());
        g.ticks(20);
        let mut d = whole(&g);
        g.ask(|w| {
            w.app.far_close();
            w.app.dev_open = true;
            w.app.look(5); // (as `[` does)
        });
        press(&mut d.app);
        d.app.speed = 2.0;
        d.app.far_set();
        let since = Instant::now();
        while g.ask(|w| w.app.speed) != 2.0 {
            assert!(since.elapsed() < Duration::from_secs(20), "what is said after the press has not come");
        }
        assert_eq!(so(&g), (true, true, 5));
    }
    // an AI's offer comes in the frame in which it closes, by its close button
    let g = Game::new(tab());
    let mut d = whole(&g);
    let _offer = own_frames(&d, choices_id(), Vec2::new(640.0, 400.0));
    g.ask(|w| w.say(offer("c1")));
    let since = Instant::now();
    while !d.app.control_held.iter().any(|m| m["t"] == "choices") {
        assert!(since.elapsed() < Duration::from_secs(20), "no offer");
        let came = d.app.far_lines().unwrap();
        d.app.control_held.extend(came);
    }
    let mut raw = egui::RawInput { focused: true, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(392.0, 760.0))), ..Default::default() };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let (mut first, app) = (true, &mut d.app);
    super::super::testing::frame(&d.ctx, raw, |ui| {
        // (a frame as eframe makes it, `App::logic` first)
        if std::mem::take(&mut first) {
            app.far_before(&ui.ctx().clone());
        }
        app.ui_tools(ui);
    });
    drop(d);
    g.gone();
    assert!(!g.ask(|w| w.app.stands()), "an offer");
}

#[path = "crossed.rs"]
mod crossed;
