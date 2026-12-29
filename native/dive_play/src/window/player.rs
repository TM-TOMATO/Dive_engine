//! What the player of a game has, apart from the game itself (M5, docs/dev/exporting.md):
//! settings that stay (the sound's volume, full screen), the window's icon, and, in an exported
//! game that allows it, the F12 report a player writes and sends to the developer.

use super::*;

/// The report a player is writing, or has just filed.
pub(super) struct PlayerReport {
    text: String,
    /// filed: where the file is, or why it could not be written
    done: Option<Result<PathBuf, String>>,
    /// a script's typing: the text goes through the text box as a player's keys would, then Enter
    typed: Option<(String, u8)>,
    /// whether the game was paused before
    was_paused: bool,
}

#[derive(Default)]
pub(super) struct Player {
    /// 0..=100; None: never set (100)
    volume: Option<u32>,
    /// None: never chosen (look.json export.fullscreen decides at the start)
    fullscreen: Option<bool>,
    /// asked for by a script: done on the next frame
    pub(super) want_fullscreen: Option<bool>,
    pub(super) report: Option<PlayerReport>,
}

/// The window's icon (look.json export.icon), when it is a picture that reads.
pub(super) fn icon(args: &Args, look: &Look) -> Option<egui::IconData> {
    let name = look.export.icon.as_ref()?;
    let dir = look_path(args).parent().map(PathBuf::from).unwrap_or_default();
    match load_png(&dir.join(name)) {
        Ok(img) => Some(egui::IconData { rgba: img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect(), width: img.resolution()[0] as u32, height: img.resolution()[1] as u32 }),
        Err(e) => {
            eprintln!("look.json export.icon: {e}");
            None
        }
    }
}

impl App {
    fn settings_path(&self) -> PathBuf {
        self.play.args.home.join("settings").join(format!("{}.json", self.play.s.game))
    }

    /// The player's settings from the last time (home/settings/<game>.json).
    pub(super) fn settings_load(&mut self) {
        let v: Value = std::fs::read_to_string(self.settings_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        self.player.volume = v["volume"].as_u64().map(|n| n.min(100) as u32);
        self.player.fullscreen = v["fullscreen"].as_bool();
        self.volume_apply();
    }

    fn settings_save(&mut self) {
        let mut m = Map::new();
        if let Some(v) = self.player.volume {
            m.insert("volume".into(), json!(v));
        }
        if let Some(f) = self.player.fullscreen {
            m.insert("fullscreen".into(), json!(f));
        }
        let path = self.settings_path();
        let r = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new("."))).map_err(|e| e.to_string())
            .and_then(|_| crate::session::write_whole(&path, &(serde_json::to_string_pretty(&Value::Object(m)).unwrap() + "\n")).map_err(|e| e.to_string()));
        if let Err(e) = r {
            self.notice(crate::say!("설정을 저장하지 못했습니다: {e}", "Settings could not be saved: {e}"));
        }
    }

    pub(super) fn volume(&self) -> u32 {
        self.player.volume.unwrap_or(100)
    }

    fn volume_apply(&self) {
        if let Some(a) = &self.play.audio {
            a.set_volume(self.volume() as f32 / 100.0);
        }
    }

    pub(super) fn set_volume(&mut self, v: i64) {
        let v = Some(v.clamp(0, 100) as u32);
        if v == self.player.volume {
            return; // (a key held down at an end of the scale: nothing new to write)
        }
        self.player.volume = v;
        self.volume_apply();
        self.settings_save();
    }

    /// Whether the game starts in full screen: what the player last chose, else what an exported
    /// game's look.json says.
    pub(super) fn starts_fullscreen(&self) -> bool {
        !self.tools && self.player.fullscreen.unwrap_or(self.play.args.exported && self.play.look.export.fullscreen)
    }

    pub(super) fn fullscreen(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen == Some(true))
    }

    /// (with the developer tools the choice is for this run only: the game then starts as a window)
    pub(super) fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        if self.tools {
            return;
        }
        self.player.fullscreen = Some(on);
        self.settings_save();
    }

    /// (scripts: {"t": "do_setting", "key": "volume" | "fullscreen", "value"})
    pub(super) fn setting_script(&mut self, m: &Value) {
        match (m["key"].as_str(), &m["value"]) {
            (Some("volume"), v) if v.is_i64() => self.set_volume(v.as_i64().unwrap_or(100)),
            (Some("fullscreen"), Value::Bool(on)) => self.player.want_fullscreen = Some(*on),
            _ => self.notice(format!("do_setting: volume (0-100) or fullscreen (true/false), not {m}")),
        }
    }

    /// May the player file a report here? Only an exported game that says so (look.json
    /// export.reports); the developer's own windows have the prompt for it.
    pub(super) fn player_reports(&self) -> bool {
        self.play.args.exported && self.play.look.export.reports
    }

    pub(super) fn player_reporting(&self) -> bool {
        self.player.report.is_some()
    }

    /// F12 in an exported game: the game waits while the player writes what happened.
    pub(super) fn player_report_open(&mut self) {
        if self.player_reports() && self.player.report.is_none() {
            self.player.report = Some(PlayerReport { text: String::new(), done: None, typed: None, was_paused: self.paused });
            self.paused = true;
        }
    }

    fn player_report_close(&mut self) {
        if let Some(r) = self.player.report.take() {
            self.paused = r.was_paused;
            self.wait_let_go(); // (the Enter or Esc that closed it)
        }
    }

    fn player_report_file(&mut self) {
        let Some(text) = self.player.report.as_ref().map(|r| r.text.trim().to_string()) else { return };
        let dir = self.play.args.home.join("bug_reports");
        let done = match self.file_report(&text, None) {
            Some(rid) => Ok(dir.join(format!("{rid}.json"))),
            None => Err(self.last_notice.as_ref().map(|n| n.1.clone()).unwrap_or_default()),
        };
        if let Some(r) = &mut self.player.report {
            r.done = Some(done);
        }
    }

    /// (scripts: {"t": "do_report", "text"}: as F12, the text typed into the box, Enter)
    pub(super) fn player_report_script(&mut self, m: &Value) {
        self.player_report_open();
        if let Some(r) = &mut self.player.report {
            r.typed = Some((m["text"].as_str().unwrap_or("").to_string(), 0));
        }
    }

    /// The report box over the game. Enter files it, Esc leaves; afterwards it says where the
    /// file is, so the player can send it.
    pub(super) fn player_report_ui(&mut self, ui: &mut egui::Ui, game: Rect) {
        let look = &self.play.look;
        let (ask, hint, saved, failed, open, close) = (look.text("report_ask").to_string(), look.text("report_hint").to_string(),
            look.text("report_saved").to_string(), look.text("report_failed").to_string(), look.text("report_open").to_string(), look.text("report_close").to_string());
        let Some(r) = &mut self.player.report else { return };
        ui.painter_at(game).rect_filled(game, 0, Color32::from_black_alpha(190));
        let z = (game.width() / 960.0).clamp(0.6, 2.0);
        let w = (520.0 * z).min(game.width() - 24.0);
        // (a script's text arrives as key events, a frame after the box has the keyboard)
        let ev = r.typed.as_mut().and_then(|(text, step)| {
            *step += 1;
            match *step {
                1 => None,
                2 => Some(egui::Event::Text(text.clone())),
                _ => Some(egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }),
            }
        });
        if r.typed.as_ref().is_some_and(|t| t.1 >= 3) {
            r.typed = None;
        }
        if let Some(ev) = ev {
            ui.ctx().input_mut(|i| i.events.push(ev));
        }
        // Enter files the report (taken before the text box sees it: it is not a new line of the
        // text; Shift+Enter is). Alt+Enter is the full screen key's.
        let plain = ui.ctx().input(|i| !i.modifiers.shift && !i.modifiers.alt);
        let enter = plain && super::take_key(ui.ctx(), Key::Enter);
        let esc = ui.ctx().input(|i| key_hit(i, Key::Escape));
        // (this window's Control+C, X and V are the game's keys, see `run`: here they are the text's)
        for (key, ask) in [(Key::C, egui::ViewportCommand::RequestCopy), (Key::X, egui::ViewportCommand::RequestCut), (Key::V, egui::ViewportCommand::RequestPaste)] {
            if ui.ctx().input(|i| i.modifiers.command && key_hit(i, key)) {
                ui.ctx().send_viewport_cmd(ask);
            }
        }
        let (mut file, mut leave, mut folder) = (false, false, None);
        egui::Area::new(Id::unique("player_report")).order(egui::Order::Foreground).fixed_pos(Pos2::new(game.center().x - w / 2.0, game.center().y - 90.0 * z))
            .show(ui.ctx(), |ui| {
                egui::Frame::new().fill(Color32::from_gray(24)).stroke(Stroke::new(1.0, Color32::from_gray(80))).corner_radius(10).inner_margin(14.0 * z).show(ui, |ui| {
                    ui.set_width(w - 28.0 * z);
                    match &r.done {
                        None => {
                            ui.label(egui::RichText::new(&ask).font(gfont(16.0 * z)).color(TEXT));
                            ui.add_space(6.0 * z);
                            let edit = ui.add(egui::TextEdit::multiline(&mut r.text).desired_rows(3).desired_width(f32::INFINITY).font(gfont(14.0 * z)));
                            // the box keeps the keyboard while it is open (a click beside it does not take it)
                            if !edit.has_focus() {
                                edit.request_focus();
                            }
                            ui.add_space(4.0 * z);
                            ui.label(egui::RichText::new(&hint).font(gfont(12.0 * z)).color(MUTED));
                            file = enter;
                            leave = esc;
                        }
                        Some(Ok(path)) => {
                            ui.label(egui::RichText::new(&saved).font(gfont(16.0 * z)).color(TEXT));
                            ui.add_space(6.0 * z);
                            ui.label(egui::RichText::new(path.display().to_string()).font(FontId::monospace(12.0 * z)).color(MUTED));
                            ui.add_space(8.0 * z);
                            ui.horizontal(|ui| {
                                if ui.button(egui::RichText::new(&open).font(gfont(13.0 * z))).clicked() {
                                    folder = path.parent().map(PathBuf::from);
                                }
                                leave = ui.button(egui::RichText::new(&close).font(gfont(13.0 * z))).clicked() || enter || esc;
                            });
                        }
                        Some(Err(e)) => {
                            ui.label(egui::RichText::new(&failed).font(gfont(16.0 * z)).color(TEXT));
                            ui.label(egui::RichText::new(e).font(gfont(12.0 * z)).color(MUTED));
                            ui.add_space(8.0 * z);
                            leave = ui.button(egui::RichText::new(&close).font(gfont(13.0 * z))).clicked() || enter || esc;
                        }
                    }
                });
            });
        if let Some(dir) = folder {
            open_folder(&dir);
        }
        if file {
            self.player_report_file();
        } else if leave {
            self.player_report_close();
        }
    }
}

/// Show a folder in the system's file manager (the player picks the report file up there).
fn open_folder(dir: &std::path::Path) {
    let prog = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Err(e) = std::process::Command::new(prog).arg(dir).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        eprintln!("{prog}: {e}");
    }
}
