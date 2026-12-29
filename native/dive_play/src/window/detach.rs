//! A tab of "도구" taken out into a window of its own (the game's tools, stage 3). The window
//! is one more of the developer window's process: the same glass, the same tab drawn by the same
//! code, and closing it puts the tab back. The developer window says where the tab went and can
//! bring it back. A detached window goes with the developer window and comes back with it
//! (far_keep). A tab is known by its name, so it stays out while look.json is being edited.

use super::own::leave_field;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The smallest a detached window can be made, and what it opens with.
const MIN: Vec2 = Vec2::new(260.0, 200.0);
const SIZE: Vec2 = Vec2::new(420.0, 460.0);

pub(super) struct Detached {
    name: String,
    /// where and how large it was asked to open. Kept as it is while the window is open: a
    /// builder that followed the window would fight the hand that drags it
    open: (Option<Pos2>, Vec2),
    /// where and how large it is now
    now: (Option<Pos2>, Vec2),
    closing: bool,
}

fn window_id(name: &str) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("dive_tool_tab", name))
}

impl App {
    pub(super) fn is_detached(&self, name: &str) -> bool {
        self.detached.iter().any(|d| d.name == name)
    }

    /// Take the tab of this name out into a window of its own.
    pub(super) fn detach(&mut self, name: &str) {
        if !self.is_detached(name) && self.play.look.tools.made.iter().any(|t| t.name == name) {
            self.detached.push(Detached { name: name.to_string(), open: (None, SIZE), now: (None, SIZE), closing: false });
        }
    }

    /// ... and back into the developer window.
    pub(super) fn attach(&mut self, name: &str) {
        self.detached.retain(|d| d.name != name);
        self.glass.close(window_id(name));
    }

    /// Bring a detached window to the front.
    pub(super) fn detached_front(&self, ctx: &egui::Context, name: &str) {
        ctx.send_viewport_cmd_to(window_id(name), egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(window_id(name), egui::ViewportCommand::Focus);
    }

    /// What a new developer window is told of the windows of this one.
    pub(super) fn detached_keep(&self) -> Value {
        self.detached.iter().map(|d| json!({"name": d.name, "at": d.now.0.map(|p| [p.x, p.y]), "size": [d.now.1.x, d.now.1.y]})).collect()
    }

    pub(super) fn detached_kept(&mut self, kept: &Value) {
        let pair = |v: &Value| Some((v[0].as_f64()? as f32, v[1].as_f64()? as f32));
        for k in kept.as_array().into_iter().flatten() {
            let Some(name) = k["name"].as_str() else { continue };
            let at = pair(&k["at"]).map(|(x, y)| Pos2::new(x, y));
            let size = pair(&k["size"]).map_or(SIZE, |(x, y)| Vec2::new(x, y).max(MIN));
            self.detached.push(Detached { name: name.to_string(), open: (at, size), now: (at, size), closing: false });
        }
    }

    /// Where the `n`th new window opens: beside the developer window where the screen has room.
    fn detached_place(ctx: &egui::Context, n: usize) -> Option<Pos2> {
        let (own, screen) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size));
        let own = own?;
        let step = 28.0 * n as f32;
        let right = own.max.x + 8.0;
        let x = if screen.is_some_and(|s| right + SIZE.x <= s.x) {
            right
        } else if own.min.x >= SIZE.x + 8.0 {
            own.min.x - SIZE.x - 8.0
        } else {
            own.min.x + 40.0
        };
        Some(Pos2::new(x + step, own.min.y.max(0.0) + step))
    }

    /// Show the detached windows. `title`: the start of their titles; `shot`: a scripted run's
    /// pictures, saved beside the developer window's (<its name>_1.png, _2.png, ...). Returns
    /// how many pictures that asked for.
    /// `at_screen`: the mouse was over a tool screen, which has the keys then.
    pub(super) fn detached_windows(&mut self, ctx: &egui::Context, title: &str, at_screen: bool, shot: Option<(&std::path::Path, &Arc<AtomicUsize>)>) -> usize {
        // a tab that look.json no longer has takes its window with it
        for gone in self.detached.iter().filter(|d| !self.play.look.tools.made.iter().any(|t| t.name == d.name)).map(|d| d.name.clone()).collect::<Vec<_>>() {
            self.attach(&gone);
        }
        let mut asked = 0;
        for k in 0..self.detached.len() {
            let name = self.detached[k].name.clone();
            let Some(n) = self.play.look.tools.made.iter().position(|t| t.name == name) else { continue };
            if self.detached[k].open.0.is_none() {
                let at = Self::detached_place(ctx, k);
                (self.detached[k].open.0, self.detached[k].now.0) = (at, at);
            }
            let (at, size) = self.detached[k].open;
            let title = format!("{title} · {name}");
            let mut builder = egui::ViewportBuilder::default().with_title(&title).with_inner_size(size).with_min_inner_size(MIN).with_taskbar(self.magnet.is_none());
            if let Some(at) = at {
                builder = builder.with_position(at);
            }
            let save = shot.map(|(tools, saved)| {
                let stem = tools.file_stem().unwrap_or_default().to_string_lossy();
                (tools.with_file_name(format!("{stem}_{}.png", k + 1)), saved.clone())
            });
            asked += save.is_some() as usize;
            ctx.show_viewport_immediate(window_id(&name), builder, |ui, _class| {
                let c = ui.ctx().clone();
                self.glass.follow(&c, &title);
                self.take_files(&c);
                self.dev_keys(&c, at_screen);
                let (outer, inner, close) = c.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect, i.viewport().close_requested()));
                if let (Some(o), Some(i)) = (outer, inner) {
                    self.detached[k].now = (Some(o.min), i.size());
                }
                self.detached[k].closing |= close;
                if close {
                    leave_field(&c); // (a number half written goes in)
                }
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                    let rect = self.glass(ui).shrink(panel::PAD);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                        ui.set_clip_rect(rect);
                        egui::Frame::new().fill(WELL).corner_radius(8).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            self.tool_tab(ui, n);
                        });
                    });
                });
                if let Some((path, saved)) = save.clone() {
                    c.request_screenshot(move |img| {
                        save_png(&path, &img);
                        saved.fetch_add(1, Ordering::SeqCst);
                    });
                }
            });
        }
        for closed in self.detached.iter().filter(|d| d.closing).map(|d| d.name.clone()).collect::<Vec<_>>() {
            self.attach(&closed);
        }
        asked
    }
}
