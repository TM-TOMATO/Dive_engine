//! Tests: random courses of what hands, the launcher and the developer window do at the game's window, frame by frame, and
//! a model that says what has to come of each step. One that goes otherwise is made as short as it can be, and printed.
//! More of them, or others: DIVE_COURSES=2000 DIVE_SEED=7 cargo test -p dive_play --lib random_courses
//! What is done is in `course`, and what has to come of it in `Run`: `act`, `keys` and `in_menu`, `ticks`.

use super::*;
use crate::pad::known;
use dive_core::rng::Pcg32;
use Do::*;

/// A key, a pad's button or the mouse's ("MouseLeft"), by its name in look.json; a menu; one of its items.
type Name = &'static str;

/// Whose window it is: a maker's, a maker's without the developer window (--no-tools), a player's (an exported game).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Of { Maker, Bare, Player }

/// What is done in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Do {
    Nothing, Down(Name), Tap(Name),
    /// what went down last goes up
    Up,
    /// Enter, on this item of the menu
    Choose(Name),
    /// another window has the keyboard in this frame
    Away,
    /// a command that the rules fail at, in the first tick that is not paused
    Boom,
    /// the launcher: another look.json; rules are built, do not build, cannot be started, are mended
    NewLook(Name), Building, BuildFailed, BadRules, Mended,
    /// the developer window. (`Send`: a report)
    Stop, GoOn, Step, LookAt(i64), PlayOn, Send, Close,
    /// an AI offers something in a window without that one, and is answered
    Offer, Answer,
}

struct Course {
    of: Of,
    /// its rules have an input hook
    hook: bool,
    /// what is done, and for how many ticks there is time in the frame
    steps: Vec<(Do, i64)>,
}

/// What is so at the window; and in the model, what has to be.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    tick: i64,
    menu: Option<Name>,
    /// the key screen (true: it waits for a key)
    keys: Option<bool>,
    /// a report is written, in the prompt or (`boxed`) in an exported game's box
    writes: bool, boxed: bool,
    looks_back: bool, offer: bool, dev_window: bool,
    /// it stands still; the pause key is on; the rules are in the game's own pause
    stands: bool, pause: bool, rests: bool,
    /// nothing is heard until all is let go of
    let_go: bool,
    /// of the launcher: its rules; its lines that wait; what was said of new rules in this frame
    building: bool, build_error: bool, waiting: usize, said: usize,
}

impl Shown {
    fn of(h: &Hands) -> Shown {
        let (a, s) = (&h.w.app, &h.w.app.play.s);
        Shown { tick: s.live_tick(), menu: ["title", "stop", "more"].into_iter().find(|n| h.menu() == Some(n)), keys: a.remap.map(|r| r.1), writes: a.reporting,
                boxed: a.player_reporting(), looks_back: s.looking(), offer: a.choosing(), dev_window: a.dev_open, stands: a.stopped(), pause: a.game_pause, rests: a.play.game_paused(),
                let_go: a.let_go, building: a.building, build_error: a.build_error.is_some(), waiting: a.control_held.len(),
                said: a.notices.iter().filter(|n| n.1.starts_with("새 규칙")).count() }
    }

    fn fields(&self) -> Vec<String> {
        let all = format!("{self:?}");
        all["Shown { ".len()..all.len() - 2].split(", ").map(String::from).collect()
    }
}

/// A course as it is played: the window, and the model with what it knows beside what is shown.
struct Run {
    h: Hands,
    of: Of,
    hook: bool,
    now: Shown,
    held: Vec<Name>,
    /// ... of it: what was held as a menu, a report or a look back closed
    over: Vec<Name>,
    /// ... and what the game knows of: nothing, while something else has the keys
    knows: Vec<Name>,
    /// pressed since the last tick, or held as the game hears again: the next one is told, however short that was
    went: Vec<Name>,
    /// ... of it: what was one of the game's own keys then (look.json may make another one of them before that tick)
    meant: Vec<Name>,
    /// it stands for a person; it stands as the rules fail; that they do was said
    person: bool, fell: bool, bad: bool,
    /// the save: its tick, and whether that was paused
    save: Option<(i64, bool)>,
    /// the menu that Esc in "more" goes back to
    from: Name,
    /// for so many frames, this one too, the game waits for a report's picture
    picture: usize,
}

const AT: Pos2 = Pos2::new(5.0, 5.0); // (where the mouse is: over the game, and over no item of a menu)

/// What the system says of it. (A pad is asked.)
fn event(k: Name, pressed: bool) -> Option<Event> {
    if k == "MouseLeft" { Some(button(AT, pressed)) } else { key_of(k).map(|k| key(k, pressed)) }
}

/// look.json with pads, a title and saves, and with this key to go right.
fn a_look(right: Name) -> Value {
    let mut l = look();
    l["input"]["axes"][0]["neg"] = json!(["Left", "PadLeft"]);
    l["input"]["axes"][0]["pos"] = json!([right, "PadRight"]);
    l["input"]["buttons"][0]["keys"] = json!(["Space", "PadA"]);
    l["menus"]["stop"]["items"].as_array_mut().unwrap().extend([json!({"text": "save", "do": "save"}), json!({"text": "title", "do": "menu:title"})]);
    l["menus"]["title"] = json!({"items": [{"text": "start", "do": "resume"}, {"text": "more", "do": "menu:more"}]});
    (l["start_menu"], l["export"]) = (json!("title"), json!({"reports": true})); // (Esc does not leave that menu)
    l["window_keys"] = json!({"restart": "R", "pause": "P"}); // (an exported game has them only if they are named)
    l
}

/// Of these, a pad's buttons.
fn pads(of: &[Name]) -> Vec<Name> { of.iter().copied().filter(|k| known(k)).collect() }

fn same(what: &str, is: Value, has_to: Value) -> Result<(), String> {
    if is == has_to { Ok(()) } else { Err(format!("{what} {is}, and it has to be {has_to}")) }
}

impl Run {
    fn new(c: &Course) -> Run {
        let mut h = if c.hook { Hands::on::<Hero<false, true>>(a_look("Right")) } else { Hands::at(a_look("Right")) };
        (h.w.app.tools, h.w.app.dev_open, h.w.app.play.args.exported) = (c.of == Of::Maker, c.of == Of::Maker, c.of == Of::Player);
        // (no letters: the first ones of a menu would take as long as fifty frames)
        let mut fonts = egui::FontDefinitions::empty();
        fonts.families.insert(egui::FontFamily::Name("game".into()), Vec::new());
        h.w.ctx.set_fonts(fonts);
        h.w.say(json!({"t": "swap", "at": 1_000_000, "exe": ""})); // (a script's, of much later: it stays)
        h.pads = pad(&[], &[]);
        h.go(vec![Event::PointerMoved(AT)], 1);
        let now = Shown::of(&h);
        Run { h, of: c.of, hook: c.hook, now, held: Vec::new(), over: Vec::new(), knows: Vec::new(), went: Vec::new(), meant: Vec::new(), person: false, fell: false, bad: false, save: None, from: "stop", picture: 0 }
    }

    /// Can that be done now? (What cannot is left out.)
    fn can(&self, d: Do) -> bool {
        let (m, maker) = (&self.now, self.of == Of::Maker);
        match d {
            Nothing | Away | Boom => true,
            // (its end comes two frames later, `Taps`; and over a game that stands it points at something)
            Tap("MouseLeft") => false,
            Down("MouseLeft") if m.boxed || maker && (m.stands || m.writes) => false,
            // (Enter would send what is written in the box)
            Down(k) | Tap(k) => !self.held.contains(&k) && !(m.boxed && k == "Enter"),
            Up => !self.held.is_empty(),
            Choose(item) => self.can(Tap("Enter")) && m.keys.is_none() && !m.looks_back && !m.writes && self.h.w.app.menu_items().iter().any(|i| i.1 == item),
            NewLook(_) | Building | BuildFailed | BadRules => self.of != Of::Player,
            Mended => self.of != Of::Player && !m.writes && self.picture == 0,
            Offer => self.of == Of::Bare,
            Answer => m.offer,
            _ if !m.dev_window || !maker => false,
            Stop => !m.stands && !m.writes,
            GoOn => m.stands && !m.writes && !m.looks_back,
            Step => m.stands && !m.writes && !m.looks_back && m.menu.is_none(),
            PlayOn => m.looks_back,
            LookAt(_) | Send | Close => true,
        }
    }

    /// The step, and a frame with time for so many ticks. Err: what is not as it has to be.
    fn step(&mut self, d: Do, ticks: i64) -> Result<(), String> {
        let d = if let Choose(item) = d { self.h.select(item); Tap("Enter") } else { d };
        let (m, mut hit, mut events) = (self.now, "", vec![Event::WindowFocused(d != Away)]);
        match d {
            Down(k) | Tap(k) => {
                hit = k;
                events.extend(event(k, true));
                if d == Tap(k) { events.extend(event(k, false)) } else { self.held.push(k) }
            }
            Up => events.extend(event(self.held.pop().unwrap(), false)),
            Away => {
                events.push(button(AT, false));
                self.held.retain(|k| known(k));
            }
            _ => self.act(d)?,
        }
        self.h.focused = d != Away;
        self.h.pads = pad(&pads(&self.held), &pads(&[hit]));
        // the launcher's lines come first (new rules wait while a report is written, or its picture is to come), then the keys
        let (open, comes) = (self.now.writes || self.picture > 0, d == BadRules);
        self.now.said = comes as usize + (m.waiting > 1 && !open) as usize;
        self.now.waiting = 1 + (open && (m.waiting > 1 || comes)) as usize;
        self.picture = self.picture.saturating_sub(1);
        let hears = self.keys(hit);
        let news: Vec<Name> = self.held.iter().filter(|k| !self.knows.contains(k)).chain([&hit]).copied().collect();
        self.knows = if hears { self.held.clone() } else { Vec::new() };
        self.h.w.app.notices.clear();
        self.h.go(events, ticks);
        let waits = m.boxed || self.stands() || self.now.writes || self.now.looks_back || self.picture > 0;
        if waits || !hears {
            (self.went, self.meant) = (Vec::new(), Vec::new()); // (what is pressed there is not the game's, now or later)
        } else {
            for k in news {
                if !self.went.contains(&k) { self.went.push(k) }
                if self.h.w.app.play.keys.iter().any(|own| own == k) { self.meant.push(k) }
            }
        }
        if ticks > 0 && !waits {
            self.ticks(ticks, false)?;
        }
        self.now.stands = self.stands();
        let mut is = Shown::of(&self.h);
        is.rests = if is.looks_back { self.now.rests } else { is.rests }; // (looking back, that is of the moment looked at)
        let differ = is.fields().into_iter().zip(self.now.fields()).filter(|(is, has_to)| is != has_to);
        let differ: Vec<String> = differ.map(|(is, has_to)| format!("{is}, and it has to be {has_to}")).collect();
        if differ.is_empty() { Ok(()) } else { Err(differ.join("; ")) }
    }

    fn stands(&self) -> bool { self.person || self.fell || self.now.offer || self.now.boxed }

    /// What is done elsewhere than at the game's window: there, and in the model.
    fn act(&mut self, d: Do) -> Result<(), String> {
        let w = &mut self.h.w;
        let (tick, rests, past) = (w.app.play.s.tick(), w.app.play.game_paused(), w.app.play.s.look_range().is_some());
        match d {
            NewLook(right) => {
                std::fs::write(w.file("look.json"), a_look(right).to_string()).unwrap();
                w.say(json!({"t": "look"}));
            }
            Building => w.say(json!({"t": "building"})),
            BuildFailed => w.say(json!({"t": "build_failed", "error": "error: no"})),
            BadRules => w.say(json!({"t": "swap", "exe": w.file("no such rules")})),
            Mended => w.app.new_rules(w.app.backend()?, None)?,
            Boom => drop(w.app.play.s.dispatch_tool(json!({"type": "boom"}))),
            Stop | GoOn => w.app.stop(d == Stop),
            LookAt(back) => w.app.look(tick - back),
            PlayOn => w.app.play_from_look(),
            Send => w.app.far_report("he falls through the floor", true),
            Close => w.app.dev_close("closed"),
            Offer => self.h.offer(),
            Answer => w.app.choose(None),
            _ => {}
        }
        let m = &mut self.now;
        match d {
            Building => m.building = true,
            BuildFailed | BadRules => (m.building, m.build_error) = (false, d == BuildFailed),
            Mended => (m.looks_back, m.build_error, self.fell, self.bad) = (false, false, false, false),
            Stop => self.person = true,
            GoOn => (self.person, self.fell) = (false, false),
            Step => for _ in 0..2 {
                self.h.w.app.advance(1, &|_| false);
                self.ticks(1, true)?;
            },
            LookAt(_) if past => (m.looks_back, self.person) = (true, true),
            PlayOn => {
                (m.tick, m.rests, m.looks_back, self.person, self.fell, self.bad) = (tick, rests, false, false, false, false);
                (m.let_go, self.over) = (true, self.held.clone());
            }
            Send => {
                (m.writes, self.picture) = (false, 3);
                self.replays()?;
            }
            Close => (m.dev_window, m.writes, m.looks_back, self.person, self.fell) = (false, false, false, false, false),
            Offer | Answer => m.offer = d == Offer,
            _ => {}
        }
        Ok(())
    }

    /// What a press means to the window, and whether the game hears of it. (What was made a key of the game on the key
    /// screen is the game's.)
    fn keys(&mut self, hit: Name) -> bool {
        let (used, past) = (self.h.w.app.play.keys.iter().any(|k| k == hit), self.h.w.app.play.s.look_range().is_some());
        let (m, maker, own) = (&mut self.now, self.of == Of::Maker, |k: Name| hit == k && !used);
        let waits = m.keys == Some(true);
        self.over.retain(|k| self.held.contains(k));
        if m.boxed || m.looks_back && !own("F12") {
            if hit == "Escape" {
                (m.boxed, m.looks_back, m.let_go, self.over) = (false, false, true, self.held.clone());
            }
            return false;
        }
        if own("LeftBracket") && maker && m.menu.is_none() {
            m.dev_window = true;
            if past {
                (m.looks_back, self.person) = (true, true);
                return false;
            }
        }
        if own("F12") && self.of == Of::Player && !waits {
            m.boxed = true;
            return false;
        }
        let hears = m.menu.is_none() && !m.let_go; // (nor in the frame in which the last of it goes up)
        if m.menu.is_some() { self.over = self.held.clone() }
        m.let_go = m.menu.is_some() || m.let_go && !self.over.is_empty();
        if m.writes {
            m.writes = hit != "Escape";
        } else if own("F12") && !waits {
            (m.writes, m.dev_window) = (maker, m.dev_window || maker);
        } else if m.menu.is_some() {
            self.in_menu(hit);
        } else if hit == "Escape" || own("PadStart") {
            (m.menu, self.from) = (Some("stop"), "stop");
        } else if own("R") {
            (m.tick, m.pause, m.rests, self.fell, self.bad) = (0, false, false, false, false);
        } else if own("P") {
            m.pause = !m.pause;
        }
        hears
    }

    /// What a press does in a menu, or on its key screen.
    fn in_menu(&mut self, hit: Name) {
        let (m, app) = (&mut self.now, &self.h.w.app);
        if let Some(waits) = m.keys {
            m.keys = match hit {
                "" => Some(waits),
                "MouseLeft" if !waits => None, // (the mouse is beside the rows)
                "Enter" | "PadA" if !waits => Some(true),
                "Escape" | "PadB" if !waits => None,
                _ => Some(false), // (where it waits, that is the new key, or gives it up)
            };
            return;
        }
        let item = match hit {
            "Enter" | "Space" | "PadA" => app.menu_items().into_iter().find(|i| i.0 == app.menu.as_ref().unwrap().1).unwrap().1,
            "Escape" | "PadB" | "PadStart" if m.menu == Some("stop") => "go on".into(),
            "Escape" | "PadB" | "PadStart" if m.menu == Some("more") && self.from == "stop" => "back".into(),
            _ => return,
        };
        match (item.as_str(), self.save) {
            ("go on" | "start", _) => (m.menu, m.pause) = (None, false),
            ("hard", _) if !self.bad => (m.menu, m.pause) = (None, false),
            ("save", _) => (m.menu, self.save) = (None, Some((m.tick, m.rests))),
            ("load", Some((tick, rests))) => (m.menu, m.pause, m.tick, m.rests, self.fell, self.bad) = (None, false, tick, rests, false, false),
            ("keys", _) => m.keys = Some(false),
            ("more", _) => m.menu = Some("more"),
            ("back", _) => (m.menu, self.from) = (Some("stop"), "stop"),
            ("title", _) => (m.menu, self.from) = (Some("title"), "title"),
            _ => {} // (the rules refuse it, there is no save, there is no such level)
        }
    }

    /// Ticks go by and the rules hear what is held, or they fail. (`button`: it lets one tick go by, and takes no key for held.)
    fn ticks(&mut self, n: i64, button: bool) -> Result<(), String> {
        let (m, app) = (&mut self.now, &mut self.h.w.app);
        let (went, meant) = (std::mem::take(&mut self.went), std::mem::take(&mut self.meant));
        if app.play.s.failed().is_some() {
            m.dev_window |= self.of == Of::Maker && !self.bad;
            (self.fell, self.bad) = (self.fell || !button, true);
            let why = app.failed_said.as_ref().map_or("", |f| &f.0);
            return if why.contains("boom") { Ok(()) } else { Err(format!("the rules fail: {why}")) };
        }
        (m.tick, m.rests) = (m.tick + n, m.pause || m.menu.is_some());
        let held = &self.knows;
        let map = app.play.look.input.remapped(&app.play.user_keys);
        let on = |names: &[String]| !button && names.iter().any(|n| held.iter().chain(&meant).any(|k| k == n));
        if !m.rests { // (a paused tick drops them)
            let has_to = json!([on(&map.axes[0].pos) as i64 - on(&map.axes[0].neg) as i64, on(&map.buttons[0].keys)]);
            same("the rules hear a direction and a jump:", json!([self.h.is("dx").as_i64().unwrap_or(0), self.h.is("jump") == true]), has_to)?;
        }
        if self.hook {
            let [told, new, pad] = ["told", "hit", "pad"].map(|w| self.h.is(w));
            let keys = |of: &[Name]| all_keys().into_iter().filter(|n| of.iter().any(|k| k == n)).collect::<Vec<_>>();
            let hit: Vec<String> = all_keys().into_iter().filter(|n| new[0].as_array().unwrap().iter().any(|k| k == n)).collect();
            // (a level that begins again is not drawn yet: the mouse is over nothing in its first tick)
            let mouse = |is: &Value, of: &[Name]| *is == true || is.is_null() && m.tick == n && of.contains(&"MouseLeft");
            let is = json!([[told[0], mouse(&told[1], held), pad[0]], [hit, mouse(&new[1], &went), pad[1]]]);
            let has_to = [held, &went].map(|of| json!([keys(of), of.contains(&"MouseLeft"), pads(of)]));
            same("the input hook is told of keys, the mouse and a pad, held and just pressed:", is, json!(has_to))?;
        }
        Ok(())
    }

    /// A report of this moment, played again, comes to the same state.
    fn replays(&mut self) -> Result<(), String> {
        let app = &mut self.h.w.app;
        let report = app.play.s.make_report("", "r001", "")?;
        let again = crate::session::Session::from_report(app.backend()?, &report)?;
        same("a report of this moment, played again, is other from this tick on, and comes to:", json!([again.mismatch, again.snap]), json!([null, app.play.s.snap]))
    }
}

/// What seldom comes of itself.
const ROWS: [&[Do]; 13] = [
    &[Tap("Escape"), Tap("PadB"), Nothing, Down("PadRight"), Nothing, Tap("PadStart"), Nothing, Choose("go on"), Stop, Step],
    &[Down("Right"), Stop, Offer, Tap("Escape"), Choose("keys"), Tap("Enter"), Tap("D"), Tap("Escape"), Tap("Escape"), GoOn, Answer],
    &[Tap("Escape"), Choose("title"), Choose("more"), Tap("Escape"), Choose("back"), Choose("more"), Tap("Escape")],
    &[Tap("F12"), Tap("PadStart"), BadRules, BadRules, BuildFailed, Tap("Escape")],
    &[BuildFailed, BadRules, Tap("F12"), BadRules, Building, Send, Nothing, Nothing],
    &[Stop, Offer, Boom, Down("Right"), GoOn, Answer, Mended, NewLook("D")],
    &[Boom, Close, Mended, Boom, LookAt(2), Offer, Mended, Answer],
    &[Tap("Escape"), Boom, Choose("go on"), Offer, Answer, Mended],
    &[Boom, LookAt(2), PlayOn, Close, Boom],
    &[Stop, Boom, Step, Mended, GoOn, Boom, Step, Tap("P"), Tap("R")],
    &[Tap("Escape"), Choose("save"), Boom, Nothing, Tap("Escape"), Choose("load"), Tap("P"), Tap("Escape"), Choose("hard")],
    &[Tap("Escape"), Choose("keys"), Tap("Enter"), Tap("F12"), Tap("Escape"), Tap("Escape"), Close, Tap("LeftBracket")],
    &[Tap("Escape"), Tap("F12"), Down("PadB"), Tap("Escape"), Nothing, Up, LookAt(2), Down("PadStart"), Close, Nothing],
];

/// The n-th course of a seed: each row in each kind of window with a hook and without, and after it anything. (Much of it cannot be done.)
fn course(seed: u64, n: usize) -> Course {
    // (the first nine are held, too)
    const KEYS: [Name; 17] = ["Right", "Left", "Space", "D", "PadRight", "PadA", "MouseLeft", "Enter", "Escape", "P", "R", "F12", "LeftBracket", "Down", "PadB", "PadStart", "PadX"];
    const ONE: [Do; 25] = [Nothing, Away, Boom, NewLook("Right"), NewLook("D"), Building, BuildFailed, BadRules, Mended, Offer, Stop, Step, LookAt(2), PlayOn, Send, Close,
        Choose("hard"), Choose("load"), Choose("buy"), Choose("more"), Choose("keys"), Choose("save"), Choose("title"), Choose("one"), Choose("back")];
    const ENDS: [Do; 9] = [Up, Up, GoOn, GoOn, Mended, Answer, Tap("Escape"), Choose("go on"), Choose("start")]; // (of what holds the game)
    let mut r = Pcg32::new((seed * 1_000_003 + n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut one = |of: usize| r.below(of as i64) as usize;
    let mut steps: Vec<(Do, i64)> = ROWS[n % ROWS.len()].iter().map(|d| (*d, 1)).collect();
    for _ in 0..30 {
        let does = match one(10) {
            0 => ROWS[one(ROWS.len())].to_vec(),
            1 | 2 => vec![Tap(KEYS[one(KEYS.len())])],
            3 => vec![Down(KEYS[one(9)])],
            4..=6 => vec![ENDS[one(ENDS.len())]],
            _ => vec![ONE[one(ONE.len())]],
        };
        steps.extend(does.into_iter().map(|d| (d, [1, 1, 1, 2, 0][one(5)])));
    }
    let kind = n / ROWS.len();
    Course { of: [Of::Maker, Of::Bare, Of::Maker, Of::Player][kind % 4], hook: kind / 4 % 2 == 0, steps }
}

/// What is wrong with the course, if anything is. (`told`: what was so, and what was done then.)
fn wrong(c: &Course, told: &mut Vec<(Shown, Do, i64)>) -> Option<String> {
    told.clear();
    let play = std::panic::AssertUnwindSafe(|| {
        let mut run = Run::new(c);
        for &(d, ticks) in &c.steps {
            if run.can(d) {
                told.push((run.now, d, ticks));
                run.step(d, ticks)?;
            }
        }
        run.replays()
    });
    std::panic::catch_unwind(play).unwrap_or(Err("a panic (what it says is above)".into())).err()
}

#[test]
fn random_courses() {
    let env = |name: &str, or: usize| std::env::var(name).map_or(or, |v| v.parse().expect(name));
    let (courses, seed) = (env("DIVE_COURSES", ROWS.len() * 4 * 2), env("DIVE_SEED", 1));
    let mut told = Vec::new();
    for n in 0..courses {
        let mut c = course(seed as u64, n);
        if wrong(&c, &mut told).is_none() {
            continue;
        }
        // as short as it can be: without all that it goes wrong without, some steps in a row or one
        c.steps = told.iter().map(|t| (t.1, t.2)).collect();
        for some in [8, 4, 2, 1, 2, 1] {
            for at in (0..c.steps.len()).rev() {
                let all = c.steps.clone();
                c.steps.drain(at..all.len().min(at + some));
                if wrong(&c, &mut told).is_none() {
                    c.steps = all;
                }
            }
        }
        let what = wrong(&c, &mut told).unwrap_or_default();
        let nothing = |f: &String| [": false", ": None", "waiting: 1", "said: 0"].iter().any(|no| f.ends_with(no));
        let so = |m: &Shown| m.fields().into_iter().filter(|f| !nothing(f)).collect::<Vec<_>>().join(", ");
        let did: String = told.iter().map(|(m, d, ticks)| format!("  {}\n    -> {d:?}, {ticks} ticks\n", so(m))).collect();
        panic!("course {n} of seed {seed}, a window of {:?}, input hook: {}\n{did}WRONG: {what}", c.of, c.hook);
    }
}
