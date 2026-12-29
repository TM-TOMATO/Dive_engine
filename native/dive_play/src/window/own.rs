//! What keeps a game its maker's own (docs/dev/own_look.md): the style its look is held to and what
//! strays from it, the values its maker may set freely (look.json tools.tune, kept in tune.json
//! beside it), and the choices an AI offers before it settles something alone.

use super::tools::as_written;
use super::*;
use std::collections::BTreeMap;

struct Card {
    label: String,
    note: String,
    picture: Option<egui::TextureHandle>,
}

struct Choices {
    id: String,
    title: String,
    cards: Vec<Card>,
}

#[derive(Default)]
pub(super) struct Own {
    /// how many strays the launcher has been told of
    told: usize,
    /// the values set in the tools (tune.json): key -> value
    tune: BTreeMap<String, Value>,
    /// tune.json did not read when it was last taken: what is in it is not in `tune`
    unread: bool,
    /// the play and tick the values were last sent at (sent again in another play: started anew,
    /// a save loaded, new rules swapped in; or at an earlier tick)
    tuned_at: Option<(u64, i64)>,
    /// keys whose value the game does not take, and why
    refused: BTreeMap<String, String>,
    choices: Option<Choices>,
}

impl Own {
    /// The game in play is another moment: the values set go to it anew.
    pub(super) fn fed_again(&mut self) {
        self.tuned_at = None;
    }
}

/// How long the rail of a slider is where there is room for it, and where there is next to none.
const RAIL_W: f32 = 100.0;
const RAIL_LEAST: f32 = 16.0;

/// A slider's own ends and step (in whole numbers where `whole` says so), and where a value stands
/// on it: one between two steps (the game's own, one written in a file) at the nearest, one past an
/// end where it is.
pub(super) struct Rail {
    min: f64,
    max: f64,
    step: Option<f64>,
    whole: bool,
    /// the ends as they are written
    ends: (f64, f64),
    pub(super) at: f64,
}

impl Rail {
    pub(super) fn new(now: f64, min: f64, max: f64, step: Option<f64>, whole: bool) -> Rail {
        let ends = (min, max);
        let min = if whole { min.ceil() } else { min };
        let step = step.filter(|s| *s > 0.0 && (!whole || s.fract() == 0.0)).or(whole.then_some(1.0));
        let (last, at) = on_steps(now, min, max.max(min), step);
        let past = now < ends.0 || now > ends.1;
        Rail { min, max: last, step, whole, ends, at: if !past { at } else if whole { now.round() } else { now } }
    }

    /// A place on it as the rules and the files get it: 0.3, not 0.30000000000000004; 20, not 20.0.
    pub(super) fn value(&self, x: f64) -> Value {
        // (nine places, more on a rail shorter than 1. Written shorter it is not past an end that it was not
        // past: 3.141592654 is more than π)
        let unit = 10f64.powf(9.0 - (self.ends.1 - self.ends.0).log10().floor().clamp(-200.0, 0.0));
        let ends = (self.ends.0.min(x), self.ends.1.max(x));
        as_written(if self.whole { x.round() } else if x.abs() < 1e6 { ((x * unit).round() / unit).clamp(ends.0, ends.1) } else { x })
    }
}

/// What a hand did with a slider in this frame.
#[derive(Default)]
pub(super) struct Slid {
    /// where it moved the knob, or the number it wrote
    pub(super) to: Option<Value>,
    /// it has hold of the knob, or is writing the number
    pub(super) held: bool,
    /// it let go of the knob, or a number was written: this value stays
    pub(super) off: bool,
    /// it is done here (it let go, or wrote the number with Enter): the keyboard may go back to the game
    pub(super) done: bool,
    /// what it wrote is no number
    pub(super) not: Option<String>,
}

/// A slider from `min` to `max`, `now` where it stands on it (one past an end: its number says so, and
/// the knob is at that end). It stands in what is left of its line: its number takes the room it needs,
/// the rail what remains.
pub(super) fn slider(ui: &mut egui::Ui, now: f64, min: f64, max: f64, step: Option<f64>, whole: bool) -> Slid {
    let rail = Rail::new(now, min, max, step, whole);
    // as many places as a point of the rail is worth, and two more where the number has them. (On steps no
    // more zeros than those have, and all of their places)
    let point = (rail.max - rail.min) / RAIL_W as f64;
    let least = if whole { 0 } else { (1.0 / point).log10().ceil().clamp(0.0, 12.0) as usize };
    let steps = rail.step.and_then(|s| Some(places(s)?.max(places(rail.min)?)));
    let (least, most) = (steps.map_or(least, |n| n.min(least)), steps.map_or(least + 2, |n| n.max(least + 2)));
    let as_shown = ui.style().number_formatter.clone();
    // the box is as wide as the longest number there can be on the rail, so that the rail stays as it is
    // while the number changes; what is written in it moves along inside
    let font = ui.style().drag_value_text_style.resolve(ui.style());
    let wide = |t: String| ui.painter().layout_no_wrap(t, font.clone(), TEXT).size().x;
    let longest = |most: usize| [format!("{:.most$}", rail.min), format!("{:.most$}", rail.max), as_shown.format(rail.at, least..=most)].map(wide).into_iter().fold(0.0, f32::max);
    // (where that is more than there is room for, the number goes without the last of them)
    let (edges, beside) = (2.0 * ui.spacing().button_padding.x, ui.spacing().item_spacing.x + 2.0);
    let line = ui.available_size_before_wrap().x; // (what stands before it in the line has had its room)
    let room = line - beside - RAIL_LEAST - edges;
    let most = if whole { 0 } else { (least..=most).rev().find(|m| longest(*m) <= room).unwrap_or(least) };
    let text = |x: f64| as_shown.format(x, least..=most);
    let size = Vec2::new((longest(most) + edges).max(ui.spacing().interact_size.x).ceil(), ui.spacing().interact_size.y);
    ui.spacing_mut().slider_width = (line - size.x - beside).clamp(RAIL_LEAST, RAIL_W);
    let mut x = rail.at;
    let mut knob = egui::Slider::new(&mut x, rail.min..=rail.max).clamping(egui::SliderClamping::Edits).show_value(false);
    if let Some(step) = rail.step {
        knob = knob.step_by(step);
    }
    if whole {
        knob = knob.fixed_decimals(0);
    }
    let r = ui.add(knob);
    let mut moved = Some(x).filter(|x| *x != rail.at);

    let id = ui.next_auto_id();
    let begun = id.with("begun");
    // what is being written belongs to the number that stood there when it was begun (and has a key been
    // pressed since?): the game may have another one by now, and egui would go on from that one's digits
    let (stood, typed): (f64, bool) = ui.data(|d| d.get_temp(begun)).unwrap_or((rail.at, false));
    let keys = |i: &egui::InputState| i.events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_)));
    let typed = typed || (ui.memory(|m| m.has_focus(id)) && ui.input(keys));
    let arrows = ui.input(|i| i.num_presses(Key::ArrowUp) + i.num_presses(Key::ArrowDown)) > 0;
    let (mut n, shown, wrote, not) = (stood, text(stood), std::cell::Cell::new(None), std::cell::Cell::new(None));
    // (a number that is typed counts once it is written: snapped to the steps after each key, 25 would be 5.
    // One that was only clicked, or written as it is, is left as it is: the box shows it shorter than it is,
    // and one past an end would go to that end)
    let written = ui.add(egui::DragValue::new(&mut n).range(rail.min..=rail.max).clamp_existing_to_range(false).update_while_editing(false)
        .speed(rail.step.filter(|_| arrows).unwrap_or(point)).min_size(size).clip_text(true).custom_formatter(|x, _| text(x))
        .custom_parser(|t| {
            let x = number_in(t);
            wrote.set(x.map(|x| (typed || t != shown) && x != rail.at));
            not.set(Some(t.trim().to_string()).filter(|t| typed && x.is_none() && !t.is_empty()));
            x
        }));
    if wrote.get().unwrap_or(n != stood) {
        n = on_steps(n, rail.min, rail.max, rail.step).1;
        moved = Some(n);
    }
    let writing = ui.memory(|m| m.has_focus(id));
    if writing {
        ui.data_mut(|d| d.insert_temp(begun, (n, typed)));
        // the end of writing it, too: the game's window is clicked to see what it does, or something else
        // here is pressed. (egui waits until the button is let go: a tick asked for by that press would be
        // run without this number)
        let elsewhere = ui.input(|i| !i.focused || (i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !written.rect.contains(p))));
        if elsewhere {
            ui.memory_mut(|m| m.surrender_focus(id));
            ui.ctx().request_repaint();
        }
    } else {
        ui.data_mut(|d| d.remove_temp::<(f64, bool)>(begun));
    }
    let to = moved.map(|x| rail.value(x)).filter(|v| *v != rail.value(rail.at));
    let (dragged, let_go) = (r.dragged() || written.dragged(), r.drag_stopped() || written.drag_stopped());
    let entered = written.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    Slid { held: dragged || writing, off: let_go || (to.is_some() && !dragged), done: let_go || entered, not: not.take(), to }
}

/// How many places a number is written with (0.25: 2), if nine are enough.
fn places(x: f64) -> Option<usize> {
    (0..=9).find(|n| {
        let t = x * 10f64.powi(*n as i32);
        (t - t.round()).abs() <= t.abs() * 1e-12
    })
}

/// The number somebody wrote: "1,000" is a thousand ("1,5" is none: it may be one and a half).
fn number_in(t: &str) -> Option<f64> {
    let t: String = t.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '−' { '-' } else { c }).collect();
    let (whole, rest) = t.split_once('.').unwrap_or((&t, ""));
    let mut groups = whole.split(',');
    let thousands = !rest.contains(',') && groups.next().is_some_and(|g| g.ends_with(|c: char| c.is_ascii_digit())) && groups.all(|g| g.len() == 3);
    if thousands { t.replace(',', "") } else { t }.parse().ok().filter(|x: &f64| x.is_finite())
}

/// Whatever is being written in is left, as by a press elsewhere: what is drawn next takes a number that was half
/// written. False: nothing was.
pub(super) fn leave_field(ctx: &egui::Context) -> bool {
    let at = ctx.memory(|m| m.focused());
    if let Some(id) = at {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    at.is_some()
}

/// What is said of a text where a number belongs.
pub(super) fn no_number(text: &str) -> String {
    crate::say!("수가 아니라서 넣지 않았습니다: {text}", "Not a number, so it was not set: {text}")
}

/// The same value, however a number is written (1 and 1.0).
pub(super) fn same(a: &Value, b: &Value) -> bool {
    a == b || (a.is_number() && a.as_f64() == b.as_f64())
}

/// The end of a slider (its last step that is not past `max`) and where `x` stands on it.
fn on_steps(x: f64, min: f64, max: f64, step: Option<f64>) -> (f64, f64) {
    let Some(s) = step else { return (max, x.clamp(min, max)) };
    let last = ((max - min) / s + 1e-6).floor();
    (min + last * s, min + ((x.clamp(min, max) - min) / s).round().min(last) * s)
}

fn tune_path(a: &Args) -> PathBuf {
    look_path(a).with_file_name("tune.json")
}

/// The values in tune.json: none where there is no such file. Err: why it does not read. (Some editors put
/// a mark before the text.)
fn read_tune(p: &std::path::Path) -> Result<BTreeMap<String, Value>, String> {
    match crate::pack::read_to_string(p) {
        Ok(t) => serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Set in the context's data by a developer window made of panels (magnet.rs).
pub(super) fn panel_face() -> egui::Id {
    egui::Id::unique("dive_panel_face")
}

/// The system's fonts for what egui's own have no letters for, each where a system keeps it (the
/// first one found is read, once). The Noto one has all three languages.
const CJK: &str = "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc";
const SYSTEM: [(&str, &[&str]); 4] = [
    ("korean", &["C:/Windows/Fonts/malgun.ttf", "/System/Library/Fonts/AppleSDGothicNeo.ttc", "/usr/share/fonts/truetype/nanum/NanumGothic.ttf", CJK]),
    ("japanese", &["C:/Windows/Fonts/YuGothM.ttc", "C:/Windows/Fonts/msgothic.ttc", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", CJK]),
    ("chinese", &["C:/Windows/Fonts/msyh.ttc", "C:/Windows/Fonts/simsun.ttc", "/System/Library/Fonts/PingFang.ttc", "/System/Library/Fonts/Hiragino Sans GB.ttc",
                  "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", CJK]),
    // (Thai, Hebrew, Vietnamese and others)
    ("other", &["C:/Windows/Fonts/segoeui.ttf", "/System/Library/Fonts/Supplemental/Arial Unicode.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]),
];

fn system_fonts() -> &'static Vec<(&'static str, Arc<egui::FontData>)> {
    static FOUND: std::sync::OnceLock<Vec<(&'static str, Arc<egui::FontData>)>> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        let mut read: Vec<&str> = Vec::new();
        SYSTEM.iter().filter_map(|(name, places)| {
            let (p, bytes) = places.iter().find_map(|p| std::fs::read(p).ok().map(|b| (*p, b)))?;
            if read.contains(&p) {
                return None; // (one file for several languages: it is there already)
            }
            read.push(p);
            Some((*name, Arc::new(egui::FontData::from_owned(bytes))))
        }).collect()
    })
}

/// Which language's font goes first: Chinese characters look a little different in each. `text`: the
/// game's look.json. Its own letters tell (kana, Hangul; Chinese has neither).
fn first_font(text: &str) -> &'static str {
    let has = |r: std::ops::RangeInclusive<char>| text.chars().any(|c| r.contains(&c));
    if has('가'..='힣') {
        "korean"
    } else if has('\u{3040}'..='\u{30ff}') {
        "japanese"
    } else if has('\u{4e00}'..='\u{9fff}') {
        "chinese"
    } else {
        "korean"
    }
}

/// egui's own fonts, and behind them the system's.
fn with_system(found: Vec<(&'static str, Arc<egui::FontData>)>) -> egui::FontDefinitions {
    let mut f = egui::FontDefinitions::default();
    for (name, data) in found {
        f.font_data.insert(name.into(), data);
        for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            f.families.entry(fam).or_default().push(name.into());
        }
    }
    // (egui has it for code only. It has the signs of the tools' buttons: a Linux system with few fonts showed boxes for them)
    f.families.entry(egui::FontFamily::Proportional).or_default().push("Hack".into());
    f
}

/// The fonts: the system's behind egui's own, and the game's font (look.json "font") in front for
/// the game's own text ("game"; the tools keep theirs). `text`: see `first_font`.
pub(super) fn fonts(ctx: &egui::Context, game: Option<Vec<u8>>, text: &str) {
    let mut found: Vec<_> = system_fonts().clone();
    let first = first_font(text);
    found.sort_by_key(|(name, _)| *name != first);
    let mut f = with_system(found);
    // the panels beside the game's window: the system's plain face, near the design's (Inter)
    if ctx.data(|d| d.get_temp::<bool>(panel_face())).unwrap_or(false) {
        if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
            f.font_data.insert("panel".into(), Arc::new(egui::FontData::from_owned(bytes)));
            f.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "panel".into());
        }
    }
    let mut own = f.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(bytes) = game {
        f.font_data.insert("game".into(), Arc::new(egui::FontData::from_owned(bytes)));
        own.insert(0, "game".into());
    }
    f.families.insert(egui::FontFamily::Name("game".into()), own);
    ctx.set_fonts(f);
}

/// Whether the bytes are a font the text drawing can use. One it cannot read would end the window
/// when its first letter is laid out, so it is tried here first, on a context of its own.
fn font_reads(b: &[u8]) -> bool {
    if !(b.starts_with(&[0, 1, 0, 0]) || b.starts_with(b"OTTO") || b.starts_with(b"true") || b.starts_with(b"ttcf")) {
        return false;
    }
    let bytes = b.to_vec();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ok = std::panic::catch_unwind(move || {
        let ctx = egui::Context::default();
        let mut f = egui::FontDefinitions::empty();
        f.font_data.insert("try".into(), Arc::new(egui::FontData::from_owned(bytes)));
        f.families.insert(egui::FontFamily::Proportional, vec!["try".into()]);
        f.families.insert(egui::FontFamily::Monospace, vec!["try".into()]);
        ctx.set_fonts(f);
        ctx.run_ui(Default::default(), |ui| {
            let _ = ui.painter().layout_no_wrap("Aa0".into(), FontId::proportional(16.0), Color32::WHITE);
        }).textures_delta.clear(); // (it is shown nowhere: a debug build of egui wants that said)
    }).is_ok();
    std::panic::set_hook(hook);
    ok
}

/// The game's own text: its font when look.json names one.
pub(super) fn gfont(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("game".into()))
}

impl App {
    /// A look.json was read (at the start, and each time it changes).
    pub(super) fn own_look(&mut self, ctx: &egui::Context) {
        let dir = look_path(&self.play.args).parent().map(PathBuf::from).unwrap_or_default();
        let font = match &self.play.look.font {
            Some(name) => match crate::pack::read(&dir.join(name)) {
                // (a file that is not a font would end the window when its text is first drawn)
                Ok(b) if font_reads(&b) => Some(b),
                Ok(_) => {
                    self.notice(crate::say!("look.json font: {name}은 글꼴 파일(ttf, otf)이 아닙니다", "look.json font: {name} is not a font file (ttf, otf)"));
                    None
                }
                Err(e) => {
                    self.notice(format!("look.json font: {name}: {e}"));
                    None
                }
            },
            None => None,
        };
        let text = crate::pack::read_to_string(&look_path(&self.play.args)).unwrap_or_default();
        fonts(ctx, font, &text);
        // the style: look.json's own colours now, the draw code's as it draws
        self.play.strays.clear();
        self.own.told = 0;
        let style = self.play.look.style.clone();
        if let Some(e) = style.wrong() {
            self.notice(e);
        }
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            style.check_look(&v, &mut self.play.strays);
        }
        // the values set before
        let values = read_tune(&tune_path(&self.play.args));
        self.own.unread = values.is_err();
        self.own.tune = values.unwrap_or_else(|e| {
            self.notice(crate::say!("tune.json을 읽지 못해 맞춰 둔 조정값이 빠졌습니다: {e}", "tune.json could not be read, so the values set by hand are left out: {e}"));
            BTreeMap::new()
        });
        self.own.tuned_at = None;
        self.own.refused.clear();
    }

    /// Each frame: tell of new strays.
    pub(super) fn own_frame(&mut self) {
        let n = self.play.strays.len();
        if n == self.own.told {
            return;
        }
        let first = self.own.told == 0;
        self.own.told = n;
        let list: Vec<Value> = self.play.strays.iter().map(|(what, value, place)| json!({"what": what, "value": value, "where": place})).collect();
        if self.play.args.live {
            self.ask_launcher(json!({"t": "style", "strays": list}));
        } else {
            for (what, value, place) in &self.play.strays {
                eprintln!("style: {what} {value} ({place})");
            }
        }
        if first && self.tools {
            self.notice(crate::say!("스타일(look.json style)에서 벗어난 것이 있습니다: 개발자 도구의 \"상태\"에 {n}개", "Some things stray from the style (look.json style): {n} under \"State\" in the developer tools"));
        }
    }

    /// The strays, under the watch lines.
    pub(super) fn strays_list(&self, ui: &mut egui::Ui) {
        if self.play.strays.is_empty() {
            return;
        }
        ui.add_space(6.0);
        ui.label(egui::RichText::new(crate::say!("스타일에서 벗어난 것 {}", "Strays from the style {}", self.play.strays.len())).size(12.0).color(AMBER));
        for (what, value, place) in &self.play.strays {
            let what = match what.as_str() {
                "color" => crate::lang::t("색", "colour"),
                "line_width" => crate::lang::t("선 두께", "line width"),
                _ => crate::lang::t("글자 크기", "text size"),
            };
            ui.label(egui::RichText::new(format!("{what} {value} · {place}")).monospace().size(12.0).color(MUTED));
        }
    }

    fn tune_value(&self, t: &crate::look::Tune) -> Value {
        self.own.tune.get(&t.key).cloned().unwrap_or_else(|| t.value.clone())
    }

    /// False: the game does not take it.
    fn tune_send(&mut self, t: &crate::look::Tune, v: &Value, scripted: bool) -> bool {
        if self.play.s.looking() || (self.play.script.is_some() && !scripted) {
            return true; // (nobody was asked)
        }
        let cmd = json!({"type": t.command, "key": t.key, "value": v});
        let r = if self.play.s.next_paused() {
            self.own.fed_again(); // (a paused tick would drop it: the first that is not gets all of them)
            self.play.s.check(&cmd)
        } else {
            self.play.s.dispatch(cmd)
        };
        match r {
            Ok(()) => {
                self.own.refused.remove(&t.key);
                true
            }
            Err(e) => {
                if self.own.refused.get(&t.key) != Some(&e) {
                    self.notice(crate::say!("조정값 {:?}: 게임이 명령 {:?}을 받지 않습니다: {e}", "tune value {:?}: the game does not take the command {:?}: {e}", t.key, t.command));
                    self.own.refused.insert(t.key.clone(), e);
                }
                false
            }
        }
    }

    /// The set values go to the rules as commands (recorded like any other): when a play starts,
    /// and again when the game is at an earlier tick than last time (started anew, or played on
    /// from an earlier moment).
    pub(super) fn tune_feed(&mut self) {
        let now = (self.play.s.generation, self.play.s.tick());
        if self.play.look.tools.tune.is_empty() || self.own.tuned_at.is_some_and(|(g, t)| g == now.0 && t <= now.1) {
            self.own.tuned_at = Some(now);
            return;
        }
        self.own.tuned_at = Some(now);
        for t in self.play.look.tools.tune.clone() {
            let v = self.tune_value(&t);
            self.tune_send(&t, &v, false);
        }
    }

    /// The values set in the tools, and which of them the game does not take, for the developer window.
    pub(super) fn tune_now(&self) -> Value {
        json!([self.own.tune, self.own.refused])
    }

    /// ... as the game's window has them.
    pub(super) fn tune_seen(&mut self, v: &Value) {
        let all = |v: &Value| v.as_object().cloned().unwrap_or_default().into_iter();
        self.own.tune = all(&v[0]).collect();
        self.own.refused = all(&v[1]).map(|(k, v)| (k, v.as_str().unwrap_or("").to_string())).collect();
    }

    /// The developer window set a value: {"key", "value", "keep", "scripted"}.
    pub(super) fn tune_asked(&mut self, m: &Value) {
        let found = self.play.look.tools.tune.iter().find(|t| Some(t.key.as_str()) == m["key"].as_str()).cloned();
        if let Some(t) = found {
            self.tune_set(&t, m["value"].clone(), m["keep"] == Value::Bool(true), m["scripted"] == Value::Bool(true));
            self.far_tune_again(); // (it shows its own word for it until it is told: what the game did not take goes back)
        }
    }

    fn tune_set(&mut self, t: &crate::look::Tune, v: Value, keep: bool, scripted: bool) {
        if self.far_tools() {
            // (the rules are in the game's window, and so is tune.json's writer; shown here at once)
            if !self.play.s.looking() && self.tune_value(t) != v {
                if same(&v, &t.value) {
                    self.own.tune.remove(&t.key);
                } else {
                    self.own.tune.insert(t.key.clone(), v.clone());
                }
            }
            return self.far_do(json!({"do": "tune", "key": t.key, "value": v, "keep": keep, "scripted": scripted}));
        }
        // (a value that cannot go to the rules now is not taken: the panel would show what the game does not have)
        if self.play.s.looking() {
            if keep {
                self.notice(crate::lang::t("되감아 보는 중에는 조정값을 바꿀 수 없습니다 (Esc로 지금으로)", "Tune values cannot be changed while looking back (Esc returns to now)"));
            }
            return;
        }
        if self.tune_value(t) != v {
            if !self.tune_send(t, &v, scripted) {
                return; // (not shown and not kept: the panel says what the game has)
            }
            if same(&v, &t.value) {
                self.own.tune.remove(&t.key);
            } else {
                self.own.tune.insert(t.key.clone(), v);
            }
        }
        if keep {
            match self.tune_write(&t.key) {
                Ok(()) => {
                    self.by_hand(json!({"what": "tune", "name": t.label, "value": self.tune_value(t)}));
                    // (it is the person's own work, and no part of what an AI changes meanwhile)
                    if self.play.args.live {
                        self.ask_launcher(json!({"t": "tuned"}));
                    }
                }
                Err(e) => self.notice(crate::say!("tune.json을 쓰지 못했습니다: {e}", "tune.json could not be written: {e}")),
            }
        }
    }

    /// The values into tune.json, `set` the one that is new. One that does not read (a comma too many, zeros
    /// after a power cut) has what was set by hand in it all the same: it is put aside, not written over.
    fn tune_write(&mut self, set: &str) -> std::io::Result<()> {
        let path = tune_path(&self.play.args);
        match read_tune(&path) {
            Ok(there) if self.own.unread => {
                // (somebody mended it meanwhile: its values count again)
                for (k, v) in there.into_iter().filter(|(k, _)| k != set) {
                    self.own.tune.entry(k).or_insert(v);
                }
                self.own.fed_again();
            }
            Ok(_) => {}
            Err(_) => {
                let name = (1..).map(|n| if n == 1 { "tune.json.bad".to_string() } else { format!("tune.json.bad{n}") })
                    .find(|n| !path.with_file_name(n).exists()).unwrap_or_default();
                std::fs::rename(&path, path.with_file_name(&name))?;
                self.notice(crate::say!("읽을 수 없던 tune.json은 {name}로 남겨 두었습니다", "The tune.json that could not be read is kept as {name}"));
            }
        }
        self.own.unread = false;
        crate::session::write_whole(&path, &(serde_json::to_string_pretty(&self.own.tune).unwrap_or_default() + "\n"))
    }

    /// (scripts: {"t": "do_tune", "key", "value"})
    pub(super) fn tune_script(&mut self, m: &Value) {
        let found = self.play.look.tools.tune.iter().find(|t| Some(t.key.as_str()) == m["key"].as_str()).cloned();
        match found {
            Some(t) => self.tune_set(&t, m["value"].clone(), true, true),
            None => eprintln!("tune: no such key {}", m["key"]),
        }
    }

    /// The "조정" panel: what the game's maker may set freely, as the game (its AI) listed it.
    pub(super) fn tune_panel(&mut self, ui: &mut egui::Ui) {
        let list = self.play.look.tools.tune.clone();
        egui::ScrollArea::vertical().id_salt("tune_scroll").auto_shrink([false, false]).show(ui, |ui| {
            if list.is_empty() {
                ui.label(egui::RichText::new(crate::lang::t("마음대로 정해도 되는 값(속도, 흔들림, 밝기 등)을 AI에게 여기에 올려 달라고 하면 \
                    슬라이더로 바로 바꿀 수 있습니다 (look.json의 tools.tune)", "Ask the AI to put values that are yours to choose (speed, shake, brightness) here, \
                    and you can change them with sliders right away (tools.tune in look.json)")).size(12.0).color(FAINT));
                return;
            }
            for t in &list {
                let now = self.tune_value(t);
                let (mut next, mut keep, mut done, mut not) = (now.clone(), false, false, None);
                let refused = self.own.refused.get(&t.key).map(|e| crate::say!("게임이 이 값을 받지 않습니다: {e}", "The game does not take this value: {e}"));
                ui.horizontal_wrapped(|ui| {
                    let name = ui.add_sized([96.0, 18.0], egui::Label::new(egui::RichText::new(&t.label).size(12.0).color(if refused.is_some() { RED } else { MUTED })).truncate());
                    if let Some(n) = refused.as_ref().or(t.note.as_ref()) {
                        name.on_hover_text(n);
                    }
                    if !t.choices.is_empty() {
                        for c in &t.choices {
                            let on = now.as_str() == Some(c);
                            if ui.add(egui::Button::new(egui::RichText::new(c).size(12.0).color(if on { TEXT } else { MUTED })).fill(if on { CHIP } else { LINE_SOFT })).clicked() {
                                (next, keep, done) = (json!(c), true, true);
                            }
                        }
                    } else if let Some(mut b) = now.as_bool() {
                        if ui.checkbox(&mut b, "").changed() {
                            (next, keep, done) = (json!(b), true, true);
                        }
                    } else {
                        // (the value the game starts with is on the slider whatever its ends are)
                        let start = t.value.as_f64().unwrap_or(t.min);
                        let whole = self.whole(t.min, t.step, "$value", &json!({"type": t.command, "value": "$value"}));
                        let s = slider(ui, now.as_f64().unwrap_or(t.min), t.min.min(start), t.max.max(start), t.step, whole);
                        (keep, done, not) = (s.off, s.done, s.not);
                        if let Some(v) = s.to {
                            next = v;
                        }
                    }
                    if !same(&now, &t.value) && ui.add(egui::Button::new(egui::RichText::new("↺").size(12.0)).frame(false)).on_hover_text(crate::lang::t("처음 값으로", "Back to the first value")).clicked() {
                        (next, keep, done) = (t.value.clone(), true, true);
                    }
                });
                self.refocus_game |= done;
                if let Some(text) = not {
                    self.notice(format!("{}: {}", t.label, no_number(&text)));
                }
                if next != now || keep {
                    self.tune_set(t, next, keep, false);
                }
            }
        });
    }

    /// The launcher's {"t": "choices", "id", "title", "items": [{"label", "note", "picture"}]}: an AI
    /// offers these and waits. No items: they are gone (answered elsewhere, or given up).
    pub(super) fn choices_set(&mut self, ctx: &egui::Context, m: &Value) {
        let cards: Vec<Card> = m["items"].as_array().into_iter().flatten().enumerate().map(|(n, it)| {
            let picture = it["picture"].as_str().and_then(|p| load_image(std::path::Path::new(p)).ok())
                .map(|(img, _)| ctx.load_texture(format!("choice{n}"), img, egui::TextureOptions::LINEAR));
            Card { label: it["label"].as_str().unwrap_or("").to_string(), note: it["note"].as_str().unwrap_or("").to_string(), picture }
        }).collect();
        self.offered = !cards.is_empty(); // (the game waits for the answer)
        self.own.choices = self.offered.then(|| Choices { id: m["id"].as_str().unwrap_or("").to_string(), title: m["title"].as_str().unwrap_or("").to_string(), cards });
    }

    /// An offer that came, its end, and a script's answer are taken up.
    pub(super) fn offers(&mut self, ctx: &egui::Context) {
        if let Some(m) = self.choices_new.take() {
            self.choices_set(ctx, &m);
        }
        if let Some(n) = self.choose_new.take() {
            self.choose(n);
        }
    }

    pub(super) fn choosing(&self) -> bool {
        self.own.choices.is_some()
    }

    /// The answer: `n` from 0, or None for "none of these".
    pub(super) fn choose(&mut self, n: Option<usize>) {
        let Some(c) = self.own.choices.take() else { return };
        self.offered = false;
        let msg = json!({"t": "choose", "id": c.id, "n": n});
        if self.play.args.live {
            self.ask_launcher(msg);
        } else {
            eprintln!("choose {msg}");
        }
        self.refocus_game = true;
    }

    /// The window the choices are in: an ordinary one, over the middle of the game's window as it opens.
    pub(super) fn choices_builder(&mut self, ctx: &egui::Context, title: &str) -> egui::ViewportBuilder {
        let n = self.own.choices.as_ref().map_or(3, |c| c.cards.len().max(1)) as f32;
        let size = Vec2::new((n * 300.0 + 28.0).clamp(480.0, 960.0), 400.0);
        if self.choices_at.is_none() {
            // (over the game's window, which is another process's: it says where it is)
            self.choices_at = self.far.game_rect.or(ctx.input(|i| i.viewport().inner_rect)).map(|r| (r.center() - size / 2.0).max(Pos2::ZERO));
        }
        let b = egui::ViewportBuilder::default().with_title(title).with_inner_size(size).with_resizable(false).with_taskbar(self.magnet.is_none());
        match self.choices_at {
            Some(at) => b.with_position(at),
            None => b,
        }
    }

    /// Its close button: none of these.
    pub(super) fn choices_closed(&mut self) {
        self.choose(None);
    }

    pub(super) fn choices_popup(&mut self, ui: &mut egui::Ui) {
        let rect = self.glass(ui);
        self.choices_cards(ui, rect, false);
    }

    /// The choices over the game area, where the tools have no windows of their own (--no-tools).
    pub(super) fn choices_overlay(&mut self, ui: &mut egui::Ui, game: Rect) {
        self.choices_cards(ui, game, true);
    }

    /// The choices side by side in `game`; a click picks one. `dim`: darken what is under them.
    fn choices_cards(&mut self, ui: &mut egui::Ui, game: Rect, dim: bool) {
        let Some(c) = &self.own.choices else { return };
        let p = ui.painter_at(game);
        if dim {
            p.rect_filled(game, 0, Color32::from_black_alpha(215));
        }
        let z = (game.width() / 960.0).clamp(0.5, 2.0);
        p.text(Pos2::new(game.center().x, game.min.y + 26.0 * z), egui::Align2::CENTER_CENTER, &c.title, FontId::proportional(20.0 * z), TEXT);
        p.text(Pos2::new(game.center().x, game.min.y + 50.0 * z), egui::Align2::CENTER_CENTER, crate::lang::t("AI가 낸 안입니다. 하나를 누르면 그것으로 갑니다", "Proposals from the AI. Click one to go with it"), FontId::proportional(12.0 * z), FAINT);
        let n = c.cards.len() as f32;
        let gap = 14.0 * z;
        let w = (game.width() - gap * (n + 1.0)) / n;
        let top = game.min.y + 72.0 * z;
        let mut picked = None;
        for (i, card) in c.cards.iter().enumerate() {
            let x = game.min.x + gap + (w + gap) * i as f32;
            let ph = card.picture.as_ref().map_or(w * 9.0 / 16.0, |t| w * t.resolution()[1] as f32 / t.resolution()[0].max(1) as f32).min(game.height() * if dim { 0.6 } else { 0.5 });
            let r = Rect::from_min_size(Pos2::new(x, top), Vec2::new(w, ph + 64.0 * z));
            let resp = ui.interact(r, Id::unique(("choice", i)), Sense::click());
            let on = resp.hovered();
            p.rect_filled(r, 10, if on { Color32::from_gray(52) } else { Color32::from_gray(32) });
            p.rect_stroke(r, 10, Stroke::new(if on { 2.0 } else { 1.0 }, if on { BLUE } else { Color32::from_gray(70) }), StrokeKind::Inside);
            let pic = Rect::from_min_size(r.min + Vec2::splat(6.0), Vec2::new(w - 12.0, ph - 6.0));
            match &card.picture {
                Some(t) => {
                    p.image(t.id(), pic, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    p.rect_filled(pic, 6, Color32::BLACK);
                    p.text(pic.center(), egui::Align2::CENTER_CENTER, crate::lang::t("그림 없음", "no picture"), FontId::proportional(12.0 * z), FAINT);
                }
            }
            p.text(Pos2::new(r.min.x + 10.0, r.min.y + ph + 8.0 * z), egui::Align2::LEFT_TOP, format!("{}. {}", i + 1, card.label), FontId::proportional(15.0 * z), TEXT);
            let g = p.layout(card.note.clone(), FontId::proportional(12.0 * z), MUTED, w - 20.0);
            p.galley(Pos2::new(r.min.x + 10.0, r.min.y + ph + 30.0 * z), g, MUTED);
            if resp.clicked() {
                picked = Some(Some(i));
            }
        }
        let words = p.layout_no_wrap(crate::lang::t("다 아님 (프롬프트에 원하는 것을 적기)", "None of these (say what you want in the prompt)").into(), FontId::proportional(12.0 * z), TEXT);
        // (the words are longer in one language than in the other)
        let wide = (words.size().x + 32.0 * z).max(250.0 * z);
        let none = Rect::from_center_size(Pos2::new(game.center().x, game.max.y - 24.0 * z), Vec2::new(wide, 28.0 * z));
        let resp = ui.interact(none, Id::unique("choice_none"), Sense::click());
        p.rect_filled(none, 8, if resp.hovered() { Color32::from_gray(60) } else { Color32::from_gray(36) });
        p.galley(none.center() - words.size() / 2.0, words, TEXT);
        if resp.clicked() {
            picked = Some(None);
        }
        if let Some(n) = picked {
            self.choose(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{frame, rect, Rebuilt, Win};
    use super::*;

    /// A sign without a font is an empty box. What a system has is not known; what comes with the engine is.
    #[test]
    fn every_sign_the_window_writes_is_in_a_font_that_comes_with_it() {
        let mut files = vec![PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        let mut signs: BTreeMap<char, String> = BTreeMap::new();
        while let Some(p) = files.pop() {
            if p.is_dir() {
                files.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            let code = std::fs::read_to_string(&p).unwrap();
            for (n, line) in code.lines().enumerate() {
                let mut quoted = false;
                let mut before = ' ';
                for (i, c) in line.char_indices() {
                    if !quoted && line[i..].starts_with("//") {
                        break; // (a remark)
                    }
                    quoted ^= c == '"' && before != '\\' && before != '\'';
                    before = c;
                    // (letters are the language's, not signs)
                    if !c.is_ascii() && !c.is_alphabetic() {
                        signs.entry(c).or_insert_with(|| format!("{}:{}", p.display(), n + 1));
                    }
                }
            }
        }
        assert!(signs.contains_key(&'▶') && signs.contains_key(&'·'), "the source was read: {signs:?}");
        let ctx = egui::Context::default();
        ctx.set_fonts(with_system(Vec::new()));
        let mut none = Vec::new();
        ctx.run_ui(Default::default(), |ui| ui.ctx().fonts_mut(|f| none = signs.iter().filter(|(c, _)| !f.has_glyph(&FontId::proportional(12.0), **c)).collect()))
            .textures_delta.clear();
        assert!(none.is_empty(), "no font for {none:?}");
    }

    #[test]
    fn a_value_between_two_steps_is_shown_at_the_nearest_and_stays_there() {
        assert_eq!(on_steps(0.36, 0.0, 1.0, Some(0.1)), (1.0, 0.4), "0.36 stands at 0.4");
        assert_eq!(on_steps(44.0, 0.0, 100.0, Some(5.0)), (100.0, 45.0));
        assert_eq!(on_steps(10.0, 0.0, 10.0, Some(4.0)), (8.0, 8.0), "the last step is not past the end");
        assert_eq!(on_steps(-3.0, 0.0, 10.0, None), (10.0, 0.0));
        // shown again it stands where it stood: nothing to call a change
        for step in [0.1, 0.25, 0.3, 1.0 / 3.0, 7.0] {
            for n in 0..200 {
                let (end, at) = on_steps(n as f64 * 0.173, 0.5, 30.0, Some(step));
                assert_eq!(on_steps(at, 0.5, end, Some(step)), (end, at), "{step} {n}");
            }
        }
    }

    #[test]
    fn a_rail_ends_where_it_is_written_and_knows_a_value_past_its_ends() {
        use std::f64::consts::PI;
        // (rounded for the eye, π would be past itself)
        for end in [PI, 2.0 / 3.0, 1e-7 / 3.0, 5e-30] {
            let rail = Rail::new(end, -end, end, None, false);
            for (x, at) in [(end, end), (-end, -end), (end / 7.0, end / 7.0), (0.0, 0.0)] {
                let v = rail.value(x).as_f64().unwrap();
                assert!((-end..=end).contains(&v) && (v - at).abs() <= end * 1e-8, "{v} for {at} of {end}");
                assert_eq!(rail.value(v), rail.value(x), "written again it is the same");
            }
        }
        assert_eq!(Rail::new(0.0, -PI, PI, None, false).value(PI), json!(PI));
        assert_eq!(Rail::new(0.0, 0.0, 1.0, Some(0.1), false).value(0.1 + 0.2), json!(0.3));
        for (now, step, whole, at) in [(5000.0, None, false, 5000.0), (100.25, Some(5.0), false, 100.25), (-1.0, Some(5.0), true, -1.0), (104.0, Some(30.0), true, 104.0), (97.0, Some(30.0), true, 90.0)] {
            let rail = Rail::new(now, 0.0, 100.0, step, whole);
            assert_eq!((rail.at, rail.value(rail.at)), (at, as_written(at)), "{now} by {step:?}");
        }
    }

    #[test]
    fn a_number_is_read_as_it_is_written() {
        for (t, x) in [("1000", Some(1000.0)), ("1,000", Some(1000.0)), (" −12,345,678.25 ", Some(-12345678.25)), ("1 000", Some(1000.0)), (".5", Some(0.5)), ("5.", Some(5.0)), ("1e3", Some(1000.0)), ("+7", Some(7.0)),
                       ("1,5", None), ("1,0000", None), (",000", None), ("1.000,5", None), ("", None), ("-", None), ("열", None), ("inf", None), ("nan", None), ("5x", None)] {
            assert_eq!(number_in(t), x, "{t:?}");
        }
    }

    #[test]
    fn a_slider_nobody_touches_changes_nothing() {
        let ctx = egui::Context::default();
        for (now, min, max, step, whole) in [(0.35, 0.0, 1.0, Some(0.1), false), (44.0, 0.0, 100.0, Some(5.0), true), (1234.0, 0.0, 9999.0, Some(100.0), true),
                                             (0.123456789, 0.0, 1.0, None, false), (40.5, 0.5, 99.0, None, true), (500.0, 0.0, 1.0, None, false), (3.0, 0.0, 10.0, Some(0.1), true)] {
            for _ in 0..3 {
                let mut got = None;
                frame(&ctx, egui::RawInput::default(), |ui| {
                    let s = slider(ui, now, min, max, step, whole);
                    got = Some((s.held || s.off || s.done, s.not, s.to));
                });
                assert_eq!(got, Some((false, None, None)), "{now} in {min}..{max} by {step:?}");
            }
        }
    }

    #[test]
    fn a_whole_result_is_written_as_a_whole_number() {
        // a click on the slider's end: 20 (not 20.0: rules may ask for a whole number), or the last step before it
        for (step, there) in [(None, json!(20)), (Some(8.0), json!(16))] {
            let ctx = egui::Context::default();
            let (mut got, mut end) = (None, None);
            for down in [None, Some(true), Some(false)] {
                let events = down.zip(end).into_iter().flat_map(|(pressed, pos)| [egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]).collect();
                frame(&ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                    let line = ui.horizontal(|ui| slider(ui, 10.5, 0.0, 20.0, step, false));
                    end = Some(line.response.rect.left_center() + Vec2::new(RAIL_W - 1.0, 0.0));
                    got = got.take().or(line.inner.to);
                });
            }
            assert_eq!(got.map(|v| v.to_string()), Some(there.to_string()));
        }
    }

    #[test]
    fn a_value_set_back_to_the_first_one_is_not_kept_however_it_is_written() {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "조정", "parts": [{"part": "tune"}]}]));
        let t: crate::look::Tune = serde_json::from_value(json!({"label": "무게", "key": "weight", "value": 1.0, "min": 0, "max": 2})).unwrap();
        w.app.play.look.tools.tune = vec![t.clone()];
        // (the shop adds half a pound a tick)
        for (set, kept, weight) in [(json!(1.5), json!({"weight": 1.5}), 2.0), (json!(1), json!({}), 1.5)] {
            w.app.tune_set(&t, set, true, false);
            assert_eq!(json!(w.app.own.tune), kept);
            let file = std::fs::read_to_string(tune_path(&w.app.play.args)).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&file).unwrap(), kept);
            w.ticks(1);
            assert_eq!(w.state("weight"), weight);
        }
        assert!(same(&json!(1), &json!(1.0)) && !same(&json!(1), &json!("1")) && !same(&json!(0), &json!(false)));
    }

    /// The shop with its weight in the panel, 1 to begin with and up to 9 (it adds half a pound a tick).
    fn tuned() -> (Win, crate::look::Tune) {
        let mut w = Win::over::<Rebuilt>(json!([{"name": "조정", "parts": [{"part": "tune"}]}]));
        let t: crate::look::Tune = serde_json::from_value(json!({"label": "무게", "key": "weight", "value": 1.0, "min": 0, "max": 9})).unwrap();
        w.app.play.look.tools.tune = vec![t.clone()];
        w.ticks(1);
        assert_eq!(w.state("weight"), 1.5, "the panel's value goes in with the first tick");
        (w, t)
    }

    #[test]
    fn a_tune_json_that_does_not_read_is_put_aside_and_never_written_over() {
        let (mut w, t) = tuned();
        let (path, ctx) = (tune_path(&w.app.play.args), egui::Context::default());
        let kept = || serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap();
        // a comma too many, zeros after a power cut, another code for the letters, no names
        let broken = [&b"{\"weight\": 3, \"speed\": 7,}"[..], &[0; 40], b"\xff\xfe{\0}\0", b"[3, 7]"];
        for (n, bytes) in broken.into_iter().enumerate() {
            std::fs::write(&path, bytes).unwrap();
            w.app.own_look(&ctx);
            assert!(w.app.own.tune.is_empty() && w.app.notices.back().unwrap().1.starts_with("tune.json을 읽지 못해"), "{:?}", w.app.notices);
            w.app.tune_set(&t, json!(4.0), true, false);
            let aside = if n == 0 { "tune.json.bad".to_string() } else { format!("tune.json.bad{}", n + 1) };
            assert_eq!((std::fs::read(path.with_file_name(&aside)).unwrap(), kept()), (bytes.to_vec(), json!({"weight": 4.0})));
            assert!(w.app.notices.back().unwrap().1.contains(&aside));
        }
        // it broke while the window had the values: those are written, and what stood there is kept
        std::fs::write(&path, "{").unwrap();
        w.app.tune_set(&t, json!(5.0), true, false);
        assert_eq!((std::fs::read(path.with_file_name("tune.json.bad5")).unwrap(), kept()), (b"{".to_vec(), json!({"weight": 5.0})));
    }

    #[test]
    fn a_tune_json_that_was_mended_meanwhile_counts_again() {
        let (mut w, t) = tuned();
        let (path, ctx) = (tune_path(&w.app.play.args), egui::Context::default());
        // (the shop takes every value of its panel for the weight, so the last one is what it has)
        w.app.play.look.tools.tune.push(crate::look::Tune { key: "speed".into(), ..t.clone() });
        for (set, all) in [(4.0, json!({"weight": 4.0, "speed": 7})), (1.0, json!({"speed": 7}))] {
            std::fs::write(&path, "{\"weight\": 3, \"speed\": 7,}").unwrap();
            w.app.own_look(&ctx);
            w.ticks(1);
            std::fs::write(&path, "{\"weight\": 3, \"speed\": 7}").unwrap();
            w.app.tune_set(&t, json!(2.0), false, false);
            w.app.tune_set(&t, json!(set), true, false);
            assert_eq!((json!(w.app.own.tune), serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap()), (all.clone(), all));
            assert!(!path.with_file_name("tune.json.bad").exists());
            w.ticks(1);
            assert_eq!(w.state("weight"), 7.5, "the rules get all of them");
            w.app.tune_set(&t, json!(2.0), true, false);
            w.ticks(1);
            assert_eq!(w.state("weight"), 2.5, "and the next time what was set");
        }
        // (a mark before the text is no fault, and the last file is whole until the new one takes its name)
        std::fs::write(&path, "\u{feff}{\"weight\": 3}").unwrap();
        let held = path.with_file_name("held");
        std::fs::hard_link(&path, &held).unwrap();
        w.app.own_look(&ctx);
        assert_eq!(json!(w.app.own.tune), json!({"weight": 3}));
        w.app.tune_set(&t, json!(4.0), true, false);
        assert_eq!(std::fs::read_to_string(&held).unwrap(), "\u{feff}{\"weight\": 3}");
    }

    #[test]
    fn a_value_typed_in_the_panel_is_kept_once_and_one_only_clicked_is_not() {
        let (mut w, _) = tuned();
        let kept = |w: &Win| std::fs::read_to_string(tune_path(&w.app.play.args)).ok().map(|t| serde_json::from_str::<Value>(&t).unwrap());
        let number = rect(&w.tab["area"]).left_top() + Vec2::new(96.0 + 8.0 + 100.0 + 8.0 + 14.0, 10.0);
        w.click(number);
        w.key(Key::Enter);
        w.click(number);
        w.type_in("2");
        assert_eq!((kept(&w), json!(w.app.own.tune)), (None, json!({})));
        w.type_in(".5");
        w.key(Key::Enter);
        assert_eq!((kept(&w), json!(w.app.own.tune)), (Some(json!({"weight": 2.5})), json!({"weight": 2.5})));
        w.ticks(1);
        assert_eq!(w.state("weight"), 3.0);
    }

    #[test]
    fn the_panels_numbers_are_whole_in_the_narrowest_window() {
        for wide in [220.0, 260.0, 392.0] {
            let mut w = Win::over::<Rebuilt>(json!([{"name": "조정", "parts": [{"part": "tune"}]}]));
            w.app.play.look.tools.tune = serde_json::from_value(json!([{"label": "어둠", "key": "dark", "value": 44, "min": 0, "max": 100, "step": 1},
                {"label": "아주 긴 이름의 조정값", "key": "weight", "value": 1234.5, "min": 0, "max": 9999}])).unwrap();
            w.app.own.tune.insert("dark".into(), json!(70)); // (set to another: the button that takes it back stands beside it)
            w.wide = wide;
            w.frame(Vec::new());
            w.frame(Vec::new());
            let end = rect(&w.tab["area"]).right();
            for (label, number) in [("어둠", "70"), ("아주 긴 이름의 조정값", "1234.5")] {
                let (of, at) = (w.word(label), w.words().into_iter().find(|t| t.0 == number).unwrap_or_else(|| panic!("no {number} in {:?}", w.words())).1);
                assert!(at.right() <= end && (at.center().y - of.y).abs() < 6.0, "{number} at {at:?}, beside {label} at {of:?}, of {end} at {wide}");
            }
            assert!(w.words().iter().any(|t| t.0 == "↺" && t.1.right() <= end));
        }
    }

    #[test]
    fn a_knob_that_is_held_still_sets_its_value_once() {
        let ctx = egui::Context::default();
        for (min, max) in [(0.0, 1.0), (0.0, 1e-6), (-3.0, 1.0 / 3.0), (0.0, 1e9)] {
            let (mut now, mut set, mut left) = (min, Vec::new(), Pos2::ZERO);
            let mut go = |at: Vec2, down: Option<bool>| {
                let events = [Some(egui::Event::PointerMoved(left + at)), down.map(|pressed| egui::Event::PointerButton { pos: left + at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() })];
                frame(&ctx, egui::RawInput { events: events.into_iter().flatten().collect(), focused: true, ..Default::default() }, |ui| {
                    let line = ui.horizontal(|ui| slider(ui, now, min, max, None, false));
                    left = line.response.rect.left_center();
                    now = line.inner.to.as_ref().and_then(Value::as_f64).unwrap_or(now);
                    set.extend(line.inner.to);
                });
                set.len()
            };
            go(Vec2::ZERO, None);
            for (n, x) in [37.3, 61.7, 83.0].into_iter().enumerate() {
                go(Vec2::new(x, 0.0), (n == 0).then_some(true));
                let after = go(Vec2::new(x, 0.0), None);
                for _ in 0..20 {
                    assert_eq!(go(Vec2::new(x, 0.0), None), after, "{min}..{max} at {x}");
                }
                assert!(after <= 2 * (n + 1), "{after}");
            }
            go(Vec2::new(83.0, 0.0), Some(false));
        }
    }

    #[test]
    fn a_value_set_right_before_a_pause_goes_in_when_the_pause_is_over() {
        let (mut w, t) = tuned();
        w.app.tune_set(&t, json!(4.0), true, false);
        w.app.pause_key();
        w.ticks(3);
        assert_eq!((w.state("paused"), w.state("weight")), (&json!(true), &json!(1.5)));
        w.app.pause_key();
        w.ticks(1);
        assert_eq!(w.state("weight"), 4.5);
        w.ticks(1);
        assert_eq!(w.state("weight"), 5.0, "once");
    }

    #[test]
    fn the_letters_of_the_game_say_which_language_goes_first() {
        assert_eq!(first_font(r#"{"title": "시작"}"#), "korean");
        assert_eq!(first_font(r#"{"title": "ゲームを始める"}"#), "japanese");
        assert_eq!(first_font(r#"{"title": "开始游戏"}"#), "chinese");
        assert_eq!(first_font(r#"{"title": "Start"}"#), "korean");
    }

    #[test]
    fn the_button_for_none_of_the_proposals_has_room_for_its_words() {
        for (korean, none) in [(false, "None of these"), (true, "다 아님")] {
            crate::lang::set(korean);
            for n in [2, 3] {
                let mut w = Win::new(json!([{"name": "t", "parts": []}]));
                fonts(&w.ctx, None, "");
                w.app.choices_set(&w.ctx, &json!({"id": "x", "title": "Which mood?", "items": vec![json!({"label": "dusk", "note": "calm colours"}); n]}));
                let screen = Rect::from_min_size(Pos2::ZERO, w.app.choices_builder(&w.ctx, "").inner_size.unwrap());
                w.out = frame(&w.ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| w.app.choices_popup(ui));
                let words = w.words().into_iter().find(|t| t.0.starts_with(none)).unwrap().1;
                let button = w.boxes().into_iter().map(|b| b.0).filter(|b| b.contains(words.center())).min_by(|a, b| a.area().total_cmp(&b.area())).unwrap();
                assert!(button.contains_rect(words.expand2(Vec2::new(4.0, 0.0))), "{n} proposals: {none}... is {:.0} px wide, its button {:.0}", words.width(), button.width());
            }
        }
    }
}
