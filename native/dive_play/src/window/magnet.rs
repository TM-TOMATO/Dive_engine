//! The developer window as panels that stick to the game's window, laid out as in the
//! design drawn for it: the tools beside the game, the prompt under it, the + menu under the prompt. A panel
//! follows the game's window, comes off when it is dragged away and sticks again when it is put
//! down near a side. Windows only (elsewhere, and in scripted runs without --float, the developer
//! window is one ordinary window).
//!
//! The developer window is a process of its own, and the two windows are not tied by the system
//! (a window owned by another process's would freeze with it when the game hangs). So a thread
//! here reads where the game's window is and moves the panels there, and keeps them over it while
//! the game's window or one of these is in front. It does so by looking, every time, at how each
//! window is (in front of the game, not minimized, not to be seen while folded) and setting what
//! is not so: what the system or the user changed in between is put right at the next look.
//!
//! Each panel has a tab on its edge towards the game (tab.rs): a click folds the panel away, the
//! tab then hangs on the game's window, and a click there brings the panel back. A folded panel
//! is cloaked (unseen, unclickable) but goes on drawing: a hidden window of egui's would not.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Weak};
use tab::{Round, Tab};

/// left, top, right, bottom on the screen, in its pixels
type Px = [i32; 4];

pub(super) const TOOLS: usize = 0;
pub(super) const PROMPT: usize = 1;

/// Space between a panel and the game's window (the tools', the prompt's: its tab is in it), and
/// how near its place a panel put down sticks to it (points).
const SPACE: [f32; 2] = [22.0, 26.0];
const NEAR: f32 = 48.0;
/// The space between the prompt and the + menu.
const MENU_GAP: f32 = 12.0;
/// The tabs, along the panel's edge and out from it: the tools', the prompt's open and folded.
const TOOLS_TAB: (f32, f32) = (148.0, 14.0);
const PROMPT_TAB: (f32, f32) = (216.0, 13.0);
const PROMPT_FOLDED: (f32, f32) = (130.0, 16.0);
/// The least height of the tools' panel beside a low game window (points).
const LEAST: f32 = 440.0;
/// The + menu's window, and how long the prompt may be left before the menu goes.
const MENU_SIZE: Vec2 = Vec2::new(332.0, 196.0);
/// How wide the tools' panel first is (the design's).
pub(super) const WIDE: f32 = 362.0;
const MENU_AWAY_S: f32 = 0.3;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Right,
    Left,
    Below,
    Above,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Right => "right",
            Side::Left => "left",
            Side::Below => "below",
            Side::Above => "above",
        }
    }

    fn parse(s: &str) -> Option<Side> {
        [Side::Right, Side::Left, Side::Below, Side::Above].into_iter().find(|x| x.name() == s)
    }

    fn across(self) -> Side {
        match self {
            Side::Right => Side::Left,
            Side::Left => Side::Right,
            Side::Below => Side::Above,
            Side::Above => Side::Below,
        }
    }

    fn round(self) -> Round {
        match self {
            Side::Right => Round::Right,
            Side::Left => Round::Left,
            Side::Below => Round::Bottom,
            Side::Above => Round::Top,
        }
    }
}

/// A tab hanging outside the `edge` of `r`, in its middle, `along` it and `out` from it; kept on
/// the screen (over `r` where the screen ends).
fn tab_place(r: Px, edge: Side, along: i32, out: i32, work: Px) -> Px {
    let (cx, cy) = ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
    let (x, y, w, h) = match edge {
        Side::Right => (r[2], cy - along / 2, out, along),
        Side::Left => (r[0] - out, cy - along / 2, out, along),
        Side::Below => (cx - along / 2, r[3], along, out),
        Side::Above => (cx - along / 2, r[1] - out, along, out),
    };
    let x = x.min(work[2] - w).max(work[0]);
    let y = y.min(work[3] - h).max(work[1]);
    [x, y, x + w, y + h]
}

/// The tools' place beside the game's window, `w` wide and as tall as it (at least `least`, and
/// on the screen). Where the asked side has no room the other one does; where neither has (the
/// game fills the screen) the panel lies over the game's own edge.
fn tools_place(side: Side, game: Px, work: Px, w: i32, least: i32, gap: i32) -> Px {
    let right = game[2] + gap + w <= work[2];
    let left = game[0] - gap - w >= work[0];
    let x = match (side, right, left) {
        (Side::Left, _, true) => game[0] - gap - w,
        (_, true, _) => game[2] + gap,
        (_, false, true) => game[0] - gap - w,
        (Side::Left, ..) => game[0].max(work[0]) + gap,
        _ => game[2].min(work[2]) - gap - w,
    };
    let y = game[1].max(work[1]);
    let h = (game[3] - y).max(least).min(work[3] - y).max(1);
    [x, y, x + w, y + h]
}

/// The prompt's place under (or over) the game's window, as wide as it.
fn prompt_place(side: Side, game: Px, work: Px, h: i32, gap: i32) -> Px {
    let below = game[3] + gap + h <= work[3];
    let above = game[1] - gap - h >= work[1];
    let y = match (side, below, above) {
        (Side::Above, _, true) => game[1] - gap - h,
        (_, true, _) => game[3] + gap,
        (_, false, true) => game[1] - gap - h,
        _ => game[3].min(work[3]) - gap - h,
    };
    let x = game[0].max(work[0]);
    [x, y, game[2].min(work[2]).max(x + 1), y + h]
}

/// The side the tools' panel sticks to when it is put down at `panel`: its own edge within `near`
/// of an edge of the game's window, next to it or just inside.
fn tools_side(panel: Px, game: Px, near: i32) -> Option<Side> {
    if panel[3] <= game[1] || panel[1] >= game[3] {
        return None;
    }
    let by = |a: i32, b: i32| (a - b).abs() <= near;
    if by(panel[0], game[2]) || by(panel[2], game[2]) {
        Some(Side::Right)
    } else if by(panel[2], game[0]) || by(panel[0], game[0]) {
        Some(Side::Left)
    } else {
        None
    }
}

fn prompt_side(panel: Px, game: Px, near: i32) -> Option<Side> {
    if panel[2] <= game[0] || panel[0] >= game[2] {
        return None;
    }
    let by = |a: i32, b: i32| (a - b).abs() <= near;
    if by(panel[1], game[3]) || by(panel[3], game[3]) {
        Some(Side::Below)
    } else if by(panel[3], game[1]) || by(panel[1], game[1]) {
        Some(Side::Above)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct Panel {
    hwnd: isize,
    /// the side of the game's window it sticks to; None: it is free
    side: Option<Side>,
    /// a hand holds it (true: by its grip, to size it): left alone until the button is up
    held: Option<bool>,
    /// folded away: only its tab shows, on the game's window
    folded: bool,
    /// the last place asked for, and where it was then: a place the system refuses is asked once
    asked: Option<(Px, Px)>,
}

#[derive(Default)]
struct State {
    /// the game's window (0: not found yet) and its process
    game: isize,
    game_pid: u32,
    panels: [Option<Panel>; 2],
    tabs: [Option<Tab>; 2],
    /// the windows' titles (the tabs are named after them)
    titles: [String; 2],
    /// a panel folded away had the keyboard: it goes back to the game
    give_back: bool,
    /// points to pixels, and the prompt's height in points
    scale: f32,
    prompt_h: f32,
    /// as a developer window before this one left its panels: the side, the place of a free one,
    /// and whether it was folded
    kept: [Option<(Option<Side>, Px, bool)>; 2],
    /// (scripts) panels to be put down at this many points from their places
    drops: Vec<(usize, [f32; 2])>,
    /// folds asked for, likewise
    folds: Vec<(usize, bool)>,
    /// a scripted run: no window is raised over the user's
    quiet: bool,
}

impl State {
    fn px(&self, points: f32) -> i32 {
        (points * self.scale.max(0.5)).round() as i32
    }

    /// Where the stuck panels belong: the tools', the prompt's.
    fn places(&self, game: Px, work: Px) -> [Option<Px>; 2] {
        let gap = self.px(SPACE[TOOLS]);
        let prompt = self.panels[PROMPT].and_then(|p| Some(prompt_place(p.side?, game, work, self.px(self.prompt_h), self.px(SPACE[PROMPT]))));
        let tools = self.panels[TOOLS].and_then(|p| {
            // (a minimized window's size is not the panel's)
            let now = sys::frame(p.hwnd).filter(|_| !sys::minimized(p.hwnd))?;
            let mut r = tools_place(p.side?, game, work, now[2] - now[0], self.px(LEAST), gap);
            // (both over a game that fills the screen: the tools end above the prompt)
            if let Some(q) = prompt.filter(|_| self.panels[PROMPT].is_some_and(|p| !p.folded)) {
                if r[0] < q[2] && q[0] < r[2] && r[1] < q[3] && q[1] < r[3] {
                    r[3] = (q[1] - gap).max(r[1] + 1);
                }
            }
            Some(r)
        });
        [tools, prompt]
    }

    /// One look: where the game's window is, and the panels after it. True: something moved.
    fn step(&mut self) -> bool {
        if !sys::alive(self.game) {
            self.game = sys::window_of_process(self.game_pid);
        }
        if self.game == 0 {
            return false;
        }
        let hidden = sys::minimized(self.game);
        if hidden {
            sys::our_windows().into_iter().for_each(|w| sys::cloak(w, true));
            self.tabs.iter_mut().flatten().for_each(Tab::hide);
            return false;
        }
        let (Some(game), Some(work)) = (sys::frame(self.game), sys::work_area(self.game)) else { return false };
        // none of ours stays minimized beside a game that is not (they have no button to come back by)
        sys::our_windows().into_iter().filter(|&w| sys::minimized(w)).for_each(sys::restore);
        let near = self.px(NEAR);
        // a panel put down by the hand: stuck if it is near a side
        if !sys::button_down() {
            for (which, p) in self.panels.iter_mut().enumerate() {
                let Some(p) = p else { continue };
                if p.held.take() == Some(false) {
                    if let Some(at) = sys::frame(p.hwnd) {
                        p.side = if which == TOOLS { tools_side(at, game, near) } else { prompt_side(at, game, near) };
                        p.folded &= p.side.is_some(); // (off the game's window there is nothing to hang on)
                    }
                }
            }
        }
        let clicks = tab::clicked();
        for which in [TOOLS, PROMPT] {
            if clicks & 1 << which != 0 {
                let folded = self.panels[which].is_some_and(|p| p.folded);
                self.fold(which, !folded);
            }
        }
        // (one for a panel that is not there yet waits for it)
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.drops).into_iter().partition(|d| self.panels[d.0].is_some());
        self.drops = later;
        for (which, by) in now {
            let Some(p) = self.panels[which] else { continue };
            // (from where it sticks, if it does; else from where it is)
            let from = self.places(game, work)[which].or_else(|| sys::frame(p.hwnd));
            let Some(r) = from else { continue };
            let (dx, dy) = (self.px(by[0]), self.px(by[1]));
            let at = [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy];
            sys::place(p.hwnd, at);
            if let Some(p) = &mut self.panels[which] {
                p.side = if which == TOOLS { tools_side(at, game, near) } else { prompt_side(at, game, near) };
                p.folded &= p.side.is_some();
            }
        }
        // (after the drops: a panel dragged off is free, and a free one does not fold)
        for (which, folded) in std::mem::take(&mut self.folds) {
            match self.panels[which] {
                Some(_) => self.fold(which, folded),
                None => self.folds.push((which, folded)),
            }
        }
        let places = self.places(game, work);
        let mut moved = false;
        let tall = self.px(self.prompt_h);
        for (which, p) in self.panels.iter_mut().enumerate() {
            let Some(p) = p.as_mut().filter(|p| p.held.is_none() && !sys::minimized(p.hwnd)) else { continue };
            let Some(now) = sys::frame(p.hwnd) else { continue };
            // a free prompt keeps its place and width, and is as tall as what is written
            let to = places[which].or_else(|| (which == PROMPT).then(|| [now[0], now[1], now[2], now[1] + tall]));
            if let Some(to) = to.filter(|t| *t != now && p.asked != Some((*t, now))) {
                sys::place(p.hwnd, to);
                p.asked = Some((to, now));
                moved = true;
            }
        }
        self.hang_tabs(game, work);
        let ours = sys::our_windows();
        for &w in &ours {
            sys::cloak(w, self.panels.iter().flatten().any(|p| p.hwnd == w && p.folded));
        }
        if !self.quiet {
            self.order(&ours);
        }
        moved
    }

    /// Each stuck panel's tab: on the panel's edge towards the game, or on the game's window.
    fn hang_tabs(&mut self, game: Px, work: Px) {
        for which in [TOOLS, PROMPT] {
            let hung = self.panels[which].and_then(|p| {
                let side = p.side?;
                let size = match (which, p.folded) {
                    (TOOLS, _) => TOOLS_TAB,
                    (_, false) => PROMPT_TAB,
                    (_, true) => PROMPT_FOLDED,
                };
                let (on, edge) = if p.folded { (game, side) } else { (sys::frame(p.hwnd).filter(|_| !sys::minimized(p.hwnd))?, side.across()) };
                Some((tab_place(on, edge, self.px(size.0), self.px(size.1), work), edge.round()))
            });
            if hung.is_some() && self.tabs[which].is_none() {
                self.tabs[which] = Tab::new(which, &format!("{} · Tab", self.titles[which]));
            }
            let scale = self.scale;
            if let Some(t) = &mut self.tabs[which] {
                match hung {
                    Some((at, round)) => t.show(at, round, scale),
                    None => t.hide(),
                }
            }
        }
    }

    /// Over the game while its window or one of ours is in front; under the other program's
    /// window when that one is in front.
    fn order(&self, ours: &[isize]) {
        let front = sys::front();
        if front == 0 {
            return;
        }
        let tabs = self.tabs.iter().flatten().map(Tab::hwnd);
        if [self.game_pid, std::process::id()].contains(&sys::process_of(front)) {
            ours.iter().copied().filter(|&w| !sys::topmost(w)).for_each(|w| sys::order(w, None));
            for (t, panel) in self.tabs.iter().zip(self.panels) {
                let Some(t) = t.as_ref().map(Tab::hwnd).filter(|&t| !sys::topmost(t)) else { continue };
                sys::order(t, None);
                // (seen to be refused now and then; put under its own panel, which is on top, it is too)
                if let Some(p) = panel.filter(|p| !sys::topmost(t) && sys::topmost(p.hwnd)) {
                    sys::order(t, Some(p.hwnd));
                }
            }
        } else if !sys::topmost(front) {
            // (under a window that is on top itself, the taskbar's, they would be on top again)
            ours.iter().copied().chain(tabs).filter(|&w| sys::topmost(w)).for_each(|w| sys::order(w, Some(front)));
        }
    }

    fn fold(&mut self, which: usize, folded: bool) {
        let front = sys::front();
        if let Some(p) = &mut self.panels[which] {
            if p.side.is_some() && p.folded != folded {
                p.folded = folded;
                self.give_back |= folded && front == p.hwnd && !self.quiet;
            }
        }
    }
}

pub(super) struct Magnet {
    state: Arc<Mutex<State>>,
    /// where the prompt's window is first asked to open
    start: Option<Pos2>,
    /// the prompt's window on screen (points), and since when neither it nor the menu is in front
    prompt_at: Option<Rect>,
    away: Option<Instant>,
    /// the AI asked for the chat at the last look
    asking: bool,
}

impl Magnet {
    /// `scripted`: the looks are taken frame by frame (`step`) and no window is raised.
    pub(super) fn new(game_pid: u32, scripted: bool) -> Magnet {
        let state = Arc::new(Mutex::new(State { game_pid, scale: 1.0, prompt_h: 63.0, quiet: scripted, ..Default::default() }));
        if !scripted {
            let weak = Arc::downgrade(&state);
            let _ = std::thread::Builder::new().name("magnet".into()).spawn(move || follow(weak));
        }
        Magnet { state, start: None, prompt_at: None, away: None, asking: false }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// A panel's window is there: it is one of ours from now on.
    pub(super) fn add(&self, which: usize, title: &str) {
        if self.with(|s| s.panels[which].is_some()) {
            return;
        }
        let Some(hwnd) = glass::handle_of(title) else { return };
        sys::dress(hwnd);
        self.with(|s| {
            s.titles[which] = title.to_string();
            let usual = if which == TOOLS { Side::Right } else { Side::Below };
            let (side, at, folded) = s.kept[which].map_or((Some(usual), None, false), |(side, at, folded)| (side, side.is_none().then_some(at), folded));
            if let Some(at) = at {
                sys::place(hwnd, at);
            }
            s.panels[which] = Some(Panel { hwnd, side, held: None, folded: folded && side.is_some(), asked: None });
        });
    }

    /// The screen's scale and the prompt's height, as this frame draws them.
    pub(super) fn want(&self, scale: f32, prompt_h: f32) {
        self.with(|s| (s.scale, s.prompt_h) = (scale, prompt_h));
    }

    /// A hand takes a panel: to move it, or (`sizing`) by its grip.
    pub(super) fn hold(&self, which: usize, sizing: bool) {
        self.with(|s| {
            if let Some(p) = &mut s.panels[which] {
                p.held = Some(sizing);
            }
        });
    }

    pub(super) fn set_folded(&self, which: usize, folded: bool) {
        self.with(|s| s.folds.push((which, folded)));
    }

    pub(super) fn folded(&self, which: usize) -> bool {
        self.with(|s| s.panels[which].is_some_and(|p| p.folded))
    }

    /// The AI asks for the chat: that is said in the tools' panel, so it comes out (once).
    pub(super) fn ask(&mut self, asking: bool) {
        if asking && !self.asking {
            self.set_folded(TOOLS, false);
        }
        self.asking = asking;
    }

    /// Our windows are no program of their own: none on the taskbar or in Alt+Tab. (By the
    /// thread that made them, each frame: the toolkit writes their styles anew when it likes.)
    pub(super) fn tidy(&self) {
        sys::our_windows().into_iter().for_each(sys::as_tool);
    }

    /// (scripts) The panel dragged and let go `by` points from where it is stuck.
    pub(super) fn drop_by(&self, which: usize, by: [f32; 2]) {
        self.with(|s| s.drops.push((which, by)));
    }

    /// One look, now (a scripted run). True: something moved.
    pub(super) fn step(&self) -> bool {
        self.with(|s| s.step())
    }

    /// Both panels are there and in their places (a scripted run takes its pictures then).
    pub(super) fn settled(&self) -> bool {
        self.with(|s| s.game != 0 && s.panels.iter().all(Option::is_some) && s.drops.is_empty() && s.folds.is_empty())
    }

    /// "tools right prompt below" ("free": off the game's window).
    pub(super) fn sides(&self) -> String {
        let side = |p: Option<Panel>| p.map_or("none".to_string(), |p| format!("{}{}", p.side.map_or("free", Side::name), if p.folded { " folded" } else { "" }));
        self.with(|s| format!("tools {} prompt {}", side(s.panels[TOOLS]), side(s.panels[PROMPT])))
    }

    /// How the panels are, for the developer window that comes after this one.
    pub(super) fn keep(&self) -> Value {
        self.with(|s| s.panels.iter().map(|p| p.and_then(|p| Some(json!({"side": p.side.map(Side::name), "at": sys::frame(p.hwnd)?, "folded": p.folded})))).collect())
    }

    pub(super) fn restore(&self, kept: &Value) {
        self.with(|s| {
            for which in [TOOLS, PROMPT] {
                let k = &kept[which];
                let at: Vec<i32> = k["at"].as_array().into_iter().flatten().filter_map(|v| v.as_i64()).map(|v| v as i32).collect();
                if let [a, b, c, d] = at[..] {
                    s.kept[which] = Some((k["side"].as_str().and_then(Side::parse), [a, b, c, d], k["folded"] == true));
                }
            }
        });
    }
}

/// The thread: as fast as the screen is drawn while the game's window moves, else now and then.
fn follow(state: Weak<Mutex<State>>) {
    sys::no_ime();
    let mut moved = Instant::now();
    loop {
        let Some(s) = state.upgrade() else { break };
        tab::pump();
        let back = {
            let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
            if s.step() {
                moved = Instant::now();
            }
            std::mem::take(&mut s.give_back).then_some(s.game)
        };
        // (outside the lock: it asks this process's windows, whose thread may be waiting for it)
        if let Some(game) = back {
            sys::to_front(game);
        }
        drop(s);
        if moved.elapsed().as_secs_f32() < 0.5 {
            sys::next_frame();
        } else {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
}

/// Let the process `pid` bring its window to the front when it is asked to.
pub(super) fn allow_front(pid: u32) {
    sys::allow_front(pid);
}

pub(super) fn prompt_window() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("dive_prompt_window")
}

fn menu_window() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("dive_attach_window")
}

fn bare(title: &str) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default().with_title(title).with_decorations(false).with_taskbar(false)
}

impl App {
    /// The tools' panel's name, as the design has it, and its close button (a panel has no frame
    /// of the system's). Returns how far down it reaches.
    pub(super) fn panel_title(&mut self, ui: &egui::Ui, rect: Rect) -> f32 {
        if self.magnet.is_none() {
            return 0.0;
        }
        ui.painter().text(rect.min + Vec2::new(14.0, 8.0), egui::Align2::LEFT_TOP, "DevTool", FontId::proportional(36.0), TEXT);
        let close = Rect::from_center_size(Pos2::new(rect.max.x - 22.0, rect.min.y + 30.0), Vec2::splat(24.0));
        let r = ui.interact(close, Id::unique("panel_close"), Sense::click()).on_hover_text(crate::lang::t("개발자 창 닫기 (게임 창에서 F12로 다시 엽니다)", "Close the developer window (F12 in the game window opens it again)"));
        ui.painter().text(close.center(), egui::Align2::CENTER_CENTER, "×", FontId::proportional(20.0), if r.hovered() { TEXT } else { MUTED });
        if r.clicked() {
            self.far.closing = true;
        }
        48.0
    }

    /// Send the keyboard to the prompt, in whichever window it is.
    pub(super) fn prompt_front(&self, ctx: &egui::Context) {
        if let Some(m) = &self.magnet {
            m.set_folded(PROMPT, false);
        }
        let id = if self.magnet.is_some() { prompt_window() } else { egui::ViewportId::ROOT };
        ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
    }

    /// Where a panel is taken by the hand to move it: the strip along its top, `tall` high.
    /// Drawn first, so that what comes after lies over it.
    pub(super) fn panel_handle(&mut self, ui: &egui::Ui, which: usize, rect: Rect, tall: f32) {
        let Some(m) = &self.magnet else { return };
        let strip = Rect::from_min_size(rect.min, Vec2::new(rect.width(), tall));
        let r = ui.interact(strip, Id::unique(("panel_handle", which)), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
        if r.drag_started() {
            m.hold(which, false);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    /// The tools' panel has no frame of the system's: its grip to size it, in the corner.
    pub(super) fn panel_grip(&mut self, ui: &egui::Ui, rect: Rect) {
        let Some(m) = &self.magnet else { return };
        let area = Rect::from_min_max(rect.max - Vec2::splat(14.0), rect.max);
        let r = ui.interact(area, Id::unique("panel_grip"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
        if r.drag_started() {
            m.hold(TOOLS, true);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast));
        }
        let s = Stroke::new(1.0, FAINT);
        for k in [4.0, 8.0].into_iter().filter(|_| ui.input(|i| i.pointer.hover_pos().is_some())) {
            ui.painter().line_segment([rect.max - Vec2::new(k + 2.0, 3.0), rect.max - Vec2::new(3.0, k + 2.0)], s);
        }
    }

    /// The prompt's window under the game's, and the menu its + opens. `shot`: a scripted run's
    /// pictures, saved beside the tools' (<name>_prompt.png, <name>_menu.png). Returns how many
    /// pictures that asked for.
    pub(super) fn magnet_windows(&mut self, ctx: &egui::Context, name: &str, shot: Option<(&std::path::Path, &Arc<AtomicUsize>)>) -> usize {
        if self.magnet.is_none() {
            return 0;
        }
        let save = |tail: &str| shot.map(|(tools, saved)| {
            let stem = tools.file_stem().unwrap_or_default().to_string_lossy();
            (tools.with_file_name(format!("{}_{tail}.png", stem.trim_end_matches("_tools"))), saved.clone())
        });
        let take = |c: &egui::Context, to: Option<(PathBuf, Arc<AtomicUsize>)>| {
            if let Some((path, saved)) = to {
                c.request_screenshot(move |img| {
                    save_png(&path, &img);
                    saved.fetch_add(1, Ordering::SeqCst);
                });
            }
        };
        let mut asked = 0;
        let title = format!("{name} · Prompt");
        let game = self.far.game_rect;
        let start = self.magnet.as_mut().and_then(|m| {
            m.start = m.start.or(game.map(|g| Pos2::new(g.min.x, g.max.y + SPACE[PROMPT])));
            m.start
        });
        // (the game keeps the keyboard when the panels come up)
        let mut b = bare(&title).with_resizable(false).with_active(false).with_min_inner_size([200.0, 40.0]).with_inner_size([game.map_or(640.0, |g| g.width()), 63.0]);
        if let Some(at) = start {
            b = b.with_position(at);
        }
        let (mut bar_focused, mut screen) = (false, None);
        let to = save("prompt");
        asked += to.is_some() as usize;
        ctx.show_viewport_immediate(prompt_window(), b, |ui, _class| {
            let c = ui.ctx().clone();
            self.glass.follow(&c, &title);
            self.take_files(&c);
            self.dev_keys(&c, false);
            let (outer, monitor, focused, close) = c.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size, i.viewport().focused, i.viewport().close_requested()));
            (bar_focused, screen) = (focused == Some(true), monitor);
            if let Some(m) = &mut self.magnet {
                m.add(PROMPT, &title);
                m.prompt_at = outer;
            }
            if close {
                self.far.closing = true;
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                let rect = self.glass(ui);
                self.panel_handle(ui, PROMPT, rect, 14.0);
                self.prompt_bar(ui, rect.shrink(1.0));
            });
            take(&c, to.clone());
        });
        if let Some(m) = &self.magnet {
            m.want(ctx.pixels_per_point(), self.bar_h());
        }
        if self.magnet.as_ref().is_some_and(|m| m.folded(PROMPT)) {
            self.attach_menu_open(false);
        }
        if !self.attach_menu_is_open() {
            self.glass.close(menu_window());
            if let Some(m) = &mut self.magnet {
                m.away = None;
            }
            return asked;
        }
        let title = format!("{name} · Attach");
        let mut b = bare(&title).with_resizable(false).with_active(false).with_always_on_top().with_inner_size(MENU_SIZE);
        if let Some(r) = self.magnet.as_ref().and_then(|m| m.prompt_at) {
            // below the prompt, unless the screen ends there
            let below = r.max.y + MENU_GAP;
            let y = if screen.is_some_and(|s| r.min.y < s.y && below + MENU_SIZE.y > s.y) { r.min.y - MENU_GAP - MENU_SIZE.y } else { below };
            b = b.with_position(Pos2::new(r.min.x, y));
        }
        let mut menu_focused = false;
        let to = save("menu");
        asked += to.is_some() as usize;
        ctx.show_viewport_immediate(menu_window(), b, |ui, _class| {
            let c = ui.ctx().clone();
            self.glass.follow(&c, &title);
            menu_focused = c.input(|i| i.viewport().focused) == Some(true);
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                let rect = self.glass(ui);
                self.attach_rows(ui, rect);
            });
            take(&c, to.clone());
        });
        // the menu goes when the hand is elsewhere (the game's window, another program)
        if self.play.args.screenshot.is_none() {
            let gone = self.magnet.as_mut().is_some_and(|m| {
                m.away = if bar_focused || menu_focused { None } else { m.away.or_else(|| Some(Instant::now())) };
                m.away.is_some_and(|t| t.elapsed().as_secs_f32() > MENU_AWAY_S)
            });
            if gone {
                self.attach_menu_open(false);
            }
        }
        asked
    }

    /// (scripts) {"t":"do_panel","panel":"tools"|"prompt", "drop":[dx,dy] | "fold":bool}
    pub(super) fn panel_script(&mut self, m: &Value) {
        let which = if m["panel"] == "prompt" { PROMPT } else { TOOLS };
        let by = |n: usize| m["drop"][n].as_f64().unwrap_or(0.0) as f32;
        if let Some(magnet) = &self.magnet {
            match m["fold"].as_bool() {
                Some(folded) => magnet.set_folded(which, folded),
                None => magnet.drop_by(which, [by(0), by(1)]),
            }
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use super::Px;
    pub fn alive(_w: isize) -> bool {
        false
    }
    pub fn window_of_process(_pid: u32) -> isize {
        0
    }
    pub fn process_of(_w: isize) -> u32 {
        0
    }
    pub fn minimized(_w: isize) -> bool {
        false
    }
    pub fn frame(_w: isize) -> Option<Px> {
        None
    }
    pub fn work_area(_w: isize) -> Option<Px> {
        None
    }
    pub fn place(_w: isize, _to: Px) {}
    pub fn our_windows() -> Vec<isize> {
        Vec::new()
    }
    pub fn cloak(_w: isize, _cloaked: bool) {}
    pub fn restore(_w: isize) {}
    pub fn topmost(_w: isize) -> bool {
        false
    }
    pub fn as_tool(_w: isize) {}
    pub fn to_front(_w: isize) {}
    pub fn no_ime() {}
    pub fn order(_w: isize, _under: Option<isize>) {}
    pub fn front() -> isize {
        0
    }
    pub fn button_down() -> bool {
        false
    }
    pub fn next_frame() {
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    pub fn dress(_w: isize) {}
    pub fn allow_front(_pid: u32) {}
}

#[cfg(windows)]
mod sys {
    use super::Px;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    type Hwnd = *mut c_void;

    #[repr(C)]
    struct MonitorInfo {
        size: u32,
        monitor: Px,
        work: Px,
        flags: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(f: unsafe extern "system" fn(Hwnd, isize) -> i32, arg: isize) -> i32;
        fn GetWindowThreadProcessId(w: Hwnd, pid: *mut u32) -> u32;
        fn GetWindow(w: Hwnd, which: u32) -> Hwnd;
        fn IsWindow(w: Hwnd) -> i32;
        fn IsWindowVisible(w: Hwnd) -> i32;
        fn IsIconic(w: Hwnd) -> i32;
        fn GetWindowRect(w: Hwnd, r: *mut [i32; 4]) -> i32;
        fn SetWindowPos(w: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn ShowWindowAsync(w: Hwnd, how: i32) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn GetAsyncKeyState(key: i32) -> i16;
        fn GetSystemMetrics(i: i32) -> i32;
        fn MonitorFromWindow(w: Hwnd, or: u32) -> *mut c_void;
        fn GetMonitorInfoW(m: *mut c_void, info: *mut MonitorInfo) -> i32;
        fn SetClassLongPtrW(w: Hwnd, index: i32, v: isize) -> usize;
        fn AllowSetForegroundWindow(pid: u32) -> i32;
        fn SetForegroundWindow(w: Hwnd) -> i32;
        fn InternalGetWindowText(w: Hwnd, text: *mut u16, max: i32) -> i32;
        fn GetClassNameW(w: Hwnd, name: *mut u16, max: i32) -> i32;
        fn GetWindowLongW(w: Hwnd, index: i32) -> i32;
        fn SetWindowLongW(w: Hwnd, index: i32, v: i32) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn GetStockObject(i: i32) -> *mut c_void;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(w: Hwnd, attr: u32, v: *mut c_void, size: u32) -> i32;
        fn DwmSetWindowAttribute(w: Hwnd, attr: u32, v: *const c_void, size: u32) -> i32;
        fn DwmFlush() -> i32;
    }

    const NOSIZE: u32 = 0x1;
    const NOMOVE: u32 = 0x2;
    const NOZORDER: u32 = 0x4;
    const NOACTIVATE: u32 = 0x10;
    const ASYNC: u32 = 0x4000;

    fn hwnd(w: isize) -> Hwnd {
        w as Hwnd
    }

    // SAFETY of the calls below: they take a window by its handle, and one that is closed only
    // makes them fail; every pointer lives through its call
    pub fn alive(w: isize) -> bool {
        w != 0 && unsafe { IsWindow(hwnd(w)) != 0 }
    }

    pub fn process_of(w: isize) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd(w), &mut pid) };
        pid
    }

    struct Find {
        pid: u32,
        found: isize,
    }

    unsafe extern "system" fn each(w: Hwnd, arg: isize) -> i32 {
        let f = &mut *(arg as *mut Find);
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        if pid == f.pid && IsWindowVisible(w) != 0 && GetWindow(w, 4).is_null() {
            f.found = w as isize;
            return 0;
        }
        1
    }

    /// The window of the game's process (it has one that shows).
    pub fn window_of_process(pid: u32) -> isize {
        let mut f = Find { pid, found: 0 };
        unsafe { EnumWindows(each, &mut f as *mut Find as isize) };
        f.found
    }

    pub fn minimized(w: isize) -> bool {
        unsafe { IsIconic(hwnd(w)) != 0 }
    }

    fn outer(w: isize) -> Option<Px> {
        let mut r = [0i32; 4];
        unsafe { (GetWindowRect(hwnd(w), &mut r) != 0).then_some(r) }
    }

    /// The window as it shows (without the unseen borders the system gives some windows).
    pub fn frame(w: isize) -> Option<Px> {
        let mut r = [0i32; 4];
        let seen = unsafe { DwmGetWindowAttribute(hwnd(w), 9, &mut r as *mut Px as *mut c_void, 16) == 0 };
        if seen && r[2] > r[0] && r[3] > r[1] {
            Some(r)
        } else {
            outer(w)
        }
    }

    /// The part of the window's screen that is not the taskbar's.
    pub fn work_area(w: isize) -> Option<Px> {
        let mut i = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, monitor: [0; 4], work: [0; 4], flags: 0 };
        unsafe { (GetMonitorInfoW(MonitorFromWindow(hwnd(w), 2), &mut i) != 0).then_some(i.work) }
    }

    /// Put the window so that what shows of it is `to`.
    pub fn place(w: isize, to: Px) {
        let (Some(o), Some(f)) = (outer(w), frame(w)) else { return };
        let r = [0, 1, 2, 3].map(|k| to[k] + o[k] - f[k]);
        unsafe { SetWindowPos(hwnd(w), null_mut(), r[0], r[1], r[2] - r[0], r[3] - r[1], NOZORDER | NOACTIVATE | ASYNC) };
    }

    unsafe extern "system" fn ours(w: Hwnd, arg: isize) -> i32 {
        let found = &mut *(arg as *mut Vec<isize>);
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        let mut title = [0u16; 8];
        // (InternalGetWindowText asks the system, not the window: no message to another thread)
        if pid == std::process::id() && IsWindowVisible(w) != 0 && InternalGetWindowText(w, title.as_mut_ptr(), 8) > 0 {
            // (not the tabs, which are placed and shown by what they hang on)
            let mut class = [0u16; 16];
            let n = GetClassNameW(w, class.as_mut_ptr(), 16).max(0) as usize;
            if String::from_utf16_lossy(&class[..n]) != "DivePanelTab" {
                found.push(w as isize);
            }
        }
        1
    }

    /// This process's windows with a name that show: the panels, the menu, the tabs taken out.
    pub fn our_windows() -> Vec<isize> {
        let mut found: Vec<isize> = Vec::new();
        unsafe { EnumWindows(ours, &mut found as *mut Vec<isize> as isize) };
        found
    }

    /// Unseen and unclickable, while the window itself goes on as before.
    pub fn cloak(w: isize, cloaked: bool) {
        let (mut now, to) = (0u32, cloaked as u32);
        unsafe {
            DwmGetWindowAttribute(hwnd(w), 14, &mut now as *mut u32 as *mut c_void, 4); // DWMWA_CLOAKED
            if (now != 0) != cloaked {
                DwmSetWindowAttribute(hwnd(w), 13, &to as *const u32 as *const c_void, 4); // DWMWA_CLOAK
            }
        }
    }

    /// Out of being minimized, without taking the keyboard.
    pub fn restore(w: isize) {
        unsafe { ShowWindowAsync(hwnd(w), 4) }; // SW_SHOWNOACTIVATE
    }

    pub fn topmost(w: isize) -> bool {
        unsafe { GetWindowLongW(hwnd(w), -20) & 0x8 != 0 } // WS_EX_TOPMOST
    }

    /// A tool window: no place on the taskbar or in Alt+Tab. (By the window's own thread.)
    pub fn as_tool(w: isize) {
        unsafe {
            let now = GetWindowLongW(hwnd(w), -20);
            let to = (now | 0x80) & !0x0004_0000; // WS_EX_TOOLWINDOW, not WS_EX_APPWINDOW
            if to != now {
                SetWindowLongW(hwnd(w), -20, to);
            }
        }
    }

    /// The tabs' thread takes no typing: it needs no input method, whose window would hang on
    /// the first tab. (Before the thread's first window.)
    pub fn no_ime() {
        #[link(name = "imm32")]
        extern "system" {
            fn ImmDisableIME(thread: u32) -> i32;
        }
        unsafe { ImmDisableIME(0) };
    }

    pub fn to_front(w: isize) {
        unsafe { SetForegroundWindow(hwnd(w)) };
    }

    /// Over every window while one of ours is in front (None); else just under `under`, the
    /// window another program brought to the front.
    pub fn order(w: isize, under: Option<isize>) {
        let flags = NOMOVE | NOSIZE | NOACTIVATE | ASYNC;
        unsafe {
            match under {
                None => {
                    SetWindowPos(hwnd(w), -1isize as Hwnd, 0, 0, 0, 0, flags); // HWND_TOPMOST
                }
                Some(front) => {
                    SetWindowPos(hwnd(w), -2isize as Hwnd, 0, 0, 0, 0, flags); // HWND_NOTOPMOST
                    SetWindowPos(hwnd(w), hwnd(front), 0, 0, 0, 0, flags);
                }
            }
        }
    }

    pub fn front() -> isize {
        unsafe { GetForegroundWindow() as isize }
    }

    /// The hand's button (the right one where the buttons are swapped).
    pub fn button_down() -> bool {
        unsafe { GetAsyncKeyState(if GetSystemMetrics(23) != 0 { 2 } else { 1 }) < 0 }
    }

    pub fn next_frame() {
        if unsafe { DwmFlush() } != 0 {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    }

    /// Round corners, no white flash while it is sized.
    pub fn dress(w: isize) {
        let round = 2u32; // DWMWCP_ROUND
        unsafe {
            DwmSetWindowAttribute(hwnd(w), 33, &round as *const u32 as *const c_void, 4);
            let edge = 0x0026_2626u32; // DWMWA_BORDER_COLOR: the design's dark line
            DwmSetWindowAttribute(hwnd(w), 34, &edge as *const u32 as *const c_void, 4);
            SetClassLongPtrW(hwnd(w), -10, GetStockObject(4) as isize); // the background: black
        }
    }

    pub fn allow_front(pid: u32) {
        unsafe { AllowSetForegroundWindow(pid) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Px = [0, 0, 1920, 1040];
    const GAME: Px = [200, 100, 1160, 671];

    #[test]
    fn a_panel_stands_beside_and_under_the_game_and_over_it_only_without_room() {
        assert_eq!(tools_place(Side::Right, GAME, WORK, 392, 440, 10), [1170, 100, 1562, 671]);
        assert_eq!(tools_place(Side::Left, [500, 100, 1460, 671], WORK, 392, 440, 10), [98, 100, 490, 671]);
        // no room on the left: the right side
        assert_eq!(tools_place(Side::Left, GAME, WORK, 392, 440, 10)[0], 1170);
        // a low game window: the panel is no lower than the least
        assert_eq!(tools_place(Side::Right, [200, 100, 1160, 300], WORK, 392, 440, 10)[3], 540);
        // the game fills the screen: over its right edge
        assert_eq!(tools_place(Side::Right, WORK, WORK, 392, 440, 10), [1518, 0, 1910, 1040]);
        assert_eq!(prompt_place(Side::Below, GAME, WORK, 58, 10), [200, 681, 1160, 739]);
        assert_eq!(prompt_place(Side::Below, [200, 400, 1160, 1020], WORK, 58, 10)[1], 332);
        assert_eq!(prompt_place(Side::Below, WORK, WORK, 58, 10), [0, 972, 1920, 1030]);
    }

    #[test]
    fn a_tab_hangs_in_the_middle_of_an_edge_and_stays_on_the_screen() {
        assert_eq!(tab_place(GAME, Side::Right, 148, 14, WORK), [1160, 311, 1174, 459]);
        assert_eq!(tab_place(GAME, Side::Below, 216, 13, WORK), [572, 671, 788, 684]);
        // a panel to the right of the game: its tab is on its left, towards the game
        let panel = [1182, 100, 1544, 671];
        assert_eq!(tab_place(panel, Side::Right.across(), 148, 14, WORK), [1168, 311, 1182, 459]);
        // the game fills the screen: the tab is over its edge
        assert_eq!(tab_place(WORK, Side::Right, 148, 14, WORK), [1906, 446, 1920, 594]);
    }

    #[test]
    fn a_panel_put_down_near_a_side_sticks_to_it_and_elsewhere_is_free() {
        let at = |x: i32, y: i32| [x, y, x + 392, y + 571];
        assert_eq!(tools_side(at(1200, 130), GAME, 48), Some(Side::Right));
        assert_eq!(tools_side(at(1160 - 392, 100), GAME, 48), Some(Side::Right)); // just inside
        assert_eq!(tools_side(at(200 - 392 - 20, 100), GAME, 48), Some(Side::Left));
        assert_eq!(tools_side(at(1470, 100), GAME, 48), None);
        assert_eq!(tools_side(at(1170, 700), GAME, 48), None); // under the game's lower edge
        let bar = |x: i32, y: i32| [x, y, x + 960, y + 58];
        assert_eq!(prompt_side(bar(260, 700), GAME, 48), Some(Side::Below));
        assert_eq!(prompt_side(bar(200, 30), GAME, 48), Some(Side::Above));
        assert_eq!(prompt_side(bar(200, 890), GAME, 48), None);
        assert_eq!(prompt_side(bar(1300, 681), GAME, 48), None);
    }
}
