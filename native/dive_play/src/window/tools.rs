//! The game's own tabs of the developer tools (look.json tools.tabs, `crate::tooltabs`), drawn
//! part by part. What a button or a control sends is a command to the rules, queued for the next
//! tick like a key (and recorded like one); while the game stands still the part says that it is
//! still to come. A tab or a part that could not be read shows why in its own place; so does one
//! whose command the rules do not have, and one whose command they refused.
//! A part whose "if" does not hold is not drawn and takes no room. The parts of a "row" stand side by
//! side, and so do buttons that follow one another; what does not fit in a line goes to the next.
//! A "screen" part is a picture the game draws itself (Game::tool_draw) with its mouse going to
//! the game's code (Game::tool_input), which answers with commands.

use super::far::rect_json;
use super::own::{no_number, same, slider, Rail, Slid};
use super::*;
use crate::expr::num;
use crate::session::{stopped, Sent};
use crate::tooltabs::{self, Control, Part, Placed, ToolTab};
use egui::emath::GuiRounding;
use std::collections::{BTreeMap, BTreeSet};

const LABEL_W: f32 = 96.0;
/// How wide a bar and an input's field are in a row (elsewhere they take what is left of the line).
const ROW_W: f32 = 110.0;
/// How tall a ready-made part (entity list, event log, ...) is inside a tab it shares.
const SHARED_H: f32 = 150.0;

/// A tool screen as the game last drew it.
struct Shown {
    /// the moment and what the game was told (the mouse, the tab's values) when it drew this
    key: String,
    ops: Result<Vec<crate::canvas::Op>, String>,
    /// what of the drawing is not shown
    note: Option<String>,
}

/// What a control was set to.
#[derive(Debug, PartialEq)]
struct Set {
    /// as it shows it (an input: the text in it)
    to: Value,
    /// its part has a command: what that did to the game is gone when the game starts over
    told: bool,
    /// what of it the rules took, by the numbers of the commands that brought it (the last ones)
    took: Vec<(u64, Value)>,
}

/// So many of them are kept (a slider that is dragged sends one in each frame).
const MOST_TAKEN: usize = 2000;

impl Set {
    /// Back to what the rules took last. False: they took nothing.
    fn back(&mut self) -> bool {
        self.took.last().map(|(_, v)| self.to = v.clone()).is_some()
    }
}

/// Why the tabs are read anew.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Again {
    /// look.json was written
    Look,
    /// the rules were built
    Rules,
    /// the game started over (`Far::since`)
    Over,
}

/// What the tabs' parts hold between frames, by a part's id (`Placed`).
#[derive(Default)]
pub(super) struct ToolState {
    /// the tool screens' pictures
    screens: BTreeMap<String, Shown>,
    /// what the controls were set to
    vals: BTreeMap<String, Set>,
    /// why what a part sent was not taken: the line under it. (Under a control for as long as what
    /// was not taken stands in it.)
    errs: BTreeMap<String, String>,
    /// what a part sent that has not run yet
    sent: BTreeMap<String, Vec<Sent>>,
    /// the parts used while an earlier moment is looked at, when nothing is sent
    back: BTreeSet<String>,
    /// the slider in whose number something was written that is none, and what
    typo: Option<(String, String)>,
    /// the mouse is over a tool screen: the keys are its code's
    pub(super) at_screen: bool,
    /// the tool screen whose code did something with the wheel that is still turning: the tab stays
    /// where it is
    wheel: Option<String>,
    /// what is being painted into the level's file (window/level.rs)
    stroke: Option<Painted>,
    /// the entity list shows the game's own state (its globals)
    pub(super) state: bool,
    /// the tabs drawn in this frame, part by part, for scripts and tests (None: nobody asks)
    pub(super) drawn: Option<Vec<Value>>,
}

impl ToolState {
    fn put(&mut self, p: &Placed, to: Value) {
        let set = self.vals.entry(p.id.clone()).or_insert(Set { to: Value::Null, told: false, took: Vec::new() });
        (set.to, set.told) = (to, p.part.command().is_some());
        self.typo = None;
    }
}

/// What a tool screen has painted since the mouse button went down.
struct Painted {
    /// which screen, in which window
    at: String,
    window: egui::ViewportId,
    /// the file of the level that was painted
    level: PathBuf,
    edits: Vec<Value>,
}

/// A number as it is written: a whole one is an integer to the rules too.
pub(super) fn as_written(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 { json!(x as i64) } else { json!(x) }
}

/// What the text in an input is to the rules.
fn typed(text: &str, number: bool) -> Result<Value, String> {
    if !number {
        return Ok(json!(text));
    }
    let x = text.trim().parse().ok().filter(|x: &f64| x.is_finite());
    x.map(as_written).ok_or_else(|| crate::say!("{:?}는 수가 아닙니다", "{:?} is not a number", text.trim()))
}

/// Does what a control was set to fit it, as look.json has it now? `was`: the part it was set in.
fn fits(part: &Part, was: Option<&Part>, set: &Value) -> bool {
    match part {
        Part::Slider { min, max, .. } => set.as_f64().is_some_and(|x| (*min..=*max).contains(&x)),
        Part::Switch { .. } => set.is_boolean(),
        Part::Select { choices, .. } => choices.iter().any(|c| same(c, set)),
        // (a number half typed is typed on)
        Part::Input { number, .. } => set.as_str().is_some_and(|t| typed(t, *number).is_ok() || matches!(was, Some(Part::Input { number: true, .. }))),
        _ => false,
    }
}

/// What one frame of a tab asks for, done once the tab is drawn.
#[derive(Default)]
struct Asked {
    /// which tab
    tab: usize,
    sends: Vec<(String, Value, Option<Value>)>,
    /// commands a tool screen's input code made: sent as they are
    made: Vec<(String, Value)>,
    select: Option<i64>,
    /// something was pressed and is done: the keyboard goes back to the game
    done: bool,
    /// the parts as they were drawn (`ToolState::drawn`; None: nobody asks), and what can be pressed
    /// in the one being drawn
    drawn: Option<Vec<Value>>,
    places: Vec<Value>,
    /// the cells of the table being drawn
    rows: Vec<Value>,
    /// the controls whose name one before them has
    twice: Vec<String>,
}

impl Asked {
    fn place(&mut self, what: impl Into<Value>, rect: Rect) {
        if self.drawn.is_some() {
            self.places.push(json!([what.into(), rect_json(rect)]));
        }
    }

    /// `says`: the lines under the part.
    fn drew(&mut self, d: Drawn, says: Vec<String>) {
        if let Some(all) = &mut self.drawn {
            let mut one = json!({"id": d.p.id, "label": d.p.part.label(), "value": d.value, "says": says, "rect": rect_json(d.rect), "places": d.places});
            if matches!(d.p.part, Part::Table { .. }) {
                one["rows"] = d.rows.into();
            }
            all.push(one);
        }
    }
}

/// A part that was just drawn. What there is to say of it comes under it, or under its row.
struct Drawn<'a> {
    p: &'a Placed,
    rect: Rect,
    /// what it shows
    value: Value,
    /// the state's value that a control shows (`tool_state`)
    state: Option<Value>,
    /// what is wrong with what stands in it
    wrong: Option<String>,
    places: Vec<Value>,
    rows: Vec<Value>,
}

fn part_id(p: &Placed) -> Id {
    Id::unique(("tool_part", &p.id))
}

/// A part's own place in egui, by its id: what is dragged or typed there goes on when something else
/// comes to stand before it.
fn place_of(p: &Placed) -> egui::UiBuilder {
    egui::UiBuilder::new().scope_id(part_id(p))
}

/// Where things of these sizes stand side by side, line under line, `gap(n)` before the n-th in its
/// line. Those of a line's height stand at its middle, higher ones at its top.
fn flow(sizes: &[Vec2], gap: impl Fn(usize) -> f32, wide: f32) -> Vec<Vec2> {
    let mut at: Vec<Vec2> = Vec::new();
    let mut top = 0.0;
    while at.len() < sizes.len() {
        let first = at.len();
        let mut x = 0.0;
        for (n, s) in sizes.iter().enumerate().skip(first) {
            let left = if n > first { x + gap(n) } else { 0.0 };
            if n > first && left + s.x > wide {
                break;
            }
            at.push(Vec2::new(left, top));
            x = left + s.x;
        }
        let line = &sizes[first..at.len()];
        let most = |h: f32| line.iter().map(|s| s.y).filter(|y| *y <= h).fold(0.0, f32::max);
        for (at, s) in at[first..].iter_mut().zip(line) {
            at.y += ((most(30.0) - s.y) / 2.0).max(0.0);
        }
        top += most(f32::INFINITY) + 4.0;
    }
    at
}

/// The name a part's value goes by in the tab's commands.
fn by_name(p: &Placed) -> Option<&String> {
    p.part.control().and_then(|c| c.name.as_ref())
}

/// The tabs' parts by their ids.
fn by_id(tabs: &[ToolTab]) -> BTreeMap<&str, &Part> {
    tabs.iter().flat_map(|t| tooltabs::all(&t.parts)).map(|p| (p.id.as_str(), &p.part)).collect()
}

fn short(v: Option<Value>) -> String {
    match v {
        None | Some(Value::Null) => "-".into(),
        Some(Value::String(s)) => s,
        Some(Value::Number(n)) => match n.as_f64() {
            Some(x) if n.is_f64() => format!("{:.2}", x),
            _ => n.to_string(),
        },
        Some(v) => v.to_string(),
    }
}

/// A value of the state as a switch shows it: rules may keep it as 0 and 1.
fn on_or_off(v: &Value) -> Option<bool> {
    v.as_bool().or(v.as_f64().map(|x| x != 0.0))
}

/// A value as look.json has it: a text without its quotes.
fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

impl App {
    /// The tabs were read anew. The tab shown stays, by its name, and what was set in the parts stays
    /// where it still fits. `before`: the tabs as they were.
    /// When the game started over, what a part's command did to it is gone: such a part begins anew, one
    /// that only gives its value to others does not. (What was sent to the new game already is that one's.)
    pub(super) fn tools_again(&mut self, before: &[ToolTab], why: Again) {
        fn carry<T>(all: &mut BTreeMap<String, T>, from: &str, to: Option<&str>) {
            if let (Some(v), Some(to)) = (all.remove(from), to) {
                all.insert(to.to_string(), v);
            }
        }
        let tabs = self.play.look.tools.made.clone();
        if let Some(n) = before.get(self.look_tab).and_then(|b| tabs.iter().position(|t| t.name == b.name)) {
            self.look_tab = n;
        }
        let (mut was, now, since) = (by_id(before), by_id(&tabs), self.far.since);
        let command = |p: Option<&&Part>| p.and_then(|p| p.command()).cloned();
        let moved = tooltabs::moved(before, &tabs);
        let ToolState { vals, errs, sent, screens, .. } = &mut self.tool;
        for (from, to) in &moved {
            let to = to.as_deref();
            carry(vals, from, to);
            carry(errs, from, to);
            carry(sent, from, to);
            if let (Some(p), Some(to)) = (was.remove(from.as_str()), to) {
                was.insert(to, p);
            }
        }
        // (a reason is for the rules and the command it was said of)
        errs.retain(|id, _| {
            let same = why == Again::Look && command(now.get(id.as_str())).is_none_or(|c| command(was.get(id.as_str())) == Some(c));
            let Some(set) = vals.get_mut(id).filter(|_| !same) else { return same };
            // what was refused goes with its reason: back to what the rules took. (What somebody wrote
            // in a field stays there)
            if !matches!(now.get(id.as_str()), Some(Part::Input { .. })) && !set.back() {
                vals.remove(id);
            }
            false
        });
        vals.retain(|id, set| {
            let part = now.get(id.as_str()).copied(); // (one that cannot be read while it is being written comes back)
            if why == Again::Over {
                set.took.retain(|(n, _)| *n > since);
                if set.took.is_empty() && part.map_or(set.told, |p| p.command().is_some()) {
                    return false;
                }
            }
            part.is_none_or(|p| fits(p, was.get(id.as_str()).copied(), &set.to))
        });
        errs.retain(|id, _| vals.contains_key(id)); // (what a button sent is told until look.json is read again)
        if why == Again::Over {
            sent.retain(|_, all| {
                all.retain(|s| s.n > since);
                !all.is_empty()
            });
        }
        screens.clear();
    }

    /// The game goes on from an earlier moment, and what these commands did to it is gone: the controls
    /// that sent them are back at what the game has of them.
    pub(super) fn tools_undone(&mut self, gone: &[u64]) {
        let (tabs, gone) = (self.play.look.tools.made.clone(), gone.iter().copied().collect::<BTreeSet<u64>>());
        let parts = by_id(&tabs);
        let ToolState { vals, errs, sent, .. } = &mut self.tool;
        sent.retain(|_, all| {
            all.retain(|s| !gone.contains(&s.n));
            !all.is_empty()
        });
        vals.retain(|id, set| {
            let (part, had) = (parts.get(id.as_str()).copied(), set.took.len());
            set.took.retain(|(n, _)| !gone.contains(n));
            if set.took.len() == had || matches!(part, Some(Part::Input { .. })) {
                return true;
            }
            errs.remove(id);
            set.back() && part.is_none_or(|p| fits(p, None, &set.to))
        });
    }

    /// The name of the tab shown.
    pub(super) fn tab_shown(&self) -> Option<&str> {
        self.play.look.tools.made.get(self.look_tab).map(|t| t.name.as_str())
    }

    /// What was set in the parts, for a new developer window (far.rs), and the tabs they stand in: who
    /// gets it may have read another look.json by now.
    pub(super) fn tools_keep(&self) -> Value {
        let t = &self.tool;
        let set: Map<String, Value> = t.vals.iter().map(|(id, s)| (id.clone(), json!([s.to, s.told, s.took]))).collect();
        let sent: Map<String, Value> = t.sent.iter().map(|(id, all)| (id.clone(), all.iter().map(|s| json!([s.n, s.waits])).collect())).collect();
        json!({"set": set, "errs": t.errs, "sent": sent, "state": t.state, "tabs": self.play.look.tools.tabs})
    }

    pub(super) fn tools_kept(&mut self, k: &Value) {
        fn each<T>(v: &Value, one: impl Fn(&Value) -> Option<T>) -> BTreeMap<String, T> {
            v.as_object().into_iter().flatten().filter_map(|(id, v)| Some((id.clone(), one(v)?))).collect()
        }
        fn list<T>(v: &Value, one: impl Fn(&Value) -> Option<T>) -> Vec<T> {
            v.as_array().into_iter().flatten().filter_map(one).collect()
        }
        let t = &mut self.tool;
        t.vals = each(&k["set"], |s| Some(Set { to: s[0].clone(), told: s[1] == Value::Bool(true), took: list(&s[2], |t| Some((t[0].as_u64()?, t[1].clone()))) }));
        t.errs = each(&k["errs"], |e| e.as_str().map(str::to_string));
        t.sent = each(&k["sent"], |all| Some(list(all, |s| Some(Sent { n: s[0].as_u64()?, waits: s[1] == Value::Bool(true) }))));
        t.state = k["state"] == Value::Bool(true);
        if k["tabs"] != json!(self.play.look.tools.tabs) {
            self.tools_again(&tooltabs::tabs(Some(&k["tabs"]).filter(|t| !t.is_null())), Again::Look);
        }
    }

    /// Open "도구" on the tab that has this ready-made part (the first tab if none has).
    pub(super) fn open_look(&mut self, d: Detail) {
        let want = |p: &Part| matches!((d, p), (Detail::Watch, Part::Watch) | (Detail::Entities, Part::Entities) | (Detail::Events, Part::Events) | (Detail::Tune, Part::Tune));
        self.detail = Some(d);
        if !matches!(d, Detail::Reports | Detail::Review) {
            self.look_tab = self.play.look.tools.made.iter().position(|t| tooltabs::all(&t.parts).iter().any(|p| want(&p.part))).unwrap_or(0);
        }
    }

    /// The names of the game's tabs, and whether something in each could not be read.
    pub(super) fn tool_tab_names(&self) -> Vec<(String, bool)> {
        self.play.look.tools.made.iter().map(|t| (t.name.clone(), !t.reads())).collect()
    }

    /// One tab, in the room it is given.
    pub(super) fn tool_tab(&mut self, ui: &mut egui::Ui, n: usize) {
        let tabs = self.play.look.tools.made.clone();
        let Some(tab) = tabs.get(n) else {
            ui.label(egui::RichText::new(crate::lang::t("이 게임은 살펴볼 탭을 두지 않았습니다 (look.json의 tools.tabs)", "This game has no tabs to look at (tools.tabs in look.json)")).size(12.0).color(FAINT));
            self.strays_list(ui);
            return;
        };
        // (egui lays the scroll bar over what is scrolled, and takes the presses there: it gets its own room)
        ui.spacing_mut().scroll.floating_allocated_width = ui.spacing().scroll.bar_width;
        let mut asked = Asked { tab: n, drawn: self.tool.drawn.as_ref().map(|_| Vec::new()), ..Default::default() };
        let area = ui.max_rect();
        let counts = self.play.s.counts();
        let shown = self.tools_shown(&tab.parts, &counts);
        // what could not be read of what is hidden: nobody would see it where it stands
        let unseen: Vec<&String> = tooltabs::all(&tab.parts).into_iter().filter(|p| shown.iter().all(|s| s.id != p.id))
            .filter_map(|p| if let Part::Bad(e) = &p.part { Some(e) } else { None }).collect();
        let mut names = BTreeSet::new();
        asked.twice = shown.iter().filter(|p| by_name(p).is_some_and(|n| !names.insert(n))).map(|p| p.id.clone()).collect();
        match (&tab.error, tab.parts.as_slice()) {
            (Some(e), _) => {
                ui.label(egui::RichText::new(crate::say!("이 탭을 읽지 못했습니다: {e}", "This tab could not be read: {e}")).size(12.0).color(RED));
                ui.label(egui::RichText::new(crate::lang::t("look.json의 tools.tabs를 고치면 바로 다시 읽습니다. 다른 탭은 그대로 쓸 수 있습니다", "Fix tools.tabs in look.json and it is read again at once. The other tabs keep working")).size(12.0).color(FAINT));
            }
            (_, [p]) if p.part.ready_made() && !shown.is_empty() => self.ready_made(ui, &p.part), // (it scrolls by itself and has all the room)
            (_, parts) => {
                self.tools_ran();
                egui::ScrollArea::vertical().id_salt(("tool_tab", &tab.name)).auto_shrink([false, false]).show(ui, |ui| {
                    if shown.is_empty() {
                        let why = if parts.is_empty() { crate::lang::t("이 탭에는 아직 부품이 없습니다", "This tab has no parts yet") } else { crate::lang::t("지금은 보일 부품이 없습니다 (if의 조건이 맞을 때 보입니다)", "No part shows right now (they show when their if holds)") };
                        ui.label(egui::RichText::new(why).size(12.0).color(FAINT));
                    }
                    self.parts_ui(ui, parts, &counts, &mut asked);
                    for e in &unseen {
                        ui.label(egui::RichText::new(crate::say!("숨은 부품을 읽지 못했습니다: {e}", "A hidden part could not be read: {e}")).size(11.0).color(RED));
                    }
                    if !shown.iter().any(|p| matches!(p.part, Part::Watch)) {
                        self.strays_list(ui);
                    }
                });
            }
        }
        if let Some(all) = &mut self.tool.drawn {
            let hidden: Vec<&str> = tooltabs::all(&tab.parts).iter().map(|p| p.id.as_str()).filter(|id| shown.iter().all(|p| p.id != *id)).collect();
            all.push(json!({"tab": tab.name, "error": tab.error, "area": rect_json(area), "parts": asked.drawn, "hidden": hidden, "unseen": unseen}));
        }
        if asked.select.is_some() {
            self.selected = asked.select;
            self.tool.state = false;
        }
        self.refocus_game |= asked.done;
        for (id, cmd, value) in asked.sends {
            self.tool_send(n, &id, &cmd, value.as_ref(), false);
        }
        self.tool_made(asked.made, false);
    }

    /// Is this part to be seen now, as its "if" says? (A row with none of its parts is not there.)
    fn tool_shown(&self, p: &Placed, counts: &BTreeMap<String, i64>) -> bool {
        p.when.as_ref().is_none_or(|w| w.cond.test(&self.play.ctx_of(&w.of, self.selected, counts)))
            && (!matches!(p.part, Part::Row { .. }) || p.part.inner().iter().any(|p| self.tool_shown(p, counts)))
    }

    /// Those of these parts that are, and of what is in them.
    fn tools_shown<'a>(&self, parts: &'a [Placed], counts: &BTreeMap<String, i64>) -> Vec<&'a Placed> {
        parts.iter().filter(|p| self.tool_shown(p, counts)).flat_map(|p| [vec![p], self.tools_shown(p.part.inner(), counts)].concat()).collect()
    }

    /// What the parts sent and has run by now is forgotten. Where the rules refused it when it was to
    /// run, that is said.
    fn tools_ran(&mut self) {
        let q = self.play.s.queue();
        let ToolState { vals, errs, sent, back, .. } = &mut self.tool;
        if !self.play.s.looking() {
            back.clear();
        }
        sent.retain(|id, all| {
            let last = all.last().map(|s| s.n);
            for (n, why) in q.refused.iter().filter(|(n, _)| all.binary_search_by_key(n, |s| s.n).is_ok()) {
                let set = vals.get_mut(id).map(|set| set.took.retain(|(took, _)| took != n));
                // (a control has been set again since: that is what stands in it)
                if set.is_none() || last == Some(*n) {
                    errs.insert(id.clone(), if why == stopped() { why.clone() } else { crate::say!("규칙이 받지 않았습니다: {why}", "The rules refused it: {why}") });
                }
            }
            all.retain_mut(|s| match q.find(s.n) {
                Some(waits) => {
                    s.waits = waits;
                    true
                }
                // (the developer window has not heard of this number yet: its copy of a game that started over
                // begins with no word of what waits there, and the first one may be older than the command)
                None => s.n > q.last,
            });
            !all.is_empty()
        });
    }

    /// Commands from a tool screen's input code, to the rules as they are.
    fn tool_made(&mut self, made: Vec<(String, Value)>, scripted: bool) {
        for (id, _) in &made {
            self.tool.errs.remove(id);
        }
        if self.play.s.looking() {
            if scripted && !made.is_empty() {
                eprintln!("tool: nothing is sent while an earlier moment is looked at");
            }
            self.tool.back.extend(made.into_iter().map(|(id, _)| id));
            return;
        }
        for (id, cmd) in made {
            let r = self.play.s.dispatch_tool(cmd);
            self.tool_sent(&id, r, scripted);
        }
    }

    /// What came of a part's command.
    fn tool_sent(&mut self, id: &str, r: Result<Sent, String>, scripted: bool) {
        match r {
            Ok(sent) => {
                self.tool.errs.remove(id);
                self.tool.sent.entry(id.to_string()).or_default().push(sent);
                if let Some(set) = self.tool.vals.get_mut(id) {
                    if set.took.len() == MOST_TAKEN {
                        set.took.drain(..MOST_TAKEN / 2);
                    }
                    set.took.push((sent.n, set.to.clone()));
                }
            }
            Err(e) => {
                if scripted {
                    eprintln!("tool: not sent: {e}");
                }
                self.tool.errs.insert(id.to_string(), crate::say!("보내지 못했습니다: {e}", "Could not be sent: {e}"));
            }
        }
    }

    /// Do the rules have this command, as they declare them? (The engine takes "pause" for all.)
    fn tool_known(&self, t: &str) -> bool {
        t == "pause" || self.play.s.decl["commands"].as_array().is_none_or(|all| all.iter().any(|c| c["type"] == t))
    }

    /// Does a control go in whole numbers? Its steps do, or the field of `cmd` its value (`what`)
    /// fills takes no others (as the game declares it).
    pub(super) fn whole(&self, min: f64, step: Option<f64>, what: &str, cmd: &Value) -> bool {
        let fields = self.play.s.decl["commands"].as_array().into_iter().flatten().find(|c| c["type"] == cmd["type"]).map(|c| &c["fields"]);
        let int = |k: &str| fields.and_then(Value::as_array).into_iter().flatten().any(|f| f[0] == k && (f[1] == "int" || f[1].get("int").is_some()));
        (step.is_some_and(|s| s.fract() == 0.0) && min.fract() == 0.0) || cmd.as_object().into_iter().flatten().any(|(k, v)| v == what && int(k))
    }

    /// ... a slider of a tab: by its own command, or by one of the tab's that takes its value by name.
    fn slider_whole(&self, tab: usize, c: &Control, min: f64, step: Option<f64>) -> bool {
        self.whole(min, step, "$value", c.command.as_ref().unwrap_or(&Value::Null)) || c.name.as_ref().is_some_and(|n| {
            let (parts, by_name) = (self.play.look.tools.made.get(tab).map_or(&[][..], |t| &t.parts), format!("${n}"));
            tooltabs::all(parts).iter().filter_map(|p| p.part.command()).any(|cmd| self.whole(min, step, &by_name, cmd))
        })
    }

    /// What a tool screen's code is told (dive_core::Tool): the screen, the mouse on it, the
    /// values of the tab's named controls and the chosen entity.
    fn tool_told(&self, tab: usize, here: &str, name: &str, size: [f32; 2], mouse: Value, keys: (Vec<String>, Vec<String>)) -> Value {
        json!({"name": name, "size": size, "values": self.tool_named(tab), "selected": self.selected,
               "pending": self.tool.stroke.as_ref().filter(|s| s.at == here).map(|s| &s.edits),
               "input": {"mouse": mouse, "keys_held": keys.0, "keys_pressed": keys.1, "screen": size, "text": "", "pads": []}})
    }

    /// A tool screen: the game's own picture (Game::tool_draw), and its mouse to Game::tool_input. As
    /// wide as the tab, in a row (`side`) no wider than its own size.
    fn tool_screen(&mut self, ui: &mut egui::Ui, here: &str, (name, size): (&str, [f32; 2]), side: bool, asked: &mut Asked) {
        let k = ((ui.available_width() - 2.0) / size[0]).clamp(0.05, if side { 1.0 } else { 8.0 });
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(size[0], size[1]) * k, Sense::click_and_drag());
        // the mouse, in the screen's own units; a drag begun on the screen goes on outside it
        let on = resp.hovered() || resp.is_pointer_button_down_on() || resp.drag_stopped();
        plain_keys(ui.ctx());
        // (what is written in a field is that field's, and an earlier moment has its own keys)
        let has_keys = resp.hovered() && !writing(ui.ctx()) && !self.play.s.looking();
        self.tool.at_screen |= has_keys;
        let (mouse, keys, busy, turned) = ui.input(|i| {
            let Some(p) = i.pointer.latest_pos().filter(|_| on) else { return (Value::Null, (Vec::new(), Vec::new()), false, false) };
            let b = |btn: egui::PointerButton| (i.pointer.button_down(btn), i.pointer.button_pressed(btn) && resp.hovered(), i.pointer.button_released(btn));
            let all = [b(egui::PointerButton::Primary), b(egui::PointerButton::Secondary), b(egui::PointerButton::Middle)];
            let j = |n: usize| json!({"down": all[n].0, "pressed": all[n].1, "released": all[n].2});
            let wheel = if resp.hovered() { wheel(i) } else { 0.0 };
            let (x, y) = ((p.x - rect.min.x) / k, (p.y - rect.min.y) / k);
            // (from where a button went down, or from where the mouse was a frame before)
            let way = if all.iter().any(|b| b.1) { i.pointer.press_origin().map_or(Vec2::ZERO, |o| p - o) } else { i.pointer.delta() } / k;
            let (mut held, mut pressed) = (Vec::new(), Vec::new());
            if has_keys {
                for name in all_keys() {
                    if key_held(i, &name) == Some(true) {
                        held.push(name.clone());
                    }
                    if key_of(&name).is_some_and(|key| key_hit(i, key)) {
                        pressed.push(name);
                    }
                }
            }
            let busy = all.iter().any(|b| b.0 || b.1 || b.2) || wheel != 0.0 || !pressed.is_empty();
            (json!({"x": x, "y": y, "sx": x, "sy": y, "from": [x - way.x, y - way.y], "left": j(0), "right": j(1), "middle": j(2), "wheel": wheel}), (held, pressed), busy, wheel != 0.0)
        });
        let told = self.tool_told(asked.tab, here, name, size, mouse, keys);
        // the picture: asked for again when the moment or what the game is told changes, or when there was
        // none (the game's window did not answer: it may by now, and the game stands still)
        let key = format!("{}|{}|{told}", self.play.s.tick(), self.play.s.generation);
        self.play.s.watch_tool(&told);
        if self.tool.screens.get(here).is_none_or(|s| s.key != key || s.ops.is_err()) {
            let (ops, note) = match self.play.s.tool_ops(&told).and_then(crate::canvas::parse_owned) {
                Ok(d) => {
                    let more = !d.shaders.is_empty() || !d.targets.is_empty() || !d.pictures.is_empty() || d.screen_shader.is_some();
                    let mut note = more.then(|| crate::lang::t("도구 화면에서는 셰이더, 그려 넣는 그림, 코드로 만든 그림을 쓰지 않습니다 (나머지만 그렸습니다)", "Tool screens do not use shaders, pasted images or images made by code (the rest was drawn)").to_string());
                    if !d.left_out.is_empty() {
                        let what = d.left_out.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
                        note = Some(crate::say!("수가 없거나 너무 커서 그리지 않은 것: {what}", "Not drawn, a number is missing or too large: {what}"));
                    }
                    (Ok(d.ops), note)
                }
                Err(e) => (Err(e), None),
            };
            self.tool.screens.insert(here.to_string(), Shown { key, ops, note });
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, BG);
        let shown = &self.tool.screens[here];
        if let Ok(ops) = &shown.ops {
            let ops: Vec<&crate::canvas::Op> = ops.iter().filter(|o| o.into.is_none()).collect();
            self.play.paint_ops(&p, &ops, Place { org: rect.min, k, z: k, pic: k });
        }
        p.rect_stroke(rect, 4.0, Stroke::new(1.0, LINE_SOFT), StrokeKind::Inside);
        match (&shown.ops, &shown.note) {
            (Err(e), _) => {
                ui.label(egui::RichText::new(crate::say!("이 화면을 그리지 못했습니다: {e}", "This screen could not be drawn: {e}")).size(11.0).color(RED));
            }
            (_, Some(n)) => {
                ui.label(egui::RichText::new(n).size(11.0).color(AMBER));
            }
            _ => {}
        }
        // the mouse and keys on it -> commands (looking back it may choose somebody, and sends nothing)
        if busy && self.play.script.is_none() {
            match self.play.s.tool_cmds(&told) {
                Ok(cmds) => {
                    if turned {
                        self.tool.wheel = (!cmds.is_empty()).then(|| here.to_string());
                    }
                    self.tool_take(ui.ctx().viewport_id(), here, cmds, asked);
                }
                Err(e) => {
                    self.tool.errs.insert(here.to_string(), crate::say!("보내지 못했습니다: {e}", "Could not be sent: {e}"));
                }
            }
        }
        // (a notch of the wheel is spread over some frames)
        if self.tool.wheel.as_deref() == Some(here) {
            let turning = ui.input_mut(|i| {
                i.smooth_scroll_delta = Vec2::ZERO;
                i.is_scrolling()
            });
            self.tool.wheel.take_if(|_| !turning);
        }
    }

    /// What a tool screen's input code answered: commands for the rules, and words to the tools.
    fn tool_take(&mut self, window: egui::ViewportId, here: &str, cmds: Vec<Value>, asked: &mut Asked) {
        // (a quick hand paints many cells at once; each command is a question to the game's window)
        let (edits, cmds): (Vec<Value>, Vec<Value>) = cmds.into_iter().partition(super::level::is_level);
        for c in edits.into_iter().take(1024) {
            let level = &self.play.args.level;
            let s = self.tool.stroke.get_or_insert_with(|| Painted { at: String::new(), window, level: level.clone(), edits: Vec::new() });
            (s.at, s.window) = (here.to_string(), window); // (its tab may get another name meanwhile)
            super::level::join(&mut s.edits, c);
        }
        for c in cmds.into_iter().take(64) {
            if c["tool"] == "select" {
                asked.select = c["id"].as_i64();
            } else {
                asked.made.push((here.to_string(), c));
            }
        }
    }

    /// The mouse button is let go (asked once the tabs are drawn): what was painted goes into the level's
    /// file, whether its screen is still shown or not (another page came up, its "if" holds no more).
    pub(super) fn tool_stroke_done(&mut self, ctx: &egui::Context) {
        if self.tool.stroke.as_ref().is_some_and(|s| !ctx.input_for(s.window, |i| i.pointer.any_down())) {
            self.tool_stroke_end(false);
        }
    }

    fn tool_stroke_end(&mut self, scripted: bool) {
        if let Some(s) = self.tool.stroke.take() {
            self.tool_level(s.at, &s.level, s.edits, scripted);
        }
    }

    /// `level`: the file of the level that was on the screen when this was asked for.
    fn tool_level(&mut self, id: String, level: &std::path::Path, edits: Vec<Value>, scripted: bool) {
        self.tool.errs.remove(&id);
        if self.play.s.looking() {
            self.tool.back.insert(id);
        } else if let Err(e) = self.level_change(level, edits) {
            if scripted {
                eprintln!("tool: the level is not changed: {e}");
            }
            self.tool.errs.insert(id, crate::say!("레벨을 고치지 못했습니다: {e}", "The level could not be changed: {e}"));
        }
    }

    fn ready_made(&mut self, ui: &mut egui::Ui, p: &Part) {
        match p {
            Part::Entities => self.inspector(ui),
            Part::Events => self.events(ui),
            Part::Tune => self.tune_panel(ui),
            _ => self.watch(ui),
        }
    }

    /// A part's name, and the part after it. In a row (`side`) the name is as wide as it is written,
    /// elsewhere the names of the parts are a column.
    fn labelled(ui: &mut egui::Ui, side: bool, label: &str, note: Option<&String>, rest: impl FnOnce(&mut egui::Ui)) {
        ui.horizontal(|ui| {
            let written = || ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.0), MUTED).size().x.ceil();
            let wide = if side { written().min(ui.available_width() / 2.0) } else { LABEL_W };
            let name = ui.add_sized([wide, 18.0], egui::Label::new(egui::RichText::new(label).size(12.0).color(MUTED)).truncate());
            if let Some(n) = note {
                name.on_hover_text(n.as_str());
            }
            rest(ui);
        });
    }

    /// The lines under a part: what is wrong with it, and that what it sent is still to come. `of`: the
    /// part's name before them, where they stand under several. Returns them as they are written.
    fn tool_says(&self, ui: &mut egui::Ui, d: &mut Drawn, of: Option<&str>, asked: &Asked) -> Vec<String> {
        let (p, wrong) = (d.p, d.wrong.take());
        let mut says: Vec<(Color32, String)> = Vec::new();
        if let Some(t) = p.part.command().and_then(|c| c["type"].as_str()).filter(|t| !self.tool_known(t)) {
            says.push((RED, crate::say!("규칙에 없는 명령입니다: {t:?} (규칙에 있다면 describe에도 적어 주세요)", "The rules have no such command: {t:?} (if they do, list it in describe too)")));
        }
        if let Some(n) = by_name(p).filter(|_| asked.twice.contains(&p.id)) {
            says.push((RED, crate::say!("같은 name의 부품이 앞에 있습니다: {n:?} (명령에는 앞의 것이 들어갑니다)", "An earlier part has the same name: {n:?} (commands get the earlier one)")));
        }
        says.extend(wrong.map(|e| (RED, e)));
        if let Some(path) = p.part.control().and_then(|c| c.shows.as_ref()) {
            // (the control has nothing to show it as: it stands as it was set last, a switch is off)
            match (d.state.take(), &p.part) {
                (None, _) => says.push((MUTED, crate::say!("지금 상태에 없는 값입니다: {path}", "Not in the state right now: {path}"))),
                (Some(v), Part::Slider { .. }) if !v.is_number() => says.push((MUTED, crate::say!("지금 상태의 값이 수가 아닙니다: {path} = {}", "The value in the state is not a number: {path} = {}", short(Some(v))))),
                (Some(v), Part::Switch { .. }) if on_or_off(&v).is_none() => says.push((MUTED, crate::say!("지금 상태의 값이 참거짓이 아닙니다: {path} = {}", "The value in the state is not true/false: {path} = {}", short(Some(v))))),
                (Some(v), Part::Select { choices, .. }) if !choices.iter().any(|c| same(c, &v)) => {
                    says.push((MUTED, crate::say!("지금 상태의 값은 선택지에 없습니다: {path} = {}", "The value in the state is not among the choices: {path} = {}", short(Some(v)))));
                }
                _ => {}
            }
        }
        says.extend(self.tool.errs.get(&p.id).map(|e| (RED, e.clone())));
        if self.tool.back.contains(&p.id) {
            says.push((RED, crate::lang::t("되감아 보는 중에는 보낼 수 없습니다 (Esc로 지금으로)", "Nothing can be sent while looking back (Esc returns to now)").into()));
        }
        let sent = self.tool.sent.get(&p.id).map_or(&[][..], |all| all);
        let waits = sent.iter().filter(|s| s.waits).count();
        if waits > 0 {
            says.push((MUTED, crate::lang::t("게임이 일시정지 중입니다. 다시 이어질 때 들어갑니다", "The game is paused. It goes in when the game goes on").into()));
        }
        // (while the ticks go on it has run before anybody could read this)
        if sent.len() > waits && self.stands() {
            let times = sent.len() - waits;
            let times = if times > 1 && matches!(p.part, Part::Button { .. }) { crate::say!(" ({times}번)", " ({times} times)") } else { String::new() };
            says.push((MUTED, crate::say!("다음 틱에 실행됩니다{times}", "Runs on the next tick{times}")));
        }
        says.into_iter().map(|(color, line)| {
            let line = of.map_or(line.clone(), |l| format!("{l}: {line}"));
            ui.label(egui::RichText::new(&line).size(11.0).color(color));
            line
        }).collect()
    }

    /// The state's value that a control shows. None: it shows none, or there is none now.
    fn tool_state(&self, p: &Placed, counts: &BTreeMap<String, i64>) -> Option<Value> {
        let c = p.part.control()?;
        c.shows.as_ref()?.get(&self.play.ctx_of(&c.of, self.selected, counts)).filter(|v| !v.is_null())
    }

    /// What a control holds, as it shows it: the state's value where it names one, else what it was
    /// last set to, else what it begins with. (What was set and has not run yet is not in the state:
    /// until then the control's own word, but for an earlier moment.) None: a number field with no
    /// number in it. `state`: its `tool_state`.
    fn tool_value(&self, tab: usize, p: &Placed, state: Option<Value>) -> Option<Value> {
        let c = p.part.control()?;
        let ran = self.play.s.looking() || !self.tool.sent.contains_key(&p.id);
        let v = match (state.filter(|_| ran), &p.part) {
            // (what is not there is false, as in an "if": rules may write a thing only while it is so)
            (None, Part::Switch { .. }) if ran && c.shows.is_some() => Some(json!(false)),
            (state, _) => state.or_else(|| self.tool.vals.get(&p.id).map(|s| s.to.clone())),
        };
        match &p.part {
            Part::Slider { value, min, max, step, .. } => {
                let rail = Rail::new(v.and_then(|v| v.as_f64()).unwrap_or(*value), *min, *max, *step, self.slider_whole(tab, c, *min, *step));
                Some(rail.value(rail.at))
            }
            Part::Switch { value, .. } => Some(json!(v.as_ref().and_then(on_or_off).unwrap_or(*value))),
            Part::Select { value, .. } => Some(v.unwrap_or_else(|| value.clone())),
            Part::Input { value, number, .. } => typed(v.as_ref().and_then(Value::as_str).unwrap_or(value), *number).ok(),
            _ => None,
        }
    }

    /// A control was set: kept, and sent if it has a command. (Looking back nothing can be sent: then
    /// it stays as it was.)
    fn tool_set(&mut self, p: &Placed, v: Value, asked: &mut Asked) {
        let cmd = p.part.command();
        if cmd.is_some() && self.play.s.looking() {
            self.tool.back.insert(p.id.clone());
            return;
        }
        self.tool.put(p, v.clone());
        asked.sends.extend(cmd.map(|cmd| (p.id.clone(), cmd.clone(), Some(v))));
    }

    /// Parts under one another.
    fn parts_ui(&mut self, ui: &mut egui::Ui, parts: &[Placed], counts: &BTreeMap<String, i64>, asked: &mut Asked) {
        let shown: Vec<&Placed> = parts.iter().filter(|p| self.tool_shown(p, counts)).collect();
        let mut rest = shown.as_slice();
        // (a part that is wider than the tab after all gives those under it no more room than there is)
        let end = ui.max_rect().right();
        while let Some(first) = rest.first() {
            // buttons that follow one another share a line
            let buttons = rest.iter().take_while(|p| matches!(p.part, Part::Button { .. })).count();
            let (now, after) = rest.split_at(buttons.max(1));
            rest = after;
            let room = Rect::from_min_max(ui.cursor().min, Pos2::new(end, ui.max_rect().bottom().max(ui.cursor().top())));
            ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                if buttons > 0 {
                    self.side_by_side(ui, now, counts, asked);
                } else {
                    let d = ui.scope_builder(place_of(first), |ui| self.part_ui(ui, first, false, counts, asked)).inner;
                    self.under(ui, vec![d], asked);
                }
            });
        }
    }

    /// Parts beside one another, each as wide as it needs. (How much that is, is known from when it was
    /// last drawn. One that is new or has outgrown its place is drawn again before the frame is shown,
    /// and what comes after it keeps clear of it as it is now: a table takes one drawing more.)
    fn side_by_side(&mut self, ui: &mut egui::Ui, parts: &[&Placed], counts: &BTreeMap<String, i64>, asked: &mut Asked) {
        let room = ui.available_rect_before_wrap();
        let mut sizes: Vec<Vec2> = parts.iter().map(|p| ui.data(|d| d.get_temp(part_id(p))).unwrap_or_default()).collect();
        // (a name begins the next part: further from the last one than a button from a button)
        let button = |n: usize| matches!(parts[n].part, Part::Button { .. });
        let (mut whole, mut drawn) = (Rect::from_min_size(room.min, Vec2::ZERO), Vec::new());
        for (n, p) in parts.iter().enumerate() {
            let at = flow(&sizes, |n| if button(n - 1) && button(n) { 4.0 } else { 14.0 }, room.width())[n];
            let was = sizes[n];
            // (wherever it stands it may be as wide as a whole line: what has no room goes to the next
            // line, nothing is squeezed into what is left of this one)
            let place = Rect::from_min_size((room.min + at).round_ui(), room.size());
            let mut cell = ui.new_child(place_of(p).max_rect(place).layout(egui::Layout::top_down(egui::Align::Min)));
            let d = self.part_ui(&mut cell, p, true, counts, asked);
            let now = d.rect.size();
            if (now - was).abs().max_elem() > 0.1 {
                ui.data_mut(|d| d.insert_temp(part_id(p), now));
                ui.ctx().request_repaint();
            }
            // (a digit more has the gap to grow into)
            if now.x > was.x + 12.0 || now.y > was.y + 4.0 {
                ui.ctx().request_discard("a part of a row needs more room");
            }
            sizes[n] = was.max(now);
            whole = whole.union(d.rect);
            drawn.push(d);
        }
        ui.advance_cursor_after_rect(whole);
        self.under(ui, drawn, asked);
    }

    /// What is to be said of parts that were drawn, under them: with the part's name where several
    /// stand side by side.
    fn under(&mut self, ui: &mut egui::Ui, drawn: Vec<Drawn>, asked: &mut Asked) {
        let several = drawn.len() > 1;
        for mut d in drawn {
            let of = d.p.part.label().filter(|_| several);
            let says = self.tool_says(ui, &mut d, of, asked);
            asked.drew(d, says);
        }
    }

    /// One part. `side`: it stands beside others in a row.
    fn part_ui<'a>(&mut self, ui: &mut egui::Ui, p: &'a Placed, side: bool, counts: &BTreeMap<String, i64>, asked: &mut Asked) -> Drawn<'a> {
        let mut wrong = None;
        // (read once: it is looked for among all entities)
        let state = self.tool_state(p, counts);
        let value = match &p.part {
            Part::Button { label, command, note } => {
                let r = ui.add(egui::Button::new(egui::RichText::new(label).size(12.0)).min_size(Vec2::new(30.0, 22.0)));
                let r = match note {
                    Some(t) => r.on_hover_text(t.as_str()),
                    None => r,
                };
                if r.clicked() {
                    asked.sends.push((p.id.clone(), command.clone(), None));
                    asked.done = true;
                }
                Value::Null
            }
            Part::Row { parts } => {
                let shown: Vec<&Placed> = parts.iter().filter(|p| self.tool_shown(p, counts)).collect();
                self.side_by_side(ui, &shown, counts, asked);
                Value::Null
            }
            Part::Text { text, dim, of } => {
                let t = text.render(&self.play.ctx_of(of, self.selected, counts));
                ui.label(egui::RichText::new(&t).size(12.0).color(if *dim { FAINT } else { MUTED }));
                json!(t)
            }
            Part::Value { label, text, of } => {
                let t = text.render(&self.play.ctx_of(of, self.selected, counts));
                Self::labelled(ui, side, label, None, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&t).monospace().size(12.0).color(TEXT)).wrap());
                });
                json!(t)
            }
            Part::Bar { label, value, max, text, of } => {
                let c = self.play.ctx_of(of, self.selected, counts);
                let (v, most) = (value.get(&c), max.get(&c));
                let said = match text {
                    Some(t) => t.render(&c),
                    None => [v, most].map(|x| x.map_or("-".into(), num)).join(" / "),
                };
                Self::labelled(ui, side, label, None, |ui| {
                    let written = ui.painter().layout_no_wrap(said.clone(), FontId::monospace(11.0), TEXT).size().x;
                    let room = (ui.available_width() - 4.0).max(40.0);
                    let wide = if side { ROW_W.max(written.ceil() + 12.0).min(room) } else { room };
                    let (r, _) = ui.allocate_exact_size(Vec2::new(wide, 16.0), Sense::hover());
                    ui.painter().rect_filled(r, 4.0, LINE_SOFT);
                    if let (Some(v), Some(most)) = (v, most.filter(|m| *m > 0.0)) {
                        let part = Rect::from_min_size(r.min, Vec2::new(r.width() * (v / most).clamp(0.0, 1.0) as f32, r.height()));
                        ui.painter().rect_filled(part, 4.0, BLUE.gamma_multiply(0.7));
                    }
                    let text = egui::WidgetText::from(egui::RichText::new(&said).color(TEXT)).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 8.0, FontId::monospace(11.0));
                    ui.painter().galley(r.center() - text.size() / 2.0, text, TEXT);
                });
                json!(said)
            }
            Part::Table { kind, when, columns, limit } => {
                // (what this one has no field for is not the player's)
                let base = Ctx::new(&self.play.s.snap, counts);
                let fits = |e: &&Value| e["alive"] != Value::Bool(false) && kind.as_ref().is_none_or(|k| e["kind"].as_str() == Some(k))
                    && when.as_ref().is_none_or(|w| e.as_object().is_some_and(|m| w.test(&base.with(m))));
                let all = self.play.s.entities().filter(fits).count();
                let rows: Vec<&Value> = self.play.s.entities().filter(fits).take(*limit).collect();
                // (what the panel has no room for is reached by scrolling sideways)
                egui::ScrollArea::horizontal().id_salt("tool_table_x").show(ui, |ui| egui::Grid::new("tool_table").num_columns(columns.len()).spacing([10.0, 2.0]).striped(true).show(ui, |ui| {
                    for (name, _) in columns {
                        ui.label(egui::RichText::new(name).size(11.0).color(FAINT));
                    }
                    ui.end_row();
                    for e in &rows {
                        let Some(m) = e.as_object() else { continue };
                        let c = base.with(m);
                        let chosen = e["id"].as_i64().is_some() && e["id"].as_i64() == self.selected;
                        let cells: Vec<String> = columns.iter().map(|(_, path)| short(path.get(&c))).collect();
                        for (k, cell) in cells.iter().enumerate() {
                            let t = egui::RichText::new(cell).monospace().size(12.0).color(if chosen { TEXT } else { MUTED });
                            if k == 0 {
                                // the row's first cell picks the entity ("$selected", the entity list)
                                let r = ui.add(egui::Label::new(t.underline()).sense(Sense::click())).on_hover_text(crate::lang::t("이 엔티티를 고릅니다", "Pick this entity"));
                                asked.place(e["id"].clone(), r.rect);
                                if r.clicked() {
                                    asked.select = e["id"].as_i64();
                                    asked.done = true;
                                }
                            } else {
                                ui.label(t);
                            }
                        }
                        ui.end_row();
                        if asked.drawn.is_some() {
                            asked.rows.push(cells.into());
                        }
                    }
                }));
                let what = kind.as_deref().unwrap_or(crate::lang::t("엔티티", "Entities"));
                let line = if all > rows.len() { crate::say!("{what} {all}개 가운데 {}개", "{} of {all} {what}", rows.len()) } else { crate::say!("{what} {all}개", "{all} {what}") };
                // (the kinds of Game::MANY are counted, but their fields are not sent to the window)
                let out: i64 = self.play.s.snap["left_out"].as_object().into_iter().flatten()
                    .filter(|(k, _)| kind.as_ref().is_none_or(|w| w == *k)).filter_map(|(_, n)| n.as_i64()).sum();
                let line = match (out, all) {
                    (0, _) => line,
                    (n, 0) => crate::say!("{what} {n}개 (수가 많은 종류라 줄로 보이지 않습니다)", "{n} {what} (a kind with too many to list)"),
                    (n, _) => crate::say!("{line} · 그 밖에 {n}개 (수가 많은 종류라 줄로 보이지 않습니다)", "{line} · {n} more (kinds with too many to list)"),
                };
                ui.label(egui::RichText::new(&line).size(11.0).color(FAINT));
                json!(line)
            }
            Part::Slider { c, value, min, max, step } => {
                let now = self.tool_value(asked.tab, p, state.clone()).unwrap_or(json!(value));
                let whole = self.slider_whole(asked.tab, c, *min, *step);
                if whole && min.ceil() > *max {
                    wrong = Some(crate::lang::t("min과 max 사이에 정수가 없습니다 (규칙의 명령이 정수만 받습니다)", "No whole number lies between min and max (the rules\' command takes whole numbers only)").into());
                }
                let mut s = Slid::default();
                Self::labelled(ui, side, &c.label, c.note.as_ref(), |ui| s = slider(ui, now.as_f64().unwrap_or(*value), *min, *max, *step, whole));
                self.tool.typo.take_if(|_| s.held);
                if let Some(text) = s.not {
                    self.tool.typo = Some((p.id.clone(), text));
                }
                asked.done |= s.done;
                if let Some(v) = s.to {
                    self.tool_set(p, v, asked);
                }
                if let Some((_, text)) = self.tool.typo.as_ref().filter(|(id, _)| *id == p.id) {
                    wrong = Some(no_number(text));
                }
                now
            }
            Part::Switch { c, value } => {
                let mut on = self.tool_value(asked.tab, p, state.clone()).and_then(|v| v.as_bool()).unwrap_or(*value);
                let mut changed = false;
                Self::labelled(ui, side, &c.label, c.note.as_ref(), |ui| changed = ui.checkbox(&mut on, "").changed());
                if changed {
                    self.tool_set(p, json!(on), asked);
                    asked.done = true;
                }
                json!(on)
            }
            Part::Select { c, choices, value } => {
                let now = self.tool_value(asked.tab, p, state.clone()).unwrap_or_else(|| value.clone());
                let mut next = None;
                Self::labelled(ui, side, &c.label, c.note.as_ref(), |ui| ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    for ch in choices {
                        let (on, name) = (same(ch, &now), plain(ch));
                        let r = ui.add(egui::Button::new(egui::RichText::new(&name).size(12.0).color(if on { TEXT } else { MUTED })).fill(if on { CHIP } else { LINE_SOFT }));
                        if r.clicked() {
                            next = Some(ch.clone());
                        }
                        asked.place(name, r.rect);
                    }
                }).inner);
                if let Some(v) = next {
                    self.tool_set(p, v, asked);
                    asked.done = true;
                }
                now
            }
            Part::Input { c, value, number } => {
                let mut text = self.tool.vals.get(&p.id).and_then(|s| s.to.as_str()).unwrap_or(value).to_string();
                let (mut go, mut changed) = (false, false);
                Self::labelled(ui, side, &c.label, c.note.as_ref(), |ui| {
                    let room = (ui.available_width() - if c.command.is_some() { 64.0 } else { 4.0 }).max(30.0);
                    let w = if side { ROW_W.min(room) } else { room };
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(w).font(FontId::proportional(12.0)));
                    asked.place("", r.rect);
                    changed = r.changed();
                    go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if c.command.is_some() {
                        let r = ui.add(egui::Button::new(egui::RichText::new(crate::lang::t("보내기", "Send")).size(12.0)).min_size(Vec2::new(30.0, 22.0)));
                        asked.place(crate::lang::t("보내기", "Send"), r.rect);
                        go |= r.clicked();
                    }
                });
                if changed || go {
                    self.tool.put(p, json!(text));
                    self.tool.errs.remove(&p.id);
                }
                asked.done |= go;
                // (typing only keeps the text: it is sent with Enter or the button. A field nobody
                // touched is not wrong)
                match (typed(&text, *number), &c.command) {
                    (Ok(v), Some(cmd)) if go => asked.sends.push((p.id.clone(), cmd.clone(), Some(v))),
                    (Err(e), _) if self.tool.vals.contains_key(&p.id) => wrong = Some(e),
                    _ => {}
                }
                json!(text)
            }
            Part::Group { title, open, parts } => {
                let reads = tooltabs::all(parts).iter().all(|p| !matches!(p.part, Part::Bad(_)));
                let said = if reads { egui::RichText::new(title).color(TEXT) } else { egui::RichText::new(format!("{title} !")).color(RED) };
                let r = egui::CollapsingHeader::new(said.size(12.0)).id_salt(("tool_group", *open)).default_open(*open).wrap_mode(egui::TextWrapMode::Truncate)
                    .show(ui, |ui| self.parts_ui(ui, parts, counts, asked));
                json!(r.body_returned.is_some())
            }
            Part::Screen { name, size } => {
                self.tool_screen(ui, &p.id, (name, *size), side, asked);
                Value::Null
            }
            Part::Bad(e) => {
                let line = crate::say!("이 부품을 읽지 못했습니다: {e}", "This part could not be read: {e}");
                ui.label(egui::RichText::new(&line).size(11.0).color(RED));
                json!(line)
            }
            made => {
                // a ready-made part beside others: a place of its own height
                ui.allocate_ui(Vec2::new(ui.available_width(), SHARED_H), |ui| {
                    ui.set_height(SHARED_H);
                    self.ready_made(ui, made);
                });
                Value::Null
            }
        };
        Drawn { p, rect: ui.min_rect(), value, state, wrong, places: std::mem::take(&mut asked.places), rows: std::mem::take(&mut asked.rows) }
    }

    /// The values the tab's commands may name ("$<name>"), as its controls show them now. (A number
    /// field with no number in it has none.) A name is one control's: the first's that is shown, else the
    /// first's (one that is hidden has its value still).
    fn tool_named(&self, tab: usize) -> BTreeMap<String, Value> {
        let counts = self.play.s.counts();
        let parts = self.play.look.tools.made.get(tab).map_or(&[][..], |t| &t.parts);
        let mut of: BTreeMap<&String, &Placed> = BTreeMap::new();
        for p in self.tools_shown(parts, &counts).into_iter().chain(tooltabs::all(parts)) {
            by_name(p).map(|n| of.entry(n).or_insert(p));
        }
        of.into_iter().filter_map(|(n, p)| Some((n.clone(), self.tool_value(tab, p, self.tool_state(p, &counts))?))).collect()
    }

    /// Send a part's command to the rules (the next tick takes it). What comes of it is kept for the
    /// part to show.
    fn tool_send(&mut self, tab: usize, id: &str, cmd: &Value, value: Option<&Value>, scripted: bool) {
        if self.play.script.is_some() && !scripted {
            return; // a recorded play is played as it was
        }
        self.tools_ran();
        if self.play.s.looking() {
            self.tool.back.insert(id.to_string());
            return;
        }
        if super::level::is_level(cmd) {
            return self.tool_level(id.to_string(), &self.play.args.level.clone(), vec![cmd.clone()], scripted);
        }
        let sent = tooltabs::fill(cmd, value, self.selected, &self.tool_named(tab)).and_then(|c| self.play.s.dispatch_tool(c));
        self.tool_sent(id, sent, scripted);
    }

    /// A script line does what a hand would: {"t": "do_tool", "tab": name, "part": label,
    /// "value": for a control}. A button is pressed; a control is set (and sends, if it has a command).
    pub(super) fn tool_script(&mut self, m: &Value) {
        let tabs = self.play.look.tools.made.clone();
        let (tab, label) = (m["tab"].as_str().unwrap_or(""), m["part"].as_str().unwrap_or(""));
        let Some(n) = tabs.iter().position(|t| t.name == tab) else {
            eprintln!("tool: no tab {tab:?}");
            return;
        };
        let parts = &tabs[n].parts;
        let Some(p) = tooltabs::find(self.tools_shown(parts, &self.play.s.counts()), label) else {
            // (a hand would not find it there either)
            match tooltabs::find(tooltabs::all(parts), label) {
                Some(_) => eprintln!("tool: part {label:?} in tab {tab:?} is not shown now (its \"if\" does not hold)"),
                None => eprintln!("tool: no part {label:?} in tab {tab:?}"),
            }
            return;
        };
        self.detail = Some(Detail::Watch);
        self.look_tab = n;
        if self.play.s.looking() && p.part.command().is_some() {
            eprintln!("tool: part {label:?}: nothing is sent while an earlier moment is looked at");
            self.tool.back.insert(p.id.clone());
            return;
        }
        match &p.part {
            Part::Button { command, .. } => self.tool_send(n, &p.id, command, None, true),
            // (what no hand could set there: a slider past its end, a choice that is not one)
            Part::Slider { .. } | Part::Switch { .. } | Part::Select { .. } if !fits(&p.part, None, &m["value"]) => {
                eprintln!("tool: part {label:?} cannot be set to {}", m["value"]);
            }
            Part::Slider { .. } | Part::Switch { .. } | Part::Select { .. } | Part::Input { .. } => {
                // (what stands in an input is a text, whatever it is to the rules)
                let (set, v) = match &p.part {
                    Part::Input { number, .. } => (json!(plain(&m["value"])), typed(&plain(&m["value"]), *number)),
                    // (between two steps it goes to the nearest, as under a hand)
                    Part::Slider { c, min, max, step, .. } => {
                        let rail = Rail::new(m["value"].as_f64().unwrap_or(*min), *min, *max, *step, self.slider_whole(n, c, *min, *step));
                        (rail.value(rail.at), Ok(rail.value(rail.at)))
                    }
                    _ => (m["value"].clone(), Ok(m["value"].clone())),
                };
                self.tool.put(p, set);
                match (p.part.command(), v) {
                    (Some(cmd), Ok(v)) => self.tool_send(n, &p.id, cmd, Some(&v), true),
                    (Some(_), Err(e)) => eprintln!("tool: not sent: {e}"),
                    _ => {}
                }
            }
            // {"click": [x, y], "button": "left" | "right" | "middle"}: pressed there, then let go
            Part::Screen { name, size } => {
                let at = |n: usize| m["click"][n].as_f64().unwrap_or(0.0);
                let button = m["button"].as_str().unwrap_or("left");
                let mut asked = Asked::default();
                for (down, up) in [(true, false), (false, true)] {
                    let off = json!({"down": false, "pressed": false, "released": false});
                    let mut mouse = json!({"x": at(0), "y": at(1), "sx": at(0), "sy": at(1), "left": off, "right": off, "middle": off, "wheel": 0.0});
                    mouse[button] = json!({"down": down, "pressed": down, "released": up});
                    let told = self.tool_told(n, &p.id, name, *size, mouse, (Vec::new(), Vec::new()));
                    match self.play.s.tool_cmds(&told) {
                        Ok(cmds) => self.tool_take(egui::ViewportId::ROOT, &p.id, cmds, &mut asked),
                        Err(e) => eprintln!("tool: screen {name:?}: {e}"),
                    }
                    if let Some(id) = asked.select.take() {
                        self.far_choose(Some(id)); // (the letting go is told of what the press chose)
                        self.tool.state = false;
                    }
                }
                self.tool_made(asked.made, true);
                self.tool_stroke_end(true);
            }
            _ => eprintln!("tool: part {label:?} does nothing when pressed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{rect, Rebuilt, Shop, Stage, Win};
    use super::*;
    use crate::backend::InProc;

    const NEXT: &str = "다음 틱에 실행됩니다";

    fn buy(label: &str) -> Value {
        json!({"part": "button", "label": label, "command": {"type": "buy", "price": 1}})
    }

    /// The game's own pause begins (or ends).
    fn pause(label: &str, on: bool) -> Value {
        json!({"part": "button", "label": label, "command": {"type": "pause", "on": on}})
    }

    fn set(w: &mut Win, tab: &str, part: &str, value: Value) {
        w.app.tool_script(&json!({"tab": tab, "part": part, "value": value}));
        w.frame(Vec::new());
    }

    #[test]
    fn a_choice_that_does_not_fit_in_its_line_goes_to_the_next_one_whole() {
        let short: Vec<String> = (1..=12).map(|n| format!("선택지 {n}")).collect();
        let long = ["a", "a choice of several words", "one more of them, a longer one", "b", "c", "d d d d d d d d d d d d", "e", "f", "g", "h", "i", "j"];
        let buttons = ["a button of words", "b", "and one more button", "c c c c c c", "the last button there is"];
        let select = |label: &str, choices: Value| json!({"part": "select", "label": label, "name": label, "choices": choices});
        let mut parts = vec![select("s", json!(short)), json!({"part": "group", "title": "g", "open": true, "parts": [select("l", json!(long))]})];
        parts.extend(buttons.map(buy));
        let mut w = Win::new(json!([{"name": "t", "parts": parts}]));
        // where each of them is, and where its line begins
        let places = |w: &Win| -> Vec<(String, Rect, f32)> {
            let of = |label: &str, all: Vec<&str>| -> Vec<(String, Rect, f32)> { all.iter().map(|c| (c.to_string(), w.place(label, c), w.place(label, all[0]).min.x)).collect() };
            let on_line = buttons.map(|b| (b.to_string(), rect(&w.part(b)["rect"]), 0.0)).to_vec();
            [of("s", short.iter().map(String::as_str).collect()), of("l", long.to_vec()), on_line].concat()
        };
        (w.wide, w.tall) = (4000.0, 4000.0); // (no scroll bar)
        w.frame(Vec::new());
        let whole = places(&w); // (each group of them in one line)
        for wide in (220..=700).step_by(4) {
            w.wide = wide as f32;
            w.frame(Vec::new());
            let area = rect(&w.tab["area"]);
            assert_eq!(area.width(), wide as f32);
            for ((what, r, left), (_, of, _)) in places(&w).into_iter().zip(&whole) {
                let is = format!("{wide}: {what:?} at {r:?}, by itself {:?}", of.size());
                assert!(area.x_range().contains(r.min.x) && r.max.x <= area.max.x, "{is}: cut off");
                match area.max.x - left - of.width() {
                    0.0.. => assert!((r.size() - of.size()).length() < 0.01, "{is}: broken though it has room"),
                    ..-2.0 => assert!(r.height() > of.height(), "{is}: longer than a line, so it is broken"),
                    _ => {} // (a hair's breadth)
                }
            }
        }
        // the last of them can be chosen
        w.wide = 420.0;
        w.frame(Vec::new());
        assert!(w.place("s", "선택지 12").min.y > w.place("s", "선택지 1").max.y);
        w.click(w.place("s", "선택지 12").center());
        assert_eq!(w.part("s")["value"], "선택지 12");
    }

    /// Where each part that is drawn stands, by its label.
    fn stand(w: &Win, labels: &[&str]) -> Vec<Rect> {
        labels.iter().map(|l| rect(&w.part(l)["rect"])).collect()
    }

    fn apart(all: &[Rect]) -> bool {
        all.iter().enumerate().all(|(n, a)| all[..n].iter().all(|b| !a.shrink(0.1).intersects(*b)))
    }

    #[test]
    fn things_side_by_side_fill_a_line_and_go_on_in_the_next() {
        let mut n = 7u32;
        let mut rand = |most: u32| {
            n = n.wrapping_mul(1103515245).wrapping_add(12345);
            (n >> 16) % most
        };
        for _ in 0..2000 {
            let wide = 100.0 + rand(500) as f32;
            let sizes: Vec<Vec2> = (0..1 + rand(12)).map(|_| Vec2::new(rand(300) as f32, if rand(4) == 0 { 90.0 } else { 14.0 + rand(10) as f32 })).collect();
            let gap = |n: usize| if n % 3 == 0 { 4.0 } else { 14.0 };
            let at = flow(&sizes, gap, wide);
            let all: Vec<Rect> = at.iter().zip(&sizes).map(|(at, s)| Rect::from_min_size(at.to_pos2(), *s)).collect();
            assert!(at.len() == sizes.len() && apart(&all), "{wide}: {all:?}");
            let mut line = 0.0;
            for (n, r) in all.iter().enumerate() {
                assert!(r.min.x == 0.0 || r.max.x <= wide, "{wide}: {all:?}");
                if n > 0 && r.min.x == 0.0 && r.width() + all[n - 1].max.x + gap(n) > 0.0 {
                    // it begins a line: there was no room for it, and the line is under all that came before
                    assert!(all[n - 1].max.x + gap(n) + r.width() > wide, "{wide}: {n} of {all:?}");
                    line = all[..n].iter().map(|r| r.max.y).fold(0.0, f32::max);
                } else if n > 0 {
                    assert_eq!(r.min.x, all[n - 1].max.x + gap(n));
                }
                assert!(r.min.y >= line, "{n} of {all:?}");
            }
        }
        // a text beside a button stands at its middle, beside a picture at its top
        let at = flow(&[Vec2::new(40.0, 14.0), Vec2::new(40.0, 22.0), Vec2::new(40.0, 90.0)], |_| 4.0, 200.0);
        assert_eq!(at, [Vec2::new(0.0, 4.0), Vec2::new(44.0, 0.0), Vec2::new(88.0, 0.0)]);
        assert!(flow(&[], |_| 4.0, 200.0).is_empty());
    }

    #[test]
    fn the_parts_of_a_row_stand_side_by_side_as_long_as_there_is_room() {
        let cells = json!([{"part": "value", "label": "금", "text": "{gold}"}, {"part": "bar", "label": "막대", "value": "gold", "max": 10}, buy("사기"), buy("또 사기"),
            {"part": "slider", "label": "몇", "name": "n", "min": 0, "max": 9, "step": 1}, {"part": "switch", "label": "켜기", "name": "on"},
            {"part": "select", "label": "종류", "name": "kind", "choices": ["가", "나", "다"]}, {"part": "input", "label": "말", "name": "word"},
            {"part": "input", "label": "보낼 말", "command": {"type": "look", "at": "$value"}, "number": true, "value": "1"}]);
        let labels = ["금", "막대", "사기", "또 사기", "몇", "켜기", "종류", "말", "보낼 말"];
        let row = json!({"part": "row", "parts": cells});
        let mut w = Win::new(json!([{"name": "t", "parts": [row, buy("아래")]}]));
        w.wide = 4000.0;
        w.frame(Vec::new());
        let whole = stand(&w, &labels);
        assert!(apart(&whole) && whole.iter().all(|r| r.min.y < whole[2].max.y && r.max.y <= whole[2].max.y), "one line: {whole:?}");
        let mut lines = Vec::new();
        for wide in (220..=1100).rev().step_by(7) {
            // (one frame: what is seen of a new width is right at once)
            w.wide = wide as f32;
            w.frame(Vec::new());
            let (now, area) = (stand(&w, &labels), rect(&w.tab["area"]));
            assert!(apart(&now), "{wide}: {now:?}");
            for (n, (r, of)) in now.iter().zip(&whole).enumerate() {
                assert!((r.size() - of.size()).length() < 0.1 && r.max.x <= area.max.x, "{wide}: {} at {r:?}, by itself {:?}", labels[n], of.size());
                if n > 0 && r.min.x < now[n - 1].min.x {
                    assert!(now[n - 1].max.x + 14.0 + r.width() > area.max.x, "{wide}: {} had room in the line before", labels[n]);
                }
            }
            lines.push(1 + now.windows(2).filter(|r| r[1].min.x < r[0].min.x).count());
            assert!(rect(&w.part("아래")["rect"]).min.y > now.iter().map(|r| r.max.y).fold(0.0, f32::max), "what comes after the row is under it");
        }
        assert!(lines.windows(2).all(|n| n[0] <= n[1]) && lines[0] == 1 && lines.last().is_some_and(|n| *n >= 4), "{lines:?}");
    }

    #[test]
    fn nothing_is_cut_off_in_the_narrowest_window() {
        let long = "a name that is longer than it should be";
        let parts = json!([{"part": "text", "text": format!("{long}, {long}, {long}")}, {"part": "value", "label": long, "text": format!("{long}, {long}")},
            {"part": "value", "label": "v", "text": "{gold}"}, {"part": "bar", "label": long, "value": "gold", "max": 9, "text": long}, buy(long), buy("b"),
            {"part": "slider", "label": long, "name": "a", "min": 0, "max": 99999, "value": 12345, "step": 1}, {"part": "slider", "label": "s", "name": "b", "min": -1, "max": 1, "value": -0.125},
            {"part": "switch", "label": long, "name": "c"}, {"part": "select", "label": long, "name": "d", "choices": [long, "a", "b"]},
            {"part": "input", "label": long, "name": "e"}, {"part": "input", "label": long, "command": {"type": "look", "at": "$value"}}, {"part": "nope"},
            {"part": "table", "columns": ["id", "kind", "key", "alive", "id", "kind", "key", "alive"]}, {"part": "screen", "name": "map", "size": [320, 90]}]);
        let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "group", "title": "g", "open": true, "parts": [{"part": "row", "parts": parts}]}]}, {"name": "u", "parts": parts}]));
        for tab in 0..2 {
            for wide in (220..=460).rev().step_by(8) {
                w.wide = wide as f32;
                w.app.look_tab = tab;
                w.frame(Vec::new());
                let area = rect(&w.tab["area"]);
                let all: Vec<(&Value, Rect)> = w.tab["parts"].as_array().unwrap().iter().filter(|p| p["id"] != "t/group g" && p["id"] != "t/g/row").map(|p| (&p["id"], rect(&p["rect"]))).collect();
                assert_eq!(all.len(), 15);
                for (id, r) in &all {
                    assert!(area.min.x <= r.min.x && r.max.x <= area.max.x, "{wide}: {id} at {r:?} in {area:?}");
                }
                assert!(apart(&all.iter().map(|a| a.1).collect::<Vec<_>>()), "{wide}: {all:?}");
            }
        }
    }

    #[test]
    fn the_parts_of_a_row_are_used_as_anywhere_else() {
        let row = json!({"part": "row", "parts": [buy("사기"), {"part": "slider", "label": "몇", "name": "n", "min": 0, "max": 100, "step": 1},
            {"part": "select", "label": "종류", "name": "kind", "choices": ["가", "나", "다"]}, {"part": "switch", "label": "켜기", "name": "on"},
            {"part": "input", "label": "말", "name": "word", "number": true}, {"part": "button", "label": "비싼 것", "command": {"type": "buy", "price": 9}}]});
        let tabs = json!([{"name": "t", "parts": [row]}]);
        let mut w = Win::new(tabs.clone());
        w.click(w.place("종류", "다").center());
        w.click(rect(&w.part("켜기")["rect"]).right_center() - Vec2::new(8.0, 0.0));
        w.click(w.place("말", "").center());
        w.type_in("7x");
        assert_eq!(json!([w.part("종류")["value"], w.part("켜기")["value"], w.part("말")["value"]]), json!(["다", true, "7x"]));
        // what is to be said stands under the row, with the name of the part it is about
        w.app.paused = true;
        w.press("사기");
        w.press("비싼 것");
        assert_eq!((w.says("사기"), w.says("말")), (vec![format!("사기: {NEXT}").as_str()], vec!["말: \"7x\"는 수가 아닙니다"]));
        assert!(w.says("비싼 것")[0].starts_with("비싼 것: 보내지 못했습니다") && w.says("몇").is_empty());
        w.app.paused = false;
        w.ticks(1);
        assert_eq!(w.state("gold"), 4);
        // a knob that is held stays in the hand while the row changes around it
        let at = rect(&w.part("몇")["rect"]).left_center() + Vec2::new(40.0, 0.0);
        w.mouse(at, None);
        w.mouse(at, Some(true));
        let before = w.part("몇")["value"].as_i64().unwrap();
        let mut wider = tabs;
        wider[0]["parts"][0]["parts"].as_array_mut().unwrap().insert(0, json!({"part": "text", "text": "새 글"}));
        w.write(wider);
        w.mouse(at + Vec2::new(90.0, 0.0), None);
        assert!(w.part("몇")["value"].as_i64().unwrap() > before + 20, "{} after {before}", w.part("몇")["value"]);
        w.mouse(at, Some(false));
    }

    #[test]
    fn a_part_of_a_row_that_grows_pushes_the_others_on_in_the_same_frame() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [
            {"part": "row", "parts": [{"part": "value", "label": "금", "text": "{gold}"}, {"part": "value", "label": "무게", "text": "{weight}"}, buy("사기")]},
            {"part": "slider", "label": "주기", "min": 0, "max": 1e15, "step": 1, "command": {"type": "dev_gold", "n": "$value"}}]}]));
        let labels = ["금", "무게", "사기"];
        let before = stand(&w, &labels);
        assert!(before[2].max.x < 200.0);
        for (gold, lines) in [(123456789012345i64, 1), (5, 1)] {
            w.app.tool_script(&json!({"tab": "t", "part": "주기", "value": gold}));
            w.app.advance(1, &|_| false);
            w.frame(Vec::new());
            let now = stand(&w, &labels);
            assert_eq!(w.part("금")["value"], gold.to_string());
            assert!(apart(&now) && now.windows(2).filter(|r| r[1].min.x < r[0].min.x).count() + 1 == lines, "{gold}: {now:?}");
        }
        w.frame(Vec::new());
        assert_eq!(stand(&w, &labels), before, "and they come back when it is small again");
    }

    #[test]
    fn a_part_is_there_only_while_its_if_holds() {
        let slider = |label: &str, cond: &str| json!({"part": "slider", "label": label, "name": "n", "min": 0, "max": 9, "step": 1, "if": cond});
        let with = |mut p: Value, cond: &str| {
            p["if"] = json!(cond);
            p
        };
        let mut w = Win::new(json!([{"name": "t", "parts": [
            slider("많을 때", "gold > 3"), slider("적을 때", "gold <= 3"), with(buy("사기"), "gold > 3"), with(buy("또 사기"), "gold > 3 && weight < 100 || gold == 1"), buy("늘"),
            {"part": "group", "title": "묶음", "open": true, "if": "gold > 3", "parts": [buy("묶음 안")]},
            {"part": "row", "parts": [with(buy("줄 1"), "gold > 3"), with(buy("줄 2"), "gold == 5")]},
            {"part": "text", "text": "끝"}, with(json!({"part": "text", "text": "오타"}), "goold > 3")]},
            {"name": "빈", "parts": [with(json!({"part": "watch"}), "gold > 3")]}]));
        let there = |w: &Win| -> Vec<String> { w.tab["parts"].as_array().unwrap().iter().filter_map(|p| p["label"].as_str().map(str::to_string)).collect() };
        assert_eq!(there(&w), ["많을 때", "사기", "또 사기", "늘", "묶음 안", "묶음", "줄 1", "줄 2"]);
        assert_eq!(w.tab["hidden"], json!(["t/$n (2)", "t/text (2)"]), "a name the game does not have holds nothing");
        set(&mut w, "t", "많을 때", json!(7));
        // it goes with the tick that ends it, not with the press: until then it says what is to come
        w.app.paused = true;
        w.press("사기");
        w.press("사기");
        assert_eq!(w.says("사기"), [format!("사기: {NEXT} (2번)")]);
        w.ticks(1);
        assert_eq!((there(&w), w.state("gold")), (["적을 때", "늘"].map(str::to_string).to_vec(), &json!(3)));
        let ends = |w: &Win| w.tab["parts"].as_array().unwrap().iter().find(|p| p["value"] == "끝").unwrap()["rect"][1].as_f64().unwrap();
        let end = ends(&w);
        // what was set in a hidden one stays; its name is that of the one that is shown
        assert_eq!(json!(w.app.tool_named(0)), json!({"n": 0}));
        set(&mut w, "t", "적을 때", json!(2));
        assert_eq!(json!(w.app.tool_named(0)), json!({"n": 2}));
        let field = |label: &str, cond: &str, value: &str| json!({"part": "input", "label": label, "name": "m", "number": true, "value": value, "if": cond});
        let was = w.app.play.look.tools.made.clone();
        w.app.play.look.tools.made = tooltabs::tabs(Some(&json!([{"name": "t", "parts": [field("a", "gold <= 3", "x"), field("b", "gold > 3", "5")]}]))).into();
        assert_eq!(json!(w.app.tool_named(0)), json!({}), "no number stands in the one that is shown: the hidden one's is not taken for it");
        w.app.play.look.tools.made = was;
        // no hand could press what is not there, so no script does
        for label in ["사기", "묶음 안", "줄 1"] {
            w.app.tool_script(&json!({"tab": "t", "part": label}));
        }
        w.ticks(1);
        assert_eq!(w.state("gold"), 3);
        w.app.tool_script(&json!({"tab": "t", "part": "늘"}));
        w.app.tool_script(&json!({"tab": "t", "part": "늘"}));
        w.ticks(1);
        assert_eq!((there(&w), w.state("gold")), (["적을 때", "또 사기", "늘"].map(str::to_string).to_vec(), &json!(1)));
        // looking back it is the moment looked at that counts
        w.app.look(0);
        w.frame(Vec::new());
        assert!(there(&w).contains(&"사기".to_string()) && w.part("많을 때")["value"] == 7);
        w.app.look_end();
        // hidden parts take no room
        w.write(json!([{"name": "t", "parts": [slider("적을 때", "gold <= 3"), with(buy("또 사기"), "gold == 1"), buy("늘"), {"part": "text", "text": "끝"}]}]));
        assert_eq!(ends(&w), end);
    }

    #[test]
    fn an_if_may_be_about_somebody_and_a_tab_with_nothing_to_show_says_so() {
        let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "watch", "if": "gold > 9"}]}, {"name": "u", "parts": [
            {"part": "button", "label": "고른 문", "of": "$selected", "if": "kind == door", "command": {"type": "look", "at": "$selected"}},
            {"part": "value", "label": "열쇠", "of": "door", "if": "id", "text": "{key}"}, {"part": "text", "text": "괴물", "of": "monster", "if": "id"}]}]));
        assert_eq!((&w.tab["parts"], &w.tab["hidden"]), (&json!([]), &json!(["t/watch"])));
        w.app.look_tab = 1;
        w.app.selected = None;
        w.frame(Vec::new());
        assert_eq!(w.tab["hidden"], json!(["u/button 고른 문", "u/text"]));
        w.app.selected = w.app.play.s.entities().next().and_then(|e| e["id"].as_i64());
        w.frame(Vec::new());
        assert_eq!(w.tab["hidden"], json!(["u/text"]));
        w.press("고른 문");
        assert!(w.says("고른 문").is_empty());
    }

    #[test]
    fn a_row_of_a_table_has_its_own_fields_and_never_the_players() {
        let level = json!({"goal": 7, "entities": [{"kind": "hero", "hp": 3, "x": 1.5}, {"kind": "crate", "hp": 9}, {"kind": "coin", "x": 2.0}, {"kind": "coin", "x": 4.25}]});
        let table = |more: Value| {
            let mut t = json!({"part": "table", "columns": ["id", "kind", "hp", "x", "goal"]});
            t.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            t
        };
        let mut w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [table(json!({}))]}]));
        let written = |w: &mut Win, more: Value| -> (Vec<Vec<String>>, String) {
            w.write(json!([{"name": "t", "parts": [table(more)]}]));
            let part = &w.tab["parts"][0];
            (part["rows"].as_array().unwrap().iter().map(|r| r.as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect()).collect(), part["value"].as_str().unwrap().to_string())
        };
        let (rows, said) = written(&mut w, json!({}));
        assert_eq!(rows, [["1", "hero", "3", "1.50", "7"], ["2", "crate", "9", "-", "7"], ["3", "coin", "-", "2.00", "7"], ["4", "coin", "-", "4.25", "7"]]);
        assert_eq!(said, "엔티티 4개");
        assert_eq!(written(&mut w, json!({"if": "hp < 5"})).0.len(), 1, "a coin has no hp: the player's is not its");
        assert_eq!(written(&mut w, json!({"if": "x > 2", "kind": "coin"})), (vec![["4", "coin", "-", "4.25", "7"].map(String::from).to_vec()], "coin 1개".into()));
    }

    #[test]
    fn a_bar_without_words_of_its_own_says_its_numbers_as_they_are() {
        let level = json!({"entities": [{"kind": "hero", "hp": 3, "max_hp": 5, "charge": 0.25, "full": 1e6}]});
        let bar = |label: &str, value: &str, max: Value| json!({"part": "bar", "label": label, "value": value, "max": max});
        let w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [bar("a", "hp", json!("max_hp")), bar("b", "hp", json!("8")), bar("c", "charge", json!(1)), bar("d", "hp", json!("mxa_hp")), bar("e", "full", json!(2e6))]}]));
        assert_eq!(["a", "b", "c", "d", "e"].map(|l| w.part(l)["value"].as_str().unwrap()), ["3 / 5", "3 / 8", "0.25 / 1", "3 / -", "1000000 / 2000000"]);
    }

    #[test]
    fn a_control_says_when_the_state_has_nothing_of_what_it_shows() {
        let level = json!({"god": true, "none": null, "entities": [{"kind": "hero"}]});
        let part = |kind: &str, label: &str, shows: &str, more: Value| {
            let mut p = json!({"part": kind, "label": label, "shows": shows, "command": {"type": "set", "what": "god", "to": "$value"}});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        let mut w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [part("switch", "a", "god", json!({})), part("switch", "b", "g.gdo", json!({"value": true})),
            part("slider", "c", "hp", json!({"min": 1, "max": 9, "of": "coin"})), part("select", "d", "none", json!({"choices": [1, 2]}))]}]));
        assert_eq!(w.says("a"), [""; 0]);
        assert_eq!(["b", "c", "d"].map(|l| w.says(l)), [vec!["지금 상태에 없는 값입니다: g.gdo"], vec!["지금 상태에 없는 값입니다: hp"], vec!["지금 상태에 없는 값입니다: none"]]);
        // a switch of what is not there is off, whatever was sent last: one press turns it on again
        assert_eq!(w.part("b")["value"], false);
        for _ in 0..2 {
            w.app.play.s.dispatch(json!({"type": "set", "what": "gdo", "to": null})).unwrap(); // (over: the rules do not say so of their own accord)
            w.ticks(1);
            assert_eq!(w.part("b")["value"], false);
            let switch = rect(&w.part("b")["rect"]);
            w.click(Pos2::new(switch.right() - 12.0, switch.center().y));
            assert_eq!((w.app.play.s.queue().next.len(), &w.part("b")["value"]), (1, &json!(true)));
            w.ticks(1);
            assert_eq!(w.state("god"), &json!(true));
        }
        // it is there once the game has it
        w.app.tool_script(&json!({"tab": "t", "part": "a", "value": false}));
        w.ticks(1);
        assert_eq!((&w.part("a")["value"], w.says("a").len()), (&json!(false), 0));
        w.app.play.s.dispatch(json!({"type": "set", "what": "none", "to": 2})).unwrap();
        w.ticks(1);
        assert_eq!((&w.part("d")["value"], w.says("d").len()), (&json!(2), 0));
    }

    #[test]
    fn a_control_says_when_it_cannot_show_what_the_state_has() {
        let level = json!({"god": 1, "off": 0, "mode": "hard", "level": 7, "entities": [{"kind": "hero"}]});
        let part = |kind: &str, label: &str, shows: &str, more: Value| {
            let mut p = json!({"part": kind, "label": label, "shows": shows, "command": {"type": "set", "what": "god", "to": "$value"}});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        let w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [part("switch", "a", "god", json!({})), part("switch", "b", "off", json!({"value": true})), part("switch", "c", "mode", json!({})),
            part("slider", "d", "mode", json!({"min": 1, "max": 9, "value": 2})), part("slider", "e", "level", json!({"min": 1, "max": 5})), part("select", "f", "mode", json!({"choices": ["easy"]}))]}]));
        assert_eq!(["a", "b", "c", "d", "e"].map(|l| w.part(l)["value"].clone()), [json!(true), json!(false), json!(false), json!(2), json!(7)]);
        assert_eq!(["a", "b", "e"].map(|l| w.says(l).len()), [0; 3]);
        assert_eq!(["c", "d", "f"].map(|l| w.says(l)), [vec!["지금 상태의 값이 참거짓이 아닙니다: mode = hard"], vec!["지금 상태의 값이 수가 아닙니다: mode = hard"], vec!["지금 상태의 값은 선택지에 없습니다: mode = hard"]]);
    }

    #[test]
    fn a_report_tells_when_a_command_of_the_makers_own_came_before_it() {
        let gold = || json!({"type": "dev_gold", "n": 900});
        let told = |s: &mut crate::session::Session| s.make_report("x", "r001", "b").unwrap().get("maker_before").cloned();
        let rules = || Box::new(InProc::<Rebuilt>::new());
        let new = || Win::over::<Rebuilt>(json!([{"name": "t", "parts": []}]));
        let mut w = new();
        let s = &mut w.app.play.s;
        s.dispatch(gold()).unwrap();
        s.advance(10, None).unwrap();
        assert_eq!(told(s), None, "it is among the commands");
        for _ in 0..40 {
            s.dispatch(json!({"type": "buy", "price": 1})).unwrap();
            s.advance(90, None).unwrap();
        }
        let rep = s.make_report("x", "r001", "b").unwrap();
        assert!(rep["keyframe_tick"].as_i64() > Some(0) && rep["maker_before"] == true, "{} {}", rep["keyframe_tick"], rep["maker_before"]);
        // whoever plays on from that report has it behind them as well
        assert_eq!(told(&mut crate::session::Session::from_report(rules(), &rep).unwrap()), Some(json!(true)));
        // taken back with the ticks it ran in; new rules begin the recording anew, and a loaded save knows of it too
        let mut w = new();
        let s = &mut w.app.play.s;
        s.advance(50, None).unwrap();
        for (back, want) in [(true, None), (false, Some(json!(true)))] {
            s.dispatch(gold()).unwrap();
            s.advance(50, None).unwrap();
            if back {
                s.look_at(20).unwrap();
                s.play_from_look().unwrap();
            }
            s.advance(10, None).unwrap();
            s.swap(rules()).unwrap();
            assert_eq!(told(s), want);
        }
        let save = s.save_data("b").unwrap();
        s.load_data(&save).unwrap();
        assert_eq!(told(s), Some(json!(true)));
    }

    #[test]
    fn what_cannot_be_read_in_a_hidden_or_closed_group_is_seen_all_the_same() {
        let group = |more: Value| {
            let mut g = json!({"part": "group", "title": "더", "parts": [{"part": "text", "txt": "a"}]});
            g.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            g
        };
        let mut w = Win::new(json!([{"name": "t", "parts": [group(json!({"if": "gold > 100"})), {"part": "text", "text": "a"}]}, {"name": "u", "parts": [group(json!({}))]}, {"name": "v", "parts": []}]));
        assert_eq!(w.app.tool_tab_names(), [("t".to_string(), true), ("u".to_string(), true), ("v".to_string(), false)]);
        assert_eq!(w.tab["unseen"], json!(["text: 모르는 항목 \"txt\" (쓸 수 있는 것: if, text, dim, of)"]));
        w.app.look_tab = 1;
        w.frame(Vec::new());
        assert_eq!((&w.tab["unseen"], &w.part("더")["value"]), (&json!([]), &json!(false)));
        assert!(w.words().iter().any(|t| t.0 == "더 !"), "its title says it: {:?}", w.words());
        w.app.look_tab = 0;
        w.write(json!([{"name": "t", "parts": [group(json!({}))]}]));
        assert!(w.app.notices.back().unwrap().1.contains("읽지 못한 부품이 있는 도구 탭: t"), "{:?}", w.app.notices);
        w.write(json!([{"name": "t", "parts": []}]));
        assert_eq!(w.app.notices.back().unwrap().1, "look.json 적용");
    }

    #[test]
    fn a_press_the_rules_fail_on_is_not_forgotten_without_a_word() {
        let mut w = Win::new(json!([{"name": "t", "parts": [
            {"part": "button", "label": "팔기", "command": {"type": "sell", "slot": 9}},
            {"part": "slider", "label": "사기", "min": 1, "max": 5, "step": 1, "command": {"type": "buy", "price": "$value"}}]}]));
        set(&mut w, "t", "사기", json!(3));
        w.press("팔기"); // (the shop fails: there is no such card)
        w.ticks(1);
        assert_eq!((w.says("팔기"), w.says("사기")), (vec!["규칙이 오류로 멈춰 실행되지 않았습니다"], vec!["규칙이 오류로 멈춰 실행되지 않았습니다"]));
        assert!(w.app.paused && w.app.notices.back().unwrap().1.starts_with("규칙 오류"));
    }

    #[test]
    fn what_stands_at_the_edge_of_a_tab_that_scrolls_can_be_pressed() {
        let level = json!({"entities": (0..3).map(|n| json!({"kind": "crate", "a": n})).collect::<Vec<_>>()});
        let table = json!({"part": "table", "columns": ["id", "kind", "a", "a_field_of_a_long_name", "another_field_as_long", "and_one_more_of_them"]});
        let mut parts = vec![json!({"part": "input", "label": "글", "name": "t"}), table];
        for long in [false, true] {
            if long {
                parts.extend((0..40).map(|n| json!({"part": "text", "text": format!("줄 {n}")})));
            }
            let mut w = Win::on::<Stage>(level.clone(), json!([{"name": "t", "parts": parts}]));
            let field = w.place("글", "");
            let left = rect(&w.tab["area"]).right() - field.right();
            assert!(if long { (10.0..18.0).contains(&left) } else { left < 8.0 }, "{long}: {left}");
            // (the mouse lies there for a while, as a hand's does: the bar grows under it)
            for _ in 0..30 {
                w.mouse(field.right_center() - Vec2::new(1.0, 0.0), None);
            }
            w.click(field.right_center() - Vec2::new(1.0, 0.0));
            w.type_in("가");
            assert_eq!(w.part("글")["value"], "가", "{long}");
            // the last row of a table that scrolls sideways
            let row = rect(&w.tab["parts"][1]["places"][2][1]);
            for _ in 0..30 {
                w.mouse(row.center_bottom() - Vec2::new(0.0, 1.0), None);
            }
            w.click(row.center_bottom() - Vec2::new(0.0, 1.0));
            assert_eq!(w.app.selected, Some(3), "{long}");
        }
    }

    #[test]
    fn nobody_is_chosen_until_somebody_is() {
        let level = json!({"entities": [{"kind": "hero", "hp": 3}, {"kind": "crate", "hp": 9}]});
        let mut w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [
            {"part": "value", "label": "누구", "of": "$selected", "text": "{kind} {hp}"},
            {"part": "button", "label": "보내기", "command": {"type": "set", "what": "who", "to": "$selected"}},
            {"part": "table", "kind": "crate", "columns": ["id"]}]}]));
        w.ticks(2);
        assert_eq!((&w.part("누구")["value"], w.app.looked_at()), (&json!("- -"), Some(1)), "the list of entities is about the player");
        w.press("보내기");
        assert!(matches!(w.says("보내기")[..], [line] if line.contains("먼저 엔티티를 고르세요")), "{:?}", w.says("보내기"));
        // the crate's row is pressed
        let at = rect(&w.tab["parts"][2]["places"][0][1]).center();
        w.click(at);
        assert_eq!((&w.part("누구")["value"], w.app.looked_at()), (&json!("crate 9"), Some(2)));
        w.press("보내기");
        w.ticks(1);
        assert_eq!((w.state("who"), w.says("보내기").len()), (&json!(2), 0));
        // the game starts over: its ids may be others'
        w.app.restart();
        w.frame(Vec::new());
        assert_eq!((&w.part("누구")["value"], w.app.looked_at()), (&json!("- -"), Some(1)));
    }

    #[test]
    fn who_was_chosen_while_the_game_stood_and_is_taken_out_is_chosen_no_more() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [
            {"part": "button", "label": "없애기", "of": "$selected", "if": "kind == door", "command": {"type": "dev_shut", "id": "$selected"}}]}]));
        let door = w.app.play.s.entities().next().and_then(|e| e["id"].as_i64());
        assert!(door.is_some() && w.app.selected.is_none());
        (w.app.paused, w.app.selected) = (true, door);
        w.frame(Vec::new());
        w.press("없애기");
        assert_eq!((w.app.selected, w.says("없애기")), (door, vec!["다음 틱에 실행됩니다"]));
        // no tick was ever run with it chosen: the first one takes it out
        w.ticks(1);
        assert_eq!((w.app.selected, &w.tab["hidden"], w.app.play.s.entities().count()), (None, &json!(["t/button 없애기"]), 0));
        // one that is still to come may be chosen, and stays so
        w.app.selected = Some(9);
        w.ticks(2);
        assert_eq!(w.app.selected, Some(9));
        // chosen in an earlier moment, where it still was; back at once, or by way of a later moment without it
        for later in [None, Some(3)] {
            w.app.look(0);
            w.app.selected = door;
            if let Some(t) = later {
                w.app.look(t);
                assert_eq!(w.app.selected, door);
            }
            w.app.look_end();
            assert_eq!(w.app.selected, None, "{later:?}");
        }
        // new rules play the same game again and get there without it (no tick was run since it was chosen)
        for ticks in [0, 3] {
            let mut w = Win::on::<Shop>(json!({"entities": [], "doors": false}), json!([{"name": "t", "parts": []}]));
            w.ticks(ticks);
            w.app.selected = door;
            assert!(w.app.play.s.entity(1).is_some() && door == Some(1));
            w.app.new_rules(Box::new(InProc::<Rebuilt>::new()), None).unwrap();
            assert_eq!((w.app.play.s.tick(), w.app.play.s.entities().count(), w.app.selected), (ticks as i64, 0, None));
        }
    }

    #[test]
    fn one_who_is_not_there_yet_in_an_earlier_moment_stays_chosen() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": []}]));
        let door = w.app.play.s.entities().next().and_then(|e| e["id"].as_i64());
        w.ticks(5);
        w.app.selected = door;
        w.ticks(5);
        for t in [2, 7, 0] {
            w.app.look(t);
            assert_eq!(w.app.selected, door, "{t}");
        }
        w.app.look_end();
        w.ticks(1);
        assert_eq!(w.app.selected, door);
    }

    #[test]
    fn what_was_set_stays_while_look_json_is_written_as_long_as_it_fits() {
        let slider = |max: i64| json!({"part": "slider", "label": "수", "name": "n", "min": 0, "max": max, "step": 1});
        let select = |choices: Value| json!({"part": "select", "label": "종류", "name": "kind", "choices": choices});
        let switch = json!({"part": "switch", "label": "켜기", "name": "on"});
        let text = json!({"part": "input", "label": "이름", "name": "word"});
        let number = |number: bool| json!({"part": "input", "label": "금", "name": "gold", "number": number, "value": "7"});
        let mut w = Win::new(json!([{"name": "가", "parts": [buy("x")]}, {"name": "나", "parts": [slider(9), select(json!([1, "b", "c"])), switch, text, number(true)]}]));
        let tab = json!({"tab": "나"});
        for (part, v) in [("수", json!(5)), ("종류", json!("c")), ("켜기", json!(true)), ("이름", json!("검")), ("금", json!(12))] {
            set(&mut w, "나", part, v);
        }
        let values = |w: &Win| -> Vec<Value> { ["수", "종류", "켜기", "이름", "금"].iter().map(|p| w.part(p)["value"].clone()).collect() };
        let all = vec![json!(5), json!("c"), json!(true), json!("검"), json!("12")];
        assert_eq!((values(&w), &w.tab["tab"]), (all.clone(), &tab["tab"]));
        // a tab before it, another part before them, a group around them, other ends and choices
        let grouped = json!([{"part": "text", "text": "새 글"}, {"part": "group", "title": "묶음", "open": true, "parts": [slider(5), switch, select(json!(["c", 2]))]}, text, number(true)]);
        w.write(json!([{"name": "새 탭", "parts": []}, {"name": "가", "parts": []}, {"name": "나", "parts": grouped}]));
        assert_eq!((values(&w), &w.tab["tab"]), (all.clone(), &tab["tab"]), "the tab shown is the one it was, and so are its values");
        assert_eq!(w.app.look_tab, 2);
        assert_eq!(json!(w.app.tool_named(2)), json!({"n": 5, "kind": "c", "on": true, "word": "검", "gold": 12}), "what a command would get");
        // a part that cannot be read for a while, a tab that is not there for a while
        w.write(json!([{"name": "나", "parts": [{"part": "slider", "label": "수", "name": "n", "min": 0}, select(json!(["c"])), switch, text, number(true)]}]));
        assert!(w.tab["parts"][0]["value"].as_str().unwrap().contains("이 부품을 읽지 못했습니다"));
        w.write(json!([{"name": "가", "parts": []}]));
        assert_eq!(w.tab["tab"], "가", "(its tab is gone: the one in its place)");
        w.write(json!([{"name": "나", "parts": [slider(9), select(json!(["c"])), switch, text, number(true)]}]));
        assert_eq!(values(&w), all);
        // what does not fit any more begins again
        w.write(json!([{"name": "나", "parts": [slider(4), select(json!([1, "b"])), switch, text, number(true)]}]));
        assert_eq!(values(&w), [json!(0), json!(1), json!(true), json!("검"), json!("12")]);
        // a number half typed is typed on; a text that is none goes with the field it was typed in
        set(&mut w, "나", "금", json!("12a"));
        w.write(json!([{"name": "나", "parts": [slider(4), select(json!([1, "b"])), switch, text, number(true)]}]));
        assert_eq!((&w.part("금")["value"], w.says("금")), (&json!("12a"), vec!["\"12a\"는 수가 아닙니다"]));
        w.write(json!([{"name": "나", "parts": [slider(4), select(json!([1, "b"])), switch, text, number(false)]}]));
        assert_eq!((&w.part("금")["value"], w.says("금").len()), (&json!("12a"), 0));
        w.write(json!([{"name": "나", "parts": [slider(4), select(json!([1, "b"])), switch, text, number(true)]}]));
        assert_eq!((&w.part("금")["value"], w.says("금").len()), (&json!("7"), 0));
        // another kind of control in its place begins as it says: the 1 that was chosen is no "on"
        set(&mut w, "나", "종류", json!(1));
        w.write(json!([{"name": "나", "parts": [slider(4), {"part": "switch", "label": "종류", "name": "kind"}, switch, text, number(true)]}]));
        assert_eq!((&w.part("종류")["value"], &w.app.tool_named(0)["kind"]), (&json!(false), &json!(false)));
        w.write(json!([{"name": "나", "parts": [slider(4), select(json!([1, "b"])), switch, text, number(true)]}]));
        // a look.json that cannot be read at all changes nothing
        std::fs::write(w.app.play.args.look.clone().unwrap(), "{").unwrap();
        w.app.control_held.push(json!({"t": "look"}));
        w.frame(Vec::new());
        assert_eq!(w.part("이름")["value"], "검");
    }

    #[test]
    fn a_game_started_over_begins_the_parts_that_told_it_something_again() {
        let control = |label: &str, name: Option<&str>, command: Option<Value>| {
            let mut c = json!({"part": "slider", "label": label, "min": 0, "max": 9, "step": 1});
            name.inspect(|n| c["name"] = json!(n));
            command.inspect(|v| c["command"] = v.clone());
            c
        };
        let look = json!({"type": "look", "at": "$value"});
        let tabs = json!([{"name": "가", "parts": []}, {"name": "나", "parts": [control("name", Some("a"), None), control("both", Some("b"), Some(look.clone())), control("command", None, Some(look)),
                          {"part": "input", "label": "text", "name": "t"}, {"part": "input", "label": "sent", "command": {"type": "look", "at": "$value"}, "number": true, "value": "1"}]}]);
        let mut w = Win::new(tabs.clone());
        for (part, v) in [("name", json!(3)), ("both", json!(4)), ("command", json!(5)), ("text", json!("six")), ("sent", json!(7))] {
            set(&mut w, "나", part, v);
        }
        let values = |w: &Win| -> Vec<Value> { ["name", "both", "command", "text", "sent"].iter().map(|p| w.part(p)["value"].clone()).collect() };
        w.write(tabs);
        assert_eq!(values(&w), [json!(3), json!(4), json!(5), json!("six"), json!("7")], "look.json alone starts nothing over");
        w.app.paused = true;
        w.press("sent"); // (its field: nothing is sent)
        w.app.restart();
        w.frame(Vec::new());
        assert_eq!(values(&w), [json!(3), json!(0), json!(0), json!("six"), json!("1")]);
        assert_eq!(w.tab["tab"], "나");
        assert!(w.tab["parts"].as_array().unwrap().iter().all(|p| p["says"] == json!([])), "nothing is to come: {}", w.tab);
    }

    #[test]
    fn what_is_sent_while_the_game_stands_still_is_said_to_come_until_it_ran() {
        let mut w = Win::new(json!([{"name": "가게", "parts": [buy("사기"), buy("또 사기"), {"part": "slider", "label": "값", "min": 0, "max": 9, "step": 1, "shows": "hand.1", "command": {"type": "sell", "slot": "$value"}}]}]));
        // while it runs nothing needs to be said
        w.press("사기");
        assert_eq!(w.says("사기").len(), 0);
        w.ticks(1);
        assert_eq!(w.state("gold"), 4);
        // it stands still: said under the button, which one of two it was, and how many times
        w.app.paused = true;
        w.press("사기");
        assert_eq!((w.says("사기"), w.says("또 사기").len()), (vec![format!("사기: {NEXT}").as_str()], 0));
        w.press("사기");
        w.press("또 사기");
        assert_eq!((w.says("사기"), w.says("또 사기")), (vec![format!("사기: {NEXT} (2번)").as_str()], vec![format!("또 사기: {NEXT}").as_str()]));
        assert_eq!(w.state("gold"), 4);
        // a control that shows the state shows what it was set to until the state has it
        assert_eq!(w.part("값")["value"], 1);
        set(&mut w, "가게", "값", json!(2));
        assert_eq!((&w.part("값")["value"], w.says("값")), (&json!(2), vec![NEXT]));
        // a tick: it ran
        w.ticks(1);
        assert!(w.tab["parts"].as_array().unwrap().iter().all(|p| p["says"] == json!([])), "{}", w.tab);
        assert_eq!((w.state("gold"), &w.part("값")["value"]), (&json!(2), &w.state("hand")[1]), "three bought, one sold; the control shows the state again");
        // look.json written meanwhile changes nothing of it; so does the prompt, for which the game stands
        // still too; and a control says it once, however often it was set
        let tabs = json!([{"name": "가게", "parts": [{"part": "text", "text": "새 글"}, buy("사기"), buy("또 사기"), {"part": "slider", "label": "보기", "min": 0, "max": 9, "step": 1, "command": {"type": "look", "at": "$value"}}]}]);
        (w.app.paused, w.app.reporting) = (false, true);
        w.write(tabs.clone());
        [3, 4, 5].into_iter().for_each(|n| set(&mut w, "가게", "보기", json!(n)));
        w.write(tabs);
        assert_eq!((w.says("보기"), &w.part("보기")["value"]), (vec![NEXT], &json!(5)));
        (w.app.paused, w.app.reporting) = (true, false);
        w.ticks(1);
        // looking back nothing is sent, and what was sent before is still to come
        w.press("사기");
        w.app.look(1);
        assert!(w.says("또 사기").is_empty());
        w.press("또 사기");
        assert!(w.says("또 사기")[0].contains("되감아 보는 중"));
        assert_eq!(w.says("사기"), [format!("사기: {NEXT}")]);
        // (nor does a control stand where a hand puts it)
        let end = rect(&w.part("보기")["rect"]).left_center() + Vec2::new(LABEL_W + 8.0 + 95.0, 0.0);
        w.click(end);
        assert_eq!(&w.part("보기")["value"], &json!(5));
        assert!(w.says("보기")[0].contains("되감아 보는 중"));
        w.app.look_end();
        w.ticks(1);
        assert_eq!((w.state("gold"), w.says("사기").len()), (&json!(1), 0));
    }

    #[test]
    fn what_is_sent_in_the_games_own_pause_is_said_to_wait_for_its_end() {
        let mut w = Win::new(json!([{"name": "가게", "parts": [buy("사기")]}]));
        w.app.game_pause = true;
        w.ticks(1);
        w.press("사기");
        let waits = ["게임이 일시정지 중입니다. 다시 이어질 때 들어갑니다"];
        assert_eq!(w.says("사기"), waits);
        w.ticks(5);
        assert_eq!((w.says("사기").as_slice(), w.state("gold")), (&waits[..], &json!(5)));
        // (the developer's stop beside it: the next tick is not when it goes in)
        w.app.paused = true;
        w.frame(Vec::new());
        assert_eq!(w.says("사기"), waits);
        (w.app.paused, w.app.game_pause) = (false, false);
        w.ticks(2);
        assert_eq!((w.says("사기").len(), w.state("gold")), (0, &json!(4)));
    }

    #[test]
    fn a_command_the_rules_do_not_have_is_said_before_anybody_presses_it() {
        let gold = |n: i64| json!({"part": "button", "label": format!("금 {n}"), "command": {"type": "dev_gold", "n": n}});
        let mut w = Win::new(json!([{"name": "가게", "parts": [gold(50), buy("사기"), {"part": "slider", "label": "금", "min": 0, "max": 9, "step": 1, "command": {"type": "dev_gold", "n": "$value"}},
                                     {"part": "group", "title": "더", "open": true, "parts": [gold(60)]}, {"part": "button", "label": "멈추기", "command": {"type": "pause", "on": true}}]}]));
        let no = "규칙에 없는 명령입니다: \"dev_gold\" (규칙에 있다면 describe에도 적어 주세요)";
        assert_eq!((w.says("금 50"), w.says("금"), w.says("금 60")), (vec![format!("금 50: {no}").as_str()], vec![no], vec![no]));
        assert_eq!((w.says("사기").len(), w.says("멈추기").len()), (0, 0), "the engine's own is every game's");
        w.press("금 60");
        assert_eq!(w.says("금 60").len(), 2, "pressed all the same: what the rules say of it is there too: {:?}", w.says("금 60"));
        // the rules are built with it: at once a button like any other
        w.app.new_rules(Box::new(InProc::<Rebuilt>::new()), None).unwrap();
        w.frame(Vec::new());
        assert!(w.tab["parts"].as_array().unwrap().iter().all(|p| p["says"] == json!([])), "{}", w.tab);
        w.press("금 60");
        w.ticks(1);
        assert_eq!(w.state("gold"), 60);
        // ... and without it again
        w.app.new_rules(Box::new(InProc::<super::super::testing::Shop>::new()), None).unwrap();
        w.frame(Vec::new());
        assert_eq!(w.says("금 60"), [no]);
        // (rules that do not say which commands they have: nobody knows better than they)
        w.app.play.s.decl.as_object_mut().unwrap().remove("commands");
        w.frame(Vec::new());
        assert!(w.says("금 60").is_empty());
    }

    #[test]
    fn parts_of_one_name_keep_what_is_theirs_when_others_come_and_go() {
        let slider = |v: &str| json!({"part": "slider", "label": "몇", "min": 0, "max": 9, "step": 1, "command": {"type": "look", "at": "$value", "of": v}});
        let group = |title: &str| json!({"part": "group", "title": title, "open": true, "parts": [slider(title), buy("하기")]});
        // (what each group shows: its slider, and whether its button has something to come)
        let shown = |w: &Win| -> Vec<(Value, usize)> {
            w.tab["parts"].as_array().unwrap().iter().filter(|p| p["label"] == "몇").zip(w.tab["parts"].as_array().unwrap().iter().filter(|p| p["label"] == "하기"))
                .map(|(s, b)| (s["value"].clone(), b["says"].as_array().unwrap().len())).collect()
        };
        let mut w = Win::new(json!([{"name": "t", "parts": [group("팔기"), group("보기")]}]));
        w.app.paused = true;
        for (n, v) in [(0, 2), (1, 7)] {
            let p = tooltabs::all(&w.app.play.look.tools.made.clone()[0].parts).into_iter().filter(|p| p.part.label() == Some("몇")).nth(n).unwrap().clone();
            let mut asked = Asked::default();
            w.app.tool_set(&p, json!(v), &mut asked);
        }
        let at = rect(&w.tab["parts"].as_array().unwrap().iter().filter(|p| p["label"] == "하기").next_back().unwrap()["rect"]).center();
        w.click(at);
        assert_eq!(shown(&w), [(json!(2), 0), (json!(7), 1)]);
        // one before them; one gone; a group around them; a bar of the slider's own words over it
        w.write(json!([{"name": "t", "parts": [group("사기"), group("팔기"), group("보기")]}]));
        assert_eq!(shown(&w), [(json!(0), 0), (json!(2), 0), (json!(7), 1)]);
        w.write(json!([{"name": "t", "parts": [{"part": "group", "title": "거래", "open": true, "parts": [group("팔기"), group("보기")]}]}]));
        assert_eq!(shown(&w), [(json!(2), 0), (json!(7), 1)]);
        let mut barred = group("보기");
        barred["parts"].as_array_mut().unwrap().insert(0, json!({"part": "bar", "label": "몇", "value": "gold", "max": 9}));
        w.write(json!([{"name": "t", "parts": [barred]}]));
        assert_eq!((shown(&w)[0].1, &w.tab["parts"][1]["value"]), (1, &json!(7)));
        // two of a name in one place: one more or less of them, and nobody can say whose it was
        w.write(json!([{"name": "t", "parts": [slider("a"), slider("b")]}]));
        w.app.tool_script(&json!({"tab": "t", "part": "몇", "value": 5}));
        w.frame(Vec::new());
        let values = |w: &Win| -> Vec<Value> { w.tab["parts"].as_array().unwrap().iter().map(|p| p["value"].clone()).collect() };
        assert_eq!(values(&w), [json!(5), json!(0)]);
        w.write(json!([{"name": "t", "parts": [slider("b")]}]));
        assert_eq!(values(&w), [json!(0)]);
    }

    #[test]
    fn a_name_is_the_first_controls_that_is_shown() {
        let slider = |label: &str, value: i64| json!({"part": "slider", "label": label, "name": "n", "min": 0, "max": 99, "step": 1, "value": value});
        let send = |label: &str| json!({"part": "button", "label": label, "command": {"type": "dev_gold", "n": "$n"}});
        let group = |title: &str, parts: Value| json!({"part": "group", "title": title, "open": true, "parts": parts});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [group("드론", json!([slider("드론 수", 10), send("드론 소환")])), group("브루트", json!([slider("브루트 수", 2), send("브루트 소환")]))]}]));
        assert_eq!((w.says("드론 수").len(), w.says("브루트 수")), (0, vec!["같은 name의 부품이 앞에 있습니다: \"n\" (명령에는 앞의 것이 들어갑니다)"]));
        w.press("드론 소환");
        w.ticks(1);
        assert_eq!(w.state("gold"), 10, "what stands over the button");
    }

    #[test]
    fn what_a_script_sets_between_two_steps_goes_where_a_hand_would_put_it() {
        let slider = |label: &str, step: Value| json!({"part": "slider", "label": label, "min": 0, "max": 100, "step": step, "command": {"type": "look", "at": "$value"}});
        let mut w = Win::new(json!([{"name": "t", "parts": [slider("열씩", json!(10)), slider("온수", Value::Null)]}]));
        for (part, value, want) in [("열씩", json!(37), 40), ("온수", json!(2.5), 3)] {
            set(&mut w, "t", part, value);
            w.ticks(1);
            let sent = w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].as_array().unwrap().last().unwrap()["cmd"]["at"].clone();
            assert_eq!((&w.part(part)["value"], sent), (&json!(want), json!(want)));
        }
    }

    /// What the parts sent as "at" or "n", as the recording has it.
    fn sent(w: &mut Win) -> Vec<Value> {
        w.ticks(1);
        w.app.play.s.make_report("x", "r001", "b").unwrap()["input_history"].as_array().unwrap().iter()
            .map(|r| r["cmd"].get("at").or(r["cmd"].get("n")).unwrap().clone()).collect()
    }

    /// Where the number of a slider stands: at the end of its line.
    fn number(w: &Win, label: &str) -> Pos2 {
        rect(&w.part(label)["rect"]).right_center() - Vec2::new(14.0, 0.0)
    }

    #[test]
    fn a_number_typed_into_a_slider_is_set_once_when_it_is_written() {
        for (min, max, step, typed, want) in [(0.0, 100.0, json!(5), "25", json!(25)), (100.0, 5000.0, json!(100), "2500", json!(2500)), (0.0, 60.0, json!(10), "34", json!(30)),
                                             (0.0, 100.0, json!(1), "250", json!(100)), (-5.0, 5.0, json!(0.5), "−1.5", json!(-1.5)), (0.0, 1.0, Value::Null, " 0.123456 ", json!(0.123456))] {
            let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "slider", "label": "수", "name": "n", "min": min, "max": max, "step": step, "command": {"type": "play", "slot": 0, "at": "$value"}},
                                                                {"part": "text", "text": "글"}]}]));
            // (`look` of the shop takes whole numbers alone: `play` takes the rest of its line as it is)
            let at = number(&w, "수");
            w.click(at);
            typed.chars().for_each(|c| w.type_in(&c.to_string()));
            assert_eq!(sent(&mut w), [json!(0); 0], "{typed}: not before it is written");
            w.key(Key::Enter);
            assert_eq!((sent(&mut w), &w.part("수")["value"]), (vec![want.clone()], &want), "{typed}");
            assert_eq!(sent(&mut w), [want], "{typed}: once");
        }
    }

    #[test]
    fn a_number_being_typed_stays_as_it_is_when_the_games_changes() {
        let gold = json!({"part": "slider", "label": "금", "min": 0, "max": 900, "step": 1, "shows": "gold", "command": {"type": "dev_gold", "n": "$value"}});
        // the shop's gold is 5, then 6, while a number is typed key by key; `leave`: how the writing ends
        let write = |typed: &[&str], leave: &dyn Fn(&mut Win)| {
            let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [gold, {"part": "text", "text": "글"}]}]));
            let at = number(&w, "금");
            w.click(at);
            for (n, key) in typed.iter().enumerate() {
                w.type_in(key);
                if n == 0 {
                    w.app.play.s.dispatch(json!({"type": "sell", "slot": 0})).unwrap();
                }
                w.ticks(1);
            }
            assert_eq!((w.state("gold"), &w.part("금")["value"]), (&json!(6), &json!(6)), "nothing is set yet, and the knob is where the game's is");
            leave(&mut w);
            w.ticks(1);
            let gold = w.state("gold").clone();
            assert_eq!((w.part("금")["value"].clone(), w.says("금").len()), (gold.clone(), (typed == ["x"]) as usize));
            gold
        };
        let enter = |w: &mut Win| w.key(Key::Enter);
        let elsewhere = |w: &mut Win| w.click(Pos2::new(5.0, 400.0));
        let window = |w: &mut Win| {
            w.focused = false;
            w.frame(Vec::new());
            w.frame(Vec::new());
        };
        for leave in [&enter as &dyn Fn(&mut Win), &elsewhere, &window] {
            assert_eq!(write(&["3", "0", "0"], leave), 300);
            assert_eq!(write(&["5"], leave), 5, "the number that stood there, written again: it is what is wanted");
            assert_eq!(write(&["x"], leave), 6, "no number");
        }
        assert_eq!(write(&["3", "0"], &|w| w.key(Key::Escape)), 6, "thought better of");
        // the box only clicked, the game's goes on
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [gold]}]));
        let at = number(&w, "금");
        w.click(at);
        w.app.play.s.dispatch(json!({"type": "sell", "slot": 0})).unwrap();
        w.ticks(1);
        w.key(Key::Enter);
        w.ticks(1);
        assert_eq!(w.state("gold"), 6);
        // ... and by the arrow keys from what stood there, a step a press
        w.click(at);
        w.key(Key::ArrowUp);
        w.key(Key::ArrowUp);
        w.ticks(1);
        assert_eq!(w.state("gold"), 8);
    }

    #[test]
    fn a_slider_stays_in_its_line_however_long_a_number_is_written() {
        for wide in [240.0, 300.0, 420.0] {
            let slider = |label: &str, max: f64, now: f64| json!({"part": "slider", "label": label, "name": label, "min": 0, "max": max, "value": now});
            let mut w = Win::new(json!([{"name": "t", "parts": [slider("a", 9.0, 0.0), slider("b", 5000.0, 1234.5678), slider("c", 1.0, 0.1), {"part": "row", "parts": [slider("d", 60.0, 5.0), {"part": "text", "text": "글"}]}]}]));
            w.wide = wide;
            w.frame(Vec::new());
            w.frame(Vec::new());
            let end = |w: &Win| rect(&w.tab["area"]).right() + 0.5;
            for (label, max) in [("a", 9.0), ("b", 5000.0), ("c", 1.0), ("d", 60.0)] {
                let was = rect(&w.part(label)["rect"]);
                assert!(was.right() <= end(&w), "{label} at {wide}: {was:?}");
                let at = number(&w, label);
                w.click(at);
                for key in ["1", ".", "2", "3", "4", "5", "6", "7", "8", "9", "1", "2", "3"] {
                    w.type_in(key);
                    assert_eq!(rect(&w.part(label)["rect"]), was, "{label} at {wide} after {key:?}");
                }
                w.key(Key::Enter);
                assert_eq!(w.part(label)["value"].as_f64().unwrap(), f64::min(1.234567891, max), "{label}: all of it was read");
                assert_eq!(rect(&w.part(label)["rect"]), was);
            }
        }
    }

    #[test]
    fn a_slider_of_small_numbers_stays_in_the_narrowest_tab() {
        for (min, max, step, now) in [(0.0, 1.0, None, 0.123456), (0.0, 0.01, Some(0.0005), 0.0025), (0.0, 0.01, None, 0.00123), (0.0, 0.001, None, 0.00012345), (-0.001, 0.001, None, -0.00012345), (-1e-6, 1e-6, None, 1.2345e-7)] {
            let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "slider", "label": "값", "name": "n", "min": min, "max": max, "step": step, "value": now}]}]));
            w.wide = 220.0; // (what a window of its own leaves at its smallest)
            w.frame(Vec::new());
            w.frame(Vec::new());
            let (part, area) = (rect(&w.part("값")["rect"]), rect(&w.tab["area"]));
            let (text, at) = w.words().pop().unwrap();
            assert!(part.right() <= area.right() + 0.5 && at.right() <= area.right(), "{min}..{max}: {part:?}, {text:?} at {at:?} in {area:?}");
            assert!(text.parse::<f64>().is_ok_and(|x| (x - now).abs() <= (max - min) / 100.0), "{text:?} for {now}");
        }
    }

    #[test]
    fn a_number_on_steps_is_shown_as_the_game_gets_it() {
        for (min, max, step, typed, shown) in [(0.0, 100.0, json!(0.001), "12.345", "12.345"), (0.0, 100.0, json!(0.001), "7", "7"), (0.0, 1.0, json!(0.1), "0.3", "0.3"), (0.0, 0.3, json!(0.1), "0.3", "0.3"), (0.0, 1.0, json!(0.25), "0.5", "0.50"),
                                               (0.05, 1.0, json!(0.1), "0.25", "0.25"), (0.0, 100.0, json!(2.5), "7.5", "7.5"), (0.0, 1.0, json!(1.0 / 3.0), "0.4", "0.3333"), (0.0, 100.0, Value::Null, "12.3456", "12.35")] {
            let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "slider", "label": "수", "name": "n", "min": min, "max": max, "step": step, "command": {"type": "play", "slot": 0, "at": "$value"}}]}]));
            let at = number(&w, "수");
            w.click(at);
            w.type_in(typed);
            w.key(Key::Enter);
            assert_eq!(w.words().pop().unwrap().0, shown, "{typed} by {step}");
        }
    }

    #[test]
    fn a_number_is_written_before_what_is_pressed_next_is_done() {
        let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "button", "label": "보기", "command": {"type": "look", "at": -1}},
                                                            {"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "command": {"type": "look", "at": "$value"}}]}]));
        let (at, button) = (number(&w, "수"), rect(&w.part("보기")["rect"]).center());
        w.click(at);
        w.type_in("42");
        // (the button stands over the slider, and is drawn before it)
        w.click(button);
        assert_eq!(sent(&mut w), [42, -1]);
        // a press in the box itself puts the cursor there (before the 7): it is written on
        w.click(at);
        w.type_in("7");
        w.click(at - Vec2::new(12.0, 0.0));
        w.type_in("5");
        assert_eq!(sent(&mut w).len(), 2);
        w.key(Key::Enter);
        assert_eq!(sent(&mut w)[2..], [57]);
    }

    #[test]
    fn what_is_written_for_a_number_and_is_none_is_said() {
        let slider = |label: &str| json!({"part": "slider", "label": label, "min": 0, "max": 9000, "step": 1, "value": 7, "command": {"type": "look", "at": "$value"}});
        let mut w = Win::new(json!([{"name": "t", "parts": [slider("a"), slider("b")]}]));
        for text in ["abc", "nan", "1,5"] {
            let at = number(&w, "a");
            w.click(at);
            assert_eq!(w.says("a"), [""; 0]);
            w.type_in(text);
            w.key(Key::Enter);
            assert_eq!((w.says("a"), w.says("b").len(), &w.part("a")["value"]), (vec![format!("수가 아니라서 넣지 않았습니다: {text}").as_str()], 0, &json!(7)));
            assert_eq!(sent(&mut w), [json!(0); 0]);
        }
        // until something else is set, wherever that is
        w.app.tool_script(&json!({"tab": "t", "part": "b", "value": 3}));
        w.frame(Vec::new());
        assert_eq!((w.says("a").len(), sent(&mut w)), (0, vec![json!(3)]));
        // nothing written is nothing wrong
        let at = number(&w, "a");
        w.click(at);
        w.key(Key::Delete);
        w.key(Key::Enter);
        assert_eq!((w.says("a").len(), sent(&mut w).len()), (0, 1));
    }

    #[test]
    fn a_field_sends_with_enter_or_its_button_alone() {
        let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "input", "label": "값", "number": true, "command": {"type": "buy", "price": "$value"}}, {"part": "text", "text": "글"}]}]));
        let waits = |w: &Win| w.app.play.s.queue().next.len();
        let (field, send) = (w.place("값", "").center(), w.place("값", "보내기").center());
        assert_eq!(w.says("값"), [""; 0], "one nobody touched is not wrong");
        // left: what is written stays, and nothing is sent
        w.click(field);
        w.type_in("2");
        w.click(Pos2::new(5.0, 400.0));
        assert_eq!((waits(&w), &w.part("값")["value"]), (0, &json!("2")));
        w.click(field);
        w.key(Key::Enter);
        w.ticks(1);
        assert_eq!(w.state("gold"), 3);
        // played on from before it was sent: what is written is the user's still
        w.app.look(w.app.play.s.tick() - 1);
        w.app.play_from_look();
        w.frame(Vec::new());
        assert_eq!((w.state("gold"), &w.part("값")["value"]), (&json!(5), &json!("2")));
        for gold in [3, 1] {
            w.click(send);
            w.ticks(1);
            assert_eq!(w.state("gold"), gold);
        }
        // refused: said until something else is written there
        w.click(send);
        assert_eq!((waits(&w), w.says("값")), (0, vec!["보내지 못했습니다: only 1 gold is left"]));
        w.click(field);
        w.type_in("0");
        assert_eq!(w.says("값"), [""; 0]);
    }

    #[test]
    fn a_table_says_how_many_there_are_of_those_it_shows() {
        let many = |kind: &str, n: i64| (0..n).map(|i| json!({"kind": kind, "hp": i})).collect::<Vec<_>>();
        let mut all = [many("coin", 25), many("crate", 3), many("star", 40)].concat();
        all.push(json!({"kind": "crate", "hp": 9, "alive": false}));
        let table = |more: Value| {
            let mut t = json!({"part": "table", "columns": ["id", "kind", "hp"]});
            t.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            t
        };
        let mut w = Win::on::<Stage>(json!({"entities": all}), json!([{"name": "t", "parts": []}]));
        w.ticks(1); // (the state of a tick comes without those of which there may be many)
        for (more, rows, said) in [
            (json!({"kind": "coin"}), 20, "coin 25개 가운데 20개"),
            (json!({"kind": "coin", "limit": 4}), 4, "coin 25개 가운데 4개"),
            (json!({"kind": "coin", "limit": 100}), 25, "coin 25개"),
            (json!({"kind": "coin", "if": "hp > 19"}), 5, "coin 5개"),
            (json!({"kind": "crate"}), 3, "crate 3개"), // (the dead one is not among them)
            (json!({"kind": "boss"}), 0, "boss 0개"),
            (json!({"kind": "star"}), 0, "star 40개 (수가 많은 종류라 줄로 보이지 않습니다)"),
            (json!({}), 20, "엔티티 28개 가운데 20개 · 그 밖에 40개 (수가 많은 종류라 줄로 보이지 않습니다)"),
        ] {
            w.write(json!([{"name": "t", "parts": [table(more.clone())]}]));
            let part = &w.tab["parts"][0];
            assert_eq!((part["rows"].as_array().unwrap().len(), &part["value"]), (rows, &json!(said)), "{more}");
        }
    }

    #[test]
    fn what_look_json_says_of_a_control_is_in_it() {
        let level = json!({"entities": [{"kind": "hero", "hp": 1}, {"kind": "crate", "hp": 3}]});
        let set = |v: Value| json!({"type": "set", "what": "got", "to": v});
        let mut w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [
            {"part": "select", "label": "종류", "name": "kind", "choices": ["a", "b", "c"], "value": "b"},
            {"part": "switch", "label": "켬", "name": "on", "value": true},
            {"part": "input", "label": "글", "name": "text", "value": "처음"},
            {"part": "select", "label": "상자의 hp", "name": "hp", "choices": [1, 2, 3], "shows": "hp", "of": "crate"},
            {"part": "slider", "label": "안쪽", "min": 0, "max": 9, "step": 1, "command": set(json!({"list": [0, "$value"], "deep": {"er": "$value"}, "kind": "$kind"}))},
            {"part": "button", "label": "단추", "note": "단추의 설명", "command": set(json!([3, "$on", "$text", "$hidden"]))},
            {"part": "slider", "label": "막대", "note": "막대의 설명", "name": "n", "min": 0, "max": 9},
            {"part": "slider", "label": "숨은 것", "if": "hp > 100", "name": "hidden", "min": 0, "max": 9, "step": 1, "value": 7}]}]));
        assert_eq!(["종류", "켬", "글", "상자의 hp"].map(|l| w.part(l)["value"].clone()), [json!("b"), json!(true), json!("처음"), json!(3)]);
        w.app.tool_script(&json!({"tab": "t", "part": "안쪽", "value": 4}));
        w.ticks(1);
        assert_eq!(w.state("got"), &json!({"list": [0, 4], "deep": {"er": 4}, "kind": "b"}));
        // (one that does not show has its value by its name still)
        w.press("단추");
        w.ticks(1);
        assert_eq!(w.state("got"), &json!([3, true, "처음", 7]));
        for (label, note) in [("단추", "단추의 설명"), ("막대", "막대의 설명")] {
            let r = rect(&w.part(label)["rect"]);
            w.mouse(Pos2::new(r.left() + 12.0, r.center().y), None);
            let seen = (0..90).any(|_| {
                w.frame(Vec::new());
                w.words().iter().any(|t| t.0 == note)
            });
            assert!(seen, "{note}");
        }
    }

    #[test]
    fn a_tab_that_cannot_be_read_or_has_nothing_in_it_says_so() {
        let mut w = Win::new(json!([{"name": "깨짐", "parts": 3}, {"name": "빔", "parts": []}, {"name": "좋음", "parts": [{"part": "text", "text": "글"}]}]));
        w.word("이 탭을 읽지 못했습니다: parts: 부품의 목록이 있어야 합니다");
        assert_eq!(w.app.tool_tab_names().iter().map(|t| t.1).collect::<Vec<_>>(), [true, false, false]);
        w.app.look_tab = 1;
        w.frame(Vec::new());
        w.word("이 탭에는 아직 부품이 없습니다");
    }

    #[test]
    fn a_dim_line_is_dimmer() {
        let text = |t: &str, more: Value| {
            let mut p = json!({"part": "text", "text": t});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        let w = Win::new(json!([{"name": "t", "parts": [text("가", json!({})), text("나", json!({"dim": true})), text("다", json!({"dim": false}))]}]));
        assert_eq!(["가", "나", "다"].map(|t| w.colour(w.word(t))), [MUTED, FAINT, MUTED]);
    }

    #[test]
    fn a_play_that_is_played_as_it_was_recorded_hears_no_hand() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [buy("사기"), map()]}]));
        w.app.play.script = Some(Default::default());
        w.press("사기");
        let at = rect(&w.tab["parts"][1]["rect"]).center();
        w.click(at);
        assert_eq!((sent(&mut w), w.state("gold")), (Vec::new(), &json!(5)));
    }

    #[test]
    fn how_full_a_bar_is_and_what_is_chosen_can_be_seen() {
        let level = json!({"half": 5, "over": 30, "entities": [{"kind": "hero"}, {"kind": "coin"}]});
        let bar = |value: &str| json!({"part": "bar", "label": value, "value": value, "max": 10, "text": " "});
        let mut w = Win::on::<Stage>(level, json!([{"name": "t", "parts": [bar("half"), bar("over"), bar("none"), {"part": "select", "label": "종류", "name": "k", "choices": ["가", "나"]},
            {"part": "table", "columns": ["id"]}, buy("a"), buy("b")]}]));
        // the part of a bar's rail that is filled
        let filled = |w: &Win, label: &str| {
            let of: Vec<(f32, Color32)> = w.boxes().iter().filter(|b| rect(&w.part(label)["rect"]).contains_rect(b.0)).map(|b| (b.0.width(), b.1)).collect();
            let wide = |c: Color32| of.iter().find(|b| b.1 == c).map(|b| b.0);
            wide(BLUE.gamma_multiply(0.7)).map(|x| x / wide(LINE_SOFT).unwrap())
        };
        assert_eq!(["half", "over", "none"].map(|l| filled(&w, l)), [Some(0.5), Some(1.0), None]);
        let of_choice = |w: &Win, what: &str| {
            let at = w.place("종류", what);
            w.boxes().iter().find(|b| (b.0.center() - at.center()).length() < 1.0).unwrap().1
        };
        assert_eq!(["가", "나"].map(|c| of_choice(&w, c)), [CHIP, LINE_SOFT]);
        let at = w.place("종류", "나").center();
        w.click(at);
        w.mouse(Pos2::new(400.0, 450.0), None);
        assert_eq!(["가", "나"].map(|c| of_choice(&w, c)), [LINE_SOFT, CHIP]);
        // the chosen row's words are bright
        let row = |w: &Win, n: usize| rect(&w.tab["parts"][4]["places"][n][1]).center();
        let colours = |w: &Win| [0, 1].map(|n| w.colour(row(w, n)));
        assert_eq!(colours(&w), [MUTED; 2]);
        w.app.selected = Some(2);
        w.app.tool.state = true;
        w.frame(Vec::new());
        assert_eq!(colours(&w), [MUTED, TEXT]);
        // (and choosing one is choosing it in the entity list, too, which may have stood on the game's own state)
        let first = row(&w, 0);
        w.click(first);
        assert_eq!((w.app.selected, w.app.tool.state), (Some(1), false));
        // buttons that follow one another belong together
        let (a, b) = (rect(&w.part("a")["rect"]), rect(&w.part("b")["rect"]));
        assert!((b.left() - a.right() - 4.0).abs() < 1.0, "{a:?} {b:?}");
    }

    fn button(at: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }
    }

    /// The wheel is turned (up is more than 0), and all that comes of it goes by.
    fn turn(w: &mut Win, notches: f32) {
        w.frame(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, notches), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown }]);
        (0..40).for_each(|_| w.frame(Vec::new()));
    }

    fn map() -> Value {
        json!({"part": "screen", "name": "map", "size": [320, 100]})
    }

    #[test]
    fn a_tap_of_a_touchpad_does_what_a_click_does() {
        let look = |at: Value| json!({"type": "look", "at": at});
        let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "button", "label": "보기", "command": look(json!(-1))}, {"part": "switch", "label": "켬", "name": "s"},
                                                            {"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "command": look(json!("$value"))}]}]));
        let on = rect(&w.part("켬")["rect"]).right_center() - Vec2::new(8.0, 0.0);
        w.tap(on);
        assert_eq!(w.part("켬")["value"], true);
        // the knob goes where the rail is tapped
        let rail = rect(&w.part("수")["rect"]).left_center() + Vec2::new(LABEL_W + 8.0 + 50.0, 0.0);
        w.tap(rail);
        let there = w.part("수")["value"].as_i64().unwrap();
        assert!((30..70).contains(&there), "{there}");
        // a number is written before what is tapped next is done
        let at = number(&w, "수");
        w.click(at);
        w.type_in("42");
        let press = rect(&w.part("보기")["rect"]).center();
        w.tap(press);
        assert_eq!(sent(&mut w), [there, 42, -1]);
        // tapped twice is pressed twice
        w.frame([true, false, true, false].map(|down| button(press, egui::PointerButton::Primary, down)).into());
        (0..6).for_each(|_| w.frame(Vec::new()));
        assert_eq!(sent(&mut w)[3..], [-1, -1]);
    }

    #[test]
    fn a_tool_screen_is_pressed_in_its_own_units_and_drawn_anew_with_each_moment() {
        let screen = |size: Value| json!({"part": "screen", "name": "map", "size": size});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [screen(json!([100, 40])), {"part": "row", "parts": [screen(json!([90, 40])), buy("a")]}]}]));
        // as wide as the tab; in a row as large as it says
        let of = |w: &Win, id: &str| rect(&w.tab["parts"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap()["rect"]);
        let (alone, beside) = (of(&w, "t/screen map"), of(&w, "t/screen map (2)"));
        assert!((alone.width() - rect(&w.tab["area"]).width()).abs() < 12.0 && (beside.width() - 90.0).abs() < 1.0, "{alone:?} {beside:?}");
        let k = alone.width() / 100.0;
        w.click(alone.min + Vec2::new(50.0, 20.0) * k);
        assert_eq!(sent(&mut w), [50020]);
        // (a white box as wide as there is gold)
        let wide = |w: &Win| w.boxes().into_iter().find(|b| b.1 == Color32::WHITE && alone.contains_rect(b.0)).unwrap().0.width() / k;
        assert!((wide(&w) - 5.0).abs() < 0.1, "{}", wide(&w));
        w.app.play.s.dispatch(json!({"type": "dev_gold", "n": 50})).unwrap();
        w.ticks(1);
        assert!((wide(&w) - 50.0).abs() < 0.1);
    }

    #[test]
    fn a_press_on_a_tool_screen_may_mean_several_commands_and_is_let_go_anywhere() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [{"part": "screen", "name": "drags", "size": [320, 100]}, {"part": "text", "text": "글"}]}]));
        let (on, off) = (rect(&w.tab["parts"][0]["rect"]).center(), Pos2::new(200.0, 440.0));
        w.mouse(on, None);
        w.mouse(on, Some(true));
        w.mouse(off, None);
        w.mouse(off, Some(false));
        assert_eq!(sent(&mut w), [1, 2, 3, 4]);
    }

    #[test]
    fn what_is_wrong_with_a_tool_screen_is_said_under_it() {
        let screen = |name: &str| json!({"part": "screen", "name": name, "size": [100, 40]});
        let tabs = json!([{"name": "t", "parts": [screen("broken"), screen("odd"), screen("deaf"), screen("shaded")]}]);
        let mut w = Win::over::<Rebuilt>(tabs.clone());
        w.tall = 900.0;
        w.frame(Vec::new());
        w.frame(Vec::new());
        let said = |w: &Win, what: &str| w.words().iter().filter(|t| t.0.starts_with(what)).count();
        assert_eq!((said(&w, "이 화면을 그리지 못했습니다"), said(&w, "수가 없거나 너무 커서 그리지 않은 것: text")), (1, 1), "{:?}", w.words());
        assert_eq!(said(&w, "도구 화면에서는 셰이더"), 1);
        let at = rect(&w.tab["parts"][2]["rect"]).center();
        w.click(at);
        assert!(w.tab["parts"][2]["says"][0].as_str().is_some_and(|s| s.starts_with("보내지 못했습니다")), "{}", w.tab);
        // rules that draw none of it: nothing of the old pictures is left at once
        w.app.new_rules(Box::new(InProc::<super::super::testing::Shop>::new()), None).unwrap();
        w.frame(Vec::new());
        assert_eq!((said(&w, "이 화면을 그리지 못했습니다"), said(&w, "수가 없거나")), (0, 0), "{:?}", w.words());
        assert!(!w.boxes().iter().any(|b| b.1 == Color32::WHITE));
    }

    #[test]
    fn what_is_written_in_a_field_is_not_the_screens_the_mouse_is_over() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [{"part": "input", "label": "이름", "name": "who"}, map()]}]));
        let key = |w: &mut Win, key: Key, text: &str| {
            for pressed in [true, false] {
                let mut events = vec![egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Default::default() }];
                events.extend((pressed && !text.is_empty()).then(|| egui::Event::Text(text.into())));
                w.frame(events);
            }
        };
        let (field, over) = (w.place("이름", "").center(), rect(&w.tab["parts"][1]["rect"]).center());
        for end in [Key::Enter, Key::Escape] {
            (0..40).for_each(|_| w.frame(Vec::new())); // (or it is a double click, which chooses the word)
            w.click(field);
            w.mouse(over, None);
            key(&mut w, Key::X, "x");
            key(&mut w, end, "");
            assert_eq!(sent(&mut w), [json!(0); 0], "{end:?} is the field's too");
        }
        assert_eq!(w.part("이름")["value"], "xx");
        key(&mut w, Key::X, "x");
        assert_eq!(sent(&mut w), [b'X']);
    }

    #[test]
    fn looking_back_a_screen_says_it_sends_nothing_only_where_it_would_have() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [map()]}]));
        let says = |w: &Win| w.tab["parts"][0]["says"].as_array().unwrap().len();
        w.ticks(30);
        w.app.look(10);
        let at = rect(&w.tab["parts"][0]["rect"]).center();
        w.mouse(at, None);
        turn(&mut w, 1.0); // (its code does nothing with that)
        w.key(Key::X); // (the keys are the timeline's now)
        assert_eq!((says(&w), w.app.selected), (0, None));
        // somebody of that moment can be chosen
        w.frame(vec![button(at, egui::PointerButton::Secondary, true)]);
        w.frame(vec![button(at, egui::PointerButton::Secondary, false)]);
        w.frame(Vec::new());
        assert_eq!((says(&w), w.app.selected), (0, Some(1)));
        w.click(at);
        assert_eq!(w.tab["parts"][0]["says"], json!(["되감아 보는 중에는 보낼 수 없습니다 (Esc로 지금으로)"]));
        w.app.look_end();
        assert_eq!(sent(&mut w), [json!(0); 0]);
        assert_eq!(says(&w), 0);
    }

    #[test]
    fn a_wheel_the_screens_code_takes_does_not_move_the_tab() {
        let text = |lines: usize| json!({"part": "text", "text": "글\n".repeat(lines)});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [text(8), map(), text(60)]}]));
        let top = |w: &Win| rect(&w.tab["parts"][1]["rect"]).top();
        let first = top(&w);
        w.mouse(Pos2::new(40.0, 20.0), None);
        turn(&mut w, -1.0);
        let moved = top(&w);
        assert!(moved < first, "over the text the tab moves");
        let at = rect(&w.tab["parts"][1]["rect"]).center();
        w.mouse(at, None);
        turn(&mut w, -1.0);
        assert_eq!((top(&w), sent(&mut w)), (moved, vec![json!(-1)]));
        turn(&mut w, 1.0); // (nothing to its code)
        assert_eq!((top(&w), sent(&mut w).len()), (first, 1));
    }

    #[test]
    fn a_table_keeps_clear_of_what_stands_beside_it_from_the_first_frame() {
        for n in 1..=6 {
            let columns = &["id", "kind", "key", "alive", "id", "kind"][..n];
            let mut w = Win::new(json!([{"name": "t", "parts": []}]));
            w.wide = 700.0;
            w.write(json!([{"name": "t", "parts": [{"part": "row", "parts": [{"part": "table", "columns": columns}, buy("1")]}]}]));
            let all = stand(&w, &["1"]);
            let table = rect(&w.tab["parts"][0]["rect"]);
            assert!(table.right() < all[0].left(), "{n}: {table:?} {all:?}");
        }
    }

    #[test]
    fn what_was_pressed_in_a_tab_gives_the_keyboard_back_to_the_game() {
        let name = |part: &str, more: Value| {
            let mut p = json!({"part": part, "label": part, "name": part});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [buy("1"), name("switch", json!({})), name("select", json!({"choices": ["가", "나"]})), name("slider", json!({"min": 0, "max": 9})),
            name("input", json!({})), {"part": "table", "columns": ["id"]}, map(), {"part": "group", "title": "더", "parts": []}]}]));
        w.tall = 700.0;
        w.frame(Vec::new());
        let given = |w: &mut Win| std::mem::take(&mut w.app.refocus_game);
        let (button, on, choice) = (rect(&w.part("1")["rect"]).center(), rect(&w.part("switch")["rect"]).right_center() - Vec2::new(8.0, 0.0), w.place("select", "나").center());
        let (field, row) = (w.place("input", "").center(), rect(&w.tab["parts"][5]["places"][0][1]).center());
        for at in [button, on, choice, row] {
            w.click(at);
            assert!(given(&mut w), "{at:?}");
        }
        // a slider once it is let go of, a number and a text once they are written
        let rail = rect(&w.part("slider")["rect"]).left_center() + Vec2::new(LABEL_W + 20.0, 0.0);
        w.mouse(rail, None);
        w.mouse(rail, Some(true));
        w.mouse(rail + Vec2::new(60.0, 0.0), None);
        assert!(!given(&mut w));
        w.mouse(rail + Vec2::new(60.0, 0.0), Some(false));
        assert!(given(&mut w));
        for at in [number(&w, "slider"), field] {
            w.click(at);
            w.type_in("3");
            assert!(!given(&mut w));
            w.key(Key::Enter);
            assert!(given(&mut w));
        }
        // (a field pressed while a number is written has the keyboard; a screen's code may want the keys)
        let (at, over) = (number(&w, "slider"), rect(&w.tab["parts"][6]["rect"]).center());
        w.click(at);
        w.type_in("5");
        w.click(field);
        w.type_in("5");
        assert_eq!((&w.part("slider")["value"], &w.part("input")["value"]), (&json!(5), &json!("35")));
        w.click(over);
        assert!(!given(&mut w));
    }

    #[test]
    fn a_number_half_typed_is_written_when_the_window_is_left() {
        let mut w = Win::new(json!([{"name": "t", "parts": [{"part": "slider", "label": "수", "min": 0, "max": 100, "step": 1, "command": {"type": "play", "slot": 0, "at": "$value"}}]}]));
        let at = number(&w, "수");
        w.click(at);
        w.type_in("42");
        // (the game's window is clicked, to see what it does)
        w.focused = false;
        w.frame(Vec::new());
        w.frame(Vec::new());
        assert_eq!((sent(&mut w), &w.part("수")["value"]), (vec![json!(42)], &json!(42)));
        w.focused = true;
        w.type_in("7");
        assert_eq!((sent(&mut w), &w.part("수")["value"]), (vec![json!(42)], &json!(42)), "nobody types in it any more");
    }

    #[test]
    fn a_slider_shows_the_value_there_is_and_changes_none_that_is_only_looked_at() {
        let gold = |max: i64| json!({"part": "slider", "label": "금", "min": 0, "max": max, "step": 1, "shows": "gold", "command": {"type": "dev_gold", "n": "$value"}});
        let named = json!({"part": "button", "label": "그대로", "command": {"type": "play", "slot": 0, "at": "$n"}});
        let weight = json!({"part": "slider", "label": "무게", "name": "n", "min": 0, "max": 1, "shows": "weight", "command": {"type": "tune", "key": "weight", "value": "$value", "at": "$value"}});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [gold(3), weight, named, {"part": "text", "text": "글"}]}]));
        let (rail, end) = (number(&w, "금"), rect(&w.part("금")["rect"]).left_center() + Vec2::new(LABEL_W + 8.0 + 99.0, 0.0));
        assert_eq!(w.part("금")["value"], 5, "the shop's 5, and not the 3 the slider ends at");
        // its number is clicked and left, with the mouse and with Enter: nothing was written
        for _ in 0..2 {
            w.click(rail);
            w.key(Key::Enter);
            w.click(rail);
            w.click(Pos2::new(5.0, 400.0));
        }
        assert_eq!((sent(&mut w), w.state("gold")), (vec![], &json!(5)));
        // ... or the number that stands there is written once more. Another one is set, the end too
        w.click(rail);
        w.type_in("5");
        w.key(Key::Enter);
        assert_eq!(sent(&mut w), [json!(0); 0]);
        w.click(rail);
        w.type_in("3");
        w.key(Key::Enter);
        assert_eq!((sent(&mut w), w.state("gold"), &w.part("금")["value"]), (vec![json!(3)], &json!(3), &json!(3)));
        // the end of the rail is a place like any other, also when the value is past it
        w.app.tool_script(&json!({"tab": "t", "part": "금", "value": 0}));
        w.write(json!([{"name": "t", "parts": [gold(9)]}]));
        set(&mut w, "t", "금", json!(9));
        w.ticks(1);
        w.write(json!([{"name": "t", "parts": [gold(3)]}]));
        assert_eq!(w.part("금")["value"], 9);
        w.click(end);
        w.ticks(1);
        assert_eq!((w.state("gold"), &w.part("금")["value"]), (&json!(3), &json!(3)));
    }

    #[test]
    fn a_long_number_is_not_cut_by_looking_at_it_and_goes_out_as_it_is() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [
            {"part": "slider", "label": "무게", "name": "n", "min": 0, "max": 9, "shows": "weight", "command": {"type": "tune", "key": "weight", "value": "$value", "at": "$value"}},
            {"part": "button", "label": "그대로", "command": {"type": "play", "slot": 0, "at": "$n"}}]}]));
        w.app.play.s.dispatch(json!({"type": "tune", "key": "weight", "value": 1.123456789})).unwrap();
        w.ticks(1);
        assert_eq!(w.part("무게")["value"], 1.623456789);
        let at = number(&w, "무게");
        w.click(at);
        w.key(Key::Enter);
        w.press("그대로");
        w.ticks(1);
        let rep = w.app.play.s.make_report("x", "r001", "b").unwrap();
        let sent: Vec<&Value> = rep["input_history"].as_array().unwrap().iter().map(|r| &r["cmd"]).collect();
        assert_eq!((sent.len(), &sent[1]["at"]), (2, &json!(1.623456789)), "{sent:?}");
    }

    #[test]
    fn a_slider_that_cannot_move_says_why() {
        let slider = |min: f64, max: f64, step: Value| json!({"part": "slider", "label": "s", "min": min, "max": max, "step": step, "command": {"type": "dev_gold", "n": "$value"}});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [slider(0.1, 0.9, Value::Null)]}]));
        assert_eq!(w.says("s"), ["min과 max 사이에 정수가 없습니다 (규칙의 명령이 정수만 받습니다)"]);
        w.write(json!([{"name": "t", "parts": [slider(0.1, 1.9, Value::Null)]}]));
        assert_eq!((w.says("s").len(), &w.part("s")["value"]), (0, &json!(1)));
        w.write(json!([{"name": "t", "parts": [slider(0.0, 0.5, json!(1))]}]));
        assert!(w.tab["parts"][0]["value"].as_str().unwrap().contains("step이 min과 max 사이보다 커서"), "{}", w.tab);
    }

    #[test]
    fn a_group_opens_and_closes_as_look_json_says_anew() {
        let group = |open: bool| json!([{"name": "t", "parts": [{"part": "group", "title": "더", "open": open, "parts": [buy("사기")]}]}]);
        let mut w = Win::new(group(false));
        let open = |w: &Win| w.tab["parts"].as_array().unwrap().last().unwrap()["value"] == json!(true);
        let settled = |w: &mut Win| (0..40).for_each(|_| w.frame(Vec::new())); // (it opens slowly)
        assert!(!open(&w));
        w.write(group(true));
        settled(&mut w);
        assert!(open(&w));
        // a hand closed it: so it stays while look.json is written for something else
        let title = rect(&w.tab["parts"].as_array().unwrap().last().unwrap()["rect"]).left_top() + Vec2::new(20.0, 8.0);
        w.click(title);
        settled(&mut w);
        assert!(!open(&w));
        w.write(group(true));
        assert!(!open(&w));
    }

    #[test]
    fn the_pause_of_the_game_is_one_whoever_begins_it() {
        let mut w = Win::new(json!([{"name": "t", "parts": [pause("멈추기", true), pause("잇기", false), buy("사기")]}]));
        let paused = |w: &Win| w.state("paused") == &json!(true);
        w.press("멈추기");
        w.ticks(1);
        assert!(paused(&w));
        // what ends it does not wait for its end
        w.press("사기");
        w.press("잇기");
        assert!(w.says("잇기").is_empty());
        w.ticks(1);
        assert_eq!((paused(&w), w.state("gold")), (false, &json!(4)), "and what waited for that goes in");
        // the key turns round what is so, whoever began it
        w.press("멈추기");
        w.ticks(1);
        w.app.pause_key();
        w.ticks(1);
        assert!(!paused(&w));
        w.app.pause_key();
        w.ticks(1);
        assert!(paused(&w));
        w.press("잇기");
        w.ticks(1);
        w.app.pause_key();
        w.ticks(1);
        assert!(paused(&w));
    }

    #[test]
    fn what_was_pressed_is_not_lost_by_a_pause_that_begins_with_it() {
        let mut w = Win::new(json!([{"name": "t", "parts": [pause("멈추기", true), pause("잇기", false), buy("사기")]}]));
        w.press("사기"); // (sent for the very tick the pause begins with)
        w.press("멈추기");
        w.ticks(3);
        assert_eq!((w.state("gold"), w.says("사기")), (&json!(5), vec!["사기: 게임이 일시정지 중입니다. 다시 이어질 때 들어갑니다"]));
        w.press("잇기");
        w.ticks(1);
        assert_eq!((w.state("gold"), w.says("사기").len()), (&json!(4), 0));
    }

    #[test]
    fn a_game_that_takes_commands_in_its_pause_gets_them_there() {
        let set = |v: i64| json!({"part": "button", "label": v.to_string(), "command": {"type": "set", "what": "got", "to": v}});
        let mut w = Win::on::<Stage>(json!({"got": 0, "entities": [{"kind": "hero"}]}), json!([{"name": "t", "parts": [pause("멈추기", true), set(1), set(2)]}]));
        w.press("멈추기");
        w.press("1");
        w.ticks(1);
        assert_eq!((w.state("paused"), w.state("got")), (&json!(true), &json!(1)));
        w.press("2");
        assert!(w.says("2").is_empty());
        w.ticks(1);
        assert_eq!((w.state("paused"), w.state("got")), (&json!(true), &json!(2)));
    }

    /// Rules built anew while the game stands still get what was pressed before them, if they take it.
    #[test]
    fn what_is_still_to_come_goes_to_new_rules_or_is_said_to_be_refused() {
        let gold = json!({"part": "button", "label": "금", "command": {"type": "dev_gold", "n": 9}});
        for games_own in [false, true] {
            let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [pause("멈추기", true), pause("잇기", false), gold, buy("사기")]}]));
            if games_own {
                w.press("멈추기");
                w.ticks(1);
            }
            w.press("금");
            w.press("사기");
            w.app.new_rules(Box::new(InProc::<super::super::testing::Shop>::new()), None).unwrap();
            w.frame(Vec::new());
            assert!(w.says("금").contains(&"금: 규칙이 받지 않았습니다: unknown command"), "{:?}", w.says("금"));
            if games_own {
                w.press("잇기");
            }
            w.ticks(1);
            assert_eq!(w.state("gold"), 4, "of the game's own pause: {games_own}");
        }
    }

    #[test]
    fn what_waited_for_the_end_of_the_pause_too_long_is_said_to_be_refused() {
        let gold = json!({"part": "button", "label": "금", "command": {"type": "dev_gold", "n": 9, "by": 3}});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [pause("멈추기", true), pause("잇기", false), gold]}]));
        w.press("멈추기");
        w.ticks(1);
        w.press("금");
        w.ticks(5);
        w.press("잇기");
        w.ticks(1);
        assert_eq!((w.state("gold"), w.says("금")), (&json!(5), vec!["금: 규칙이 받지 않았습니다: too late"]));
    }

    /// Neither what was sent nor what waited for the end of the pause goes into the game that is there
    /// after a save was loaded, or after an earlier moment was played on.
    #[test]
    fn what_was_still_to_come_does_not_come_in_another_moment() {
        for (games_own, load) in [(false, true), (true, true), (true, false)] {
            let mut w = Win::new(json!([{"name": "t", "parts": [pause("멈추기", true), buy("사기")]}]));
            w.ticks(5);
            assert!(w.app.save_game("1"));
            if games_own {
                w.press("멈추기");
                w.ticks(1);
            }
            w.press("사기");
            if load {
                assert!(w.app.load_game("1"));
            } else {
                w.app.look(3);
                w.app.play_from_look();
            }
            w.ticks(3);
            assert!(w.state("gold") == 5 && w.state("paused") != true, "of the game's own pause: {games_own}, a save: {load}: {}", w.app.play.s.snap);
        }
    }

    /// The first picture of a game started over is its own, though the one before it stood at the same
    /// tick.
    #[test]
    fn a_tool_screen_shows_the_level_that_was_started() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "t", "parts": [{"part": "screen", "name": "map", "size": [100, 40]}]}]));
        let wide = |w: &Win| w.boxes().into_iter().find(|b| b.1 == Color32::WHITE).unwrap().0.width() * 100.0 / rect(&w.part("map")["rect"]).width();
        assert!((wide(&w) - 5.0).abs() < 0.1, "{}", wide(&w));
        std::fs::write(w.file("other.json"), r#"{"entities": [], "wide": 30}"#).unwrap();
        let args = Args { level: w.file("other.json"), ..w.app.play.args.clone() };
        assert!(w.app.restart_with(args));
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.tick(), 0);
        assert!((wide(&w) - 35.0).abs() < 0.1, "{}", wide(&w));
    }

    #[test]
    fn a_long_line_leaves_the_parts_under_it_their_room() {
        let long = "a line that is a good deal longer than the narrowest window there is, and then some";
        let choices: Vec<String> = (1..=12).map(|n| format!("선택지 {n}")).collect();
        let table = json!({"part": "table", "columns": ["id", "kind", "key", "alive", "id", "kind", "key", "alive", "id", "kind"]});
        let after = |label: &str| json!([{"part": "select", "label": label, "name": label, "choices": choices}, {"part": "input", "label": format!("{label} 보낼 말"), "command": {"type": "look", "at": "$value"}}]);
        for (n, wide) in [json!({"part": "text", "text": long}), json!({"part": "value", "label": "지금", "text": long.replace(' ', "_")}), json!({"part": "bar", "label": "b", "value": 1, "max": 2, "text": long}),
            json!({"part": "group", "title": long, "open": true, "parts": []}), json!({"part": "button", "label": long.replace(' ', "_"), "command": {"type": "look", "at": 1}}), table, json!({"part": "watch"})].into_iter().enumerate() {
            let mut parts = vec![wide];
            parts.extend(after("a").as_array().unwrap().clone());
            let mut w = Win::new(json!([{"name": "t", "parts": parts}]));
            w.app.play.look.tools.watch = serde_json::from_value(json!([{"label": "줄", "text": long}, {"label": long, "text": "1"}])).unwrap();
            for width in [220.0, 260.0, 380.0] {
                w.wide = width;
                w.frame(Vec::new());
                let choices: Vec<Rect> = choices.iter().map(|c| w.place("a", c)).collect();
                let all = [choices, vec![w.place("a 보낼 말", ""), w.place("a 보낼 말", "보내기")]].concat();
                assert!(all.iter().all(|r| r.max.x <= width) && apart(&all), "{n} at {width}: {all:?}");
            }
        }
    }

    #[test]
    fn a_drag_and_typing_go_on_in_their_part_when_another_comes_before_it() {
        let slider = json!({"part": "slider", "label": "수", "name": "n", "min": 0, "max": 100, "step": 1});
        let word = json!({"part": "input", "label": "말", "name": "word"});
        let text = json!({"part": "text", "text": "새 글"});
        let mut w = Win::new(json!([{"name": "t", "parts": [slider, word]}]));
        // the knob is taken, then look.json is written with a text before the slider
        let at = rect(&w.part("수")["rect"]).left_center() + Vec2::new(LABEL_W + 40.0, 0.0);
        w.mouse(at, None);
        w.mouse(at, Some(true));
        let before = w.part("수")["value"].as_i64().unwrap();
        assert!(before > 10, "{before}");
        w.write(json!([{"name": "t", "parts": [text, slider, word]}]));
        w.mouse(at + Vec2::new(40.0, 0.0), None);
        let after = w.part("수")["value"].as_i64().unwrap();
        assert!(after > before + 20, "{before} to {after}: the hand still has it");
        w.mouse(at + Vec2::new(40.0, 0.0), Some(false));
        // the same of a field somebody types in
        w.click(w.place("말", "").center());
        w.type_in("ab");
        w.write(json!([{"name": "t", "parts": [text, text, slider, word]}]));
        w.type_in("cd");
        assert_eq!(w.part("말")["value"], "abcd");
    }

    #[test]
    fn a_button_sends_nothing_while_the_number_it_reads_is_none() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "돈", "parts": [{"part": "input", "label": "금", "name": "n", "number": true, "value": "1000"},
            {"part": "button", "label": "주기", "command": {"type": "dev_gold", "n": "$n"}}]}]));
        let give = |w: &mut Win| {
            w.press("주기");
            w.ticks(1);
            w.state("gold").clone()
        };
        assert_eq!(give(&mut w), 1000, "what the field begins with");
        w.click(w.place("금", "").center());
        w.key(Key::End);
        w.type_in("5x");
        assert_eq!((&w.part("금")["value"], w.says("금")), (&json!("10005x"), vec!["\"10005x\"는 수가 아닙니다"]));
        assert_eq!(give(&mut w), 1000);
        assert!(w.says("주기")[0].contains("수가 아닙니다"), "{:?}", w.says("주기"));
        w.click(w.place("금", "").center());
        w.key(Key::End);
        w.key(Key::Backspace);
        assert_eq!(give(&mut w), 10005);
        for no in ["inf", "NaN", "1e999", "", "1 2"] {
            assert!(typed(no, true).is_err(), "{no:?}");
        }
        assert_eq!((typed(" 2.0 ", true), typed("2.5", true), typed("2.0", false)), (Ok(json!(2)), Ok(json!(2.5)), Ok(json!("2.0"))));
        set(&mut w, "돈", "금", json!(0.125));
        assert_eq!(w.part("금")["value"], "0.125", "a script's number is typed as it is written");
    }

    #[test]
    fn a_slider_goes_in_whole_numbers_where_its_steps_or_its_command_do() {
        let slider = |label: &str, more: Value| {
            let mut p = json!({"part": "slider", "label": label, "min": 1, "max": 5, "value": 2.5});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        // (the shop takes a price of 1 to 5 and any whole place to look at; nobody says what a "play" of it takes)
        let w = Win::new(json!([{"name": "t", "parts": [
            slider("가격", json!({"command": {"type": "buy", "price": "$value"}})), slider("자리", json!({"command": {"type": "look", "at": "$value"}})),
            slider("다른 칸", json!({"command": {"type": "look", "at": 3, "far": "$value"}})), slider("칸", json!({"name": "a", "step": 1})),
            slider("반 칸", json!({"name": "b", "step": 1, "min": 0.5})), slider("그냥", json!({"name": "c"}))]}]));
        assert_eq!(["가격", "자리", "다른 칸", "칸", "반 칸", "그냥"].map(|p| w.part(p)["value"].clone()), [json!(3), json!(3), json!(2.5), json!(3), json!(2.5), json!(2.5)]);
    }

    #[test]
    fn a_slider_read_by_name_goes_in_whole_numbers_where_the_command_takes_no_others() {
        let slider = |label: &str, name: &str, value: f64| json!({"part": "slider", "label": label, "name": name, "min": 1, "max": 50, "value": value});
        let mut w = Win::over::<Rebuilt>(json!([{"name": "돈", "parts": [slider("몇", "n", 10.4), slider("세기", "power", 2.5),
            {"part": "group", "title": "더", "open": true, "parts": [{"part": "button", "label": "주기", "command": {"type": "dev_gold", "n": "$n"}}]}]}]));
        assert_eq!(json!(w.app.tool_named(0)), json!({"n": 10, "power": 2.5}), "10, not 10.4: as the slider shows it");
        assert_eq!((&w.part("몇")["value"], &w.part("세기")["value"]), (&json!(10), &json!(2.5)));
        w.press("주기");
        w.ticks(1);
        assert_eq!(w.state("gold"), 10);
    }
}
