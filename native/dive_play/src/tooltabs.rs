//! The developer tools' own tabs of a game (look.json "tools"."tabs"): each tab is a list of
//! parts, and a part is one of a few kinds the window knows how to draw. Data only: what a
//! button does is a command to the rules, like any key.
//!
//!   "tabs": [{"name": "웨이브", "parts": [
//!     {"part": "text",   "text": "웨이브 {g.wave}/{g.waves}", "dim": false},
//!     {"part": "value",  "label": "점수", "text": "{g.score}"},
//!     {"part": "bar",    "label": "체력", "value": "hp", "max": "max_hp", "text": "{hp}/{max_hp}"},
//!     {"part": "table",  "kind": "drone", "if": "hp < 2", "columns": ["id", "hp", "x", "y"], "limit": 20},
//!     {"part": "button", "label": "적 10", "command": {"type": "dev_spawn", "kind": "drone", "n": 10}, "note": "..."},
//!     {"part": "slider", "label": "수", "min": 1, "max": 50, "step": 1, "value": 10, "shows": "g.x",
//!                        "command": {"type": "dev_spawn", "kind": "drone", "n": "$value"}},
//!     {"part": "switch", "label": "무적", "value": false, "shows": "g.god", "command": {"type": "dev_god", "on": "$value"}},
//!     {"part": "select", "label": "종류", "choices": ["drone", "brute"], "value": "drone", "command": {...}},
//!     {"part": "input",  "label": "이름", "value": "", "number": false, "command": {...}},
//!     {"part": "group",  "title": "더 보기", "open": false, "parts": [...]},
//!     {"part": "row",    "parts": [...]},
//!     {"part": "screen", "name": "map", "size": [320, 180]},
//!     {"part": "watch"}, {"part": "entities"}, {"part": "events"}, {"part": "tune"}
//!   ]}]
//!
//! "screen" is a picture the game draws itself (the rules' Game::tool_draw, by the part's name):
//! `size` is the screen in its own units, scaled to the room the tools give it. The mouse on it
//! goes to Game::tool_input, which answers with commands.
//!
//! In a command, the text "$value" stands for the control's value and "$selected" for the id of
//! the entity chosen in the tools (a table row, the entity list). A control may have a "name"
//! instead of (or beside) a command: "$<name>" in any command of the same tab is then its value
//! (a select and a slider that a button sends: {"type": "dev_spawn", "kind": "$kind", "n": "$n"}).
//! A control with a command sends it whenever its value changes. "shows": the control shows
//! this value of the game's state instead of what was last sent, so it is true after a restart
//! or a look back. "of" (text, value, bar, and controls with "shows"): whose fields those are, if
//! not the player's: a kind, {"kind", "if"}, an entity's id or "$selected" (`look::Of`).
//! The last four parts are ready-made: tools.watch's lines, the entity list
//! with its fields (tools.fields), the event log (tools.hide_events) and tools.tune's controls.
//! With no "tabs" the tools have those four, one tab each.
//!
//! "row" puts its parts side by side, each with its name and as wide as it needs; what has no room
//! left in a line goes to the next one whole. It takes every kind but those that fill the tab's width
//! themselves (a group, another row, the ready-made ones).
//!
//! Every part may have an "if", a condition as in the rest of look.json ("g.wave > 2 && hp < 3"): it is
//! shown only while that holds, a group or a row with all that is in it. It reads the same fields as
//! the part ("of"; a part that shows nobody's may have "of" for its "if" alone). What was set in a part
//! stays while it is hidden, and is still the "$<name>" of the tab's commands; of two controls with one
//! name the one that is shown counts. (A table's own "if" chooses its rows: to hide a table put it into
//! a row or a group with one.)
//!
//! A tab or a part that cannot be read does not stop the look from loading: it is kept as its
//! error and shown in its place, and the rest works. (Of one in a group that is closed or hidden the
//! tab's name and the group's say it.) A tab is known by its name (the one shown, one in a window of its
//! own), so a second one of the same name is such an error too.

use crate::expr::{Cond, Num, Path, Template};
use crate::look::Of;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MOST_TABS: usize = 12;
pub const MOST_PARTS: usize = 60;
pub const MOST_ROWS: usize = 200;
pub const MOST_COLUMNS: usize = 8;
/// The choices of a `select`, and the letters of a tab's name.
const MOST_CHOICES: usize = 12;
const MOST_NAME: usize = 16;

#[derive(Clone, Debug)]
pub struct ToolTab {
    /// no other tab of the look has it
    pub name: String,
    pub parts: Vec<Placed>,
    /// why the tab as a whole could not be read
    pub error: Option<String>,
}

impl ToolTab {
    /// Can the tab and all that is in it be read?
    pub fn reads(&self) -> bool {
        self.error.is_none() && all(&self.parts).iter().all(|p| !matches!(p.part, Part::Bad(_)))
    }
}

/// A part as it stands in its tab.
#[derive(Clone, Debug)]
pub struct Placed {
    /// What the window keeps the part's value and its messages under: the tab's name, the titles of
    /// the groups around it and the part's own name ("웨이브/몇", "웨이브/더/button 적 10"); a control
    /// with a "name" has only that one ("웨이브/$n"). Not its place: another part put before it leaves
    /// it what it is (and where a group comes around it: `moved`). No other part of the look has it.
    pub id: String,
    /// it is shown only while this holds (None: always)
    pub when: Option<When>,
    pub part: Part,
}

/// A part's "if", and whose fields it reads (None: the player's).
#[derive(Clone, Debug)]
pub struct When {
    pub cond: Cond,
    pub of: Option<Of>,
}

#[derive(Clone, Debug)]
pub struct Control {
    pub label: String,
    /// sent when the value changes ("$value" in it); None: the control only holds a value, by `name`
    pub command: Option<Value>,
    /// "$<name>" in the tab's commands is this control's value
    pub name: Option<String>,
    pub shows: Option<Path>,
    /// whose field `shows` is (None: the player's)
    pub of: Option<Of>,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Part {
    Text { text: Template, dim: bool, of: Option<Of> },
    Value { label: String, text: Template, of: Option<Of> },
    Bar { label: String, value: Num, max: Num, text: Option<Template>, of: Option<Of> },
    Table { kind: Option<String>, when: Option<Cond>, columns: Vec<(String, Path)>, limit: usize },
    Button { label: String, command: Value, note: Option<String> },
    Slider { c: Control, value: f64, min: f64, max: f64, step: Option<f64> },
    Switch { c: Control, value: bool },
    Select { c: Control, choices: Vec<Value>, value: Value },
    Input { c: Control, value: String, number: bool },
    Group { title: String, open: bool, parts: Vec<Placed> },
    /// parts side by side
    Row { parts: Vec<Placed> },
    /// a picture the game draws itself, in its own units
    Screen { name: String, size: [f32; 2] },
    Watch,
    Entities,
    Events,
    Tune,
    /// a part that could not be read: why
    Bad(String),
}

impl Part {
    /// What a script names a part by (`do_tool`): its label, a group's title.
    pub fn label(&self) -> Option<&str> {
        match self {
            Part::Value { label, .. } | Part::Bar { label, .. } | Part::Button { label, .. } => Some(label),
            Part::Group { title, .. } => Some(title),
            Part::Screen { name, .. } => Some(name),
            _ => self.control().map(|c| c.label.as_str()),
        }
    }

    /// What holds a value: a slider, a switch, a select, an input.
    pub fn control(&self) -> Option<&Control> {
        match self {
            Part::Slider { c, .. } | Part::Switch { c, .. } | Part::Select { c, .. } | Part::Input { c, .. } => Some(c),
            _ => None,
        }
    }

    /// The command a button or a control sends.
    pub fn command(&self) -> Option<&Value> {
        match self {
            Part::Button { command, .. } => Some(command),
            _ => self.control()?.command.as_ref(),
        }
    }

    /// Its own name, for `Placed::id`: a control's "name", else its label. What is no control says its
    /// kind too: a bar, or the group around it, often has the label of the slider under it.
    fn own_name(&self) -> String {
        match self {
            Part::Text { .. } => "text".into(),
            Part::Value { label, .. } => format!("value {label}"),
            Part::Bar { label, .. } => format!("bar {label}"),
            Part::Table { kind, .. } => format!("table {}", kind.as_deref().unwrap_or("")),
            Part::Button { label, .. } => format!("button {label}"),
            Part::Slider { c, .. } | Part::Switch { c, .. } | Part::Select { c, .. } | Part::Input { c, .. } => c.name.as_ref().map_or_else(|| c.label.clone(), |n| format!("${n}")),
            Part::Group { title, .. } => format!("group {title}"),
            Part::Row { .. } => "row".into(),
            Part::Screen { name, .. } => format!("screen {name}"),
            Part::Watch => "watch".into(),
            Part::Entities => "entities".into(),
            Part::Events => "events".into(),
            Part::Tune => "tune".into(),
            Part::Bad(_) => "?".into(),
        }
    }

    /// The ready-made part that fills a tab by itself (it scrolls on its own).
    pub fn ready_made(&self) -> bool {
        matches!(self, Part::Watch | Part::Entities | Part::Events | Part::Tune)
    }

    /// The parts in it (a group, a row).
    pub fn inner(&self) -> &[Placed] {
        match self {
            Part::Group { parts, .. } | Part::Row { parts } => parts,
            _ => &[],
        }
    }
}

/// The four tabs a game has when it names none.
pub fn default_tabs() -> Vec<ToolTab> {
    named([(crate::lang::t("상태", "State"), Part::Watch), (crate::lang::t("엔티티", "Entities"), Part::Entities), (crate::lang::t("이벤트", "Events"), Part::Events), (crate::lang::t("조정", "Tune"), Part::Tune)].into_iter()
        .map(|(n, p)| ToolTab { name: n.to_string(), parts: vec![placed(p)], error: None }).collect())
}

/// look.json tools.tabs as the window uses it. Never an error: what cannot be read is kept as such.
pub fn tabs(given: Option<&Value>) -> Vec<ToolTab> {
    let Some(given) = given else { return default_tabs() };
    let Some(given) = given.as_array() else {
        // (with those a game has that names none)
        let why = crate::lang::t("tabs에는 탭의 목록을 적습니다: [{\"name\", \"parts\"}, ...]", "tabs is a list of tabs: [{\"name\", \"parts\"}, ...]").to_string();
        return named([vec![ToolTab { name: String::new(), parts: Vec::new(), error: Some(why) }], default_tabs()].concat());
    };
    let mut out: Vec<ToolTab> = given.iter().take(MOST_TABS).map(tab).collect();
    if given.len() > MOST_TABS {
        out.push(ToolTab { name: "…".into(), parts: Vec::new(), error: Some(crate::say!("탭은 {MOST_TABS}개까지입니다 ({}개가 적혀 있습니다)", "at most {MOST_TABS} tabs ({} are written)", given.len())) });
    }
    named(out)
}

/// `name`, or with a number if it is taken: "웨이브", "웨이브 (2)", "웨이브 (3)".
fn untaken(name: String, taken: &mut BTreeSet<String>) -> String {
    let mut got = name.clone();
    let mut n = 1;
    while !taken.insert(got.clone()) {
        n += 1;
        got = format!("{name} ({n})");
    }
    got
}

/// Tabs and parts by names of their own. A second tab of a name is an error in its place, under a
/// name with a number: the first keeps what is known by the name (its window, its parts' values).
fn named(mut tabs: Vec<ToolTab>) -> Vec<ToolTab> {
    /// `at`: the tab's name and the titles of the groups they stand in
    fn parts_named(tab: &str, at: &str, parts: &mut [Placed], taken: &mut BTreeSet<String>) {
        for p in parts {
            let by_name = p.part.control().is_some_and(|c| c.name.is_some());
            p.id = untaken(format!("{}/{}", if by_name { tab } else { at }, p.part.own_name()), taken);
            match &mut p.part {
                Part::Group { title, parts, .. } => parts_named(tab, &format!("{at}/{title}"), parts, taken),
                Part::Row { parts } => parts_named(tab, at, parts, taken),
                _ => {}
            }
        }
    }
    // (what is written is that tab's own: "웨이브 (2)" beside two called "웨이브", "탭 3" beside a third with no name)
    let mut taken: BTreeSet<String> = tabs.iter().map(|t| t.name.clone()).collect();
    let mut first = BTreeSet::new();
    for (n, t) in tabs.iter_mut().enumerate() {
        if t.name.is_empty() {
            t.name = untaken(crate::say!("탭 {}", "Tab {}", n + 1), &mut taken);
        } else if !first.insert(t.name.clone()) {
            let why = crate::say!("같은 이름의 탭이 있습니다: {:?}. 탭은 이름으로 구별하므로 다른 이름을 적어 주세요", "two tabs have the same name: {:?}. Tabs are told apart by name, so give this one another", t.name);
            *t = ToolTab { name: untaken(t.name.clone(), &mut taken), parts: Vec::new(), error: Some(t.error.take().unwrap_or(why)) };
        }
    }
    let mut taken = BTreeSet::new();
    for t in &mut tabs {
        parts_named(&t.name, &t.name, &mut t.parts, &mut taken);
    }
    tabs
}

/// The parts that are known by another id than before: the id each had, and the id it has. One that
/// stands in another group, or in none any more, is found by its own name and the title of the group
/// right around it, else by its own name alone, where no other could be meant. Where several of one
/// name stand in one place and there are more or fewer of them than before, nobody can say which of
/// them is which: None.
pub fn moved(before: &[ToolTab], now: &[ToolTab]) -> Vec<(String, Option<String>)> {
    struct Known<'a> {
        tab: &'a str,
        group: &'a str,
        own: String,
        /// its place and its name, without the number that tells it from others there
        at: String,
        id: &'a str,
    }
    fn known<'a>(tab: &'a str, group: &'a str, at: &str, parts: &'a [Placed], out: &mut Vec<Known<'a>>) {
        for p in parts {
            let own = p.part.own_name();
            out.push(Known { tab, group, at: format!("{at}/{own}"), own, id: &p.id });
            match &p.part {
                Part::Group { title, parts, .. } => known(tab, title, &format!("{at}/{title}"), parts, out),
                other => known(tab, group, at, other.inner(), out),
            }
        }
    }
    /// all of them, and how many stand at each `at`
    fn list(tabs: &[ToolTab]) -> (Vec<Known<'_>>, BTreeMap<String, usize>) {
        let (mut out, mut many) = (Vec::new(), BTreeMap::new());
        tabs.iter().for_each(|t| known(&t.name, "", &t.name, &t.parts, &mut out));
        out.iter().for_each(|k| *many.entry(k.at.clone()).or_default() += 1);
        (out, many)
    }
    let ((mut gone, before), (mut new, now)) = (list(before), list(now));
    let lost = |k: &Known| now.get(&k.at).is_some_and(|n| *n != before[&k.at]);
    let mut out: Vec<(String, Option<String>)> = gone.iter().filter(|k| lost(k)).map(|k| (k.id.to_string(), None)).collect();
    let (ids_before, ids_now): (BTreeSet<&str>, BTreeSet<&str>) = (gone.iter().map(|k| k.id).collect(), new.iter().map(|k| k.id).collect());
    gone.retain(|k| before[&k.at] == 1 && !ids_now.contains(k.id));
    new.retain(|k| now[&k.at] == 1 && !ids_before.contains(k.id));
    for by_group in [true, false] {
        let like = |a: &Known, b: &Known| a.tab == b.tab && a.own == b.own && (!by_group || a.group == b.group);
        let only = |of: &Known, among: &[Known]| -> Option<String> {
            let mut all = among.iter().filter(|k| like(k, of));
            all.next().filter(|_| all.next().is_none()).map(|k| k.id.to_string())
        };
        let sure: Vec<(String, String)> = new.iter().filter(|k| only(k, &new).is_some()).filter_map(|k| Some((only(k, &gone)?, k.id.to_string()))).collect();
        gone.retain(|k| sure.iter().all(|(from, _)| from != k.id));
        new.retain(|k| sure.iter().all(|(_, to)| to != k.id));
        out.extend(sure.into_iter().map(|(from, to)| (from, Some(to))));
    }
    out
}

/// (its id is given once the whole look is read: `named`)
fn placed(part: Part) -> Placed {
    Placed { id: String::new(), when: None, part }
}

/// (one with no name: "", `named` gives it one)
fn tab(v: &Value) -> ToolTab {
    let name = v["name"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let bad = |why: String| ToolTab { name: name.clone().unwrap_or_default(), parts: Vec::new(), error: Some(why) };
    let Some(m) = v.as_object() else { return bad(crate::lang::t("탭은 {\"name\", \"parts\"}여야 합니다", "a tab is {\"name\", \"parts\"}").into()) };
    if let Some(k) = m.keys().find(|k| !matches!(k.as_str(), "name" | "parts")) {
        return bad(crate::say!("모르는 항목 {k:?} (탭에는 name과 parts가 있습니다)", "unknown key {k:?} (a tab has name and parts)"));
    }
    let Some(name) = name.clone().filter(|s| s.chars().count() <= MOST_NAME) else { return bad(crate::say!("name: 1자에서 {MOST_NAME}자", "name: 1 to {MOST_NAME} characters")) };
    let Some(list) = m.get("parts").and_then(Value::as_array) else { return bad(crate::lang::t("parts: 부품의 목록이 있어야 합니다", "parts: a list of parts is needed").into()) };
    let mut left = MOST_PARTS;
    let parts = parts(list, &mut left, 0);
    ToolTab { name, parts, error: None }
}

fn parts(list: &[Value], left: &mut usize, depth: usize) -> Vec<Placed> {
    let mut out = Vec::new();
    for v in list {
        if *left == 0 {
            out.push(placed(Part::Bad(crate::say!("한 탭의 부품은 {MOST_PARTS}개까지입니다", "at most {MOST_PARTS} parts in a tab"))));
            break;
        }
        *left -= 1;
        // (one that cannot be read is always shown: it is its error)
        out.push(part(v, left, depth).unwrap_or_else(|e| placed(Part::Bad(e))));
    }
    out
}

/// The kind, and the name on it where one is written: slider "수".
fn whose(kind: &str, m: &Map<String, Value>) -> String {
    let key = match kind {
        "group" => "title",
        "screen" => "name",
        _ => "label",
    };
    m.get(key).and_then(Value::as_str).map_or_else(|| kind.to_string(), |name| format!("{kind} {name:?}"))
}

/// A part's "if", taken out of what is written of it. Its "of" is for the "if" too, and stays for the
/// part only where that shows somebody's fields itself.
fn when(kind: &str, m: &mut Map<String, Value>) -> Result<Option<When>, String> {
    if kind == "table" {
        return Ok(None); // (its rows' own)
    }
    let Some(cond) = m.remove("if") else { return Ok(None) };
    let cond = serde_json::from_value(cond).map_err(|e| format!("{}: if: {}", whose(kind, m), in_words(&e.to_string())))?;
    let of = m.get("of").cloned().map(serde_json::from_value).transpose().map_err(|e| format!("{}: {}", whose(kind, m), in_words(&e.to_string())))?;
    if !matches!(kind, "text" | "value" | "bar") && !m.contains_key("shows") {
        m.remove("of");
    }
    Ok(Some(When { cond, of }))
}

fn part(v: &Value, left: &mut usize, depth: usize) -> Result<Placed, String> {
    let mut m = v.as_object().cloned().ok_or(crate::lang::t("부품은 {\"part\": 종류, ...}여야 합니다", "a part is {\"part\": kind, ...}"))?;
    let kind = match m.remove("part") {
        Some(Value::String(k)) => k,
        _ => return Err(crate::lang::t("\"part\"에 부품의 종류가 있어야 합니다", "\"part\" must name the kind of part").into()),
    };
    let when = when(&kind, &mut m)?;
    let part = part_of(&kind, m, left, depth)?;
    Ok(Placed { when, ..placed(part) })
}

/// What is written of a part, as its kind has it. What is wrong is told with the key it is in.
fn read<T: DeserializeOwned>(kind: &str, m: Map<String, Value>) -> Result<T, String> {
    let said = |m: Map<String, Value>| serde_json::from_value::<T>(Value::Object(m)).map_err(|e| e.to_string());
    said(m.clone()).map_err(|e| {
        if e.starts_with("unknown field `of`") {
            let why = if kind == "table" { crate::lang::t("표의 줄은 저마다 자기 값을 보입니다", "each row of a table shows its own values") } else { crate::lang::t("if와 함께 적습니다", "it goes together with if") };
            return crate::say!("{}: of는 누구의 값을 보는지를 말합니다. {why}", "{}: of says whose values are read. {why}", whose(kind, &m));
        }
        let mut line = in_words(&e);
        if e.starts_with("unknown field") {
            // (any part may have one: `when`. A table's own is among its keys)
            if kind != "table" {
                line = line.replace("쓸 수 있는 것: ", "쓸 수 있는 것: if, ").replace("(allowed: ", "(allowed: if, ");
            }
        } else if !e.starts_with("missing field") {
            // (serde does not name the key: it is the one without which it says something else, or nothing)
            let without = |k: &String| said(m.iter().filter(|(other, _)| *other != k).map(|(k, v)| (k.clone(), v.clone())).collect());
            if let Some(k) = m.keys().find(|k| without(k).err().as_ref() != Some(&e)).filter(|k| !e.starts_with(k.as_str())) {
                line = format!("{k}: {line}");
            }
        }
        format!("{}: {line}", whose(kind, &m))
    })
}

/// How the words of serde and of look.json's small language (expr.rs, `Of`) end, and what the errors
/// here say instead.
const WORDS: [(&str, &str); 12] = [
    (" is not a path (like hp, g.score, count.enemy)", "는 경로가 아닙니다 (예: hp, g.score, count.enemy)"),
    (": write count.<kind> (a global called count: g.count...)", "는 count.<종류>로 적습니다 (이름이 count인 상태의 값은 g.count...)"),
    (" must be a number or a field name", ": 수나 경로를 적습니다 (예: 5, \"max_hp\")"),
    ("empty part", "빈 조건이 있습니다"),
    ("missing value after the operator", "견줄 값이 뒤에 없습니다"),
    (" is not a number, true/false, 'text' or another value (max_hp, g.goal)", "는 수, true/false, '글', 다른 값(max_hp, g.goal) 가운데 하나가 아닙니다"),
    ("'{' without '}'", "{를 닫는 }가 없습니다"),
    ("'}' without '{'", "}를 여는 {가 없습니다"),
    (": after \":\" goes 06 (at least six characters, zeros in front), .2 (two decimals) or both (05.1)", ": 콜론 뒤에는 06(앞을 0으로 채워 여섯 자리), .2(소수 두 자리), 05.1(둘 다)처럼 적습니다"),
    (" divides by a number", ": 나누는 것은 수여야 합니다"),
    ("division by 0", "0으로 나눌 수 없습니다"),
    (" is not a kind, an entity's id or {\"kind\": ..., \"if\": ...}", ": 종류의 이름, 엔티티의 id, {\"kind\", \"if\"}, \"$selected\" 가운데 하나를 적습니다"),
];

fn in_words(e: &str) -> String {
    if let Some(rest) = e.strip_prefix("of: ") {
        return format!("of: {}", in_words(rest));
    }
    if let Some(rest) = e.strip_prefix("unknown field `") {
        // ("..., expected `a`", "expected `a` or `b`", "expected one of `a`, `b`")
        let (name, known) = rest.split_once('`').unwrap_or((rest, ""));
        return crate::say!("모르는 항목 {name:?} (쓸 수 있는 것: {})", "unknown key {name:?} (allowed: {})", known.split('`').skip(1).step_by(2).collect::<Vec<_>>().join(", "));
    }
    if let Some(name) = e.strip_prefix("missing field `").and_then(|r| r.strip_suffix('`')) {
        return crate::say!("{name}: 적어야 합니다", "{name}: is required");
    }
    if let Some((got, want)) = e.strip_prefix("invalid ").and_then(|r| r.split_once(' ')).and_then(|(_, r)| r.split_once(", expected ")) {
        if crate::lang::en() {
            let want = if want == "usize" { "a whole number of 1 or more" } else if matches!(want, "f32" | "f64") { "a number" } else { want };
            let got = got.strip_prefix("string ").unwrap_or(got);
            return format!("expected {want} (it is {got})");
        }
        let want = match want {
            "a string" => "글을",
            "a boolean" => "true나 false를",
            "a sequence" => "목록([...])을",
            "usize" => "1 이상의 정수를",
            "f32" | "f64" => "수를",
            w if w.contains("array") => "[수, 수]를",
            w => w,
        };
        let got = match got {
            "map" => "{...}",
            "sequence" => "[...]",
            g => g.strip_prefix("string ").or(g.split('`').nth(1)).unwrap_or(g),
        };
        return format!("{want} 적습니다 (지금은 {got}{})", if e.starts_with("invalid length") { "개" } else { "" });
    }
    // ("condition "...": ...", "text "...": ...")
    if crate::lang::en() {
        return e.to_string();
    }
    let whose = [("condition ", "조건 "), ("text ", "글 ")];
    let e = whose.iter().find_map(|(theirs, ours)| e.strip_prefix(theirs).map(|r| format!("{ours}{r}"))).unwrap_or(e.to_string());
    WORDS.iter().find_map(|(theirs, ours)| e.strip_suffix(theirs).map(|r| format!("{r}{ours}"))).unwrap_or(e)
}

fn part_of(kind: &str, rest: Map<String, Value>, left: &mut usize, depth: usize) -> Result<Part, String> {
    Ok(match kind {
        "watch" | "entities" | "events" | "tune" => {
            if let Some(k) = rest.keys().next() {
                return Err(crate::say!("{kind}: 모르는 항목 {k:?} (쓸 수 있는 것: if)", "{kind}: unknown key {k:?} (allowed: if)"));
            }
            match kind {
                "watch" => Part::Watch,
                "entities" => Part::Entities,
                "events" => Part::Events,
                _ => Part::Tune,
            }
        }
        "text" => {
            let d: TextDef = read(kind, rest)?;
            Part::Text { text: d.text, dim: d.dim, of: d.of }
        }
        "value" => {
            let d: ValueDef = read(kind, rest)?;
            Part::Value { label: d.label, text: d.text, of: d.of }
        }
        "bar" => {
            let d: BarDef = read(kind, rest)?;
            Part::Bar { label: d.label, value: d.value, max: d.max, text: d.text, of: d.of }
        }
        "table" => {
            let d: TableDef = read(kind, rest)?;
            if d.columns.is_empty() || d.columns.len() > MOST_COLUMNS {
                return Err(crate::say!("table: columns는 1개에서 {MOST_COLUMNS}개", "table: columns: 1 to {MOST_COLUMNS}"));
            }
            if d.limit == 0 {
                return Err(crate::lang::t("table: limit: 1 이상의 정수를 적습니다 (지금은 0)", "table: limit: a whole number of 1 or more (it is 0)").into());
            }
            let columns = d.columns.iter().map(|c| Path::parse(c).map(|p| (c.clone(), p)).map_err(|e| format!("table: columns: {}", in_words(&e))))
                .collect::<Result<Vec<_>, _>>()?;
            Part::Table { kind: d.kind, when: d.when, columns, limit: d.limit.min(MOST_ROWS) }
        }
        "button" => {
            let d: ButtonDef = read(kind, rest)?;
            command(&d.command).map_err(|e| format!("button {:?}: {e}", d.label))?;
            Part::Button { label: d.label, command: d.command, note: d.note }
        }
        "slider" => {
            let d: SliderDef = read(kind, rest)?;
            if !(d.min < d.max) {
                return Err(crate::say!("slider {:?}: min은 max보다 작아야 합니다", "slider {:?}: min must be less than max", d.label));
            }
            if let Some(s) = d.step.filter(|s| *s < 0.0) {
                return Err(crate::say!("slider {:?}: step은 0보다 커야 합니다 (지금은 {s})", "slider {:?}: step must be more than 0 (it is {s})", d.label));
            }
            if d.step.is_some_and(|s| s > d.max - d.min) {
                return Err(crate::say!("slider {:?}: step이 min과 max 사이보다 커서 움직일 곳이 없습니다", "slider {:?}: step is larger than the room between min and max, so nothing can move", d.label));
            }
            let value = d.value.unwrap_or(d.min);
            if !(d.min..=d.max).contains(&value) {
                return Err(crate::say!("slider {:?}: value({value})는 min({})과 max({}) 사이여야 합니다", "slider {:?}: value ({value}) must be between min ({}) and max ({})", d.label, d.min, d.max));
            }
            let c = control(kind, d.label, d.command, d.name, (d.shows, d.of), d.note)?;
            Part::Slider { c, value, min: d.min, max: d.max, step: d.step.filter(|s| *s > 0.0) }
        }
        "switch" => {
            let d: SwitchDef = read(kind, rest)?;
            Part::Switch { c: control(kind, d.label, d.command, d.name, (d.shows, d.of), d.note)?, value: d.value }
        }
        "select" => {
            let d: SelectDef = read(kind, rest)?;
            if d.choices.is_empty() || d.choices.len() > MOST_CHOICES || d.choices.iter().any(|c| !(c.is_string() || c.is_number() || c.is_boolean())) {
                return Err(crate::say!("select {:?}: choices는 글, 수, 참거짓 1개에서 {MOST_CHOICES}개", "select {:?}: choices: 1 to {MOST_CHOICES} texts, numbers or true/false", d.label));
            }
            let same = |a: &Value, b: &Value| a == b || a.is_number() && a.as_f64() == b.as_f64();
            let value = match &d.value {
                None => d.choices[0].clone(),
                Some(v) => d.choices.iter().find(|c| same(c, v)).ok_or_else(|| crate::say!("select {:?}: value({v})는 choices 가운데 하나여야 합니다", "select {:?}: value ({v}) must be one of choices", d.label))?.clone(),
            };
            Part::Select { c: control(kind, d.label, d.command, d.name, (d.shows, d.of), d.note)?, choices: d.choices, value }
        }
        "input" => {
            let d: InputDef = read(kind, rest)?;
            let value = match d.value {
                Value::Null => String::new(),
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                _ => return Err(crate::say!("input {:?}: value에는 글이나 수를 적습니다", "input {:?}: value is a text or a number", d.label)),
            };
            Part::Input { c: control(kind, d.label, d.command, d.name, (None, None), d.note)?, value, number: d.number }
        }
        "group" => {
            let d: GroupDef = read(kind, rest)?;
            if depth >= 2 {
                return Err(crate::say!("group {:?}: 묶음 안의 묶음은 두 겹까지입니다", "group {:?}: groups nest two deep at most", d.title));
            }
            Part::Group { title: d.title, open: d.open, parts: parts(&d.parts, left, depth + 1) }
        }
        "row" => {
            let d: RowDef = read(kind, rest)?;
            let mut parts = parts(&d.parts, left, depth);
            for p in parts.iter_mut().filter(|p| matches!(p.part, Part::Group { .. } | Part::Row { .. }) || p.part.ready_made()) {
                *p = placed(Part::Bad(crate::lang::t("row 안에는 group, row, watch, entities, events, tune을 넣을 수 없습니다 (탭의 폭을 모두 쓰는 부품입니다)", "a row cannot hold group, row, watch, entities, events or tune (they take the whole width of the tab)").into()));
            }
            Part::Row { parts }
        }
        "screen" => {
            let d: ScreenDef = read(kind, rest)?;
            if d.name.is_empty() || !d.name.chars().all(in_a_name) {
                return Err(crate::lang::t("screen: name은 영문자, 숫자, 밑줄 (규칙의 tool_draw가 이 이름으로 그립니다)", "screen: name is letters, digits and underscores (the rules\' tool_draw draws under this name)").into());
            }
            let size = d.size.unwrap_or([320.0, 180.0]);
            if size.iter().any(|v| !(16.0..=2048.0).contains(v)) {
                return Err(crate::say!("screen {:?}: size는 [가로, 세로], 각각 16에서 2048", "screen {:?}: size is [width, height], each 16 to 2048", d.name));
            }
            Part::Screen { name: d.name, size }
        }
        k => return Err(crate::say!("모르는 부품 {k:?}: text, value, bar, table, button, slider, switch, select, input, group, row, screen, watch, entities, events, tune 가운데 하나", "unknown part {k:?}: one of text, value, bar, table, button, slider, switch, select, input, group, row, screen, watch, entities, events, tune")),
    })
}

fn control(kind: &str, label: String, cmd: Option<Value>, name: Option<String>, (shows, of): (Option<String>, Option<Of>), note: Option<String>) -> Result<Control, String> {
    match &cmd {
        Some(c) => {
            command(c).map_err(|e| format!("{kind} {label:?}: {e}"))?;
            if !holds(c, "$value") {
                return Err(crate::say!("{kind} {label:?}: command 안에 \"$value\"가 있어야 합니다 (이 부품의 값이 들어갈 자리)", "{kind} {label:?}: command must hold \"$value\" (where this part\'s value goes)"));
            }
        }
        None if name.is_none() => return Err(crate::say!("{kind} {label:?}: command나 name 가운데 하나는 있어야 합니다", "{kind} {label:?}: needs command or name")),
        None => {}
    }
    if let Some(n) = &name {
        if n.is_empty() || matches!(n.as_str(), "value" | "selected") || !n.chars().all(in_a_name) {
            return Err(crate::say!("{kind} {label:?}: name은 영문자, 숫자, 밑줄 (value와 selected는 쓸 수 없습니다)", "{kind} {label:?}: name is letters, digits and underscores (value and selected are taken)"));
        }
    }
    let shows = shows.map(|s| Path::parse(&s).map_err(|e| format!("{kind} {label:?}: shows: {}", in_words(&e)))).transpose()?;
    if of.is_some() && shows.is_none() {
        return Err(crate::say!("{kind} {label:?}: of는 shows나 if가 누구의 값을 보는지를 말합니다. shows나 if를 함께 적어 주세요", "{kind} {label:?}: of says whose values shows or if read. Write shows or if with it"));
    }
    Ok(Control { label, command: cmd, name, shows, of, note })
}

/// A command as look.json may write it: {"type": "...", ...}.
fn command(cmd: &Value) -> Result<(), String> {
    let m = cmd.as_object().ok_or(crate::lang::t("command는 {\"type\": ...}여야 합니다", "command is {\"type\": ...}"))?;
    if m.get("tool").is_some_and(|t| t == "undo") {
        return Ok(()); // (no command to the rules: the last change of the level's file is taken back)
    }
    if !m.get("type").is_some_and(|t| t.as_str().is_some_and(|s| !s.is_empty() && !s.starts_with('$'))) {
        return Err(crate::lang::t("command.type에 명령의 이름이 있어야 합니다", "command.type must name the command").into());
    }
    Ok(())
}

/// (what a control's `name` is made of)
fn in_a_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn holds(v: &Value, what: &str) -> bool {
    match v {
        Value::String(s) => s == what,
        Value::Array(a) => a.iter().any(|x| holds(x, what)),
        Value::Object(m) => m.values().any(|x| holds(x, what)),
        _ => false,
    }
}

/// The command to send: "$value", "$selected" and the tab's named values ("$<name>") filled in.
/// Err: what is missing.
pub fn fill(cmd: &Value, value: Option<&Value>, selected: Option<i64>, named: &BTreeMap<String, Value>) -> Result<Value, String> {
    Ok(match cmd {
        Value::String(s) if s == "$value" => value.cloned().ok_or(crate::lang::t("이 부품에는 값이 없습니다", "this part has no value"))?,
        Value::String(s) if s == "$selected" => json!(selected.ok_or(crate::lang::t("먼저 엔티티를 고르세요 (표의 줄이나 엔티티 목록에서)", "pick an entity first (in a table row or the entity list)"))?),
        Value::String(s) if s.len() > 1 && s.starts_with('$') && s[1..].chars().all(in_a_name) => named.get(&s[1..]).cloned().ok_or_else(|| crate::say!("이 탭에 name이 {:?}인 부품이 없거나, 거기 적힌 것이 수가 아닙니다", "this tab has no part named {:?}, or what is written there is not a number", &s[1..]))?,
        Value::String(s) => match s.split('$').skip(1).map(|rest| rest.split(|c| !in_a_name(c)).next().unwrap_or("")).find(|n| matches!(*n, "value" | "selected") || named.contains_key(*n)) {
            Some(n) => return Err(crate::say!("{s:?}: \"${n}\"은 따옴표 안에 그것만 적어야 값으로 바뀝니다", "{s:?}: \"${n}\" becomes a value only when it stands alone inside the quotes")),
            None => cmd.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, value, selected, named)).collect::<Result<_, _>>()?),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| fill(x, value, selected, named).map(|x| (k.clone(), x))).collect::<Result<Map<_, _>, _>>()?),
        v => v.clone(),
    })
}

/// Every part, those in groups and rows included, in the order they are written.
pub fn all(parts: &[Placed]) -> Vec<&Placed> {
    parts.iter().flat_map(|p| [vec![p], all(p.part.inner())].concat()).collect()
}

/// The part a script names by its label: the first of these that can be pressed or set, else the first.
pub fn find<'a>(parts: impl IntoIterator<Item = &'a Placed>, label: &str) -> Option<&'a Placed> {
    let named: Vec<&Placed> = parts.into_iter().filter(|p| p.part.label() == Some(label) && !matches!(p.part, Part::Group { .. })).collect();
    let used = |p: &&&Placed| p.part.command().is_some() || p.part.control().is_some() || matches!(p.part, Part::Screen { .. });
    named.iter().find(used).or(named.first()).copied()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextDef {
    text: Template,
    #[serde(default)]
    dim: bool,
    of: Option<Of>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ValueDef {
    label: String,
    text: Template,
    of: Option<Of>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BarDef {
    label: String,
    value: Num,
    max: Num,
    text: Option<Template>,
    of: Option<Of>,
}

fn d_rows() -> usize {
    20
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableDef {
    kind: Option<String>,
    #[serde(rename = "if")]
    when: Option<Cond>,
    columns: Vec<String>,
    #[serde(default = "d_rows")]
    limit: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ButtonDef {
    label: String,
    command: Value,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SliderDef {
    label: String,
    command: Option<Value>,
    name: Option<String>,
    min: f64,
    max: f64,
    step: Option<f64>,
    value: Option<f64>,
    shows: Option<String>,
    of: Option<Of>,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchDef {
    label: String,
    command: Option<Value>,
    name: Option<String>,
    #[serde(default)]
    value: bool,
    shows: Option<String>,
    of: Option<Of>,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectDef {
    label: String,
    command: Option<Value>,
    name: Option<String>,
    choices: Vec<Value>,
    value: Option<Value>,
    shows: Option<String>,
    of: Option<Of>,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputDef {
    label: String,
    command: Option<Value>,
    name: Option<String>,
    /// a text or a number
    #[serde(default)]
    value: Value,
    #[serde(default)]
    number: bool,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenDef {
    name: String,
    size: Option<[f32; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupDef {
    title: String,
    #[serde(default)]
    open: bool,
    parts: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowDef {
    parts: Vec<Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(v: Value) -> Vec<ToolTab> {
        tabs(Some(&v))
    }

    #[test]
    fn no_tabs_named_gives_the_four_ready_made_ones() {
        let t = tabs(None);
        assert_eq!(t.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["상태", "엔티티", "이벤트", "조정"]);
        assert!(t.iter().all(|t| t.parts.len() == 1 && t.parts[0].part.ready_made() && t.error.is_none()));
        assert!(made(json!([])).is_empty(), "a game may have none");
        // what is no list is an error among them, and the rest of the look is read
        for odd in [json!({"name": "a", "parts": []}), json!("x"), json!(3), json!(null)] {
            let t = made(odd);
            assert_eq!(t.iter().map(|t| (t.name.as_str(), t.reads())).collect::<Vec<_>>(), [("탭 1", false), ("상태", true), ("엔티티", true), ("이벤트", true), ("조정", true)]);
            assert!(t[0].error.as_ref().unwrap().contains("탭의 목록"));
        }
    }

    #[test]
    fn every_kind_of_part_reads() {
        let t = made(json!([{"name": "웨이브", "parts": [
            {"part": "text", "text": "웨이브 {g.wave}"},
            {"part": "value", "label": "점수", "text": "{g.score}"},
            {"part": "bar", "label": "체력", "value": "hp", "max": 5},
            {"part": "table", "kind": "drone", "if": "hp < 2", "columns": ["id", "hp"]},
            {"part": "button", "label": "다음", "command": {"type": "dev_wave"}},
            {"part": "slider", "label": "수", "min": 1, "max": 50, "command": {"type": "dev_spawn", "kind": "drone", "n": "$value"}},
            {"part": "switch", "label": "무적", "shows": "g.god", "command": {"type": "dev_god", "on": "$value"}},
            {"part": "select", "label": "종류", "choices": ["drone", "brute"], "command": {"type": "pick", "kind": "$value"}},
            {"part": "input", "label": "이름", "command": {"type": "name", "text": "$value"}},
            {"part": "slider", "label": "몇", "name": "n", "min": 1, "max": 50},
            {"part": "button", "label": "소환", "command": {"type": "dev_spawn", "kind": "drone", "n": "$n"}},
            {"part": "group", "title": "더", "parts": [{"part": "events"}, {"part": "button", "label": "안", "command": {"type": "x", "id": "$selected"}}]},
            {"part": "watch"}, {"part": "entities"}, {"part": "tune"},
            {"part": "screen", "name": "map"}, {"part": "screen", "name": "graph", "size": [200, 80]}
        ]}]));
        assert_eq!((t.len(), t[0].parts.len(), t[0].error.is_none()), (1, 17, true));
        assert!(matches!(&t[0].parts[15].part, Part::Screen { name, size } if name == "map" && *size == [320.0, 180.0]));
        assert!(matches!(&find(all(&t[0].parts), "graph").unwrap().part, Part::Screen { size, .. } if size[1] == 80.0));
        assert!(t[0].parts.iter().all(|p| !matches!(p.part, Part::Bad(_))), "{:?}", t[0].parts);
        assert!(matches!(&t[0].parts[5].part, Part::Slider { value, .. } if *value == 1.0), "a slider starts at its least");
        assert!(matches!(&t[0].parts[7].part, Part::Select { value, .. } if value == "drone"));
        assert_eq!(find(all(&t[0].parts), "안").unwrap().part.command().unwrap()["id"], "$selected", "in a group too");
        assert!(find(all(&t[0].parts), "없음").is_none() && find(all(&t[0].parts), "더").is_none(), "a group is not pressed");
        assert_eq!(all(&t[0].parts).len(), 19);
    }

    #[test]
    fn a_second_tab_of_a_name_is_an_error_in_its_place() {
        let tab = |name: &str, label: &str| json!({"name": name, "parts": [{"part": "button", "label": label, "command": {"type": "a"}}]});
        let t = made(json!([tab("웨이브", "첫째"), tab("지도", "x"), tab("웨이브", "둘째"), tab(" 웨이브 ", "셋째"), tab("웨이브 (2)", "제 이름"),
                            {"name": "지도", "parts": 3}, {"parts": []}, {"name": "탭 7", "parts": []}]));
        let names: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["웨이브", "지도", "웨이브 (3)", "웨이브 (4)", "웨이브 (2)", "지도 (2)", "탭 7 (2)", "탭 7"]);
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), t.len(), "whatever is known by a name is one tab's");
        let said: Vec<bool> = t.iter().map(|t| t.error.as_ref().is_some_and(|e| e.contains("같은 이름의 탭이 있습니다"))).collect();
        assert_eq!(said, [false, false, true, true, false, false, false, false]);
        assert!(t[5].error.as_ref().unwrap().contains("parts"), "what is wrong with the tab itself comes first");
        assert!(t[0].error.is_none() && t[0].parts.len() == 1 && t[2].parts.is_empty());
        assert!(t[4].error.is_none() && t[7].error.is_none(), "a name that is written is that tab's own");
    }

    #[test]
    fn a_part_is_known_by_its_tab_and_its_own_name_wherever_it_stands() {
        let slider = |label: &str| json!({"part": "slider", "label": label, "name": "n", "min": 0, "max": 9});
        let button = |label: &str| json!({"part": "button", "label": label, "command": {"type": "a"}});
        let ids = |v: Value| -> Vec<String> { made(v).iter().flat_map(|t| all(&t.parts).iter().map(|p| p.id.clone()).collect::<Vec<_>>()).collect() };
        let before = ids(json!([{"name": "가", "parts": [slider("수"), button("적 10"), button("적 10")]}, {"name": "나", "parts": [button("적 10")]}]));
        assert_eq!(before, ["가/$n", "가/button 적 10", "가/button 적 10 (2)", "나/button 적 10"]);
        // another tab and other parts before them, another label on a control with a name. Those of a group
        // are its own; what only shows something is no other than the control of the same words
        let after = ids(json!([{"name": "새", "parts": [button("적 10")]}, {"name": "나", "parts": [{"part": "text", "text": "a"}, button("적 10")]},
                               {"name": "가", "parts": [{"part": "group", "title": "더", "parts": [button("적 10"), slider("몇 마리"), {"part": "row", "parts": [{"part": "bar", "label": "적", "value": 1, "max": 2}, {"part": "switch", "label": "적", "command": {"type": "a", "b": "$value"}}]}]}, button("적 10")]}]));
        assert_eq!(after, ["새/button 적 10", "나/text", "나/button 적 10", "가/group 더", "가/더/button 적 10", "가/$n", "가/더/row", "가/더/bar 적", "가/더/적", "가/button 적 10"]);
        // and no two are the same, whatever is written
        let odd = ids(json!([{"name": "a", "parts": [button("b/c"), button("b (2)"), button("b"), button("b"), {"part": "nope"}, {"part": "nope"}, {"part": "watch"}, {"part": "watch"}]},
                             {"name": "a/b", "parts": [button("c")]}]));
        assert_eq!(odd.iter().collect::<BTreeSet<_>>().len(), odd.len(), "{odd:?}");
    }

    #[test]
    fn a_part_that_stands_elsewhere_now_is_found_again_where_no_other_could_be_meant() {
        let slider = |label: &str| json!({"part": "slider", "label": label, "command": {"type": "a", "n": "$value"}, "min": 0, "max": 9});
        let group = |title: &str, parts: Value| json!({"part": "group", "title": title, "parts": parts});
        let went = |before: Value, now: Value| -> BTreeMap<String, String> {
            let tab = |parts: Value| made(json!([{"name": "t", "parts": parts}]));
            moved(&tab(before), &tab(now)).into_iter().map(|(from, to)| (from, to.unwrap_or("?".into()))).collect()
        };
        let to = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> { pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
        let two = json!([group("팔기", json!([slider("몇")])), group("보기", json!([slider("몇")]))]);
        assert_eq!(went(two.clone(), two.clone()), to(&[]));
        // a group more before them, one less, the other way round: each is known by its group
        assert_eq!(went(two.clone(), json!([group("사기", json!([slider("몇")])), two[0], two[1]])), to(&[]));
        assert_eq!((went(two.clone(), json!([two[1]])), went(two.clone(), json!([two[1], two[0]]))), (to(&[]), to(&[])));
        // a group around both, and none any more
        let more = json!([group("거래", two.clone())]);
        let all = [("t/group 팔기", "t/거래/group 팔기"), ("t/팔기/몇", "t/거래/팔기/몇"), ("t/group 보기", "t/거래/group 보기"), ("t/보기/몇", "t/거래/보기/몇")];
        assert_eq!(went(two.clone(), more.clone()), to(&all));
        assert_eq!(went(more, two.clone()), to(&all.map(|(a, b)| (b, a))));
        // a group around one, one of another title around it (even if that is its own name)
        assert_eq!(went(json!([slider("몇")]), json!([group("몇", json!([slider("몇")]))])), to(&[("t/몇", "t/몇/몇")]));
        assert_eq!(went(two.clone(), json!([group("팔아 버리기", json!([slider("몇")])), two[1]])), to(&[("t/팔기/몇", "t/팔아 버리기/몇")]));
        // a group around one of two, and another title on the other's: first the one that is known by its group
        assert_eq!(went(two.clone(), json!([group("거래", json!([two[0]])), group("보여 주기", json!([slider("몇")]))])),
                   to(&[("t/group 팔기", "t/거래/group 팔기"), ("t/팔기/몇", "t/거래/팔기/몇"), ("t/보기/몇", "t/보여 주기/몇")]));
        // two that it may be: neither
        assert_eq!(went(json!([slider("몇")]), json!([group("a", json!([slider("몇")])), group("b", json!([slider("몇")]))])), to(&[]));
        assert_eq!(went(two.clone(), json!([group("a", json!([slider("몇")])), group("b", json!([slider("몇")]))])), to(&[]));
        // several of one name in one place are told apart by their order, so not when one is there or gone
        let same = json!([slider("몇"), slider("몇")]);
        assert_eq!(went(same.clone(), same.clone()), to(&[]));
        assert_eq!(went(same.clone(), json!([slider("몇")])), to(&[("t/몇", "?"), ("t/몇 (2)", "?")]));
        assert_eq!(went(json!([slider("몇")]), same.clone()), to(&[("t/몇", "?")]));
        assert_eq!(went(same, json!([group("더", json!([slider("몇")])), slider("몇")])), to(&[("t/몇", "?"), ("t/몇 (2)", "?")]));
    }

    #[test]
    fn a_script_means_the_part_of_a_label_that_can_be_used() {
        let bar = json!({"part": "bar", "label": "체력", "value": "hp", "max": 5});
        let t = made(json!([{"name": "t", "parts": [bar, {"part": "group", "title": "체력", "parts": [{"part": "slider", "label": "체력", "name": "hp", "min": 0, "max": 9}]}, {"part": "value", "label": "수", "text": "a"}]}]));
        assert!(matches!(find(all(&t[0].parts), "체력").unwrap().part, Part::Slider { .. }));
        assert!(matches!(find(all(&t[0].parts), "수").unwrap().part, Part::Value { .. }), "one that cannot be used is found all the same: what is wrong with it can be said");
    }

    #[test]
    fn what_cannot_be_read_is_kept_as_its_error_and_the_rest_works() {
        let t = made(json!([
            {"name": "좋음", "parts": [
                {"part": "buton", "label": "x", "command": {"type": "a"}},
                {"part": "button", "label": "x"},
                {"part": "button", "label": "x", "command": {"n": 1}},
                {"part": "slider", "label": "s", "min": 0, "max": 9, "command": {"type": "a"}},
                {"part": "slider", "label": "s", "min": 0, "max": 9},
                {"part": "switch", "label": "w", "name": "value"},
                {"part": "slider", "label": "s", "min": 9, "max": 0, "command": {"type": "a", "v": "$value"}},
                {"part": "value", "label": "v", "text": "{g.score", "extra": 1},
                {"part": "table", "columns": []},
                {"part": "watch", "label": "x"},
                {"part": "group", "title": "g", "parts": [{"part": "nope"}, {"part": "events"}]},
                "text",
                {"part": "value", "label": "ok", "text": "{tick}"},
                {"part": "screen", "name": "두 글자"},
                {"part": "screen", "name": "map", "size": [4, 100]},
                {"part": "slider", "label": "s", "name": "s", "min": 0, "max": 0.5, "step": 1},
                {"part": "slider", "label": "s", "name": "s", "min": 0, "max": 0.5, "step": 0.5}
            ]},
            {"name": "", "parts": []},
            {"name": "나쁨", "parts": 3},
            {"name": "더", "parts": [], "color": "red"},
            7
        ]));
        assert_eq!(t.len(), 5);
        let p = &t[0].parts;
        assert!(t[0].error.is_none() && p.len() == 17 && matches!(&p[16].part, Part::Slider { .. }));
        for (n, has) in [(0, "모르는 부품"), (1, "command"), (2, "command.type"), (3, "$value"), (4, "하나는"), (5, "name은"), (6, "min"), (7, "value \"v\":"), (8, "columns"), (9, "모르는 항목"), (11, "부품은"), (13, "name은"), (14, "size는"), (15, "step이 min과 max 사이보다")] {
            assert!(matches!(&p[n].part, Part::Bad(e) if e.contains(has)), "{n}: {:?}", p[n]);
        }
        assert!(matches!(&p[10].part, Part::Group { parts, .. } if matches!(parts[0].part, Part::Bad(_)) && matches!(parts[1].part, Part::Events)));
        assert!(!t[0].reads() && made(json!([{"name": "a", "parts": [{"part": "group", "title": "g", "parts": [{"part": "events"}]}]}]))[0].reads());
        assert!(matches!(&p[12].part, Part::Value { .. }), "the part after the bad ones is there");
        assert_eq!(t.iter().skip(1).map(|t| t.error.is_some()).collect::<Vec<_>>(), [true, true, true, true]);
        assert_eq!((t[1].name.as_str(), t[2].name.as_str(), t[4].name.as_str()), ("탭 2", "나쁨", "탭 5"));
    }

    #[test]
    fn what_is_wrong_is_said_in_words_and_with_the_key_it_is_in() {
        let of = |kind: &str| match kind {
            "text" => json!({"text": "a"}),
            "value" => json!({"label": "v", "text": "a"}),
            "bar" => json!({"label": "b", "value": "hp", "max": 5}),
            "table" => json!({"columns": ["id"]}),
            "button" => json!({"label": "b", "command": {"type": "a"}}),
            "slider" => json!({"label": "s", "name": "s", "min": 0, "max": 9}),
            "select" => json!({"label": "c", "name": "c", "choices": [1]}),
            "group" => json!({"title": "g", "parts": []}),
            "screen" => json!({"name": "map"}),
            _ => json!({"label": "i", "name": "i"}),
        };
        let made_with = |kind: &str, key: &str, v: Value| {
            let mut p = of(kind);
            (p["part"], p[key]) = (json!(kind), v);
            made(json!([{"name": "t", "parts": [p]}])).remove(0).parts.remove(0).part
        };
        for (kind, key, v, says) in [
            ("slider", "mim", json!(1), "slider \"s\": 모르는 항목 \"mim\" (쓸 수 있는 것: if, label, command, name, min, max, step, value, shows, of, note)"),
            ("text", "txt", json!("a"), "text: 모르는 항목 \"txt\" (쓸 수 있는 것: if, text, dim, of)"),
            ("table", "where", json!("hp"), "table: 모르는 항목 \"where\" (쓸 수 있는 것: kind, if, columns, limit)"),
            ("watch", "label", json!("a"), "watch: 모르는 항목 \"label\" (쓸 수 있는 것: if)"),
            ("slider", "max", json!("많이"), "slider \"s\": max: 수를 적습니다 (지금은 \"많이\")"),
            ("slider", "max", json!(null), "slider \"s\": max: 수를 적습니다 (지금은 null)"),
            ("slider", "label", json!(3), "slider: label: 글을 적습니다 (지금은 3)"),
            ("text", "dim", json!(0.5), "text: dim: true나 false를 적습니다 (지금은 0.5)"),
            ("switch", "value", json!("on"), "switch \"i\": value: true나 false를 적습니다 (지금은 \"on\")"),
            ("table", "limit", json!(-1), "table: limit: 1 이상의 정수를 적습니다 (지금은 -1)"),
            ("table", "limit", json!(0), "table: limit: 1 이상의 정수를 적습니다 (지금은 0)"),
            ("slider", "step", json!(-1), "slider \"s\": step은 0보다 커야 합니다 (지금은 -1)"),
            ("table", "columns", json!("id"), "table: columns: 목록([...])을 적습니다 (지금은 \"id\")"),
            ("table", "columns", json!(["id", "h p"]), "table: columns: \"h p\"는 경로가 아닙니다 (예: hp, g.score, count.enemy)"),
            ("slider", "shows", json!("g."), "slider \"s\": shows: \"g.\"는 경로가 아닙니다 (예: hp, g.score, count.enemy)"),
            ("group", "parts", json!({"part": "text"}), "group \"g\": parts: 목록([...])을 적습니다 (지금은 {...})"),
            ("screen", "size", json!([320]), "screen \"map\": size: [수, 수]를 적습니다 (지금은 1개)"),
            ("screen", "size", json!([1, 2, 3]), "screen \"map\": size: [수, 수]를 적습니다 (지금은 3개)"),
            ("screen", "name", json!(true), "screen: name: 글을 적습니다 (지금은 true)"),
            ("bar", "max", json!([5]), "bar \"b\": max: [5]: 수나 경로를 적습니다 (예: 5, \"max_hp\")"),
            ("bar", "value", json!("h p"), "bar \"b\": value: \"h p\"는 경로가 아닙니다 (예: hp, g.score, count.enemy)"),
            ("bar", "if", json!("true"), "bar \"b\": if: 조건 \"true\": \"true\"는 경로가 아닙니다 (예: hp, g.score, count.enemy)"),
            ("text", "text", json!("HP {hp"), "text: 글 \"HP {hp\": {를 닫는 }가 없습니다"),
            ("value", "text", json!("{hp:x}"), "value \"v\": 글 \"{hp:x}\": {hp:x}: 콜론 뒤에는 06(앞을 0으로 채워 여섯 자리), .2(소수 두 자리), 05.1(둘 다)처럼 적습니다"),
            ("value", "text", json!("{hp/0}"), "value \"v\": 글 \"{hp/0}\": 0으로 나눌 수 없습니다"),
            ("value", "text", json!("{hp/x}"), "value \"v\": 글 \"{hp/x}\": {hp/x}: 나누는 것은 수여야 합니다"),
            ("table", "if", json!("hp <"), "table: if: 조건 \"hp <\": 견줄 값이 뒤에 없습니다"),
            ("button", "if", json!("hp && "), "button \"b\": if: 조건 \"hp && \": 빈 조건이 있습니다"),
            ("button", "if", json!("hp > 1.x"), "button \"b\": if: 조건 \"hp > 1.x\": \"1.x\"는 수, true/false, '글', 다른 값(max_hp, g.goal) 가운데 하나가 아닙니다"),
            ("button", "if", json!("count.a.b"), "button \"b\": if: 조건 \"count.a.b\": \"count.a.b\"는 count.<종류>로 적습니다 (이름이 count인 상태의 값은 g.count...)"),
            ("button", "if", json!(true), "button \"b\": if: 글을 적습니다 (지금은 true)"),
            ("value", "of", json!([2]), "value \"v\": of: [2]: 종류의 이름, 엔티티의 id, {\"kind\", \"if\"}, \"$selected\" 가운데 하나를 적습니다"),
            ("value", "of", json!({"kind": "a", "when": "hp"}), "value \"v\": of: 모르는 항목 \"when\" (쓸 수 있는 것: kind, if)"),
            ("button", "of", json!("boss"), "button \"b\": of는 누구의 값을 보는지를 말합니다. if와 함께 적습니다"),
            ("table", "of", json!("boss"), "table: of는 누구의 값을 보는지를 말합니다. 표의 줄은 저마다 자기 값을 보입니다"),
            ("input", "value", json!(true), "input \"i\": value에는 글이나 수를 적습니다"),
            ("slider", "value", json!(12), "slider \"s\": value(12)는 min(0)과 max(9) 사이여야 합니다"),
            ("select", "value", json!("1"), "select \"c\": value(\"1\")는 choices 가운데 하나여야 합니다"),
        ] {
            assert!(matches!(&made_with(kind, key, v.clone()), Part::Bad(e) if e == says), "{:?} is not {says:?}", made_with(kind, key, v));
        }
        let none = |p: Value| made(json!([{"name": "t", "parts": [p]}])).remove(0).parts.remove(0).part;
        assert!(matches!(none(json!({"part": "value", "text": "a"})), Part::Bad(e) if e == "value: label: 적어야 합니다"));
        // a field may begin with a number written as one
        for (v, text) in [(json!(5), "5"), (json!(-0.5), "-0.5"), (json!("5"), "5"), (json!(null), "")] {
            assert!(matches!(made_with("input", "value", v), Part::Input { value, .. } if value == text));
        }
    }

    #[test]
    fn every_part_may_have_an_if() {
        let cond = "g.wave > 2 && hp < max_hp || kind == boss";
        let plain = [json!({"part": "text", "text": "a"}), json!({"part": "value", "label": "v", "text": "{hp}"}), json!({"part": "bar", "label": "b", "value": "hp", "max": 5}),
            json!({"part": "button", "label": "b", "command": {"type": "a"}}), json!({"part": "slider", "label": "s", "name": "s", "min": 0, "max": 9}),
            json!({"part": "switch", "label": "w", "name": "w"}), json!({"part": "select", "label": "c", "name": "c", "choices": [1]}), json!({"part": "input", "label": "i", "name": "i"}),
            json!({"part": "group", "title": "g", "parts": [{"part": "text", "text": "a"}]}), json!({"part": "row", "parts": [{"part": "text", "text": "a"}]}),
            json!({"part": "screen", "name": "map"}), json!({"part": "watch"}), json!({"part": "entities"}), json!({"part": "events"}), json!({"part": "tune"})];
        for p in &plain {
            let with = |more: Value| -> Placed {
                let mut p = p.clone();
                p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                made(json!([{"name": "t", "parts": [p]}])).remove(0).parts.remove(0)
            };
            assert!(with(json!({})).when.is_none());
            let got = with(json!({"if": cond}));
            assert!(got.when.as_ref().is_some_and(|w| w.of.is_none()) && !matches!(got.part, Part::Bad(_)), "{p}: {got:?}");
            // whose fields it reads: those the part itself shows, where it shows any
            let got = with(json!({"if": cond, "of": "$selected"}));
            assert!(got.when.as_ref().is_some_and(|w| matches!(w.of, Some(Of::Selected))) && !matches!(got.part, Part::Bad(_)), "{p}: {got:?}");
            if let Part::Text { of, .. } | Part::Value { of, .. } | Part::Bar { of, .. } = &got.part {
                assert!(matches!(of, Some(Of::Selected)), "{p}");
            }
            // one that is wrong is an error in the part's place, and that is not hidden
            for (no, has) in [(json!({"if": "hp <"}), "if: "), (json!({"if": true}), "if: "), (json!({"if": ""}), "if: "), (json!({"if": "hp", "of": [2]}), "of: ")] {
                let got = with(no);
                assert!(got.when.is_none() && matches!(&got.part, Part::Bad(e) if e.contains(has) && e.starts_with(p["part"].as_str().unwrap())), "{p}: {got:?}");
            }
        }
        // a part wrong in another way is shown whatever its "if" says
        let t = made(json!([{"name": "t", "parts": [{"part": "button", "label": "b", "if": "hp"},
            {"part": "switch", "label": "w", "shows": "god", "of": "boss", "if": "hp", "command": {"type": "a", "on": "$value"}},
            {"part": "button", "label": "b", "of": "boss", "command": {"type": "a"}}, {"part": "input", "label": "i", "name": "i", "of": "boss"},
            {"part": "table", "columns": ["id"], "if": "hp < 2"}, {"part": "table", "columns": ["id"], "of": "boss"}]}]));
        let p = &t[0].parts;
        assert!(p[0].when.is_none() && matches!(&p[0].part, Part::Bad(e) if e.contains("command")), "{:?}", p[0]);
        assert!(matches!(&p[1], Placed { when: Some(When { of: Some(Of::Kind(k, None)), .. }), part: Part::Switch { c, .. }, .. } if k == "boss" && c.of.is_some()), "{:?}", p[1]);
        assert!(p[2..4].iter().all(|p| matches!(&p.part, Part::Bad(e) if e.contains("if와 함께"))), "with no \"if\" there is nothing it could mean: {:?}", &p[2..4]);
        // a table's is about its rows
        assert!(p[4].when.is_none() && matches!(&p[4].part, Part::Table { when: Some(_), .. }), "{:?}", p[4]);
        assert!(matches!(&p[5].part, Part::Bad(e) if e.contains("표의 줄은")), "{:?}", p[5]);
    }

    #[test]
    fn a_row_takes_the_parts_that_can_stand_beside_others() {
        let button = |label: &str| json!({"part": "button", "label": label, "command": {"type": "a"}});
        let slider = json!({"part": "slider", "label": "수", "name": "n", "min": 0, "max": 9});
        let row = json!({"part": "row", "if": "g.wave", "parts": [
            {"part": "text", "text": "a"}, {"part": "value", "label": "v", "text": "a"}, {"part": "bar", "label": "b", "value": 1, "max": 2}, button("적"), slider,
            {"part": "switch", "label": "w", "name": "w"}, {"part": "select", "label": "c", "name": "c", "choices": [1]}, {"part": "input", "label": "i", "name": "i"},
            {"part": "screen", "name": "map"}, {"part": "table", "columns": ["id"], "if": "hp < 2"}, {"part": "nope"},
            {"part": "group", "title": "g", "if": "hp > 5", "parts": [button("안")]}, {"part": "row", "parts": []}, {"part": "watch"}, {"part": "entities"}, {"part": "events"}, {"part": "tune"}]});
        let t = made(json!([{"name": "가", "parts": [button("적"), {"part": "group", "title": "더", "parts": [row]}, slider]}]));
        let parts = &t[0].parts;
        let cells = parts[1].part.inner()[0].part.inner();
        assert_eq!(cells.len(), 17);
        assert!(cells[..10].iter().all(|p| !matches!(p.part, Part::Bad(_))), "{cells:?}");
        assert!(matches!(&cells[10].part, Part::Bad(e) if e.contains("모르는 부품") && e.contains("row")));
        assert!(cells[11..].iter().all(|p| p.when.is_none() && matches!(&p.part, Part::Bad(e) if e.starts_with("row 안에는"))), "{:?}", &cells[11..]);
        // its parts are found, known by the same names as elsewhere, and counted
        assert!(find(all(parts), "수").is_some_and(|p| p.id == "가/$n") && find(all(parts), "안").is_none());
        assert_eq!((cells[3].id.as_str(), cells[4].id.as_str(), parts[2].id.as_str(), parts[1].part.inner()[0].id.as_str()), ("가/더/button 적", "가/$n", "가/$n (2)", "가/더/row"));
        let many: Vec<Value> = (0..MOST_PARTS).map(|_| json!({"part": "text", "text": "a"})).collect();
        let t = made(json!([{"name": "많음", "parts": [{"part": "row", "parts": many}, button("적")]}]));
        let cells = t[0].parts[0].part.inner();
        assert!(cells.len() == MOST_PARTS && matches!(&cells.last().unwrap().part, Part::Bad(e) if e.contains("60")), "the row is one of them");
        assert!(matches!(&t[0].parts[1].part, Part::Bad(_)));
        for no in [json!({"part": "row"}), json!({"part": "row", "parts": 3}), json!({"part": "row", "parts": [], "title": "x"})] {
            assert!(matches!(&made(json!([{"name": "t", "parts": [no]}]))[0].parts[0].part, Part::Bad(e) if e.starts_with("row: ")), "{no}");
        }
    }

    #[test]
    fn the_tabs_written_in_the_documents_read() {
        let written = |doc: &str| {
            let doc = doc.replace("\r\n", "\n");
            let found: Vec<Value> = doc.split("```json\n").skip(1).filter_map(|s| s.split("```").next()).filter(|s| s.starts_with("\"tabs\": [") || s.starts_with("\"tools\": {\"tabs\": ["))
                .map(|s| serde_json::from_str(&format!("{{{s}}}")).unwrap_or_else(|e| panic!("{e}: {s}"))).collect();
            assert_eq!(found.len(), 1);
            let t = made(found[0].get("tools").unwrap_or(&found[0])["tabs"].clone());
            assert!(t.iter().all(|t| t.error.is_none()) && t.iter().flat_map(|t| all(&t.parts)).all(|p| !matches!(p.part, Part::Bad(_))), "{t:?}");
            t
        };
        // (both languages read; the tests speak Korean, so the names are compared with that page)
        for english in [include_str!("../../../docs/dev/look_json.md"), include_str!("../../../docs/dev/tool_screen.md"), include_str!("../../../docs/dev/making_a_game.md")] {
            written(english);
        }
        let t = written(include_str!("../../../docs/dev/ko/look_json.md"));
        let parts: Vec<&Placed> = t.iter().flat_map(|t| all(&t.parts)).collect();
        assert!(t.len() > 1 && parts.iter().any(|p| p.when.is_some()) && parts.iter().any(|p| matches!(p.part, Part::Row { .. })));
        let screen = written(include_str!("../../../docs/dev/ko/tool_screen.md"));
        assert!(all(&screen[0].parts).iter().any(|p| matches!(p.part, Part::Screen { .. })));
        // the four ready-made ones, which a list of one's own leaves out, are all in the one for a new game
        let new = written(include_str!("../../../docs/dev/ko/making_a_game.md"));
        for ready in tabs(None) {
            assert!(new.iter().any(|t| format!("{t:?}") == format!("{ready:?}")), "{ready:?}");
        }
    }

    #[test]
    fn a_part_may_say_whose_fields_it_shows() {
        let t = made(json!([{"name": "둘째", "parts": [
            {"part": "value", "label": "점수", "text": "{points}", "of": {"kind": "paddle", "if": "side == 2"}},
            {"part": "bar", "label": "체력", "value": "hp", "max": 5, "of": "$selected"},
            {"part": "text", "text": "{hp}", "of": 3},
            {"part": "switch", "label": "무적", "shows": "god", "of": "boss", "command": {"type": "dev_god", "on": "$value"}},
            {"part": "switch", "label": "무적", "of": "boss", "command": {"type": "dev_god", "on": "$value"}},
            {"part": "value", "label": "점수", "text": "{points}", "of": {"kind": "paddle", "when": "side == 2"}},
            {"part": "value", "label": "점수", "text": "{points}", "of": [2]}
        ]}]));
        let p = &t[0].parts;
        assert!(matches!(&p[0].part, Part::Value { of: Some(Of::Kind(k, Some(_))), .. } if k == "paddle"), "{:?}", p[0]);
        assert!(matches!(&p[1].part, Part::Bar { of: Some(Of::Selected), .. }) && matches!(&p[2].part, Part::Text { of: Some(Of::Id(3)), .. }));
        assert!(matches!(&p[3].part, Part::Switch { c, .. } if matches!(&c.of, Some(Of::Kind(k, None)) if k == "boss")));
        for (n, has) in [(4, "shows"), (5, "\"when\""), (6, "종류의 이름")] {
            assert!(matches!(&p[n].part, Part::Bad(e) if e.contains(has)), "{n}: {:?}", p[n]);
        }
    }

    #[test]
    fn too_many_are_cut_with_a_word() {
        let many: Vec<Value> = (0..MOST_PARTS + 5).map(|_| json!({"part": "text", "text": "a"})).collect();
        let t = made(json!([{"name": "많음", "parts": many}]));
        assert_eq!(t[0].parts.len(), MOST_PARTS + 1);
        assert!(matches!(t[0].parts.last().map(|p| &p.part), Some(Part::Bad(e)) if e.contains("60")));
        let tabs_given: Vec<Value> = (0..MOST_TABS + 2).map(|n| json!({"name": format!("t{n}"), "parts": []})).collect();
        let t = made(json!(tabs_given));
        assert!(t.len() == MOST_TABS + 1 && t.last().unwrap().error.is_some());
    }

    #[test]
    fn the_limits_are_those_the_document_names() {
        let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/dev/ko/look_json.md")).unwrap();
        let said = [format!("탭 {MOST_TABS}개(이름은 {MOST_NAME}자까지)"), format!("한 탭의 부품 {MOST_PARTS}개"), format!("필드 경로({MOST_COLUMNS}개까지)"),
            format!("줄 수(1부터 {MOST_ROWS}까지, 기본 {})", d_rows()), format!("여럿 중 하나 ({MOST_CHOICES}개까지)")];
        said.iter().for_each(|s| assert!(doc.contains(s), "{s}"));
        let first = |p: Value| made(json!([{"name": "t", "parts": [p]}])).remove(0).parts.remove(0).part;
        let bad = |p: Value, has: &str| matches!(first(p), Part::Bad(e) if e.contains(has));
        // as many as that, and not one more
        let named = |n: usize| made(json!([{"name": "가".repeat(n), "parts": []}])).remove(0).error;
        assert!(named(MOST_NAME).is_none() && named(MOST_NAME + 1).is_some_and(|e| e.contains("name")));
        let table = |n: usize| json!({"part": "table", "columns": vec!["id"; n]});
        assert!(matches!(first(table(MOST_COLUMNS)), Part::Table { .. }) && bad(table(MOST_COLUMNS + 1), "columns"));
        let select = |n: usize| json!({"part": "select", "label": "c", "name": "c", "choices": (0..n).collect::<Vec<_>>()});
        assert!(matches!(first(select(MOST_CHOICES)), Part::Select { .. }) && bad(select(MOST_CHOICES + 1), "choices"));
        for (given, rows) in [(json!(1), 1), (json!(MOST_ROWS), MOST_ROWS), (json!(5000), MOST_ROWS)] {
            assert!(matches!(first(json!({"part": "table", "columns": ["id"], "limit": given})), Part::Table { limit, .. } if limit == rows));
        }
        let screen = |w: f64| json!({"part": "screen", "name": "map", "size": [w, 100]});
        assert!([16.0, 2048.0].iter().all(|w| matches!(first(screen(*w)), Part::Screen { .. })) && [15.0, 2049.0].iter().all(|w| bad(screen(*w), "size")));
        // a group in a group, and none in that
        let group = |parts: Value| json!({"part": "group", "title": "g", "parts": parts});
        let deep = made(json!([{"name": "t", "parts": [group(json!([group(json!([group(json!([]))]))]))]}]));
        let bad: Vec<bool> = all(&deep[0].parts).iter().map(|p| matches!(&p.part, Part::Bad(e) if e.contains("두 겹"))).collect();
        assert_eq!(bad, [false, false, true]);
    }

    #[test]
    fn a_name_is_letters_that_a_command_can_name() {
        let slider = |name: &str| made(json!([{"name": "t", "parts": [{"part": "slider", "label": "s", "name": name, "min": 0, "max": 9}]}])).remove(0).parts.remove(0).part;
        assert!(["n", "how_many", "N2"].iter().all(|n| matches!(slider(n), Part::Slider { .. })));
        for name in ["", "value", "selected", "몇", "a b", "$n"] {
            assert!(matches!(slider(name), Part::Bad(e) if e.contains("name은 영문자, 숫자, 밑줄")), "{name:?}");
        }
        // a command's own name is written out
        for kind in [json!("$kind"), json!(""), json!(3), Value::Null] {
            let p = made(json!([{"name": "t", "parts": [{"part": "button", "label": "b", "command": {"type": kind}}]}])).remove(0).parts.remove(0).part;
            assert!(matches!(p, Part::Bad(e) if e.contains("command.type")), "{kind}");
        }
        // a step of 0 is none
        let step = |v: Value| made(json!([{"name": "t", "parts": [{"part": "slider", "label": "s", "name": "s", "min": 0, "max": 9, "step": v}]}])).remove(0).parts.remove(0).part;
        assert!(matches!(step(json!(0)), Part::Slider { step: None, .. }) && matches!(step(json!(0.5)), Part::Slider { step: Some(s), .. } if s == 0.5));
    }

    #[test]
    fn a_command_is_filled_with_the_value_and_the_chosen_entity() {
        let cmd = json!({"type": "dev_spawn", "kind": "$kind", "n": "$value", "at": ["$selected", "plain"]});
        let named = BTreeMap::from([("kind".to_string(), json!("brute"))]);
        assert_eq!(fill(&cmd, Some(&json!(7)), Some(3), &named).unwrap(), json!({"type": "dev_spawn", "kind": "brute", "n": 7, "at": [3, "plain"]}));
        assert!(fill(&cmd, Some(&json!(7)), None, &named).unwrap_err().contains("엔티티"));
        assert!(fill(&cmd, None, Some(3), &named).is_err());
        assert!(fill(&cmd, Some(&json!(7)), Some(3), &BTreeMap::new()).unwrap_err().contains("\"kind\""));
        // a name in the middle of a text stays what it is, and that is told; a "$" that is no name is a text
        let named = BTreeMap::from([("kind".to_string(), json!("brute")), ("n".to_string(), json!(4))]);
        for (text, name) in [("적 $n마리", "n"), ("$n마리", "n"), ("a$kind", "kind"), ("값 $value", "value"), ("#$selected", "selected")] {
            assert_eq!(fill(&json!({"type": "a", "b": [text]}), Some(&json!(7)), Some(3), &named), Err(format!("{text:?}: \"${name}\"은 따옴표 안에 그것만 적어야 값으로 바뀝니다")));
        }
        for text in ["$", "$5.00", "5$", "a $b", "$$"] {
            assert_eq!(fill(&json!([text]), None, None, &named), Ok(json!([text])));
        }
    }

    /// A control's value may stand anywhere in its command, but it has to stand there.
    #[test]
    fn a_controls_command_has_its_value_somewhere() {
        for (cmd, has) in [(json!({"type": "a", "at": ["$value", 0]}), true), (json!({"type": "a", "at": {"x": [1, {"y": "$value"}]}}), true), (json!({"type": "a", "at": [0, "$n"]}), false), (json!({"type": "a", "at": "$values"}), false)] {
            let t = made(json!([{"name": "t", "parts": [{"part": "switch", "label": "s", "command": cmd}]}]));
            match &t[0].parts[0].part {
                Part::Bad(e) => assert!(!has && e.contains("command 안에 \"$value\"가 있어야 합니다"), "{cmd}: {e}"),
                p => assert!(has && matches!(p, Part::Switch { .. }), "{cmd}: {p:?}"),
            }
        }
    }
}
