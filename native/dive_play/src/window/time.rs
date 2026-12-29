//! Time: running ticks, looking back at an earlier moment (the timeline) and playing on from it, and the
//! game's own reading of the mouse and keys for each advance.

use super::*;

/// A command as a person reads it: its name, then what it carries ("move (dx 0, dy -1)").
pub(super) fn command_text(c: &Value) -> String {
    let name = c["type"].as_str().unwrap_or("?");
    if name == crate::session::MENU_INPUT {
        let part = |k: &str| c[k].as_str().unwrap_or("?");
        return match c["chose"].as_str() {
            Some(item) => crate::say!("메뉴 {}: {} → {item}", "menu {}: {} → {item}", part("menu"), part("key")),
            None => crate::say!("메뉴 {}: {}", "menu {}: {}", part("menu"), part("key")),
        };
    }
    let plain = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { crate::lang::t("예", "yes") } else { crate::lang::t("아니오", "no") }.to_string(),
        other => other.to_string(),
    };
    let with: Vec<String> = c.as_object().into_iter().flatten().filter(|(k, _)| k.as_str() != "type")
        .map(|(k, v)| format!("{k} {}", plain(v))).collect();
    if with.is_empty() { name.to_string() } else { format!("{name} ({})", with.join(", ")) }
}

impl App {
    /// Somebody stops the game, or lets it go on. (A stop that the failed rules made ends when they are mended.
    /// This one does not.)
    pub(super) fn stop(&mut self, on: bool) {
        (self.paused, self.failed_run) = (on, false);
        self.offered &= on; // (one that goes on under an AI's offer does so after the answer, too)
    }

    /// The tools hold the game: somebody stopped it, its rules failed, or an AI's offer waits for its answer.
    pub(super) fn stopped(&self) -> bool {
        self.paused || self.offered
    }

    /// On with the game in play, out of a look back too. (The developer window may not know yet that there is one.)
    pub(super) fn play_on(&mut self) {
        if self.far_tools() {
            self.far_do(json!({"do": "play_on"}));
            return self.far_runs();
        }
        self.look_end();
        self.stop(false);
    }

    /// The pause key: the game's own pause begins, or ends.
    pub(super) fn pause_key(&mut self) {
        // (one of the tools may have begun or ended it: the key turns round what is so)
        let now = self.play.game_paused();
        if self.pause_told != now {
            (self.pause_told, self.game_pause) = (now, now);
        }
        self.game_pause = !self.game_pause;
    }

    /// `n` ticks: this frame's commands (keys or the script), then the rules.
    pub(super) fn advance(&mut self, n: i64, held: &dyn Fn(&str) -> bool) {
        if self.far_tools() {
            return self.far_do(json!({"do": "step", "n": n})); // (time is the game's window's to move)
        }
        if n <= 0 || self.play.s.looking() {
            return;
        }
        let pause_told = self.pause_told;
        if self.play.script.is_none() {
            // the game's own pause (its key, or any menu over the game: a start menu, the pause
            // menu, "game over"): the rules are told when it begins and ends, and decide what a
            // paused tick does (Game::paused). The ticks go on in every screen of the game
            let want = self.game_pause || self.menu.is_some();
            if want != self.pause_told {
                self.pause_told = want;
                if want != self.play.game_paused() {
                    match self.play.s.dispatch(json!({"type": "pause", "on": want})) {
                        Ok(()) => {}
                        Err(e) => self.notice(crate::say!("일시정지 명령 거부: {e}", "Pause command refused: {e}")),
                    }
                }
            }
            // (whoever ended it, the window, a button of the tools or the rules themselves: what was held when it
            // began may be let go by now, and a paused tick drops what it is told. All of it is said again)
            let paused = self.play.s.next_paused();
            if self.was_paused != paused {
                self.was_paused = paused;
                self.play.input.forget();
            }
            // (a paused tick drops them: the first one that is not gets them)
            if !self.play.s.next_paused() {
                self.tune_feed();
                self.outside_feed();
            }
            let went = std::mem::take(&mut self.raw.went);
            // (what is typed goes before the keys: the Enter that ends a syllable comes together with it)
            let typed_first = self.play.s.custom_input && self.play.s.text_input;
            if typed_first {
                self.input_hook();
            }
            for c in self.play.input.commands(held, &|k| went.iter().any(|w| w == k)) {
                if let Err(e) = self.play.s.dispatch(c.clone()) {
                    if self.play.input.refused(&c) {
                        self.notice(crate::say!("명령 거부: {e}", "Command refused: {e}"));
                    }
                }
            }
            if self.play.s.custom_input && !typed_first {
                self.input_hook();
            }
        } else if self.play.args.clock.is_some() && !self.play.s.next_paused() {
            self.outside_feed(); // (a run from a file has the time that was asked for with it)
        }
        // (a value set for this tick, and it is the first one of the pause: the one after it gets them all)
        if self.play.look.tools.tune.iter().any(|t| self.play.s.drops(&t.command)) {
            self.own.fed_again();
        }
        self.see_chosen(); // (it was chosen while the game stood, and these ticks may take it out)
        let script = self.play.script.take();
        let r = self.play.s.advance(n, script.as_deref());
        self.play.script = script;
        self.was_paused |= self.play.game_paused(); // (one that began with what the keys say in this tick, too)
        // (one more tick let go by does not make it a stop of the person's own)
        self.failed_run = r.is_err() && (!self.paused || self.failed_run);
        if let Err(e) = r {
            // (a run from a file: whoever started it reads there, and sees no notice)
            if self.play.args.screenshot.is_some() {
                let now = self.play.s.tick();
                let (at, last) = self.play.s.failed_in().unwrap_or((now, now));
                let among = if at < last { format!(" (in one of the ticks {at} to {last})") } else { String::new() };
                self.shot_error.get_or_insert((format!("{e}{among}"), at));
            } else if self.play.script.is_some() && self.failed_said.is_none() {
                eprintln!("error: {e}");
            }
            // (what the rules were told for this tick is lost: the end of a pause, and what the keys say, are told again)
            self.pause_told = pause_told;
            self.play.input.forget();
            let why = if e.contains("did not answer in time") {
                crate::lang::t("규칙이 응답하지 않아 멈췄습니다 (끝나지 않는 반복일 수 있습니다). 코드를 고치면 다시 시작합니다", "The rules stopped answering (maybe a loop that never ends). They start again when the code is fixed").to_string()
            } else {
                crate::say!("규칙 오류: {e}", "Rules error: {e}")
            };
            // (rules that are gone fail at every try until they are mended, with other words: the first reason is the
            // one. What was said already opens no window: closed after that, it stays closed)
            let said = self.failed_said.take().filter(|(first, gone)| *gone || *first == why).unwrap_or_else(|| {
                self.dev_open |= self.tools;
                (why, self.play.s.failed().is_some())
            });
            self.notice(said.0.clone());
            self.failed_said = Some(said);
            self.paused = true;
        }
        for (at, cmd, why) in std::mem::take(&mut self.play.s.dropped) {
            // (a picture is of the play that the file says: without one of its commands it is another one)
            if self.play.args.screenshot.is_some() && self.play.script.iter().flatten().any(|i| i["tick"] == at && i["cmd"] == cmd) {
                // (the first one that went wrong: what was refused later in these ticks may come of it)
                if self.shot_error.as_ref().is_none_or(|(_, first)| at < *first) {
                    self.shot_error = Some((format!("tick {at}: {why}"), at));
                }
            }
            // (another command of the same tick came first: what a key holds is said again)
            if self.play.input.refused(&cmd) {
                self.notice(crate::say!("명령 거부: {why}", "Command refused: {why}"));
            }
        }
        if self.play.script.is_none() {
            self.auto_menus();
        }
        self.after_ticks();
    }

    /// The outside values the game declared (the real clock), recorded like any command.
    fn outside_feed(&mut self) {
        if self.play.s.outside.is_empty() {
            return;
        }
        let clock = crate::clock::now(self.play.args.clock, self.play.s.tick());
        for e in self.play.s.feed_outside(clock) {
            self.notice(crate::say!("외부값 오류: {e}", "Outside value error: {e}"));
        }
    }

    /// Was the one chosen ever there? (An id may be chosen that comes later.) Asked before the game is
    /// at another moment.
    pub(super) fn see_chosen(&mut self) {
        self.selected_seen = self.selected.filter(|id| self.selected_seen == Some(*id) || self.play.s.entity(*id).is_some());
    }

    /// Nobody is chosen once the one who was is gone. (An earlier moment may only not have it yet.)
    pub(super) fn drop_chosen(&mut self) {
        if !self.play.s.looking() && self.selected.is_some_and(|id| self.selected_seen == Some(id) && self.play.s.entity(id).is_none()) {
            self.selected = None;
        }
    }

    /// What the ticks just run (or just looked at again) did: sounds, effects, the event log.
    pub(super) fn after_ticks(&mut self) {
        self.drop_chosen();
        let evs: Vec<Value> = std::mem::take(&mut self.play.s.events);
        // (a pause looked at again on the timeline is counted already)
        for e in evs.iter().filter(|_| !self.play.s.looking()) {
            match (e["type"].as_str(), e["tick"].as_i64()) {
                (Some("paused"), Some(t)) => self.play.still_from = Some(t),
                (Some("resumed"), Some(t)) => self.play.still += self.play.still_from.take().map_or(0, |f| (t - f).max(0)),
                _ => {}
            }
        }
        // (a pause may have begun with these ticks, or a menu opened: what they sound is heard in it)
        self.hold_sound();
        // the game's own sound (Game::sound), next to look.json's event sounds
        if self.play.s.custom_sound && self.play.audio.is_some() {
            match self.play.s.sound_ops(&evs) {
                Ok(ops) => {
                    let unknown = self.play.audio.as_ref().map(|a| a.apply(&ops)).unwrap_or_default();
                    let now = unknown.first().map(|n| crate::say!("소리 코드가 look.json에 없는 소리를 찾음: {n:?}", "The sound code asked for a sound that look.json does not have: {n:?}"));
                    if now.is_some() && now != self.sound_error {
                        self.notice(now.clone().unwrap());
                    }
                    self.sound_error = now;
                }
                Err(e) => {
                    if self.sound_error.as_deref() != Some(e.as_str()) {
                        self.notice(crate::say!("소리 코드 오류, look.json의 소리만 냄: {e}", "Sound code error, only look.json\'s sounds play: {e}"));
                    }
                    self.sound_error = Some(e);
                }
            }
        }
        // (a sound once, however many things of these ticks have it: ten at once are not ten times as loud)
        let mut heard = std::collections::BTreeSet::new();
        for e in evs {
            self.play.add_fx(&e);
            if let (Some(a), Some(n)) = (&self.play.audio, self.play.look.events.get(e["type"].as_str().unwrap_or("")).and_then(|f| f.sound.as_ref())) {
                if heard.insert(n.clone()) {
                    a.play(n);
                }
            }
            if e["type"].as_str().is_some_and(|t| self.play.look.tools.hide_events.iter().any(|h| h == t)) {
                continue;
            }
            let mut rest = e.as_object().cloned().unwrap_or_default();
            let t = rest.remove("tick").unwrap_or(Value::Null);
            let ty = rest.remove("type").and_then(|x| x.as_str().map(String::from)).unwrap_or_default();
            let extra = if rest.is_empty() { String::new() } else { Value::Object(rest).to_string() };
            self.push_log(MUTED, format!("{t:>6}  {ty}  {extra}"));
        }
    }

    /// The game shown is at another moment than the frame before (a jump along the timeline, a
    /// save loaded, another level, a restart): what the window kept of the moment before goes.
    /// `live`: the game in play itself is elsewhere now, not only the moment looked at, so the
    /// keys held, the menus opened by themselves and who is controlled start over too.
    pub(super) fn moment_changed(&mut self, live: bool) {
        self.play.fx.clear(); // effects of another moment do not hang on
        self.play.canvas_for = None;
        self.pointed = None;
        if live {
            // the state may hold "moving right" from another time: send what the keys say now
            self.play.input.forget();
            // ... and may be paused or not, whatever was asked here: asked again if they differ
            self.pause_told = self.play.game_paused();
            self.play.still = 0; // (the pauses so far were another time's: the animations would wait for it to come again)
            self.play.still_from = self.play.game_paused().then(|| self.play.s.tick());
            self.auto_on.clear();
            self.own.fed_again();
            self.acc = 0.0;
            self.selected = None; // (its id may be another's now)
            self.play.last_centre.set(None);
            if let Some(g) = self.play.gpu.borrow_mut().as_mut() {
                g.keep_targets(|_| false); // what another time drew into a picture that stays
            }
        }
    }

    /// Show an earlier tick (the game in play waits; Session::look_at).
    pub(super) fn look(&mut self, tick: i64) {
        if self.far_tools() {
            return self.far_do(json!({"do": "look", "tick": tick}));
        }
        let (was, before) = (self.play.s.looking(), self.play.s.tick());
        self.see_chosen(); // (chosen in the moment looked at so far, and maybe gone in the next one)
        match self.play.s.look_at(tick) {
            Ok(()) => {
                if !was {
                    // back in the present, the game waits for "play" (one that stood because its rules failed, too)
                    self.stop(true);
                    (self.tl_play, self.tl_acc) = (false, 0.0); // (new rules may have ended a look that played)
                }
                let now = self.play.s.tick();
                if (before..=before + 8).contains(&now) {
                    self.pointed = None; // played on a little: its effects stay
                } else {
                    self.moment_changed(false);
                }
                self.after_ticks();
            }
            Err(e) => {
                self.tl_play = false;
                self.notice(crate::say!("되감기 오류: {e}", "Look-back error: {e}"));
            }
        }
    }

    /// `look` for a picture: one of another tick than the one asked for would pass for that one. (On the timeline the
    /// nearest there is, is meant.)
    pub(super) fn look_for_picture(&mut self, tick: i64) -> Result<(), String> {
        self.look(tick);
        let now = self.play.s.tick();
        if now == tick {
            return Ok(());
        }
        let (first, last) = self.play.s.look_range().unwrap_or((now, now));
        Err(format!("--look-at {tick}: this play has the ticks {first} to {last}\nno picture was made"))
    }

    pub(super) fn look_end(&mut self) {
        if self.far_tools() {
            self.tl_play = false;
            return self.far_do(json!({"do": "look_end"}));
        }
        if !self.play.s.looking() {
            return;
        }
        self.see_chosen(); // (one of that moment may be gone by now)
        self.play.s.look_end();
        self.drop_chosen();
        self.tl_play = false;
        self.moment_changed(false);
    }

    /// Play on from the tick looked at; what came after it is dropped.
    pub(super) fn play_from_look(&mut self) {
        if self.far_tools() {
            self.far_do(json!({"do": "play_from_look"}));
            return self.far_runs();
        }
        match self.play.s.play_from_look() {
            Ok(gone) => {
                self.tools_undone(&gone);
                self.far_undone(&gone);
                self.tl_play = false;
                self.well_again();
                self.stop(false);
                self.wait_let_go();
                let selected = self.selected; // the same moment, played on: who was looked at stays
                self.moment_changed(true);
                self.selected = selected;
                self.notice(crate::say!("틱 {}부터 이어서 플레이", "Playing on from tick {}", self.play.s.tick()));
            }
            Err(e) => self.notice(crate::say!("이어 하기 실패: {e}", "Could not play on from here: {e}")),
        }
    }

    /// Keys while looking back: arrows step, Space plays, Esc returns to now.
    pub(super) fn look_keys(&mut self, ctx: &egui::Context) {
        let (esc, left, right, space, home) = ctx.input(|i| (key_hit(i, Key::Escape), i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::OpenBracket),
            i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::CloseBracket), key_hit(i, Key::Space), key_hit(i, Key::Home)));
        let t = self.play.s.tick();
        if esc {
            self.look_end();
            self.wait_let_go();
        } else if left || right {
            self.tl_play = false;
            self.look(t + right as i64 - left as i64);
        } else if home {
            self.tl_play = false;
            self.look(i64::MIN / 2);
        } else if space {
            self.tl_play = !self.tl_play && t < self.play.s.live_tick();
        }
    }

    /// The keys the lines of the tools name ("Esc로 지금으로", "[ ] 로 한 틱씩") in the tools' own windows, for
    /// where the keyboard is in one of them, and nothing is being written there. Once a frame in each.
    pub(super) fn dev_keys(&mut self, ctx: &egui::Context, at_screen: bool) {
        plain_keys(ctx);
        if writing(ctx) {
            // (a button that Tab went to has Space, Enter and Esc; these two mean nothing to it)
            if !at_screen && !ctx.text_edit_focused() {
                let step = ctx.input(|i| i.key_pressed(Key::CloseBracket) as i64 * self.play.s.looking() as i64 - i.key_pressed(Key::OpenBracket) as i64);
                if step != 0 {
                    self.tl_play = false;
                    self.look(self.play.s.tick() + step);
                }
            }
            return;
        }
        if self.play.s.looking() {
            self.look_keys(ctx);
        } else if self.picking && ctx.input(|i| key_hit(i, Key::Escape)) {
            self.picking = false;
        } else if self.reporting && !self.attach_menu_is_open() && ctx.input(|i| key_hit(i, Key::Escape)) {
            self.cancel_report();
            self.refocus_game = true;
        } else if !at_screen && ctx.input(|i| i.key_pressed(Key::OpenBracket)) {
            self.look(self.play.s.tick() - 1);
        }
    }

    /// The timeline in the developer window: the recorded ticks as a track to drag, marks where
    /// commands were applied, and (while looking back) the step and play buttons.
    pub(super) fn timeline(&mut self, ui: &mut egui::Ui) {
        let Some((a, b)) = self.play.s.look_range() else { return };
        let (looking, t) = (self.play.s.looking(), self.play.s.tick());
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::click_and_drag());
        let track = Rect::from_min_max(Pos2::new(rect.min.x + 8.0, rect.center().y - 1.5), Pos2::new(rect.max.x - 8.0, rect.center().y + 1.5));
        let x_of = |tick: i64| track.min.x + (tick - a) as f32 / (b - a) as f32 * track.width();
        let p = ui.painter();
        p.rect_filled(track, 2, LINE);
        p.rect_filled(Rect::from_min_max(track.min, Pos2::new(x_of(t), track.max.y)), 2, if looking { BLUE } else { MUTED });
        // where commands were applied (thinned to one mark a pixel)
        let mut last_x = f32::MIN;
        for c in self.play.s.command_ticks() {
            let x = x_of(c).round();
            if x > last_x {
                p.vline(x, track.min.y - 6.0..=track.min.y - 1.0, Stroke::new(1.0, MUTED));
                last_x = x;
            }
        }
        if let Some(m) = self.play.s.mismatch {
            p.vline(x_of(m), rect.y_range(), Stroke::new(2.0, RED));
        }
        p.circle_filled(Pos2::new(x_of(t), rect.center().y), if resp.hovered() || resp.dragged() { 7.0 } else { 5.5 }, if looking { BLUE } else { TEXT });
        let resp = resp.on_hover_text(crate::lang::t("지난 순간 보기: 끌거나 클릭 ([ ] 로 한 틱씩)", "Look at past moments: drag or click ([ ] step one tick)"));
        let mut go = None;
        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let k = ((pos.x - track.min.x) / track.width()).clamp(0.0, 1.0);
                go = Some(a + (k * (b - a) as f32).round() as i64);
            }
        }
        // (used here, the keys go on in the game's window)
        let mut used = resp.drag_stopped() || resp.clicked();
        let (mut end, mut on, mut close) = (false, false, false);
        if looking {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let small = |t: &str| egui::Button::new(egui::RichText::new(t).size(13.0)).min_size(Vec2::new(26.0, 22.0));
                if ui.add(small("◂")).on_hover_text(crate::lang::t("한 틱 이전 (←)", "One tick back (←)")).clicked() {
                    go = Some(t - 1);
                }
                if ui.add(small(if self.tl_play { "▮▮" } else { "▶" })).on_hover_text(crate::lang::t("여기서부터 다시 보기 (Space)", "Replay from here (Space)")).clicked() {
                    self.tl_play = !self.tl_play && t < b;
                    used = true;
                }
                if ui.add(small("▸")).on_hover_text(crate::lang::t("한 틱 다음 (→)", "One tick forward (→)")).clicked() {
                    go = Some(t + 1);
                }
                used |= go.is_some() && !resp.dragged();
                ui.label(egui::RichText::new(crate::say!("틱 {t} / {b}  ·  {:.1}초 전", "tick {t} / {b}  ·  {:.1}s ago", (b - t) as f32 * TICK)).monospace().size(12.0).color(TEXT));
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let text = |t: &str| egui::Button::new(egui::RichText::new(t).size(12.0));
                on = ui.add(text(crate::lang::t("여기서 이어 하기", "Play on from here"))).on_hover_text(crate::lang::t("이 순간부터 직접 플레이합니다. 이 뒤의 기록은 버립니다", "You play from this moment. The recording after it is dropped")).clicked();
                end = ui.add(text(crate::lang::t("지금으로", "Back to now"))).on_hover_text(crate::lang::t("되감기를 끝내고 하던 게임으로 (Esc)", "Stop looking back and return to the game (Esc)")).clicked();
                if self.play.args.replay.is_some() {
                    close = ui.add(text(crate::lang::t("리포트 닫기", "Close the report"))).on_hover_text(crate::lang::t("리포트 다시 보기를 끝내고 레벨을 처음부터", "Stop replaying the report and start the level over")).clicked();
                }
            });
            // (one line that is always there: a line that comes and goes with each tick makes the
            // whole panel jump while the moments play)
            let cmds: Vec<(String, Option<String>)> = self.play.s.told_at(t).into_iter()
                .map(|c| (command_text(c), self.play.s.command_doc(c["type"].as_str().unwrap_or("")))).collect();
            let line = match cmds.as_slice() {
                [] => crate::lang::t("이 틱의 명령: 없음", "Commands this tick: none").to_string(),
                [(c, Some(doc))] => crate::say!("이 틱의 명령: {c}  ·  {doc}", "Commands this tick: {c}  ·  {doc}"),
                more => crate::say!("이 틱의 명령: {}", "Commands this tick: {}", more.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>().join("  ·  ")),
            };
            let shown = ui.add(egui::Label::new(egui::RichText::new(line).size(11.0).color(if cmds.is_empty() { FAINT } else { MUTED })).truncate());
            if !cmds.is_empty() {
                shown.on_hover_text(cmds.iter().map(|(c, doc)| match doc {
                    Some(d) => format!("{c}\n    {d}"),
                    None => c.clone(),
                }).collect::<Vec<_>>().join("\n"));
            }
            if let Some(m) = self.play.s.mismatch {
                ui.label(egui::RichText::new(crate::say!("틱 {m}부터 리포트와 다르게 진행됩니다 (규칙이 바뀌었거나 다른 컴퓨터의 리포트)", "From tick {m} it goes differently from the report (the rules changed, or the report is from another computer)")).size(11.0).color(RED));
            }
        }
        self.refocus_game |= used || on || end || close;
        if close {
            let args = Args { replay: None, look_at: None, ..self.play.args.clone() };
            self.restart_with(args);
        } else if on {
            self.play_from_look();
        } else if end || (looking && go == Some(b) && !resp.dragged()) {
            self.look_end();
        } else if let Some(g) = go {
            self.tl_play = false;
            self.look(g);
        }
    }

    /// The game's own reading of the mouse and keys (Game::input) -> commands for this advance.
    pub(super) fn input_hook(&mut self) {
        let raw = std::mem::take(&mut self.raw);
        self.raw.held = raw.held.clone(); // held keys carry on; edges and the wheel start over
        let [text, later] = raw.text;
        self.raw.text[0] = later;
        self.raw.composing = raw.composing.clone();
        for (n, b) in raw.buttons.iter().enumerate() {
            self.raw.buttons[n].0 = b.0;
        }
        self.raw.pos = raw.pos;
        self.raw.pads = raw.pads.clone();
        self.raw.untouched = raw.untouched;
        let still = crate::pad::PadNow::default();
        let pads: Vec<Value> = raw.pads.iter().map(|p| if raw.untouched { &still } else { p }).enumerate().map(|(n, p)| json!({
            "held": p.held, "pressed": raw.pad_pressed.get(n).cloned().unwrap_or_default(),
            "left": p.left, "right": p.right, "lt": p.lt, "rt": p.rt})).collect();
        let [sw, sh] = self.play.look.screen.size;
        let z = self.play.zoom;
        let mouse = match (raw.pos, self.play.cam.get()) {
            (Some(p), Some((o, unit, area))) if area.contains(p) => {
                let b = |n: usize| json!({"down": raw.buttons[n].0, "pressed": raw.buttons[n].1, "released": raw.buttons[n].2});
                json!({"x": (p.x - o.x) / unit, "y": (p.y - o.y) / unit, "sx": (p.x - area.min.x) / z, "sy": (p.y - area.min.y) / z,
                       "left": b(0), "right": b(1), "middle": b(2), "wheel": raw.wheel})
            }
            _ => {
                // (let go outside the game: told when the pointer is back, or a drag would never end)
                for (n, b) in raw.buttons.iter().enumerate() {
                    self.raw.buttons[n].2 = b.2;
                }
                Value::Null
            }
        };
        let input = json!({"mouse": mouse, "keys_held": raw.held, "keys_pressed": raw.pressed, "screen": [sw, sh],
                           "text": text, "composing": raw.composing, "pads": pads});
        let mut errors = Vec::new();
        match self.play.s.input_cmds(&input) {
            Ok(cmds) => {
                self.input_error = None;
                for c in cmds.into_iter().take(64) {
                    if let Err(e) = self.play.s.dispatch(c) {
                        errors.push(crate::say!("명령 거부: {e}", "Command refused: {e}"));
                    }
                }
            }
            Err(e) => {
                if self.input_error.as_deref() != Some(e.as_str()) {
                    errors.push(crate::say!("입력 코드 오류, look.json의 키만 씀: {e}", "Input code error, only look.json\'s keys are used: {e}"));
                }
                self.input_error = Some(e);
            }
        }
        for e in errors {
            self.notice(e);
        }
    }

    /// The game stands still until the user goes on: nothing that was sent to it runs yet. (Its own
    /// pause is not that: there the ticks go on.)
    pub(super) fn stands(&self) -> bool {
        self.stopped() || self.reporting || self.play.s.looking()
    }

    pub(super) fn run_ticks(&mut self, held: Vec<String>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        if dt > 0.0 {
            self.fps = self.fps * 0.9 + 0.1 / dt;
        }
        self.hold_sound();
        if self.play.s.looking() && self.tl_play && !self.reporting {
            // the timeline plays: the recorded ticks again, at the chosen speed
            self.tl_acc = (self.tl_acc + dt * self.speed).min(TICK * 8.0);
            let n = (self.tl_acc / TICK) as i64;
            self.tl_acc -= n as f32 * TICK;
            if n > 0 {
                self.look(self.play.s.tick() + n);
                self.tl_play &= self.play.s.tick() < self.play.s.live_tick();
            }
        }
        // (a menu does not hold the ticks: it is the game's own pause, see `advance`)
        if self.stands() || self.out_holds() {
            self.acc = 0.0;
            // clicks and key presses made while the game waits are not played later
            self.raw.went.clear();
            self.raw.pressed.clear();
            self.raw.text = Default::default();
            self.raw.pad_pressed.clear();
            self.raw.wheel = 0.0;
            for b in &mut self.raw.buttons {
                (b.1, b.2) = (false, false);
            }
            return;
        }
        self.acc = (self.acc + dt * self.speed).min(TICK * 8.0);
        let held_fn = |k: &str| held.iter().any(|h| h == k);
        let mut n = 0;
        while self.acc >= TICK {
            n += 1;
            self.acc -= TICK;
        }
        self.advance(n, &held_fn); // one request for this frame's ticks
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{frame, Stage, Thing, Vals, Win};
    use super::*;
    use dive_core::{Game, JsonScene, World};
    use egui::{Event, ImeEvent};

    type W = World<Thing, Vals, JsonScene>;

    /// The stage with an input hook that sends on the text it is told. TYPES: it takes typed text.
    struct Typing<const TYPES: bool>;

    impl<const TYPES: bool> Game for Typing<TYPES> {
        type E = Thing;
        type G = Vals;
        type Scene = JsonScene;
        const NAME: &'static str = "stage";
        const CUSTOM_INPUT: bool = true;
        const TEXT_INPUT: bool = TYPES;
        fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Stage::scene(text, name) }
        fn new_globals() -> Vals { Stage::new_globals() }
        fn populate(w: &mut W) -> Result<(), String> { Stage::populate(w) }
        fn input(_: &W, i: &dive_core::Input) -> Vec<Value> { vec![told(&i.text, &i.composing)] }
        fn command(w: &mut W, c: &Value) { Stage::command(w, c) }
        fn validate(w: &W, c: &Value) -> Result<(), String> { Stage::validate(w, c) }
        fn systems(w: &mut W) { Stage::systems(w) }
        fn describe() -> Value { Stage::describe() }
    }

    fn told(text: &str, composing: &str) -> Value {
        json!({"type": "set", "what": "told", "to": [text, composing]})
    }

    /// The window of this game, in which Enter gives the answer.
    fn win<GM: Game + 'static>() -> Win {
        let mut w = Win::over::<GM>(json!([{"name": "t", "parts": []}]));
        let look = json!({"view": {"unit_px": 1}, "input": {"buttons": [{"command": "set", "with": {"what": "answer", "to": true}, "keys": ["Enter"]}]}});
        w.app.play.set_look(Look::parse(&look.to_string()).unwrap()).unwrap();
        w
    }

    /// A frame of the game's window with these events, and then so many ticks: the commands in them.
    fn turn(w: &mut Win, events: Vec<Event>, ticks: i64) -> Vec<Value> {
        let t = w.app.play.s.live_tick();
        let Win { app, ctx, focused, .. } = &mut *w;
        frame(ctx, egui::RawInput { events, focused: *focused, ..Default::default() }, |ui| {
            plain_keys(ui.ctx());
            let held = app.keys(ui.ctx());
            app.advance(ticks, &|k| held.iter().any(|h| h == k));
        });
        (t..t + ticks).flat_map(|t| w.app.play.s.commands_at(t)).cloned().collect()
    }

    fn composing(text: &str) -> Event {
        Event::Ime(ImeEvent::Preedit { text: text.into(), active_range_chars: None })
    }

    fn finished(text: &str) -> Event {
        Event::Ime(ImeEvent::Commit(text.into()))
    }

    #[test]
    fn the_enter_that_ends_a_syllable_comes_after_it() {
        let answer = json!({"type": "set", "what": "answer", "to": true});
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: Some(Key::Enter), pressed, repeat: false, modifiers: Default::default() };
        let end = || vec![composing(""), finished("과"), enter(true), enter(false)];
        assert_eq!(turn(&mut win::<Typing<true>>(), end(), 1), [told("과", ""), answer.clone()]);
        // ... also when no tick falls in that frame
        let mut w = win::<Typing<true>>();
        turn(&mut w, end(), 0);
        assert_eq!(turn(&mut w, vec![], 1), [told("과", ""), answer.clone()]);
        // ... and when the syllable comes a little later than the Enter that ended it
        assert_eq!(turn(&mut win::<Typing<true>>(), vec![enter(true), finished("과")], 1), [told("과", ""), answer.clone()]);
        // a letter typed after the Enter is for the next answer
        let letter = |t: &str| Event::Text(t.into());
        let mut w = win::<Typing<true>>();
        assert_eq!(turn(&mut w, vec![letter("a"), enter(true), letter("b")], 1), [told("a", ""), answer.clone()]);
        turn(&mut w, vec![enter(false), enter(true)], 0);
        assert_eq!(turn(&mut w, vec![letter("c")], 1), [told("b", ""), answer.clone()]);
        assert_eq!(turn(&mut w, vec![], 1), [told("c", "")]);
        // a game that takes no text has look.json's keys first, as ever
        assert_eq!(turn(&mut win::<Typing<false>>(), end(), 1), [answer, told("", "")]);
    }

    #[test]
    fn a_syllable_is_told_while_it_is_being_composed() {
        let mut w = win::<Typing<true>>();
        assert_eq!(turn(&mut w, vec![composing("ㅅ")], 1), [told("", "ㅅ")]);
        turn(&mut w, vec![composing("사")], 0);
        for _ in 0..2 {
            assert_eq!(turn(&mut w, vec![], 1), [told("", "사")], "as long as it is, tick or no tick");
        }
        assert_eq!(turn(&mut w, vec![composing(""), finished("사"), composing("ㄱ")], 1), [told("사", "ㄱ")]);
        assert_eq!(turn(&mut w, vec![finished("ㄱ")], 1), [told("ㄱ", "")]);
        // the prompt takes the keys: nothing half made stays behind
        turn(&mut w, vec![composing("ㅂ")], 1);
        w.ctx.memory_mut(|m| m.request_focus(prompt_id()));
        assert_eq!(turn(&mut w, vec![], 1), [told("", "")]);
        w.ctx.memory_mut(|m| m.surrender_focus(prompt_id()));
        assert_eq!(turn(&mut w, vec![], 1), [told("", "")]);
        // ... nor when another window has the keyboard, on a system that says nothing of the syllable
        assert_eq!(turn(&mut w, vec![composing("ㅂ")], 1), [told("", "ㅂ")]);
        w.focused = false;
        assert_eq!(turn(&mut w, vec![], 1), [told("", "")]);
    }
}
