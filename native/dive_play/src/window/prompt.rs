//! The prompt at the foot of the developer window, and the menu its + opens over it (the layout
//! of the design drawn for it).
//!
//!   [ Tick | File | Screen | Image ]         over the + while open
//!   [+  Prompt                        (↑)]
//! What was chosen to go with the text shows as chips over it.

use super::*;

const BAR: f32 = 58.0;
const CHIPS: f32 = 30.0;
const MENU: Vec2 = Vec2::new(236.0, 152.0);
const ROW: f32 = 34.0;
const SIZE: f32 = 16.0;

/// The prompt's and the + menu's measures.
struct Look {
    bar: f32,
    font: f32,
    /// the +: its middle from the left, half the length of its strokes
    plus: (f32, f32),
    /// the send button: its middle from the right, its size
    send: (f32, f32),
    /// the text box: from the left, above and below, and its own margin
    edit: (f32, f32, f32, i8),
    /// the menu's rows: their height, the first one's top, their inset and their text's
    row: (f32, f32, f32, f32),
}

/// In one window with the tools.
const ONE: Look = Look { bar: BAR, font: SIZE, plus: (26.0, 9.0), send: (27.0, 34.0), edit: (46.0, 13.0, 6.0, 6), row: (ROW, 8.0, 6.0, 10.0) };
/// Under the game's window, as drawn in the design.
const OWN: Look = Look { bar: 63.0, font: 24.0, plus: (32.0, 12.0), send: (36.0, 42.0), edit: (55.0, 13.0, 12.0, 2), row: (44.0, 12.0, 7.0, 11.0) };
const ITEMS: [(&str, &str, &str); 4] = [
    ("Tick", "이 순간에 게임을 멈추고 적습니다 (F12). 다시 누르면 계속합니다", "Stops the game at this moment to write (F12). Click again to go on"),
    ("File", "파일을 붙입니다: 글 파일이나 그림", "Attach a file: a text file or a picture"),
    ("Screen", "보낼 때 지금 게임 화면의 그림을 함께 보냅니다. 누르면 켜고 끕니다", "Sends a picture of the game screen along. Click to turn on and off"),
    ("Image", "그림 파일을 붙입니다. 복사한 그림은 Ctrl+V로, 파일은 끌어다 놓아도 됩니다", "Attach a picture file. A copied picture comes in with Ctrl+V, a file can be dropped on the window"),
];

pub(super) struct Prompt {
    /// the bar's height, with the chips and the lines of text as last drawn
    h: f32,
    menu: bool,
    /// a Hangul syllable (or another input method's text) is being composed in the box
    composing: bool,
    /// frames until the text is sent: Enter came while a syllable was composed, and the syllable
    /// is put into the text with or just after that Enter
    send_soon: u8,
}

impl Default for Prompt {
    fn default() -> Self {
        Prompt { h: BAR, menu: false, composing: false, send_soon: 0 }
    }
}

impl App {
    fn measures(&self) -> &'static Look {
        if self.magnet.is_some() { &OWN } else { &ONE }
    }

    pub(super) fn attach_menu_open(&mut self, open: bool) {
        self.bar.menu = open;
    }

    /// How tall the prompt is, with its chips and lines of text as last drawn.
    pub(super) fn bar_h(&self) -> f32 {
        self.bar.h
    }

    /// The + menu over the prompt, in `rect` of the same window.
    fn attach_menu(&mut self, ui: &egui::Ui, rect: Rect) {
        egui::Area::new(Id::unique("attach_menu")).order(egui::Order::Foreground).fade_in(false).fixed_pos(rect.min).show(ui.ctx(), |ui| {
            ui.allocate_exact_size(rect.size(), Sense::hover());
            ui.painter().rect_filled(rect, 10, BG);
            ui.painter().rect_stroke(rect, 10, Stroke::new(1.0, CHIP), StrokeKind::Inside);
            self.attach_rows(ui, rect);
        });
    }

    pub(super) fn attach_menu_is_open(&self) -> bool {
        self.bar.menu
    }

    /// The menu's rows, and what a click on one does.
    pub(super) fn attach_rows(&mut self, ui: &egui::Ui, rect: Rect) {
        let on = [self.reporting, false, self.attach.screen, false];
        let mut chosen = None;
        let look = self.measures();
        let (tall, first, inset, text) = look.row;
        for (n, (name, ko, en)) in ITEMS.iter().enumerate() {
            let tip = &crate::lang::t(ko, en);
            let row = Rect::from_min_size(rect.min + Vec2::new(inset, first + n as f32 * tall), Vec2::new(rect.width() - 2.0 * inset, tall));
            let r = ui.interact(row, Id::unique(("attach_item", n)), Sense::click()).on_hover_text(*tip);
            if r.hovered() {
                // (the design's chosen row is darker than the menu)
                ui.painter().rect_filled(row, 8, if self.magnet.is_some() { Color32::from_black_alpha(110) } else { CHIP });
            }
            ui.painter().text(row.left_center() + Vec2::new(text, 0.0), egui::Align2::LEFT_CENTER, *name, FontId::proportional(look.font), TEXT);
            if on[n] {
                // a tick mark: this goes with the text
                let c = row.right_center() - Vec2::new(18.0, 0.0);
                let s = Stroke::new(2.0, TEXT);
                ui.painter().line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(-2.0, 5.0)], s);
                ui.painter().line_segment([c + Vec2::new(-2.0, 5.0), c + Vec2::new(7.0, -5.0)], s);
            }
            if r.clicked() {
                chosen = Some(n);
            }
        }
        let Some(n) = chosen else { return };
        self.bar.menu = false;
        self.focus_prompt = true;
        match n {
            0 if self.reporting => self.cancel_report(),
            0 => self.reporting = true,
            2 => {
                self.attach.screen = !self.attach.screen;
                self.notice(if self.attach.screen { crate::lang::t("보낼 때 게임 화면이 함께 갑니다", "The game screen goes along when you send") } else { crate::lang::t("게임 화면은 빼고 보냅니다", "The game screen is left out") });
            }
            _ if self.play.args.live => self.ask_launcher(json!({"t": "pick", "kind": if n == 3 { "image" } else { "file" }})),
            _ => self.notice(crate::lang::t("파일을 창에 끌어다 놓으세요 (--no-live에서는 파일 선택 창이 없습니다)", "Drop the file on the window (--no-live has no file dialog)")),
        }
    }

    /// What goes with the text. A click on a chip takes its thing out again.
    fn chips(&mut self, ui: &egui::Ui, mut x: f32, y: f32) {
        if self.reporting && chip(ui, &mut x, y, "prompt_moment", format!("Tick {}  ×", self.play.s.tick()), RED, CHIP,
                                  crate::lang::t("이 순간에 멈춰 있습니다. 누르면 계속합니다", "Stopped at this moment. Click to go on")).clicked() {
            self.cancel_report();
        }
        let point = self.pointed.as_ref().map(|p| p.label());
        if let Some(label) = point {
            if chip(ui, &mut x, y, "prompt_point", format!("◎ {label}  ×"), AMBER, CHIP, crate::lang::t("이 대상에 대한 말로 보냅니다. 누르면 뺍니다", "Sent as being about this. Click to remove")).clicked() {
                self.pointed = None;
            }
        }
        let mut out = None;
        for (n, f) in self.attach.files.iter().enumerate() {
            let name: String = if f.label.chars().count() > 16 { f.label.chars().take(15).chain(['…']).collect() } else { f.label.clone() };
            if chip(ui, &mut x, y, &format!("prompt_file{n}"), format!("{name}  ×"), TEXT, CHIP,
                    &crate::say!("{}: 함께 보냅니다. 누르면 뺍니다", "{}: goes along. Click to remove", f.label)).clicked() {
                out = Some(n);
            }
        }
        if let Some(n) = out {
            self.attach.files.remove(n);
        }
    }

    /// The text box in `rect` (UI Pattern Atlas "Prompt Input"): grows to 120 px, Enter sends,
    /// Shift+Enter adds a line. Enter while a Hangul syllable is composed sends too, with that syllable.
    pub(super) fn prompt_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        // (beside the game's window the bar is a window of its own: it has no box inside it)
        let alone = self.magnet.is_some();
        if !alone {
            ui.painter().rect_filled(rect, 14, WELL);
        }
        if self.reporting || !alone {
            let edge = if self.reporting { Stroke::new(1.5, RED) } else { Stroke::new(1.0, LINE_SOFT) };
            ui.painter().rect_stroke(rect, if alone { 8 } else { 14 }, edge, StrokeKind::Inside);
        }
        let has_chips = self.reporting || self.pointed.is_some() || !self.attach.files.is_empty();
        let top = if has_chips { CHIPS } else { 0.0 };
        if has_chips {
            self.chips(ui, rect.min.x + 12.0, rect.min.y + 6.0 + CHIPS / 2.0);
        }
        // the + and the send button stay on the last line
        let look = self.measures();
        let line = rect.max.y - if alone { (look.bar - 2.0) / 2.0 } else { look.bar / 2.0 };
        let plus = Rect::from_center_size(Pos2::new(rect.min.x + look.plus.0, line), Vec2::splat(look.plus.1 * 2.0 + 14.0));
        let menu = Rect::from_min_size(Pos2::new(rect.min.x, rect.min.y - 6.0 - MENU.y), MENU);
        let r = ui.interact(plus, Id::unique("prompt_plus"), Sense::click()).on_hover_text(crate::lang::t("함께 보낼 것: Tick, File, Screen, Image", "To send along: Tick, File, Screen, Image"));
        if r.hovered() || self.bar.menu {
            ui.painter().rect_filled(plus, 8, WELL);
        }
        let (c, s) = (plus.center(), Stroke::new(1.8, TEXT));
        let arm = look.plus.1;
        ui.painter().line_segment([c - Vec2::new(arm, 0.0), c + Vec2::new(arm, 0.0)], s);
        ui.painter().line_segment([c - Vec2::new(0.0, arm), c + Vec2::new(0.0, arm)], s);
        if r.clicked() {
            self.bar.menu = !self.bar.menu;
        } else if self.bar.menu && !r.hovered() && ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !menu.contains(p))) {
            self.bar.menu = false; // a press anywhere else
        }
        let send = Rect::from_center_size(Pos2::new(rect.max.x - look.send.0, line), Vec2::splat(look.send.1));
        let (left, above, below, margin) = look.edit;
        let edit_rect = Rect::from_min_max(Pos2::new(rect.min.x + left, rect.min.y + above + top), Pos2::new(send.min.x - 6.0, rect.max.y - below));
        let to_ai = self.agent && self.mode == Mode::Ai;
        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        if esc && self.bar.menu {
            self.bar.menu = false;
        } else if esc && ui.memory(|m| m.focused() == Some(prompt_id())) {
            self.cancel_report();
            ui.memory_mut(|m| m.surrender_focus(prompt_id()));
            self.refocus_game = true;
        }
        let was_composing = self.bar.composing;
        let mut ime = false;
        ui.input(|i| for e in &i.events {
            if let egui::Event::Ime(e) = e {
                ime = true;
                match e {
                    egui::ImeEvent::Preedit { text, .. } => self.bar.composing = !text.is_empty(),
                    egui::ImeEvent::Commit(_) => self.bar.composing = false,
                    _ => {}
                }
            }
        });
        let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
        let mut out = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(edit_rect), |ui| {
            egui::ScrollArea::vertical().id_salt("prompt_scroll").max_height(120.0).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::multiline(&mut self.prompt).id(prompt_id()).frame(egui::Frame::NONE).desired_rows(1)
                    .desired_width(edit_rect.width()).font(FontId::proportional(look.font)).text_color(TEXT)
                    .return_key(Some(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, Key::Enter)))
                    // (Esc is this box's own, above: egui would only take the caret away)
                    .event_filter(egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() })
                    .margin(egui::Margin::symmetric(4, margin)));
                out = Some(r);
            });
        });
        let r = out.expect("prompt drawn");
        if self.prompt.is_empty() {
            // (egui's own hint is too faint on glass)
            let at = Pos2::new(edit_rect.min.x + 4.0, line);
            ui.painter_at(edit_rect.expand2(Vec2::new(0.0, 8.0))).text(at, egui::Align2::LEFT_CENTER, "Prompt", FontId::proportional(look.font), MUTED);
        }
        if self.focus_prompt {
            r.request_focus();
            self.focus_prompt = false;
        }
        // Enter sends. The Enter that ends a Hangul syllable sends as well, once the syllable is in
        // the text (it comes with that Enter or a frame after it), so one Enter is enough
        let mut go = false;
        if r.has_focus() && enter {
            if ime || was_composing || self.bar.composing {
                self.bar.send_soon = 2;
            } else {
                go = true;
            }
        }
        if self.bar.send_soon > 0 {
            self.bar.send_soon -= 1;
            go |= self.bar.send_soon == 0;
        }
        let empty = self.prompt.trim().is_empty();
        let p = ui.painter().clone();
        p.circle_filled(send.center(), look.send.1 / 2.0, Color32::BLACK);
        p.circle_stroke(send.center(), look.send.1 / 2.0 - 0.5, Stroke::new(1.0, CHIP));
        if to_ai && self.ai_busy {
            // while the agent works the send button is its stop button (one request at a time)
            p.rect_filled(Rect::from_center_size(send.center(), Vec2::splat(12.0)), 2, TEXT);
            if ui.interact(send, Id::unique("prompt_stop"), Sense::click()).on_hover_text(crate::lang::t("AI 멈추기", "Stop the AI")).clicked() {
                self.stop_agent();
            }
            go = false;
        } else {
            let (c, s) = (send.center(), Stroke::new(2.0, if empty { FAINT } else { TEXT }));
            p.line_segment([c + Vec2::new(0.0, 7.0), c + Vec2::new(0.0, -7.0)], s);
            p.line_segment([c + Vec2::new(-5.5, -1.5), c + Vec2::new(0.0, -7.0)], s);
            p.line_segment([c + Vec2::new(5.5, -1.5), c + Vec2::new(0.0, -7.0)], s);
            let b = ui.interact(send, Id::unique("prompt_send"), if empty { Sense::hover() } else { Sense::click() })
                .on_hover_text(if to_ai { crate::lang::t("AI에게 보내기 (지금 플레이 기록과 함께)", "Send to the AI (with the recording of the play so far)") } else { crate::lang::t("보내기 (버그 신고)", "Send (bug report)") });
            go |= b.clicked();
        }
        if go && !empty {
            self.bar.menu = false;
            self.send_report();
            ui.memory_mut(|m| m.surrender_focus(prompt_id()));
            self.refocus_game = true; // back to the game
        }
        self.bar.h = (r.rect.height().min(120.0) + 26.0).max(look.bar) + top;
        // (beside the game's window the menu is a window of its own: magnet.rs)
        if self.bar.menu && self.magnet.is_none() {
            self.attach_menu(ui, menu);
        }
    }
}
