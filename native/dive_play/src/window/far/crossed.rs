//! Anything done at both windows, and what they say to each other let through word by word: every way in which the two
//! can cross. What comes of it has to be what comes of the same things done one after another, in one of the orders in
//! which they can have been meant: what a window had heard of the other's as something was done there came before it.
//! `M` says what each thing does. (More of them: DIVE_PAIRS=2000 DIVE_SEED=7 in the environment.)

use super::*;
use dive_core::rng::Pcg32;
use std::collections::{BTreeSet, VecDeque};
use std::io::PipeWriter;
use std::sync::Mutex;

/// What is done at the developer window, by what it means to the one who does it. (Takes, Gone: it shows an offer that
/// came, or no longer.)
#[derive(Clone, Copy, Debug, PartialEq)]
enum A { Stop, GoOn, Step, Look(i64), Now, PlayOn, Restart, Cancel, Send, Answer, Close, Takes, Gone }

/// ... and at the game's window: by a hand, the rules, the launcher, and by a script (Close, Open: the developer window).
#[derive(Clone, Copy, Debug, PartialEq)]
enum B { Fail, Mend, Tick, Back, Esc, Report, Restart, Offer, Withdraw, Close, Open }

/// What a hand does at the developer window, or a script there. (Button: the one that says "stop" or "go on".)
#[derive(Clone, Copy, Debug, PartialEq)]
enum P { Button, Step, Look(i64), Now, PlayOn, Restart, Cancel, Send, Answer, Close, Hide, Show }

/// A frame of one of the windows, in which so many of the other's words arrive; or a line of a script.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ev { Dev(usize, Option<P>), Game(usize, Option<B>), Script(P) }

/// What was done, how many of the things done in the other window were known there, and which developer window it was (from 1).
type Did<T> = (T, usize, usize);

/// What both windows have to show: the tick, the one looked at, that the game stands, that a report is written, that an
/// offer is open, that the rules fail, that there is a developer window.
type Seen = (i64, Option<i64>, bool, bool, bool, bool, bool);

/// The game, and what each thing makes of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct M {
    tick: i64,
    /// where the recording begins, and the tick looked at
    from: i64, back: Option<i64>,
    /// it stands for a person; it stands as the rules fail; they fail; they will in the next tick
    person: bool, fell: bool, bad: bool, boom: bool,
    /// an offer is open (true: the game was let go on under it); a report is written
    offer: Option<bool>, writes: bool,
    /// there is a developer window; so many are closed
    open: bool, closed: usize,
}

impl M {
    fn new() -> M { M { tick: 20, from: 0, back: None, person: false, fell: false, bad: false, boom: false, offer: None, writes: false, open: true, closed: 0 } }

    fn stands(&self) -> bool { self.person || self.fell || self.offer == Some(false) }

    fn seen(&self) -> Seen { (self.tick, self.back, self.stands() || self.bad, self.writes, self.offer.is_some(), self.bad, self.open) }

    fn goes(&mut self) {
        (self.person, self.fell, self.offer) = (false, false, self.offer.map(|_| true));
    }

    fn closes(&mut self, n: usize) {
        (self.person, self.fell, self.offer, self.writes, self.back, self.open, self.closed) = (false, false, None, false, None, false, n);
    }

    fn one_tick(&mut self) {
        if self.bad || std::mem::take(&mut self.boom) {
            (self.open, self.fell, self.bad) = (self.open || !self.bad, self.fell || !self.stands(), true);
        } else {
            self.tick += 1;
        }
    }

    fn look(&mut self, tick: i64) {
        if self.from < self.tick {
            if self.back.is_none() {
                (self.person, self.fell) = (true, false);
            }
            self.back = Some(tick.clamp(self.from, self.tick));
        }
    }

    fn restart(&mut self) {
        (self.tick, self.from, self.back, self.fell, self.bad, self.boom, self.writes) = (0, 0, None, false, false, false, false);
    }

    /// (in the n-th developer window)
    fn dev(&mut self, a: A, n: usize) {
        match a {
            A::Restart => self.restart(),
            A::Step => if self.back.is_none() { self.one_tick() },
            A::Send => self.writes = false, // (what somebody wrote is kept, and the report with it, though its window goes)
            _ if n <= self.closed => {} // (a script has closed it meanwhile: nothing holds the game for it)
            A::Stop => (self.person, self.fell) = (true, false),
            A::GoOn => {
                self.back = None;
                self.goes();
            }
            A::Look(tick) => self.look(tick),
            A::Now => self.back = None,
            A::PlayOn => {
                if let Some(tick) = self.back.take() {
                    (self.tick, self.bad, self.boom) = (tick, false, false);
                }
                self.goes();
            }
            A::Cancel => self.writes = false,
            A::Takes => self.offer = Some(false),
            A::Answer | A::Gone => self.offer = None,
            A::Close => self.closes(n),
        }
    }

    /// (n: how many developer windows there were by then)
    fn game(&mut self, b: B, n: usize) {
        match b {
            B::Fail | B::Tick => {
                self.boom |= b == B::Fail && !self.bad;
                if !(self.stands() || self.writes || self.back.is_some()) {
                    self.one_tick();
                }
            }
            B::Mend => if !self.writes { (self.bad, self.boom, self.fell, self.back, self.from) = (false, false, false, None, self.tick) },
            B::Back => if self.back.is_none() {
                self.open = true;
                self.look(self.tick - 1);
            },
            B::Esc => if self.back.is_some() { self.back = None } else { self.writes = false },
            B::Report => (self.writes, self.open) = (true, true),
            B::Restart => if self.back.is_none() && !self.writes { self.restart() },
            B::Offer | B::Open => self.open = true,
            B::Withdraw => {}
            B::Close => if self.open { self.closes(n) },
        }
    }
}

/// What a window says, until it is let through.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Said {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

impl Said {
    fn take(&self) -> Vec<Value> {
        let all = std::mem::take(&mut *self.0.lock().unwrap());
        String::from_utf8(all).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}

/// Both windows, on one thread: the game's (g) and the developer's (d).
struct Pair {
    g: Win,
    d: Option<Win>,
    said_g: Said,
    said_d: Said,
    /// words on their way to a window, each with how many things had been done in the other one as it was said
    to_g: VecDeque<(Value, usize)>,
    to_d: VecDeque<(Value, usize)>,
    did_g: Vec<Did<B>>,
    did_d: Vec<Did<A>>,
    /// so many of the other's things a window goes by (the developer window by none it hears of, while an answer to it is out)
    g_knows: usize,
    d_heard: usize,
    d_knows: usize,
    /// developer windows so far; this one's pipes (they end with it); nobody sees it; it closes in its next frame
    windows: usize,
    pipes: Option<[PipeWriter; 2]>,
    hidden: bool,
    closing: bool,
}

/// What this means to the one who does it, by what the window shows. (A script says what it means. But its "pause" and
/// "step" are the buttons.)
fn means(app: &App, p: P, script: bool) -> Option<A> {
    let looks = app.play.s.looking();
    Some(match p {
        P::Button if app.reporting => return None,
        P::Button => if app.stopped() { A::GoOn } else { A::Stop },
        P::Step if app.can_step() => A::Step,
        P::Look(tick) if script || app.play.s.look_range().is_some() => A::Look(tick),
        P::Now if script || looks => A::Now,
        P::PlayOn if script || looks => A::PlayOn,
        P::Restart => A::Restart,
        P::Cancel if app.reporting => A::Cancel,
        P::Send => A::Send,
        P::Answer if app.choosing() => A::Answer,
        _ => return None,
    })
}

/// The script's word for it.
const WORDS: [(&str, P); 6] = [("pause", P::Button), ("step", P::Step), ("look", P::Look(0)), ("now", P::Now), ("play", P::PlayOn), ("restart", P::Restart)];

fn line(p: P) -> Option<Value> {
    let tick = if let P::Look(tick) = p { tick } else { 0 };
    let word = WORDS.iter().find(|w| std::mem::discriminant(&w.1) == std::mem::discriminant(&p));
    word.map(|w| json!({"t": "do_dev", "do": w.0, "tick": tick})).or((p == P::Answer).then(|| json!({"t": "do_choose", "n": 0})))
}

impl Pair {
    fn new() -> Pair {
        let mut g = Win::over::<Shop>(json!([{"name": "t", "parts": []}]));
        g.app.tools = true;
        g.app.advance(20, &|_| false);
        let mut p = Pair { g, d: None, said_g: Said::default(), said_d: Said::default(), to_g: VecDeque::new(), to_d: VecDeque::new(), did_g: Vec::new(), did_d: Vec::new(),
                           g_knows: 0, d_heard: 0, d_knows: 0, windows: 0, pipes: None, hidden: false, closing: false };
        p.g.app.dev_open = true;
        p.open();
        p
    }

    /// (as `Game::open`)
    fn open(&mut self) {
        let (from_d, to_g) = std::io::pipe().unwrap();
        let (from_g, to_d) = std::io::pipe().unwrap();
        let (here, there) = (Wire::new(Box::new(self.said_d.clone()), from_g, || {}), Wire::new(Box::new(self.said_g.clone()), from_d, || {}));
        let proc = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
        self.g.app.far_meet(Child { proc, wire: there });
        self.g.app.far_frame(&self.g.ctx);
        let mut said = self.said_g.take();
        let hello = said.remove(0);
        let mut app = tools_app(self.g.app.play.args.clone(), &hello, here).unwrap();
        app.far_kept(&hello["keep"]);
        self.to_d = said.into_iter().map(|m| (m, self.did_g.len())).collect();
        self.d = Some(Win::of(app, self.g.dir.clone(), channel().0));
        self.said_d.take();
        (self.windows, self.pipes, self.hidden) = (self.windows + 1, Some([to_g, to_d]), false);
        self.dev(usize::MAX, None);
    }

    /// The developer window takes a line, and goes on with those that it held. (A script's press is noted as it is done.)
    fn takes(&mut self, m: Option<(Value, usize)>) {
        let d = &mut self.d.as_mut().unwrap().app;
        let (m, n) = m.unzip();
        d.control_held.extend(m);
        let presses = |d: &App| d.control_held.iter().filter(|m| m["t"] == "do_dev").cloned().collect::<Vec<_>>();
        let lines = presses(d);
        let what: Vec<Option<A>> = lines.iter().map(|m| {
            let p = WORDS.iter().find(|w| m["do"] == w.0).unwrap().1;
            means(d, if let P::Look(_) = p { P::Look(m["tick"].as_i64().unwrap()) } else { p }, true)
        }).collect();
        d.control();
        let done = lines.len() - presses(d).len();
        self.did_d.extend(what.into_iter().take(done).flatten().map(|a| (a, self.d_knows, self.windows)));
        self.d_heard = self.d_heard.max(n.unwrap_or(0));
        if d.far.base.is_some() && d.far.acked_in >= d.far.asked {
            self.d_knows = self.d_heard;
        }
    }

    /// A frame of the developer window. (Where nobody sees it, all that eframe runs of one.)
    fn dev(&mut self, words: usize, does: Option<P>) {
        if self.d.is_none() {
            return;
        }
        self.takes(None);
        for _ in 0..words.min(self.to_d.len()) {
            let m = self.to_d.pop_front();
            self.takes(m);
        }
        self.takes(None);
        let Win { app, ctx, .. } = self.d.as_mut().unwrap();
        let mut did = |a: A| self.did_d.push((a, self.d_knows, self.windows));
        let told = std::mem::take(&mut self.closing);
        let closes = told || does == Some(P::Close);
        self.closing = std::mem::take(&mut app.far.closing) && !closes;
        if closes {
            app.far_bye(&egui::Context::default());
            if !told { did(A::Close) }
        }
        self.hidden = (self.hidden || does == Some(P::Hide)) && does != Some(P::Show);
        let (new, chosen) = (app.choices_new.clone(), app.choose_new.is_some());
        let open = new.as_ref().map_or(app.choosing(), |m| m["items"][0].is_object());
        if !self.hidden {
            app.far_look(ctx);
            app.offers(ctx);
        } else if !closes {
            let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| app.far_before(ctx));
        }
        if new.is_some() && app.choices_new.is_none() {
            did(if open { A::Takes } else { A::Gone });
        }
        if chosen && open && app.choose_new.is_none() {
            did(A::Answer);
        }
        if !self.hidden {
            // (a hand presses what it sees)
            if let Some((p, a)) = does.filter(|_| app.far.base.is_some()).and_then(|p| means(app, p, false).map(|a| (p, a))) {
                did(a);
                match p {
                    P::Cancel => app.cancel_report(),
                    P::Answer => app.choose(Some(0)),
                    P::Send => {
                        (app.prompt, app.attach.screen) = ("he falls".into(), false);
                        app.send_report();
                    }
                    _ => {
                        let m = line(p).unwrap();
                        app.far_press(m["do"].as_str().unwrap(), &m);
                    }
                }
            }
            app.far_after(false);
        }
        on_its_way(&mut self.to_g, self.said_d.take(), self.g_knows, self.did_d.len());
        if closes {
            self.d = None;
            self.to_d.clear();
        }
    }

    /// A frame of the game's window.
    fn game(&mut self, words: usize, does: Option<B>) {
        self.g.app.control();
        let (looks, open) = (self.g.app.play.s.looking(), self.g.app.dev_open);
        let mut say = |m: Value| {
            self.g.say(m);
            self.g.app.control();
        };
        let dev = |what: &str| json!({"t": "do_dev", "do": what});
        match does {
            Some(B::Offer) => say(offer("c1")),
            Some(B::Withdraw) => say(json!({"t": "choices", "id": "c1", "items": []})),
            Some(B::Close) => say(dev("close")),
            Some(B::Open) => say(dev("open")),
            _ => {}
        }
        let app = &mut self.g.app;
        match does {
            Some(b @ (B::Fail | B::Tick)) => {
                if b == B::Fail && app.play.s.failed().is_none() {
                    app.play.s.dispatch(json!({"type": "sell", "slot": 9})).unwrap();
                }
                if !app.stands() { app.advance(1, &|_| false) }
            }
            Some(B::Mend) => if !app.report_open() { app.new_rules(Box::new(InProc::<Shop>::new()), None).unwrap() },
            Some(B::Back) => if !looks {
                app.dev_open = true;
                app.look(app.play.s.tick() - 1);
            },
            Some(B::Esc) => if looks { app.look_end() } else { app.cancel_report() },
            Some(B::Report) => app.report_key(),
            Some(B::Restart) => if !looks && !app.reporting { app.restart() },
            _ => {}
        }
        self.did_g.extend(does.filter(|b| *b != B::Close || open).map(|b| (b, self.g_knows, self.windows)));
        self.talk(words);
    }

    /// The game's window hears the other's words and says its own (`far_frame`).
    fn talk(&mut self, words: usize) {
        let app = &mut self.g.app;
        // (as it begins there: the prompt is wanted, then the other's words)
        let focus = std::mem::take(&mut app.focus_prompt);
        app.dev_open |= focus;
        for _ in 0..words.min(self.to_g.len()) {
            let (m, n) = self.to_g.pop_front().unwrap();
            app.far_said(m);
            self.g_knows = self.g_knows.max(n);
        }
        app.focus_prompt = focus && app.dev_open;
        if app.far.child.is_some() {
            let ends = self.d.is_none() && self.to_g.is_empty();
            let focus = ends && std::mem::take(&mut app.focus_prompt);
            let want = app.dev_open || focus;
            if ends {
                self.pipes = None;
                while !app.far.child.as_ref().unwrap().wire.gone() {
                    std::thread::yield_now();
                }
                assert!(app.far.said_bye, "it went without a word");
                app.dev_open = false; // (or it starts a real one)
            }
            app.far.seen_at = Instant::now().checked_sub(Duration::from_millis(200)).unwrap(); // (it says how the game is in every frame)
            app.far_frame(&self.g.ctx);
            if ends {
                (app.dev_open, app.focus_prompt) = (want, focus);
            }
        }
        let said = self.said_g.take();
        if self.d.is_some() {
            on_its_way(&mut self.to_d, said, self.d_heard, self.did_g.len());
        }
        if self.g.app.dev_open && self.g.app.far.child.is_none() {
            self.open();
        }
    }

    fn does(&mut self, e: Ev) {
        match e {
            Ev::Dev(words, p) => self.dev(words, p),
            Ev::Game(words, b) => self.game(words, b),
            Ev::Script(p) => if let Some(m) = line(p) {
                self.g.say(m);
                self.g.app.control();
                self.talk(0);
            },
        }
    }

    /// All that is on its way arrives.
    fn rest(&mut self) {
        for n in 0..12 {
            self.dev(usize::MAX, if n == 0 && self.hidden { Some(P::Show) } else { None });
            self.game(usize::MAX, None);
            if n > 3 && self.to_d.is_empty() && self.to_g.is_empty() {
                return;
            }
        }
    }

    fn seen(&mut self) -> Result<Seen, String> {
        let bad = self.g.app.play.s.failed().is_some();
        let a = &self.g.app;
        if let Some(d) = &self.d {
            let of = |a: &App| (a.play.s.live_tick(), a.play.s.tick(), a.play.s.looking(), a.paused, a.offered, a.reporting, a.tl_play);
            if of(&d.app) != of(a) {
                return Err(format!("the developer window shows {:?} of a game that is {:?}", of(&d.app), of(a)));
            }
        }
        let back = a.play.s.looking().then(|| a.play.s.tick());
        Ok((a.play.s.live_tick(), back, a.stopped() || bad, a.reporting, self.d.as_ref().is_some_and(|d| d.app.choosing()), bad, a.dev_open))
    }
}

/// (The last word of a frame tells of all that was done in it, the ones before it of no more than was told already.)
fn on_its_way(to: &mut VecDeque<(Value, usize)>, said: Vec<Value>, heard: usize, done: usize) {
    let (all, before) = (said.len(), to.back().map_or(heard, |l| l.1));
    to.extend(said.into_iter().enumerate().map(|(n, m)| (m, if n + 1 == all { done } else { before })));
}

/// When all has come to rest these are done too, each where it can be: what the game stands for shows itself by what lets it go.
const THEN: [(fn(&Seen) -> bool, Ev); 4] = [
    (|s| s.5, Ev::Game(0, Some(B::Mend))),
    (|s| s.4, Ev::Dev(0, Some(P::Answer))),
    (|s| s.3, Ev::Dev(0, Some(P::Cancel))),
    (|s| s.1.is_some(), Ev::Dev(0, Some(P::Now))),
];

/// All that these can come to, one after another.
fn ends(d: &[Did<A>], g: &[Did<B>]) -> BTreeSet<Vec<Seen>> {
    let (mut all, mut known, mut todo) = (BTreeSet::new(), BTreeSet::new(), vec![(0, 0, M::new())]);
    while let Some((i, j, mut m)) = todo.pop() {
        if !known.insert((i, j, m)) {
            continue;
        }
        if let Some(&(a, _, n)) = d.get(i).filter(|a| a.1 <= j) {
            let mut m = m;
            m.dev(a, n);
            todo.push((i + 1, j, m));
        }
        if let Some(&(b, _, n)) = g.get(j).filter(|b| b.1 <= i) {
            let mut m = m;
            m.game(b, n);
            todo.push((i, j + 1, m));
        }
        if (i, j) == (d.len(), g.len()) {
            let mut row = vec![m.seen()];
            for (can, does) in THEN {
                if can(&m.seen()) {
                    match does {
                        Ev::Dev(_, Some(P::Answer)) => m.dev(A::Answer, usize::MAX),
                        Ev::Dev(_, Some(P::Cancel)) => m.dev(A::Cancel, usize::MAX),
                        Ev::Dev(..) => m.dev(A::Now, usize::MAX),
                        _ => m.game(B::Mend, 0),
                    }
                }
                row.push(m.seen());
            }
            all.insert(row);
        }
    }
    all
}

/// What is wrong with the course, if anything is.
fn wrong(c: &[Ev]) -> Option<String> {
    let play = std::panic::AssertUnwindSafe(|| {
        let mut p = Pair::new();
        c.iter().for_each(|e| p.does(*e));
        p.rest();
        let did = format!("{:?}\n    {:?}", p.did_d, p.did_g);
        let say = |why: String| format!("(done at the developer window; at the game's. Each: so many of the other's were known, which developer window it was)\n    {did}\n{why}");
        let all = ends(&p.did_d, &p.did_g);
        let mut row = vec![p.seen().map_err(say)?];
        for (can, does) in THEN {
            if can(row.last().unwrap()) {
                p.does(does);
                p.rest();
            }
            row.push(p.seen().map_err(say)?);
        }
        let has_to: String = all.iter().map(|row| format!("\n    {row:?}")).collect();
        if all.contains(&row) { Ok(()) } else { Err(say(format!("comes to\n    {row:?}\nand has to come to one of{has_to}"))) }
    });
    std::panic::catch_unwind(play).unwrap_or(Err("a panic (what it says is above)".into())).err()
}

fn course(seed: u64, n: u64) -> Vec<Ev> {
    let mut r = Pcg32::new((seed * 1_000_003 + n).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut one = |of: usize| r.below(of as i64) as usize;
    const HAND: [P; 17] = [P::Button, P::Button, P::Button, P::Button, P::Step, P::Look(5), P::Look(12), P::Now, P::PlayOn, P::Restart, P::Cancel, P::Send, P::Answer, P::Answer, P::Close, P::Hide, P::Show];
    const GAME: [B; 15] = [B::Fail, B::Fail, B::Mend, B::Mend, B::Tick, B::Tick, B::Back, B::Esc, B::Report, B::Restart, B::Offer, B::Offer, B::Withdraw, B::Close, B::Open];
    let (scripts, hides) = (one(4) == 0, one(3) == 0);
    (0..4 + one(12)).map(|_| {
        let words = [0, 0, 1, 1, 2, 3, 99, 99][one(8)];
        let (p, b) = (HAND[one(if hides { 17 } else { 15 })], GAME[one(if scripts { 15 } else { 13 })]);
        match one(10) {
            0..=3 => Ev::Dev(words, Some(p)),
            4 => Ev::Dev(words, None),
            5..=7 => Ev::Game(words, Some(b)),
            8 if scripts => Ev::Script(p),
            _ => Ev::Game(words, None),
        }
    }).collect()
}

/// As short as it can be, and still wrong.
fn shorter(mut c: Vec<Ev>) -> Vec<Ev> {
    for _ in 0..2 {
        for at in (0..c.len()).rev() {
            let mut less = c.clone();
            less.remove(at);
            if wrong(&less).is_some() {
                c = less;
            }
        }
    }
    for at in 0..c.len() {
        for words in [0, 99] {
            let mut plain = c.clone();
            if let Ev::Dev(n, _) | Ev::Game(n, _) = &mut plain[at] {
                *n = words;
            }
            if plain != c && wrong(&plain).is_some() {
                c = plain;
                break;
            }
        }
    }
    c
}

#[test]
fn random_crossings() {
    let env = |name: &str, or: u64| std::env::var(name).map_or(or, |v| v.parse().expect(name));
    let (pairs, seed) = (env("DIVE_PAIRS", 60), env("DIVE_SEED", 1));
    for n in 0..pairs {
        let c = course(seed, n);
        if wrong(&c).is_some() {
            let c = shorter(c);
            panic!("course {n} of seed {seed}: {c:?}\n{}", wrong(&c).unwrap_or_default());
        }
    }
}
