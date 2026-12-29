//! The game's menus, saving and loading, and the key settings screen (look.json "menus").

use super::*;

/// A menu that opened by itself while the game had the keys takes none for so long (s): what goes down then was
/// meant for the game, and "game over" would be gone unread. For so long after a press, too, but in all no longer than that.
const WAITS: f64 = 0.5;
const WAITS_ON: f64 = 0.3;
const WAITS_MOST: f64 = 1.5;

/// Which of the auto_menus opens now, and which conditions have had their turn. `now`: each one's
/// menu and whether its condition holds; `on`: those that had their turn before; `open`: the menu
/// that is open. While one is, the others wait: they open after it, if they still hold.
fn auto_due<'a>(now: &[(&'a str, bool)], on: &[bool], open: Option<&'a str>) -> (Option<&'a str>, Vec<bool>) {
    let had = |n: usize| on.get(n) == Some(&true);
    let due = now.iter().enumerate().find(|(n, (_, holds))| *holds && !had(*n)).map(|(_, (menu, _))| *menu).filter(|_| open.is_none());
    let shown = open.or(due);
    (due, now.iter().enumerate().map(|(n, (menu, holds))| *holds && (had(n) || shown == Some(*menu))).collect())
}

impl App {
    /// The level file beside the current one with this name (and the same extension).
    pub(super) fn level_file(&self, name: &str) -> Option<PathBuf> {
        let cur = &self.play.args.level;
        let p = cur.with_file_name(format!("{name}.{}", cur.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()));
        crate::pack::is_file(&p).then_some(p)
    }

    pub(super) fn save_path(&self, slot: &str) -> PathBuf {
        // per game: two games with one home do not see each other's saves
        self.play.args.home.join("saves").join(&self.play.s.game).join(format!("{slot}.json"))
    }

    /// The open menu's visible items: (index in the menu, text, what it does).
    pub(super) fn menu_items(&self) -> Vec<(usize, String, Action)> {
        let Some(m) = self.menu.as_ref().and_then(|(n, _)| self.play.look.menus.get(n)) else { return Vec::new() };
        let counts = self.play.s.counts();
        let c = self.play.player_ctx(&counts);
        m.items.iter().enumerate().filter_map(|(i, it)| {
            let a = it.action().ok()?;
            if it.cond.as_ref().is_some_and(|k| !k.test(&c)) {
                return None;
            }
            if let Some(want) = it.if_saved {
                let there = match &a {
                    Action::Load(slot) | Action::Save(slot) => self.save_path(slot).is_file(),
                    _ => std::fs::read_dir(self.save_path("").parent()?).is_ok_and(|d| d.flatten().any(|f| f.path().extension().is_some_and(|e| e == "json"))),
                };
                if there != want {
                    return None;
                }
            }
            let text = it.text.render(&c);
            // what the setting is now, beside its name
            let text = match a {
                Action::Volume => format!("{text}   < {}% >", self.volume()),
                Action::Fullscreen => format!("{text}   [{}]", if self.fullscreen_on { "x" } else { " " }),
                _ => text,
            };
            Some((i, text, a))
        }).collect()
    }

    pub(super) fn open_menu(&mut self, name: &str) {
        self.menu_said = None;
        self.menu_roll = 0.0;
        self.menu_wait = None;
        self.menu_back.clear();
        if self.play.look.menus.contains_key(name) {
            self.menu = Some((name.to_string(), 0));
            if !self.menu_own {
                self.menu_told();
            }
            if [&self.play.look.pause_menu, &self.play.look.start_menu].into_iter().flatten().any(|m| m == name) {
                self.menu_first = Some(name.to_string());
            }
        } else {
            self.notice(crate::say!("look.json에 메뉴 {name:?}가 없습니다", "look.json has no menu {name:?}"));
        }
    }

    /// The key screen at once (`--menu keys`), over a menu that leads to it: it is drawn in that one's colours.
    pub(super) fn open_keys(&mut self) {
        let menus = &self.play.look.menus;
        let of = menus.iter().find(|(_, m)| m.items.iter().any(|i| i.action() == Ok(Action::Keys))).or(menus.iter().next());
        self.menu = Some((of.map(|(n, _)| n.clone()).unwrap_or_default(), 0));
        self.remap = Some((0, false));
    }

    /// Says in the trace that this menu is open and takes keys.
    fn menu_told(&self) {
        if let Some((name, _)) = &self.menu {
            crate::trace::note(json!({"t": "menu", "name": name, "tick": self.play.s.tick()}));
        }
    }

    /// The open menu takes no keys yet: it opened by itself, and until now they went to the game (`WAITS`). One that
    /// comes right after another menu ("good night", then "day 2") takes them at once. `pad`: pad buttons that went down now.
    pub(super) fn menu_waits(&mut self, ctx: &egui::Context, pad: &[String]) -> bool {
        let (now, went) = ctx.input(|i| (i.time, i.pointer.any_pressed() || !pad.is_empty()
            || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, repeat: false, .. }))));
        if std::mem::take(&mut self.menu_own) {
            self.menu_wait = Some(if now - self.menu_last < WAITS { (now, now) } else { (now, now + WAITS) });
        }
        if let Some((from, until)) = &mut self.menu_wait {
            if now < *until {
                if went {
                    *until = until.max(now + WAITS_ON).min(*from + WAITS_MOST);
                }
                return true;
            }
            self.menu_wait = None;
            self.menu_told();
        }
        self.menu_last = now;
        false
    }

    /// From the open menu to this one. Back in a menu that led here the choice stands where it stood.
    fn go_to_menu(&mut self, name: &str) {
        let (from, mut way) = (self.menu.clone(), std::mem::take(&mut self.menu_back));
        self.open_menu(name); // (one opened in any other way has none that led to it)
        match way.iter().position(|(m, _)| m == name) {
            Some(n) => self.menu = way.drain(n..).next(),
            None => way.extend(from.filter(|(m, _)| m != name)),
        }
        self.menu_back = way;
    }

    pub(super) fn save_game(&mut self, slot: &str) -> bool {
        let path = self.save_path(slot);
        let r = self.play.s.save_data(&build_id(&self.play.args))
            .and_then(|data| std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new("."))).map_err(|e| e.to_string()).map(|_| data))
            .and_then(|data| crate::session::write_whole(&path, &serde_json::to_string(&data).unwrap()).map_err(|e| e.to_string()));
        crate::trace::note(json!({"t": "save", "slot": slot, "ok": r.is_ok(), "tick": self.play.s.tick()}));
        match r {
            Ok(()) => {
                self.notice(crate::say!("저장됨 ({slot}, 틱 {})", "Saved ({slot}, tick {})", self.play.s.tick()));
                true
            }
            Err(e) => {
                self.notice(crate::say!("저장 실패: {e}", "Save failed: {e}"));
                false
            }
        }
    }

    pub(super) fn load_game(&mut self, slot: &str) -> bool {
        let path = self.save_path(slot);
        let r = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            .and_then(|v| self.play.s.load_data(&v));
        crate::trace::note(json!({"t": "load", "slot": slot, "ok": r.is_ok(), "tick": self.play.s.tick()}));
        match r {
            Ok(()) => {
                if let Some(p) = self.level_file(&self.play.s.level_name.clone()) {
                    self.play.args.level = p;
                }
                if let Some(a) = &self.play.audio {
                    a.mixer.lock().unwrap().begin(); // (as when a level starts: not the middle of the song before)
                }
                self.well_again();
                self.moment_changed(true);
                self.far_over(); // (another game than the one the tools' parts told something)
                let tabs = self.play.look.tools.made.clone();
                self.tools_again(&tabs, super::tools::Again::Over);
                self.notice(crate::say!("불러옴 ({slot}, 틱 {})", "Loaded ({slot}, tick {})", self.play.s.tick()));
                true
            }
            Err(e) => {
                self.notice(crate::say!("불러오기 실패: {e}", "Load failed: {e}"));
                false
            }
        }
    }

    /// The menu closes and the game goes on, one that the pause key had stopped before too.
    fn go_on(&mut self) {
        self.menu = None;
        self.game_pause = false;
    }

    pub(super) fn menu_do(&mut self, a: Action, ctx: &egui::Context) {
        if crate::trace::on() {
            crate::trace::note(json!({"t": "do", "what": format!("{a:?}"), "tick": self.play.s.tick()}));
        }
        match a {
            Action::Resume => self.go_on(),
            Action::Restart => {
                self.menu = None;
                self.restart();
            }
            // (one that failed leaves the menu open and says so there: the player has no other place to see it)
            Action::Save(slot) => {
                if self.save_game(&slot) {
                    self.menu = None;
                } else {
                    self.menu_said = Some(self.play.look.text("save_failed").to_string());
                }
            }
            Action::Load(slot) => {
                if self.load_game(&slot) {
                    self.go_on();
                } else {
                    self.menu_said = Some(self.play.look.text("load_failed").to_string());
                }
            }
            Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::Keys => self.remap = Some((0, false)),
            Action::Fullscreen => {
                let on = !self.fullscreen(ctx);
                self.set_fullscreen(ctx, on);
            }
            // (Enter and a click go up and around; left and right step it, see menu_keys)
            Action::Volume => self.set_volume(if self.volume() >= 100 { 0 } else { self.volume() as i64 + 10 }),
            Action::Menu(name) => self.go_to_menu(&name),
            Action::Level(name) => {
                match self.level_file(&name) {
                    Some(p) => {
                        let args = Args { level: p, ..self.play.args.clone() };
                        if self.restart_with(args) {
                            self.menu = None;
                        }
                    }
                    None => self.notice(crate::say!("레벨 {name:?}가 지금 레벨과 같은 폴더에 없습니다", "Level {name:?} is not in the folder of the current level")),
                }
            }
            Action::Command(c) => {
                match self.play.s.dispatch(c) {
                    Ok(()) => self.go_on(),
                    // (the rules' own words are for the maker)
                    Err(e) => {
                        self.menu_said = Some(self.play.look.text("refused").to_string());
                        self.notice(crate::say!("명령 거부: {e}", "Command refused: {e}"));
                    }
                }
            }
        }
    }

    /// What went down now goes into the recording (`Session::menu_input`): the game does not get it, but
    /// the timeline and a report show it. `on`: the item it stands on then; `chose`: it did what that says.
    fn menu_record(&mut self, ctx: &egui::Context, pad: &[String], menu: &str, on: &str, chose: bool) {
        let mut went: Vec<String> = ctx.input(|i| all_keys().into_iter().filter(|n| key_of(n).is_some_and(|k| key_hit(i, k))).collect());
        went.extend(pad.iter().cloned());
        if ctx.input(|i| i.pointer.primary_pressed()) {
            went.push("MouseLeft".into());
        }
        for key in went {
            self.play.s.menu_input(json!({"menu": menu, "key": key, if chose { "chose" } else { "on" }: on}));
        }
    }

    /// One of these keys means a step in a menu: it went down there, or is held on and the system says it again. (Held
    /// since before the menu it means none, in one that opened by itself.)
    fn steps(&self, i: &egui::InputState, keys: &[Key]) -> bool {
        let old = |k: &Key| self.menu_over.as_ref().is_some_and(|held| held.contains(&format!("{k:?}")));
        keys.iter().any(|k| i.key_pressed(*k) && !old(k))
    }

    /// Keys, the mouse and gamepads while a menu is open. `pad`: pad buttons that went down now.
    pub(super) fn menu_keys(&mut self, ctx: &egui::Context, pad: &[String]) {
        if self.remap.is_some() {
            self.remap_keys(ctx, pad);
            return;
        }
        let items = self.menu_items();
        let Some((name, mut sel)) = self.menu.clone() else { return };
        if items.is_empty() {
            self.menu = None; // nothing to choose: never trap the player
            return;
        }
        if self.menu_wait.is_some() {
            let on = items.iter().find(|(i, _, _)| *i == sel).unwrap_or(&items[0]).1.clone();
            self.menu_record(ctx, pad, &name, &on, false);
            return;
        }
        let padded = |n: &str| pad.iter().any(|b| b == n);
        let (up, down, go, back, pos, click) = ctx.input(|i| (
            self.steps(i, &[Key::ArrowUp, Key::W]), self.steps(i, &[Key::ArrowDown, Key::S]),
            key_hit(i, Key::Enter) || key_hit(i, Key::Space), key_hit(i, Key::Escape),
            i.pointer.latest_pos(), i.pointer.primary_pressed()));
        let at = items.iter().position(|(i, _, _)| *i == sel).unwrap_or(0);
        let mut at = at;
        if up || padded("PadUp") {
            at = (at + items.len() - 1) % items.len();
        }
        if down || padded("PadDown") {
            at = (at + 1) % items.len();
        }
        self.menu_roll += ctx.input(wheel); // (draw_menu turns the list: it knows the rows)
        let hover = pos.and_then(|p| self.menu_rects.iter().find(|(_, r)| r.contains(p)).map(|(i, _)| *i));
        if let Some(h) = hover.and_then(|h| items.iter().position(|(i, _, _)| *i == h)) {
            if ctx.input(|i| i.pointer.delta() != Vec2::ZERO) || click { // (not `is_moving`: that goes on for some frames, against the keys)
                at = h;
            }
        }
        if items[at].0 != sel {
            self.menu_said = None;
        }
        sel = items[at].0;
        self.menu = Some((name.clone(), sel));
        if items[at].2 == Action::Volume {
            let (less, more) = ctx.input(|i| (self.steps(i, &[Key::ArrowLeft, Key::A]), self.steps(i, &[Key::ArrowRight, Key::D])));
            let step = (more || padded("PadRight")) as i64 - (less || padded("PadLeft")) as i64;
            if step != 0 {
                self.set_volume(self.volume() as i64 + 10 * step);
            }
        }
        let chosen = go || padded("PadA") || (click && hover == Some(sel));
        // (before it is done: another level or a loaded save has a recording of its own)
        self.menu_record(ctx, pad, &name, &items[at].1, chosen);
        if chosen {
            self.menu_do(items[at].2.clone(), ctx);
        } else if (back || padded("PadB") || padded("PadStart")) && self.play.look.start_menu.as_deref() != Some(name.as_str()) {
            // Esc goes back to the menu that led here, if an item leads there ("start anew?", asked from the title: that is "no",
            // though "yes" is `resume`), and else leaves one that has a way out; the start menu has none
            let look = &self.play.look;
            let leads = |to: &String| items.iter().any(|(_, _, a)| matches!(a, Action::Menu(n) if n == to));
            if let Some(n) = self.menu_back.last().map(|(m, _)| m.clone()).filter(leads) {
                self.go_to_menu(&n);
            } else if items.iter().any(|(_, _, a)| *a == Action::Resume) || look.pause_menu.as_deref() == Some(name.as_str()) {
                self.go_on();
            } else if !look.auto_menus.iter().any(|a| a.menu == name) {
                // ... or an item that leads back to the pause or start menu. (Not in one that opened by itself:
                // "to the title" is a choice in "game over")
                if let Some(n) = self.menu_first.clone().filter(leads) {
                    self.go_to_menu(&n);
                }
            }
        }
    }

    /// A menu opens when one of look.json's auto_menus conditions turns true (or as soon as the menu
    /// that was open then is closed).
    pub(super) fn auto_menus(&mut self) {
        let look = &self.play.look;
        if look.auto_menus.is_empty() {
            return;
        }
        let counts = self.play.s.counts();
        let c = self.play.player_ctx(&counts);
        let now: Vec<(&str, bool)> = look.auto_menus.iter().map(|a| (a.menu.as_str(), a.cond.test(&c))).collect();
        // a list of another length is a reloaded look.json: what holds already does not open a menu
        let known = self.auto_on.len() == now.len() || self.auto_on.is_empty();
        let (due, on) = if known {
            auto_due(&now, &self.auto_on, self.menu.as_ref().map(|(m, _)| m.as_str()))
        } else {
            (None, now.iter().map(|(_, holds)| *holds).collect())
        };
        let due = due.map(String::from);
        self.auto_on = on;
        if let Some(m) = due {
            self.menu_own = self.play.args.screenshot.is_none(); // (a picture shows it as it is once it takes keys)
            self.open_menu(&m);
        }
    }

    /// Sounds and music hold with the game: all of it in the tools' stop and while a report is written
    /// (no ticks run). In the game's own pause (the key's, a menu's, the one a loaded save is in) the
    /// ticks go on, and what starts then is heard.
    pub(super) fn hold_sound(&self) {
        let own = self.play.game_paused() || (self.play.script.is_none() && (self.game_pause || self.menu.is_some()));
        if let Some(a) = &self.play.audio {
            a.set_paused(self.stopped() || self.reporting, own);
        }
    }

    /// The player's keys changed: use them now and keep them (home/keys.json).
    pub(super) fn apply_keys(&mut self) {
        self.play.input = InputState::new(self.play.look.input.remapped(&self.play.user_keys));
        self.play.input.forget(); // (the rules may still hold what a key said that is let go of by now)
        self.play.keys = self.play.input.keys();
        let dir = self.play.args.home.join("keys");
        let path = dir.join(format!("{}.json", self.play.s.game));
        let r = std::fs::create_dir_all(&dir).map_err(|e| e.to_string())
            .and_then(|_| crate::session::write_whole(&path, &serde_json::to_string_pretty(&self.play.user_keys).unwrap()).map_err(|e| e.to_string()));
        if let Err(e) = r {
            self.notice(crate::say!("키 설정 저장 실패: {e}", "Key settings could not be saved: {e}"));
        }
    }

    /// The key screen: Up/Down choose, Enter then a key (or a pad button) gives it, Backspace
    /// goes back to look.json's keys, Esc leaves. A click on a row gives it a key, one beside the rows leaves.
    pub(super) fn remap_keys(&mut self, ctx: &egui::Context, pad: &[String]) {
        let Some((mut sel, waiting)) = self.remap else { return };
        let slots = self.play.look.input.remapped(&self.play.user_keys).slots();
        if slots.is_empty() {
            self.remap = None;
            return;
        }
        sel = sel.min(slots.len() - 1);
        let (pos, click, moves, turned) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.delta() != Vec2::ZERO, wheel(i)));
        let row = pos.and_then(|p| self.menu_rects.iter().find(|(_, r)| r.contains(p))).map(|(n, _)| *n).filter(|n| *n < slots.len());
        if let (false, true, Some(n)) = (waiting, moves || click, row) {
            sel = n;
        }
        self.menu_record(ctx, pad, "keys", &slots[sel].label, false);
        if waiting {
            if click || ctx.input(|i| key_hit(i, Key::Escape)) {
                self.remap = Some((sel, false));
                return;
            }
            // the first key that went down: a keyboard key or a pad button
            let key = ctx.input(|i| all_keys().into_iter().find(|n| key_of(n).is_some_and(|k| key_hit(i, k))))
                .or_else(|| pad.first().cloned());
            if let Some(k) = key {
                // a keyboard key replaces the keyboard keys and keeps the pad buttons, and the other way round
                let is_pad = crate::pad::known(&k);
                let mut keys: Vec<String> = slots[sel].keys.iter().filter(|o| crate::pad::known(o) != is_pad).cloned().collect();
                keys.push(k);
                self.play.user_keys.insert(slots[sel].id.clone(), keys);
                self.apply_keys();
                self.remap = Some((sel, false));
            }
            return;
        }
        if click {
            // (between two rows, or on the mark that there are more of them, is not beside them)
            let list = self.menu_rects.iter().fold(Rect::NOTHING, |all, (_, r)| all.union(*r)).expand(8.0 * self.play.zoom);
            self.remap = (row.is_some() || pos.is_some_and(|p| list.contains(p))).then_some((sel, row.is_some()));
            return;
        }
        self.menu_roll += turned; // (draw_remap turns the list)
        let padded = |n: &str| pad.iter().any(|b| b == n);
        let (up, down, go, back, reset) = ctx.input(|i| (self.steps(i, &[Key::ArrowUp]), self.steps(i, &[Key::ArrowDown]), key_hit(i, Key::Enter),
                                                         key_hit(i, Key::Escape), key_hit(i, Key::Backspace) || key_hit(i, Key::Delete)));
        if up || padded("PadUp") {
            sel = (sel + slots.len() - 1) % slots.len();
        }
        if down || padded("PadDown") {
            sel = (sel + 1) % slots.len();
        }
        self.remap = Some((sel, go || padded("PadA")));
        if reset && self.play.user_keys.remove(&slots[sel].id).is_some() {
            self.apply_keys();
        }
        if back || padded("PadB") {
            self.remap = None;
        }
    }

    pub(super) fn draw_remap(&mut self, p: &egui::Painter, area: Rect) {
        let Some((mut sel, waiting)) = self.remap else { return };
        let z = self.play.zoom;
        // (in the colours of the menu it was opened from. What covers the game there may be thin and light:
        // here it lies on a dark ground, for the words are white)
        let of = self.menu.as_ref().and_then(|(n, _)| self.play.look.menus.get(n));
        let (color, back) = of.map_or((Color::rgb(255, 220, 90), Color([2, 6, 23, 225])), |m| (m.color, m.background));
        p.rect_filled(area, 0, Color32::from_rgb(2, 6, 23).blend(c32(back)).gamma_multiply_u8(back.0[3].max(225)));
        let slots = self.play.look.input.remapped(&self.play.user_keys).slots();
        let (rows, room) = (vec![30.0 * z; slots.len()], area.height() - 16.0 * z);
        // (the wheel turns a list that does not fit, as in a menu)
        let turned = self.menu_roll.trunc();
        self.menu_roll -= turned;
        if turned != 0.0 && !slots.is_empty() {
            let shown = fit_rows(&rows, None, (self.remap_from as f32 - turned).max(0.0) as usize, 90.0 * z, room).1;
            self.remap_from = shown.start;
            sel = sel.clamp(shown.start, shown.end - 1);
            self.remap = Some((sel, waiting));
        }
        let (k, shown) = fit_rows(&rows, Some(sel), self.remap_from, 90.0 * z, room);
        self.remap_from = shown.start;
        let z = z * k;
        let row = 30.0 * z;
        let mut y = area.center().y - (row * shown.len() as f32 + 90.0 * z) / 2.0;
        let wide = area.width() - 16.0 * z;
        let title = self.play.look.text("keys_title");
        shadow_text(p, Pos2::new(area.center().x, y), egui::Align2::CENTER_TOP, title, fit_size(p, title, 30.0 * z, wide), c32(color));
        y += 54.0 * z;
        let w = (420.0 * z).min(wide);
        more_rows(p, area.center().x + w / 2.0 + 2.0 * z, y, y + row * shown.len() as f32, z, &shown, slots.len());
        self.menu_rects.clear();
        for (i, s) in slots.iter().enumerate().take(shown.end).skip(shown.start) {
            let r = Rect::from_min_size(Pos2::new(area.center().x - w / 2.0, y), Vec2::new(w, row - 4.0 * z));
            let on = i == sel;
            self.menu_rects.push((i, r));
            if on {
                p.rect_filled(r, 6.0 * z, Color32::from_rgba_unmultiplied(255, 255, 255, 28));
            }
            let mine = self.play.user_keys.contains_key(&s.id);
            let keys = if on && waiting { self.play.look.text("keys_press").to_string() } else { s.keys.join("  ") };
            // (the two share the row: a long name leaves the keys their room)
            let half = (w - 36.0 * z) / 2.0;
            p.text(r.left_center() + Vec2::new(12.0 * z, 0.0), egui::Align2::LEFT_CENTER, &s.label, gfont(fit_size(p, &s.label, 16.0 * z, half)), if on { TEXT } else { MUTED });
            p.text(r.right_center() - Vec2::new(12.0 * z, 0.0), egui::Align2::RIGHT_CENTER, &keys, fit_font(p, &keys, FontId::monospace(14.0 * z), half),
                   if mine { c32(Color::rgb(168, 240, 138)) } else if on { TEXT } else { MUTED });
            y += row;
        }
        let hint = self.play.look.text("keys_hint");
        p.text(Pos2::new(area.center().x, y + 14.0 * z), egui::Align2::CENTER_TOP, hint, gfont(fit_size(p, hint, 12.0 * z, wide)), MUTED);
    }

    pub(super) fn draw_menu(&mut self, p: &egui::Painter, area: Rect) {
        if self.remap.is_some() {
            self.draw_remap(p, area);
            return;
        }
        self.menu_rects.clear();
        let items = self.menu_items();
        let Some((name, mut sel)) = self.menu.clone() else { return };
        let Some(m) = self.play.look.menus.get(&name).cloned() else { return };
        let z = self.play.zoom;
        p.rect_filled(area, 0, c32(m.background));
        let counts = self.play.s.counts();
        let c = self.play.player_ctx(&counts);
        let title = m.title.as_ref().map(|t| t.render(&c));
        let sub = self.menu_said.clone().or_else(|| m.sub.as_ref().map(|t| t.render(&c)));
        // the letters' size and the height of the title, the sub and each row at a scale, and how wide
        // the rows are. A text of several lines takes as much more as those lines need
        let lay = |z: f32, wide: f32| {
            let part = |t: Option<&String>, size: f32, high: f32, wide: f32| t.map_or((0.0, 0.0), |t| {
                let size = fit_size(p, t, size * z, wide);
                (size, high * z + more_lines(p, t, size))
            });
            let w = items.iter().map(|(_, t, _)| p.layout_no_wrap(t.clone(), gfont(20.0 * z), TEXT).size().x).fold(160.0 * z, f32::max) + 48.0 * z;
            let w = w.min(wide);
            let rows: Vec<(f32, f32)> = items.iter().map(|(_, t, _)| part(Some(t), 20.0, 36.0, w - 16.0 * z)).collect();
            (part(title.as_ref(), 38.0, 56.0, wide), part(sub.as_ref(), 15.0, 26.0, wide), rows, w)
        };
        // (as high as they would be with room at the sides: narrower texts only get smaller)
        let (t, s, rows, _) = lay(z, f32::INFINITY);
        let (head, rows) = (t.1 + s.1 + 18.0 * z, rows.iter().map(|r| r.1).collect::<Vec<f32>>());
        let room = area.height() - 16.0 * z;
        let mut at = items.iter().position(|(i, _, _)| *i == sel).unwrap_or(0);
        if let Some((first, ..)) = items.get(at) {
            sel = *first; // (a picture of a menu whose first item is hidden: no key was there to choose another)
        }
        let waits = self.menu_own || self.menu_wait.is_some(); // (no row is lit until one can be chosen)
        // the wheel turns a list that does not fit by a row, and the chosen row goes along only when
        // it would leave sight
        let turned = self.menu_roll.trunc();
        self.menu_roll -= turned;
        if turned != 0.0 && !items.is_empty() {
            let shown = fit_rows(&rows, None, (self.menu_from as f32 - turned).max(0.0) as usize, head, room).1;
            self.menu_from = shown.start;
            at = at.clamp(shown.start, shown.end - 1);
            if items[at].0 != sel {
                sel = items[at].0;
                self.menu = Some((name, sel));
                self.menu_said = None;
            }
        }
        let (k, shown) = fit_rows(&rows, Some(at), self.menu_from, head, room);
        self.menu_from = shown.start;
        let z = z * k;
        let ((title_size, title_high), (sub_size, sub_high), rows, w) = lay(z, area.width() - 16.0 * z);
        let rows = &rows[shown.clone()];
        let high: f32 = rows.iter().map(|r| r.1).sum();
        let mut y = area.center().y - (title_high + sub_high + 18.0 * z + high) / 2.0;
        let line = |y: f32, t: &str, size: f32, colour: Color32| {
            let at = Pos2::new(area.center().x, y);
            middle_text(p, at + Vec2::new(1.0, 1.5), false, t, size, Color32::from_black_alpha(colour.a().min(200)));
            middle_text(p, at, false, t, size, colour);
        };
        if let Some(t) = &title {
            line(y, t, title_size, c32(m.color));
        }
        y += title_high;
        if let Some(t) = &sub {
            line(y, t, sub_size, if self.menu_said.is_some() { AMBER } else { MUTED });
        }
        y += sub_high + 18.0 * z;
        more_rows(p, area.center().x + w / 2.0 + 2.0 * z, y, y + high, z, &shown, items.len());
        for ((i, text, _), (size, high)) in items[shown].iter().zip(rows) {
            let r = Rect::from_min_size(Pos2::new(area.center().x - w / 2.0, y), Vec2::new(w, high - 4.0 * z));
            let on = *i == sel && !waits;
            if on {
                p.rect_filled(r, 8.0 * z, Color32::from_rgba_unmultiplied(255, 255, 255, 28));
                p.rect_stroke(r, 8.0 * z, Stroke::new(1.5 * z, c32(m.color)), StrokeKind::Inside);
            }
            middle_text(p, Pos2::new(r.center().x, r.center().y), true, text, *size, if on { TEXT } else { MUTED });
            self.menu_rects.push((*i, r));
            y += high;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::draw::tests::{area, game, run, show};
    use super::super::testing::{Shop, Stage, Win};
    use super::*;

    /// A frame of an open menu, as the window has it: what the mouse and the keys do, then the menu drawn.
    fn frame(w: &mut Win, events: Vec<egui::Event>) {
        show(w, events, |app, p, area| {
            app.menu_keys(p.ctx(), &[]);
            if app.menu.is_some() {
                app.draw_menu(p, area);
            }
        });
    }

    fn key(key: Key) -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Default::default() }).to_vec()
    }

    /// (the first row shown, how many, the chosen one)
    fn list(w: &Win) -> (usize, usize, usize) {
        (w.app.menu_rects[0].0, w.app.menu_rects.len(), w.app.menu.as_ref().unwrap().1)
    }

    fn items(n: usize) -> Vec<Value> {
        (1..=n).map(|i| json!({"text": format!("item {i}"), "do": {"command": {"type": "set", "what": "chosen", "to": i}}})).collect()
    }

    /// Eight items under a title on a screen of 320x180, where six of them show.
    fn long_menu() -> Win {
        let look = json!({"screen": {"size": [320, 180]}, "view": {"unit_px": 1}, "menus": {"pause": {"title": "Pause", "items": items(8)}}});
        let mut w = game::<Stage>(json!({"entities": []}), look);
        w.app.open_menu("pause");
        frame(&mut w, vec![]);
        assert_eq!(list(&w), (0, 6, 0));
        w
    }

    #[test]
    fn what_a_player_keeps_is_whole_until_the_next_one_takes_its_name() {
        // (written over in place it would be neither the old one nor the new one when the PC loses its power)
        let mut w = long_menu();
        let keep = |w: &mut Win, n: i64| {
            run(w, 1);
            assert!(w.app.save_game("1"));
            w.app.play.user_keys.insert("go".into(), vec![format!("F{n}")]);
            w.app.apply_keys();
            w.app.set_volume(n);
        };
        keep(&mut w, 1);
        let (home, name) = (w.app.play.args.home.clone(), format!("{}.json", w.app.play.s.game));
        let files = [w.app.save_path("1"), home.join("keys").join(&name), home.join("settings").join(&name)];
        let first = files.clone().map(|f| std::fs::read(f).unwrap());
        // (a second name for the same file)
        let held = files.clone().map(|f| f.with_extension("held"));
        files.iter().zip(&held).for_each(|(f, h)| std::fs::hard_link(f, h).unwrap());
        keep(&mut w, 2);
        for n in 0..files.len() {
            assert!(std::fs::read(&files[n]).unwrap() != first[n] && std::fs::read(&held[n]).unwrap() == first[n], "{:?}", files[n]);
        }
        // (a key held down at an end of the volume sets the same one many times a second)
        std::fs::remove_file(&files[2]).unwrap();
        w.app.set_volume(2);
        assert!(!files[2].exists(), "nothing new is nothing to write");
    }

    #[test]
    fn a_long_menu_stands_still_under_the_mouse() {
        for row in [4, 5] {
            let mut w = long_menu();
            // the mouse comes down over the rows and rests on this one
            for i in 0..=row {
                let to = w.app.menu_rects[i].1.center();
                frame(&mut w, vec![egui::Event::PointerMoved(to)]);
            }
            for _ in 0..30 {
                frame(&mut w, vec![]);
            }
            assert_eq!(list(&w), (0, 6, row));
            // and a click does what it says
            let pos = w.app.menu_rects[row].1.center();
            frame(&mut w, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
            assert!(w.app.menu.is_none());
            run(&mut w, 1);
            assert_eq!(w.state("chosen"), row + 1);
        }
    }

    #[test]
    fn the_first_row_there_is_is_lit_in_a_picture_of_a_menu() {
        // (`--menu NAME --screenshot`: the menu is drawn, and no key ever comes)
        let mut rows = items(3);
        rows[0]["if"] = json!("n > 0");
        let mut w = game::<Stage>(json!({"entities": [], "n": 0}), json!({"screen": {"size": [320, 180]}, "view": {"unit_px": 1}, "menus": {"m": {"items": rows}}}));
        w.app.open_menu("m");
        show(&mut w, vec![], |app, p, area| app.draw_menu(p, area));
        let lit: Vec<Rect> = w.out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.rect),
            _ => None,
        }).collect();
        assert_eq!((w.app.menu_rects.len(), lit), (2, vec![w.app.menu_rects[0].1]));
    }

    #[test]
    fn keys_move_a_long_menu_as_far_as_they_need_and_the_wheel_a_row() {
        let mut w = long_menu();
        let press = |w: &mut Win, k: Key| {
            frame(w, key(k));
            list(w)
        };
        let down: Vec<_> = (0..8).map(|_| press(&mut w, Key::ArrowDown)).collect();
        assert_eq!(down, [(0, 6, 1), (0, 6, 2), (0, 6, 3), (0, 6, 4), (0, 6, 5), (1, 6, 6), (2, 6, 7), (0, 6, 0)]);
        assert_eq!([press(&mut w, Key::ArrowUp), press(&mut w, Key::ArrowUp)], [(2, 6, 7), (2, 6, 6)]);
        // the wheel: a row each notch, not past an end, and the chosen row goes along at the edge
        let turn = |w: &mut Win, y: f32| {
            frame(w, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, y), phase: egui::TouchPhase::Move,
                                                    source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
            list(w)
        };
        assert_eq!([1.0, 1.0, 1.0, -1.0, -1.0, -1.0].map(|y| turn(&mut w, y)),
                   [(1, 6, 6), (0, 6, 5), (0, 6, 5), (1, 6, 5), (2, 6, 5), (2, 6, 5)]);
        // a touchpad: parts of a notch add up
        assert_eq!([0.4, 0.4, 0.4].map(|y| turn(&mut w, y)), [(2, 6, 5), (2, 6, 5), (1, 6, 5)]);
    }

    #[test]
    fn a_text_of_several_lines_has_its_room_in_a_menu() {
        let look = |size: [i32; 2]| json!({"screen": {"size": size}, "view": {"unit_px": 1}, "menus": {
            "plain": {"title": "T", "sub": "s", "items": items(2)},
            "lines": {"title": "T\nU", "sub": "1\n2\n3\n4", "items": [{"text": "a\nb\nc", "do": "resume"}, {"text": "d", "do": "quit"}]},
            "long": {"title": "T\nU", "sub": "1\n2\n3\n4", "items": items(8)}}});
        let shown = |size: [i32; 2], name: &str| {
            let mut w = game::<Stage>(json!({"entities": []}), look(size));
            w.app.open_menu(name);
            frame(&mut w, vec![]);
            w
        };
        for (size, name) in [([960, 540], "plain"), ([960, 540], "lines"), ([320, 180], "lines"), ([320, 180], "long")] {
            let w = shown(size, name);
            // the title, the sub (a text and its shadow each) and the texts of the rows
            let texts: Vec<Rect> = w.words().into_iter().map(|t| t.1).collect();
            let rows: Vec<Rect> = w.app.menu_rects.iter().map(|r| r.1).collect();
            assert_eq!(texts.len(), 4 + rows.len());
            // from the top each below the one before, and all on the screen
            let mut parts = vec![texts[0].union(texts[1]), texts[2].union(texts[3])];
            parts.extend(&rows);
            assert!(parts.windows(2).all(|p| p[0].max.y <= p[1].min.y), "{size:?} {name}: {parts:?}");
            assert!(parts.iter().all(|p| area(&w).contains_rect(*p)), "{size:?} {name}: {parts:?}");
            assert!(texts[4..].iter().zip(&rows).all(|(t, r)| r.contains_rect(*t)), "{size:?} {name}: {texts:?} in {rows:?}");
        }
        // one line each: the places these have always had
        let rows = shown([960, 540], "plain").app.menu_rects;
        assert_eq!(rows.iter().map(|(_, r)| (r.min.y, r.max.y)).collect::<Vec<_>>(), [(284.0, 316.0), (320.0, 352.0)]);
    }

    #[test]
    fn auto_menus_wait_for_the_open_one() {
        let both = [("level_up", true), ("game_over", true)];
        // two in one step: the first, and the other after it
        let (due, on) = auto_due(&both, &[], None);
        assert_eq!((due, &on[..]), (Some("level_up"), &[true, false][..]));
        let (due, on) = auto_due(&both, &on, Some("level_up"));
        assert_eq!((due, &on[..]), (None, &[true, false][..]));
        assert_eq!(auto_due(&both, &on, None), (Some("game_over"), vec![true, true]));
        assert_eq!(auto_due(&both, &[true, true], None), (None, vec![true, true]), "once each");
        // it holds no more when the other closes: nothing
        assert_eq!(auto_due(&[("level_up", true), ("game_over", false)], &on, None), (None, vec![true, false]));
        // the one open already is the one it asks for
        assert_eq!(auto_due(&[("title", true)], &[], Some("title")), (None, vec![true]));
    }

    #[test]
    fn a_choice_due_behind_the_title_menu_comes_when_that_closes() {
        let look = json!({"view": {"unit_px": 1}, "start_menu": "title", "auto_menus": [{"if": "phase == 'choose'", "menu": "class"}],
                          "menus": {"title": {"items": [{"text": "start", "do": "resume"}]}, "class": {"items": items(2)}}});
        let mut w = game::<Stage>(json!({"phase": "choose", "entities": []}), look);
        let after = |w: &mut Win| {
            run(w, 16);
            w.app.menu.as_ref().map(|m| m.0.clone())
        };
        w.app.open_menu("title"); // (the window opens it before the first tick)
        assert_eq!(after(&mut w).as_deref(), Some("title"));
        w.app.menu = None;
        assert_eq!(after(&mut w).as_deref(), Some("class"));
        // closed without a choice: once is enough
        w.app.menu = None;
        assert_eq!(after(&mut w), None);
        // a look.json read again with one more of them: what holds already opens nothing
        let again = w.app.play.look.auto_menus[0].clone();
        w.app.play.look.auto_menus.push(again);
        assert_eq!(after(&mut w), None);
        // it begins anew
        for (to, menu) in [("play", None), ("choose", Some("class"))] {
            w.app.play.s.dispatch(json!({"type": "set", "what": "phase", "to": to})).unwrap();
            assert_eq!(after(&mut w).as_deref(), menu);
        }
    }

    #[test]
    fn what_starts_in_the_games_pause_is_heard_in_it() {
        for own in [false, true] {
            let mut look = json!({"view": {"unit_px": 1}, "sounds": {"beep": {"freq": 200, "secs": 5.0}}, "events": {"played": {"sound": "beep"}},
                                  "auto_menus": [{"if": "played.len > 1", "menu": "won"}], "menus": {"won": {"items": [{"text": "go on", "do": "resume"}]}}});
            if own {
                look["events"]["paused"] = json!({"sound": "beep"});
            }
            let mut w = game::<Shop>(json!({"entities": []}), look);
            let mut a = crate::audio::Audio::silent();
            assert!(a.set_look(&w.app.play.look, std::path::Path::new("")).is_empty());
            let mixer = a.mixer.clone();
            w.app.play.audio = Some(a);
            // is anything heard in the next two frames of the window?
            let heard = |w: &mut Win| [(); 2].map(|_| {
                w.app.last = Instant::now() - std::time::Duration::from_millis(100);
                w.app.run_ticks(Vec::new());
                let mut out = [0.0; 64];
                mixer.lock().unwrap().fill(&mut out);
                out.iter().any(|x| *x != 0.0)
            });
            let send = |w: &mut Win, c: Value| w.app.play.s.dispatch(c).unwrap();
            send(&mut w, json!({"type": "play", "slot": 0}));
            assert_eq!(heard(&mut w), [true; 2]);
            // one of the tools begins the pause: the card's sound waits, the pause's own does not
            send(&mut w, json!({"type": "pause", "on": true}));
            assert_eq!((heard(&mut w), w.app.play.game_paused()), ([own; 2], true));
            // the tools' stop and a report hold that one too
            w.app.paused = true;
            assert_eq!(heard(&mut w), [false; 2]);
            (w.app.paused, w.app.reporting) = (false, true);
            assert_eq!(heard(&mut w), [false; 2]);
            w.app.reporting = false;
            send(&mut w, json!({"type": "pause", "on": false}));
            assert_eq!(heard(&mut w), [true; 2]);
            // an event that opens a menu by itself sounds behind it
            mixer.lock().unwrap().begin();
            assert_eq!(heard(&mut w), [false; 2]);
            send(&mut w, json!({"type": "play", "slot": 1}));
            assert_eq!((heard(&mut w), w.app.menu.is_some()), ([true; 2], true));
        }
    }
}
