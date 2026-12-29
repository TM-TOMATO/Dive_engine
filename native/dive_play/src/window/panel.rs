//! The developer window: status and controls, the timeline, the three parts (the talk with the AI,
//! the bugs, a look at the game), the line of notices and the prompt.

use super::*;

/// A small rounded label in the prompt's chip row; `left` moves past it.
pub(super) fn chip(ui: &egui::Ui, left: &mut f32, y: f32, id: &str, label: String, fg: Color32, bg: Color32, hover: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label, FontId::proportional(12.0), fg);
    let r = Rect::from_min_size(Pos2::new(*left, y - g.size().y / 2.0 - 4.0), g.size() + Vec2::new(16.0, 8.0));
    let resp = ui.interact(r, Id::unique(id), Sense::click()).on_hover_text(hover);
    ui.painter().rect_filled(r, 8, bg);
    if resp.hovered() {
        ui.painter().rect_stroke(r, 8, Stroke::new(1.0, fg), StrokeKind::Inside);
    }
    ui.painter().galley(r.min + Vec2::new(8.0, 4.0), g, fg);
    *left = r.max.x + 6.0;
    resp
}

/// The panel's parts.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Ai,
    Bugs,
    Look,
}

const ATTENTION_H: f32 = 84.0;
/// The line of notices over the prompt, the most its record is tall, and how long a notice is new.
const NOTE_H: f32 = 24.0;
const RECORD_H: f32 = 280.0;
const FRESH_S: f32 = 4.0;
pub(super) const PAD: f32 = 12.0;

/// How long ago, in a word or two.
fn ago(s: f32) -> String {
    match s as u64 {
        0..=4 => crate::lang::t("방금", "just now").to_string(),
        n @ 5..=59 => crate::say!("{n}초 전", "{n}s ago"),
        n @ 60..=3599 => crate::say!("{}분 전", "{}m ago", n / 60),
        n => crate::say!("{}시간 전", "{}h ago", n / 3600),
    }
}

/// A value of the state as it is written, the beginning of a very long one.
fn value_text(v: &Value) -> String {
    let t = v.to_string();
    match t.char_indices().nth(600) {
        Some((at, _)) => format!("{}…{}", &t[..at], v.as_array().map_or(String::new(), |a| crate::say!(" (모두 {}개)", " ({} in all)", a.len()))),
        None => t,
    }
}

impl App {
    /// Where the developer window first opens: beside the game's window. From then on it is the
    /// user's to place and size (the game's window does not move it).
    pub(super) fn dev_place(&mut self, ctx: &egui::Context) {
        if self.dev_at.is_some() {
            return;
        }
        let (outer, screen) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size));
        if let Some(o) = outer {
            let (wide, w) = (screen.map_or(f32::INFINITY, |s| s.x), self.dev_size.x + 16.0);
            // right of the game window; left of it, or over its right part, where the screen ends
            let x = if o.max.x + GAP + w <= wide {
                o.max.x + GAP
            } else if o.min.x - GAP - w >= 0.0 {
                o.min.x - GAP - w
            } else {
                (wide - w - GAP).max(0.0)
            };
            self.dev_at = Some(Pos2::new(x, o.min.y.max(0.0)));
        }
    }

    /// The developer window is gone: its close button was pressed (it said so as it went), or its process
    /// ended. The game plays on, whatever it was held for there, and the window comes back where it was.
    pub(super) fn dev_close(&mut self, how: &str) {
        self.dev_open = false;
        self.notices_open = false;
        self.stop(false);
        (self.reporting, self.picking, self.pointed) = (false, false, None);
        self.look_end();
        self.notice(crate::say!("{how}. 게임 창에서 신고 키(F12)를 누르면 다시 열립니다", "{how}. The report key (F12) in the game window opens it again"));
    }

    /// The glass over all a window draws in. Returns its place.
    pub(super) fn glass(&mut self, ui: &egui::Ui) -> Rect {
        let rect = ui.max_rect();
        self.glass.paint(ui, rect);
        rect
    }

    /// Show one of the developer window's own windows. `shot`: save its picture there, and count it.
    pub(super) fn tool_window(&mut self, ctx: &egui::Context, w: ToolWindow, shot: Option<(PathBuf, Arc<std::sync::atomic::AtomicUsize>)>) {
        ctx.show_viewport_immediate(w.id, w.builder, |ui, _class| {
            let c = ui.ctx().clone();
            self.glass.follow(&c, &w.title);
            self.take_files(&c);
            if c.input(|i| i.viewport().close_requested()) {
                (w.closed)(self);
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| (w.draw)(self, ui));
            if let Some((path, saved)) = shot.clone() {
                c.request_screenshot(move |img| {
                    save_png(&path, &img);
                    saved.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                });
            }
        });
    }

    /// Scripted run, each frame of it: the game window's picture, taken from the seventh, closes the game.
    /// Now and then the system does not show a frame, and the picture asked for with it never comes: it is
    /// asked for again (the moment shown is the same), or the window would stand there for good.
    pub(super) fn save_window(&self, ctx: &egui::Context, path: PathBuf) {
        const AGAIN: u32 = 90;
        if self.shot_frames < 7 || !(self.shot_frames - 7).is_multiple_of(AGAIN) {
            return;
        }
        let (c2, saved, lost) = (ctx.clone(), self.shot_saved.clone(), self.shot_lost.clone());
        ctx.request_screenshot(move |img| {
            if !saved.swap(true, std::sync::atomic::Ordering::SeqCst) {
                *lost.lock().unwrap() = write_png(&path, &img).err();
                c2.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
            }
        });
    }

    /// The developer window, top to bottom: status and controls, the timeline and the three parts
    /// (they take the room there is); at its foot "look at the chat" while that holds, the line
    /// of notices and the prompt. Beside the game's window (magnet.rs) the prompt is a window of
    /// its own, and this one is a panel moved and sized by the hand.
    pub(super) fn dev_window(&mut self, ui: &mut egui::Ui) {
        let rect = self.glass(ui);
        let float = self.magnet.is_some();
        self.panel_handle(ui, magnet::TOOLS, rect, 48.0);
        let bar = Rect::from_min_max(Pos2::new(rect.min.x + PAD, rect.max.y - PAD - self.bar_h()), rect.max - Vec2::splat(PAD));
        let bar = if float { Rect::from_min_max(Pos2::new(bar.min.x, bar.max.y + 6.0), Pos2::new(bar.max.x, bar.max.y + 6.0)) } else { bar };
        let note = Rect::from_min_max(Pos2::new(bar.min.x, bar.min.y - 6.0 - NOTE_H), Pos2::new(bar.max.x, bar.min.y - 6.0));
        let mut floor = note.min.y - 6.0;
        if self.attention.is_some() && self.attention != self.attention_closed {
            let a = Rect::from_min_max(Pos2::new(bar.min.x, floor - ATTENTION_H), Pos2::new(bar.max.x, floor));
            floor = a.min.y - 8.0;
            self.attention_banner(ui, a);
        }
        let title = self.panel_title(ui, rect);
        let body = Rect::from_min_max(rect.min + Vec2::new(PAD + 2.0, PAD + title), Pos2::new(rect.max.x - PAD - 2.0, floor));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            self.status_block(ui);
            ui.add_space(6.0);
            self.controls(ui);
            ui.add_space(4.0);
            self.timeline(ui);
            ui.add_space(8.0);
            self.tabs(ui, body.max.y);
        });
        self.notice_line(ui, note);
        if !float {
            self.prompt_bar(ui, bar);
        }
        self.panel_grip(ui, rect);
        if self.notices_open {
            self.notice_record(ui, note);
        }
    }

    /// "Look at the chat": the chat waits for the user there.
    fn attention_banner(&mut self, ui: &egui::Ui, rect: Rect) {
        let Some((sure, text)) = self.attention.clone() else { return };
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 10, WELL);
        p.rect_stroke(rect, 10, Stroke::new(1.5, AMBER), StrokeKind::Inside);
        p.circle_filled(Pos2::new(rect.min.x + 16.0, rect.min.y + 18.0), 4.5, AMBER);
        let title = if sure { crate::lang::t("대화창에서 승인을 기다립니다", "Waiting for approval in the chat") } else { crate::lang::t("대화창을 확인해 주세요", "Please check the chat") };
        p.text(Pos2::new(rect.min.x + 28.0, rect.min.y + 18.0), egui::Align2::LEFT_CENTER, title, FontId::proportional(14.0), TEXT);
        let more = match (sure, text.is_empty()) {
            (true, false) => text,
            (true, true) => crate::lang::t("AI가 할 일을 허락할지 대화창에서 묻고 있습니다", "The chat is asking whether to allow what the AI wants to do").to_string(),
            (false, _) => crate::lang::t("요청을 받은 대화창에서 한동안 소식이 없습니다. 승인을 기다리고 있을 수 있습니다", "The chat that took the request has been quiet for a while. It may be waiting for approval").to_string(),
        };
        let g = p.layout(more, FontId::proportional(12.0), MUTED, rect.width() - 28.0);
        p.galley(Pos2::new(rect.min.x + 14.0, rect.min.y + 32.0), g, MUTED);
        let x = Rect::from_center_size(Pos2::new(rect.max.x - 16.0, rect.min.y + 18.0), Vec2::splat(22.0));
        let r = ui.interact(x, Id::unique("attention_close"), Sense::click()).on_hover_text(crate::lang::t("닫기", "Close"));
        p.text(x.center(), egui::Align2::CENTER_CENTER, "×", FontId::proportional(16.0), if r.hovered() { TEXT } else { MUTED });
        if r.clicked() {
            self.attention_closed = self.attention.clone();
            self.refocus_game = true;
        }
    }

    /// The last notice, in one line; a click opens the record of them all. While pointing: what to do.
    fn notice_line(&mut self, ui: &egui::Ui, rect: Rect) {
        let r = ui.interact(rect, Id::unique("notice_line"), Sense::click()).on_hover_text(crate::lang::t("알림: 누르면 지금까지의 알림을 모두 봅니다", "Notices: click to see them all"));
        if r.hovered() || self.notices_open {
            ui.painter().rect_filled(rect, 6, WELL);
        }
        let p = ui.painter_at(rect);
        let count = crate::say!("알림 {} {}", "Notices {} {}", self.notices.len(), if self.notices_open { "▾" } else { "▴" });
        let count = p.text(Pos2::new(rect.max.x - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, count, FontId::proportional(11.0), FAINT);
        let (text, c) = if self.picking {
            (crate::lang::t("게임 화면에서 가리킬 대상이나 위치를 클릭 · Esc 취소", "Click what or where you mean in the game · Esc cancels").to_string(), AMBER)
        } else {
            match self.notices.back() {
                Some((t, m)) => (m.replace('\n', " "), if t.elapsed().as_secs_f32() < FRESH_S { TEXT } else { MUTED }),
                None => (crate::lang::t("알림이 없습니다", "No notices").to_string(), FAINT),
            }
        };
        // one line: the end is cut (the record has it whole)
        let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(12.0), c);
        job.wrap = egui::text::TextWrapping::truncate_at_width((count.min.x - rect.min.x - 16.0).max(0.0));
        let g = p.layout_job(job);
        p.galley(Pos2::new(rect.min.x + 8.0, rect.center().y - g.size().y / 2.0), g, c);
        if r.clicked() {
            self.notices_open = !self.notices_open;
        }
    }

    /// The record of the notices over their line: the oldest at the top, the last at the bottom.
    fn notice_record(&mut self, ui: &egui::Ui, line: Rect) {
        let h = RECORD_H.min(line.min.y - ui.max_rect().min.y - 2.0 * PAD).max(80.0);
        let rect = Rect::from_min_max(Pos2::new(line.min.x, line.min.y - 4.0 - h), Pos2::new(line.max.x, line.min.y - 4.0));
        let mut close = false;
        egui::Area::new(Id::unique("notice_record")).order(egui::Order::Foreground).fade_in(false).fixed_pos(rect.min).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, CHIP)).corner_radius(8).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_width(rect.width() - 18.0);
                ui.set_height(rect.height() - 18.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(crate::lang::t("알림 기록", "Notices so far")).size(12.0).color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.add(egui::Button::new(egui::RichText::new("×").size(14.0).color(MUTED)).frame(false)).on_hover_text(crate::lang::t("닫기", "Close")).clicked();
                    });
                });
                if self.notices.is_empty() {
                    ui.label(egui::RichText::new(crate::lang::t("아직 알림이 없습니다", "No notices yet")).size(12.0).color(FAINT));
                }
                egui::ScrollArea::vertical().id_salt("notices").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for (t, m) in &self.notices {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(&format!("{}  ", ago(t.elapsed().as_secs_f32())), 0.0, egui::TextFormat::simple(FontId::proportional(11.0), FAINT));
                        job.append(m, 0.0, egui::TextFormat::simple(FontId::proportional(12.0), MUTED));
                        ui.label(job);
                    }
                });
            });
        });
        // a press anywhere else in the window closes it
        let away = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !line.contains(p)));
        if close || away {
            self.notices_open = false;
        }
    }

    pub(super) fn status(&self) -> (&'static str, Color32) {
        if self.reporting {
            (crate::lang::t("신고 중", "Reporting"), RED)
        } else if self.play.s.looking() {
            (crate::lang::t("되감기", "Looking back"), BLUE)
        } else if self.ai_busy {
            (crate::lang::t("AI 작업 중", "AI working"), BLUE)
        } else if self.building {
            (crate::lang::t("빌드 중", "Building"), AMBER)
        } else if self.stopped() {
            (crate::lang::t("멈춤", "Paused"), AMBER)
        } else if self.menu.is_some() {
            (crate::lang::t("게임 메뉴 · 틱은 흐름", "Game menu · ticks run"), AMBER)
        } else if self.play.game_paused() {
            (crate::lang::t("게임 일시정지 · 틱은 흐름", "Game paused · ticks run"), AMBER)
        } else if self.play.completed() {
            (crate::lang::t("클리어", "Cleared"), GREEN)
        } else {
            (crate::lang::t("실행 중", "Running"), GREEN)
        }
    }

    pub(super) fn status_block(&mut self, ui: &mut egui::Ui) {
        let (label, c) = self.status();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, c);
            ui.label(egui::RichText::new(label).color(TEXT).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // (while looking back: the tick shown and the tick the game is at)
                let tick = if self.play.s.looking() { crate::say!("틱 {} / {}", "tick {} / {}", self.play.s.tick(), self.play.s.live_tick()) } else { crate::say!("틱 {}", "tick {}", self.play.s.tick()) };
                ui.label(egui::RichText::new(tick).monospace().size(12.0).color(MUTED));
                // (the names have what the tick leaves of the line)
                let names = egui::RichText::new(format!("{} · {}", self.play.s.game, self.play.s.level_name)).color(MUTED);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(names).truncate()));
            });
        });
        if let Some(e) = &self.build_error {
            let first = e.lines().find(|l| l.contains("error")).unwrap_or(crate::lang::t("빌드 실패", "build failed"));
            ui.label(egui::RichText::new(crate::say!("빌드 실패: {first}", "Build failed: {first}")).size(12.0).color(RED))
                .on_hover_text(e.as_str());
        }
    }

    /// The stop / go-on button does what it says.
    pub(super) fn stop_pressed(&mut self) {
        if self.stopped() { self.play_on() } else { self.stop(true) }
    }

    /// "One tick" can be pressed.
    pub(super) fn can_step(&self) -> bool {
        self.stopped() && !self.reporting && self.menu.is_none() && !self.play.s.looking()
    }

    /// The buttons, each with its name: more of what each does shows on hover.
    pub(super) fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            // (the design's panel is narrower: the row stays one line with the sound button)
            if self.magnet.is_some() {
                ui.spacing_mut().button_padding.x = 5.0;
                ui.spacing_mut().item_spacing.x = 3.0;
            }
            let button = |t: egui::RichText| egui::Button::new(t.size(12.0)).min_size(Vec2::new(30.0, 24.0));
            let small = |t: &str| button(t.into());
            let tip = crate::lang::t("게임의 시간을 멈추고 다시 흐르게 합니다. 개발자 도구의 멈춤이라 틱이 흐르지 않습니다 (게임 안의 일시정지와 다릅니다)", "Stops the game\'s time and lets it run again. This is the developer tools\' stop, so no tick passes (unlike the game\'s own pause)");
            if ui.add(small(if self.stopped() { crate::lang::t("▶ 계속", "▶ Resume") } else { crate::lang::t("▮▮ 멈춤", "▮▮ Pause") })).on_hover_text(tip).clicked() && !self.reporting {
                self.stop_pressed();
                self.refocus_game = true;
            }
            if ui.add_enabled(self.can_step(), small(crate::lang::t("▸ 한 틱", "▸ One tick"))).on_hover_text(crate::lang::t("멈춘 동안 한 틱만 진행", "One tick forward while stopped")).clicked() {
                self.advance(1, &|_| false);
            }
            if ui.add(small(crate::lang::t("↺ 다시 시작", "↺ Restart"))).on_hover_text(crate::lang::t("레벨과 look.json을 새로 읽고 처음부터", "Read the level and look.json again and start over")).clicked() {
                self.restart();
                self.refocus_game = true;
            }
            let tip = crate::lang::t("가리키기: 누른 뒤 게임 화면에서 대상이나 위치를 클릭하면 다음 말에 함께 갑니다. Alt+클릭으로 바로 가리킬 수도 있습니다", "Point: click this, then click a thing or a place in the game, and it goes with what you say next. Alt+click points right away");
            if ui.add(small(crate::lang::t("◎ 가리키기", "◎ Point")).selected(self.picking)).on_hover_text(tip).clicked() {
                self.picking = !self.picking;
                self.refocus_game = true;
            }
            // (the game's sound: the game's window has it)
            if let Some(muted) = self.far.muted {
                let note = egui::RichText::new("♪");
                if ui.add(button(if muted { note.weak().strikethrough() } else { note })).on_hover_text(if muted { crate::lang::t("소리 켜기", "Sound on") } else { crate::lang::t("소리 끄기", "Sound off") }).clicked() {
                    self.far_do(json!({"do": "mute"}));
                    self.refocus_game = true;
                }
            }
            // speed: one button that steps through the speeds (right click: back)
            let n = SPEEDS.iter().position(|x| (self.speed - x).abs() < 1e-6).unwrap_or(2);
            let r = ui.add(small(&format!("{}×", SPEEDS[n]))).on_hover_text(crate::lang::t("속도: 누르면 빨라지고, 오른쪽 클릭하면 느려집니다", "Speed: click for faster, right-click for slower"));
            if r.clicked() {
                self.speed = SPEEDS[(n + 1) % SPEEDS.len()];
                self.refocus_game = true;
            } else if r.secondary_clicked() {
                self.speed = SPEEDS[(n + SPEEDS.len() - 1) % SPEEDS.len()];
                self.refocus_game = true;
            }
        });
    }

    fn tab(&self) -> Tab {
        match self.detail {
            None | Some(Detail::Review) => Tab::Ai,
            Some(Detail::Reports) => Tab::Bugs,
            Some(_) => Tab::Look,
        }
    }

    /// The panel's three parts, one at a time: the talk with the AI (and what it changed), the
    /// bugs, a look at the game. `floor`: how far down the panel may reach.
    pub(super) fn tabs(&mut self, ui: &mut egui::Ui, floor: f32) {
        let (tab, changes) = (self.tab(), self.review.items.len());
        let items = [
            (Tab::Ai, if changes == 0 { crate::lang::t("AI 대화", "AI chat").to_string() } else { crate::say!("AI 대화 · 변경 {changes}", "AI chat · {changes} changes") }, crate::lang::t("AI와 주고받은 것, AI가 바꾼 것을 남길지 되돌릴지", "What you and the AI said, and whether to keep or undo what the AI changed")),
            (Tab::Bugs, crate::say!("버그 {}", "Bugs {}", self.reports.len() + self.hunt_waiting()), crate::lang::t("버그 리포트, 자동 버그 찾기와 그 후보", "Bug reports, the bug hunt and its candidates")),
            (Tab::Look, if self.play.strays.is_empty() { crate::lang::t("도구", "Tools").to_string() } else { crate::lang::t("도구 !", "Tools !").to_string() }, crate::lang::t("이 게임의 도구: 상태, 엔티티, 이벤트, 조정할 값과 게임이 따로 둔 탭", "This game\'s tools: state, entities, events, values to tune and the tabs the game adds")),
        ];
        let top = ui.cursor().min.y;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            for (t, name, tip) in items {
                let on = tab == t;
                let r = ui.add(egui::Label::new(egui::RichText::new(name).size(13.0).color(if on { TEXT } else { MUTED })).sense(Sense::click())).on_hover_text(tip);
                if on {
                    ui.painter().hline(r.rect.x_range(), r.rect.max.y + 4.0, Stroke::new(2.0, TEXT));
                }
                if r.clicked() {
                    self.detail = match t {
                        Tab::Ai => None,
                        Tab::Bugs => Some(Detail::Reports),
                        Tab::Look => Some(Detail::Watch),
                    };
                    self.refocus_game = true;
                }
            }
        });
        let y = ui.cursor().min.y.max(top + 21.0);
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, LINE_SOFT));
        ui.add_space(8.0);
        // what is left down to the floor, for the part that scrolls
        let room = |ui: &egui::Ui, most: f32| (floor - ui.cursor().min.y - 18.0).min(most).max(90.0);
        let well = |ui: &mut egui::Ui, h: f32, inside: &mut dyn FnMut(&mut egui::Ui)| {
            egui::Frame::new().fill(WELL).corner_radius(8).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(h);
                inside(ui);
            });
        };
        match self.tab() {
            Tab::Ai => {
                if changes > 0 {
                    ui.label(egui::RichText::new(crate::say!("AI가 바꾼 것 {changes}", "Changed by the AI {changes}")).size(12.0).color(MUTED));
                    let h = room(ui, DETAIL_H + 90.0).min((floor - ui.cursor().min.y) * 0.55);
                    well(ui, h.max(90.0), &mut |ui| self.review_list(ui));
                    ui.add_space(8.0);
                }
                let h = room(ui, f32::INFINITY) + 16.0;
                self.conversation(ui, h);
            }
            Tab::Bugs => {
                let h = room(ui, f32::INFINITY);
                well(ui, h, &mut |ui| self.reports_list(ui));
            }
            Tab::Look => {
                // the game's own tabs (look.json tools.tabs; the four ready-made ones if it names none)
                let names = self.tool_tab_names();
                self.look_tab = self.look_tab.min(names.len().saturating_sub(1));
                if !names.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                        for (n, (name, bad)) in names.iter().enumerate() {
                            let mut said = if *bad { format!("{name} !") } else { name.clone() };
                            if self.is_detached(name) {
                                said.push_str(crate::lang::t(" (창)", " (window)"));
                            }
                            let t = egui::RichText::new(said).size(12.0).color(if *bad { RED } else { TEXT });
                            if ui.add(egui::Button::new(t).selected(self.look_tab == n).min_size(Vec2::new(0.0, 22.0))).clicked() {
                                self.look_tab = n;
                                self.refocus_game = true;
                            }
                        }
                        let here = &names[self.look_tab].0;
                        if !self.is_detached(here) {
                            let t = egui::RichText::new(crate::lang::t("새 창으로", "New window")).size(11.0).color(FAINT);
                            if ui.add(egui::Button::new(t).frame(false)).on_hover_text(crate::lang::t("이 탭을 따로 창으로 띄웁니다. 그 창을 닫으면 여기로 돌아옵니다", "Opens this tab as a window of its own. Closing that window brings it back here")).clicked() {
                                let here = here.clone();
                                self.detach(&here);
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                let (h, n) = (room(ui, f32::INFINITY), self.look_tab);
                let out = names.get(n).filter(|(name, _)| self.is_detached(name)).map(|(name, _)| name.clone());
                well(ui, h, &mut |ui| match &out {
                    None => self.tool_tab(ui, n),
                    Some(name) => {
                        ui.label(egui::RichText::new(crate::lang::t("이 탭은 따로 띄운 창에 있습니다", "This tab is in a window of its own")).size(12.0).color(FAINT));
                        ui.horizontal(|ui| {
                            if ui.button(crate::lang::t("그 창 보기", "Show that window")).clicked() {
                                self.detached_front(ui.ctx(), name);
                            }
                            if ui.button(crate::lang::t("여기로 가져오기", "Bring it back here")).clicked() {
                                self.attach(name);
                            }
                        });
                    }
                });
            }
        }
    }

    /// The game's own lines (look.json tools.watch), then the frame rate and the build.
    pub(super) fn watch(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("watch_scroll").auto_shrink([false, false]).show(ui, |ui| {
            let counts = self.play.s.counts();
            // (a line longer than the panel is wide goes on below)
            let label = |w: &crate::look::Watch| ui.painter().layout_no_wrap(w.label.clone(), FontId::proportional(12.0), MUTED).size().x;
            let wide = ui.available_width() - 12.0;
            let names = self.play.look.tools.watch.iter().map(label).fold(0.0, f32::max).min(wide / 2.0);
            egui::Grid::new("watch").num_columns(2).spacing([12.0, 2.0]).max_col_width((wide - names).max(60.0)).show(ui, |ui| {
                for w in &self.play.look.tools.watch {
                    ui.label(egui::RichText::new(&w.label).color(MUTED).size(12.0));
                    let c = self.play.ctx_of(&w.of, self.selected, &counts);
                    ui.add(egui::Label::new(egui::RichText::new(w.text.render(&c)).monospace().size(12.0).color(TEXT)).wrap());
                    ui.end_row();
                }
            });
            if self.play.look.tools.watch.is_empty() {
                ui.label(egui::RichText::new(crate::lang::t("look.json의 tools.watch에 줄을 적으면 여기에 보입니다", "Lines written in look.json\'s tools.watch show here")).size(12.0).color(FAINT));
            }
            self.strays_list(ui);
            ui.add_space(4.0);
            ui.label(egui::RichText::new(format!("{:.0} fps   build {}", self.fps, build_id(&self.play.args))).monospace().size(12.0).color(FAINT));
        });
    }

    /// Whom the list of entities shows: the one chosen, else the player.
    pub(super) fn looked_at(&self) -> Option<i64> {
        self.selected.or_else(|| self.play.s.player()?["id"].as_i64())
    }

    pub(super) fn inspector(&mut self, ui: &mut egui::Ui) {
        let s = &self.play.s;
        let label = |e: &Value| format!("#{} {}{}", e["id"], e["kind"].as_str().unwrap_or("?"),
                                        if e["alive"] == Value::Bool(false) { crate::lang::t(" (죽음)", " (dead)") } else { "" });
        // the game's own state (its globals: a board, a deck, the score), first in the list; a game
        // without entities has nothing else
        let state = self.tool.state || s.entities().next().is_none();
        // (with nobody chosen it is about the player, who is not chosen by that)
        let (shown, player) = (self.looked_at(), self.selected.is_none());
        let current = match shown.and_then(|id| s.entity(id)).map(label) {
            _ if state => crate::lang::t("게임 상태", "Game state").into(),
            Some(who) if player => crate::say!("{who} (고른 것이 없으면 조종하는 엔티티)", "{who} (the entity you control, when nothing is picked)"),
            Some(who) => who,
            None => crate::lang::t("선택 없음", "Nothing picked").into(),
        };
        let mut pick = None;
        egui::ComboBox::from_id_salt("ent").selected_text(current).width(ui.available_width()).show_ui(ui, |ui| {
            if ui.selectable_label(state, crate::lang::t("게임 상태", "Game state")).clicked() {
                pick = Some(None);
            }
            for e in s.entities().take(2000) {
                if ui.selectable_label(!state && e["id"].as_i64() == shown, label(e)).clicked() {
                    pick = Some(e["id"].as_i64());
                }
            }
        });
        if let Some(p) = pick {
            self.tool.state = p.is_none();
            self.selected = p.or(self.selected);
            self.refocus_game = true;
        }
        ui.add_space(6.0);
        let (f, first): (Map<String, Value>, Vec<String>) = if state {
            let own = ["entities", "left_out", "rng", "next_id", "seed", "tick", "paused"];
            (self.play.s.snap.as_object().into_iter().flatten().filter(|(k, _)| !own.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(), Vec::new())
        } else {
            let Some(e) = self.looked_at().and_then(|id| self.play.s.entity(id)) else { return };
            (Play::fields(e), self.play.look.tools.fields.get(e["kind"].as_str().unwrap_or("")).cloned().unwrap_or_default())
        };
        if f.is_empty() {
            ui.label(egui::RichText::new(if state { crate::lang::t("이 게임은 엔티티 밖의 상태가 없습니다", "This game has no state outside its entities") } else { crate::lang::t("이 엔티티에는 필드가 없습니다", "This entity has no fields") }).size(12.0).color(FAINT));
        }
        // the fields look.json tools.fields lists for this kind first; the rest dimmed
        let mut rows: Vec<(&String, &Value, bool)> = first.iter().filter_map(|k| f.get_key_value(k)).map(|(k, v)| (k, v, true)).collect();
        rows.extend(f.iter().filter(|(k, _)| !first.contains(k)).map(|(k, v)| (k, v, first.is_empty())));
        // (a list or a text longer than the panel is wide goes on below)
        let wide = (ui.available_width() - 134.0).max(80.0);
        egui::ScrollArea::vertical().id_salt("fields").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("fields").num_columns(2).spacing([12.0, 6.0]).min_col_width(110.0).max_col_width(wide).show(ui, |ui| {
                for (k, v, main) in rows {
                    ui.label(egui::RichText::new(k).color(if main { MUTED } else { FAINT }));
                    ui.add(egui::Label::new(egui::RichText::new(value_text(v)).monospace().color(if main { TEXT } else { FAINT })).wrap());
                    ui.end_row();
                }
            });
        });
    }

    pub(super) fn events(&mut self, ui: &mut egui::Ui) {
        if self.log.is_empty() {
            ui.label(egui::RichText::new(crate::lang::t("아직 이벤트가 없습니다", "No events yet")).color(FAINT));
            return;
        }
        egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for (c, s) in &self.log {
                ui.label(egui::RichText::new(s).monospace().size(12.0).color(*c));
            }
        });
    }

    pub(super) fn reports_list(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("reports").auto_shrink([false, false]).show(ui, |ui| {
            let mut open = self.hunt_rows(ui);
            if self.reports.is_empty() {
                ui.label(egui::RichText::new(crate::lang::t("아직 없습니다. F12를 누르고 무엇이 이상했는지 적으면 여기에 쌓입니다", "None yet. Press F12 and say what looked wrong, and it is listed here")).color(FAINT));
            }
            let (mut at, mut tidy, ai_on) = (None, None, self.ai_on());
            for r in &self.reports {
                ui.horizontal_wrapped(|ui| {
                    if ui.add(egui::Button::new(egui::RichText::new("▶").size(11.0)).min_size(Vec2::new(22.0, 18.0)))
                        .on_hover_text(if r.tidy.is_some() { crate::lang::t("이 리포트를 타임라인에서 다시 봄 (문제가 보이는 곳부터)", "Replay this report on the timeline (from where the problem shows)") } else { crate::lang::t("이 리포트를 타임라인에서 다시 봄", "Replay this report on the timeline") })
                        .clicked()
                    {
                        open = Some(r.path.clone());
                        at = r.tidy.as_ref().map(|t| t.0);
                    }
                    ui.label(egui::RichText::new(&r.id).monospace().color(TEXT));
                    ui.label(egui::RichText::new(crate::say!("틱 {}", "tick {}", r.tick)).color(FAINT));
                    ui.label(egui::RichText::new(&r.comment).color(MUTED));
                    if r.tidy.is_none() && r.can_tidy && ai_on
                        && ui.add(egui::Button::new(egui::RichText::new(crate::lang::t("정리", "Tidy")).size(11.0)))
                            .on_hover_text(crate::lang::t("AI가 기록을 읽고, 문제가 보이는 구간과 정확한 설명을 붙입니다 (리포트마다 한 번)", "The AI reads the recording and adds where the problem shows and a precise description (once per report)")).clicked()
                    {
                        tidy = Some(r.id.clone());
                    }
                });
                if let Some((a, b, text)) = &r.tidy {
                    ui.label(egui::RichText::new(crate::say!("정리 (틱 {a}–{b}): {text}", "Tidied (ticks {a}–{b}): {text}")).color(TEXT).size(12.0))
                        .on_hover_text(crate::lang::t("AI가 기록을 읽고 붙인 설명입니다. 신고문은 위에 그대로 있습니다", "A description the AI added after reading the recording. Your own words are kept above"));
                }
                self.alike_row(ui, &r.id);
                ui.add_space(4.0);
            }
            if let Some(id) = tidy {
                self.tidy_do(&id);
            }
            if let Some(p) = open {
                let args = Args { replay: Some(p), look_at: at, ..self.play.args.clone() };
                self.restart_with(args);
            }
            ui.add_space(6.0);
            self.ai_row(ui);
            ui.label(egui::RichText::new(self.play.args.home.join("bug_reports").display().to_string()).small().color(FAINT));
        });
    }

    /// What was sent and what came of it (UI Pattern Atlas "Agent Steps"): newest at the bottom,
    /// `most` tall at most.
    pub(super) fn conversation(&mut self, ui: &mut egui::Ui, most: f32) {
        let top = ui.cursor().min.y;
        if self.agent {
            // who takes the prompt
            let (c, line) = match (&self.link_who, &self.link_fallback) {
                (Some(w), _) => (GREEN, crate::say!("● 연결됨: {w}", "● Connected: {w}")),
                (None, Some(f)) => (AMBER, crate::say!("○ 대화창 연결 안 됨 · 대신 자동 실행 ({f})", "○ No chat connected · run automatically instead ({f})")),
                (None, None) => (AMBER, crate::lang::t("○ 대화창 연결 안 됨 · 보내면 연결될 때까지 기다립니다", "○ No chat connected · what you send waits until one connects").to_string()),
            };
            ui.label(egui::RichText::new(line).color(c).size(12.0)).on_hover_text(
                crate::lang::t("개발하던 대화창(Claude Code, Codex 등)에서 \"게임 피드백 받아줘\"라고 하면, \
                 그 에이전트가 이 창의 요청을 받아 처리합니다", "Say \"take the game\'s feedback\" in the chat you develop in (Claude Code, Codex, ...), \
                 and that agent takes this window\'s requests"));
            let (name, tip) = if self.mode == Mode::Ai {
                (crate::lang::t("보내는 곳: AI", "Goes to: AI"), crate::lang::t("프롬프트가 AI에게 갑니다. 누르면 버그 신고로만 저장합니다", "The prompt goes to the AI. Click to only save bug reports"))
            } else {
                (crate::lang::t("보내는 곳: 버그 신고만", "Goes to: bug reports only"), crate::lang::t("프롬프트가 버그 신고로만 저장됩니다. 누르면 AI에게 보냅니다", "The prompt is only saved as a bug report. Click to send to the AI"))
            };
            if ui.add(egui::Button::new(egui::RichText::new(name).size(12.0))).on_hover_text(tip).clicked() {
                self.mode = if self.mode == Mode::Ai { Mode::Report } else { Mode::Ai };
            }
            ui.add_space(4.0);
        }
        let mut picked = None;
        let most = (most - (ui.cursor().min.y - top)).max(60.0);
        egui::ScrollArea::vertical().id_salt("ai_log").max_height(most).auto_shrink([false, true]).stick_to_bottom(true).show(ui, |ui| {
            if self.ai_steps.is_empty() {
                let intro = if self.agent {
                    crate::lang::t("아래에 원하는 것을 적으면 AI가 그 순간의 플레이 기록과 함께 받아 게임을 고칩니다. \
                     고친 내용은 게임 창에 바로 반영됩니다", "Say what you want below, and the AI gets it with the recording of the play up to this moment and changes the game. \
                     The change shows in the game window right away")
                } else {
                    crate::lang::t("아래에 이상했던 점을 적으면 그 순간의 플레이 기록과 함께 버그 리포트로 저장됩니다", "Say what looked wrong below, and it is saved as a bug report with the recording of the play up to this moment")
                };
                ui.label(egui::RichText::new(intro).color(FAINT));
                ui.add_space(4.0);
                ui.label(egui::RichText::new(crate::lang::t("화면의 무언가에 대한 말이면 Alt+클릭으로 가리키세요 (멈춘 동안에는 그냥 클릭)", "If it is about something on the screen, point at it with Alt+click (a plain click while stopped)")).size(12.0).color(FAINT));
                if self.agent && self.link_who.is_none() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(crate::lang::t("개발하던 대화창에서 \"게임 피드백 받아줘\"라고 하면 \
                        그 대화창의 에이전트가 받습니다", "Say \"take the game\'s feedback\" in the chat you develop in, \
                        and the agent of that chat takes it")).size(12.0).color(FAINT));
                }
                // the game's own example requests (look.json tools.suggest); first, while the game has
                // no direction file, a way to one
                let first = self.no_direction.then(|| crate::lang::t("이 게임의 방향을 정하자 (분위기, 색, 하지 않을 것)", "Let\'s settle this game\'s direction (mood, colours, what it will not do)").to_string());
                if first.is_some() || !self.play.look.tools.suggest.is_empty() {
                    ui.add_space(8.0);
                    for t in first.iter().chain(&self.play.look.tools.suggest) {
                        let b = egui::Button::new(egui::RichText::new(t).size(12.0).color(MUTED)).fill(LINE_SOFT).corner_radius(8);
                        if ui.add(b).on_hover_text(crate::lang::t("프롬프트에 넣기", "Put into the prompt")).clicked() {
                            picked = Some(t.clone());
                        }
                    }
                }
            }
            for (c, s) in &self.ai_steps {
                ui.label(egui::RichText::new(s).color(*c).size(if *c == MUTED { 12.0 } else { 13.0 }));
            }
            if self.ai_busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(crate::lang::t("작업 중 (보내기 버튼 자리의 ■로 멈춤)", "Working (■ in place of the send button stops it)")).color(FAINT).size(12.0));
                });
            }
        });
        if let Some(t) = picked {
            self.prompt = t;
            self.focus_prompt = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{frame, Win};
    use super::*;

    #[test]
    fn a_picture_that_does_not_come_is_asked_for_again_and_the_first_that_comes_closes_the_game() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let path = w.file("shot.png");
        // what a frame of a scripted run asks of the system
        let mut asked = || {
            w.app.shot_frames += 1;
            let mut out = frame(&w.ctx, egui::RawInput::default(), |ui| w.app.save_window(ui.ctx(), path.clone()));
            (w.app.shot_frames, std::mem::take(&mut out.viewport_output.get_mut(&egui::ViewportId::ROOT).unwrap().commands))
        };
        let mut pictures: Vec<_> = (0..200).map(|_| asked()).filter(|(_, all)| !all.is_empty()).collect();
        assert_eq!(pictures.iter().map(|p| p.0).collect::<Vec<_>>(), [7, 97, 187]);
        let mut come = |colour: Color32| match pictures.pop().unwrap().1.pop() {
            Some(egui::ViewportCommand::Screenshot(s)) => s.complete(Arc::new(egui::ColorImage::filled([2, 2], colour))),
            c => panic!("{c:?}"),
        };
        // the last one comes, and then one before it: the first to come is the one that counts
        come(Color32::RED);
        assert!(matches!(asked().1[..], [egui::ViewportCommand::Close]));
        come(Color32::BLUE);
        assert!(asked().1.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), encode_png(&egui::ColorImage::filled([2, 2], Color32::RED)).unwrap());
        assert_eq!(*w.app.shot_lost.lock().unwrap(), None);
    }

    #[test]
    fn a_picture_that_cannot_be_written_is_told() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let path = w.file("not there").join("shot.png");
        w.app.shot_frames = 7;
        let mut out = frame(&w.ctx, egui::RawInput::default(), |ui| w.app.save_window(ui.ctx(), path.clone()));
        match out.viewport_output.get_mut(&egui::ViewportId::ROOT).unwrap().commands.pop() {
            Some(egui::ViewportCommand::Screenshot(s)) => s.complete(Arc::new(egui::ColorImage::filled([2, 2], Color32::RED))),
            c => panic!("{c:?}"),
        }
        let lost = w.app.shot_lost.lock().unwrap().clone().unwrap();
        assert!(lost.starts_with(&format!("{}: ", path.display())), "{lost}");
    }

    /// (in a process of its own: what it says there is looked at)
    #[test]
    fn a_picture_of_another_window_that_cannot_be_written_is_told_on_stderr() {
        const TO: &str = "DIVE_TEST_PICTURE";
        if let Some(path) = std::env::var_os(TO) {
            return save_png(std::path::Path::new(&path), &egui::ColorImage::filled([2, 2], Color32::RED));
        }
        let path = Win::new(json!([{"name": "t", "parts": []}])).file("not there").join("shot_tools.png");
        let me = std::thread::current().name().unwrap().to_string();
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &me, "--nocapture"]).env(TO, &path).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(&format!("error: {}: ", path.display())), "{said}");
    }

    #[test]
    fn the_tick_is_not_written_over_the_name_of_the_game() {
        for (korean, menu, back) in [(false, "tick 10800", "tick 10500 / 10800"), (true, "틱 10800", "틱 10500 / 10800")] {
            crate::lang::set(korean);
            let mut w = Win::new(json!([{"name": "t", "parts": []}]));
            w.ctx.data_mut(|d| d.insert_temp(own::panel_face(), true)); // (the letters of the panel beside the game's window)
            own::fonts(&w.ctx, None, "");
            (w.app.play.s.game, w.app.play.s.level_name) = ("platformer".into(), "platformer_1".into());
            // (a panel at its least, the one beside the game's window, the window of its own)
            let line = |w: &mut Win, tick: &str| for wide in [300.0, magnet::WIDE, DEV_W] {
                let (app, screen) = (&mut w.app, Rect::from_min_size(Pos2::ZERO, Vec2::new(wide, 700.0)));
                w.out = frame(&w.ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| app.dev_window(ui));
                let x = |t: &str| w.words().into_iter().find(|x| x.0.starts_with(t)).unwrap_or_else(|| panic!("no {t:?} in {:?}", w.words())).1.x_range();
                let (state, name, at) = (x(w.app.status().0), x("platformer"), x(tick));
                assert!(state.max < name.min && name.max < at.min, "{wide} px wide: {:?} {state:?}, the name {name:?}, {tick:?} {at:?}", w.app.status().0);
            };
            w.ticks(10800);
            w.app.menu = Some(("pause".into(), 0));
            line(&mut w, menu);
            w.app.look(10500);
            line(&mut w, back);
        }
    }
}
