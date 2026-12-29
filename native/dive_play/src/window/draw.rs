//! Drawing the world and the HUD as look.json says: tiles, entities, sprites, effects, bars and icons;
//! and finding what is under the pointer.

use super::*;

/// A picture file as egui pixels: a PNG, or an Aseprite file as a sheet of its frames.
pub(super) fn load_image(path: &std::path::Path) -> Result<(egui::ColorImage, Option<AseMeta>), String> {
    if crate::aseprite::is_ase(&path.to_string_lossy()) {
        let a = crate::aseprite::load(path)?;
        let (size, px) = a.sheet();
        let all = crate::aseprite::Tag { frames: (0..a.frames.len() as u32).collect(), fps: a.fps() };
        let meta = AseMeta { frame: a.size, all, tags: a.tags };
        return Ok((egui::ColorImage::from_rgba_unmultiplied(size, &px), Some(meta)));
    }
    load_png(path).map(|i| (i, None))
}

/// An image file as egui pixels (any PNG colour type).
pub(super) fn load_png(path: &std::path::Path) -> Result<egui::ColorImage, String> {
    let f = crate::pack::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut dec = png::Decoder::new(std::io::Cursor::new(f));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().map_err(|e| format!("{}: {e}", path.display()))?;
    // (what a graphics card takes as one picture)
    if r.info().width > 8192 || r.info().height > 8192 {
        return Err(format!("{}: {} x {} is too large: a picture can be 8192 pixels a side at most", path.display(), r.info().width, r.info().height));
    }
    let mut buf = vec![0; r.output_buffer_size().ok_or("image too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err(format!("{}: palette not expanded", path.display())),
    };
    Ok(egui::ColorImage::from_rgba_unmultiplied([info.width as usize, info.height as usize], &rgba))
}

/// One HUD icon in the square `r`.
pub(super) fn draw_icon(p: &egui::Painter, r: Rect, shape: IconShape, c: Color32) {
    let (o, s) = (r.center(), r.width() / 2.0);
    let at = |x: f32, y: f32| o + Vec2::new(x * s, y * s);
    let poly = |pts: Vec<Pos2>| p.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
    match shape {
        IconShape::Circle => {
            p.circle_filled(o, s * 0.9, c);
        }
        IconShape::Square => {
            p.rect_filled(r.shrink(s * 0.12), s * 0.2, c);
        }
        IconShape::Diamond => {
            poly(vec![at(0.0, -1.0), at(0.8, 0.0), at(0.0, 1.0), at(-0.8, 0.0)]);
        }
        IconShape::Heart => {
            // two lobes and a point
            p.circle_filled(at(-0.45, -0.35), s * 0.5, c);
            p.circle_filled(at(0.45, -0.35), s * 0.5, c);
            poly(vec![at(-0.92, -0.15), at(0.92, -0.15), at(0.0, 0.95)]);
        }
        IconShape::Star => {
            // five triangles round a pentagon (a star is not convex)
            let pt = |k: f32, rad: f32| {
                let a = -std::f32::consts::FRAC_PI_2 + k * std::f32::consts::TAU / 10.0;
                o + Vec2::new(a.cos(), a.sin()) * s * rad
            };
            poly((0..5).map(|k| pt(k as f32 * 2.0 + 1.0, 0.42)).collect());
            for k in 0..5 {
                let k = k as f32 * 2.0;
                poly(vec![pt(k, 1.0), pt(k + 1.0, 0.42), pt(k - 1.0, 0.42)]);
            }
        }
    }
}

pub(super) fn c32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0[0], c.0[1], c.0[2], c.0[3])
}

pub(super) fn shadow_text(p: &egui::Painter, at: Pos2, align: egui::Align2, text: &str, size: f32, c: Color32) {
    p.text(at + Vec2::new(1.0, 1.5), align, text, gfont(size), Color32::from_black_alpha(c.a().min(200)));
    p.text(at, align, text, gfont(size), c);
}

/// A text of one line or several, each line in the middle around `at` (`half`: `at` is the middle of its height, too).
pub(super) fn middle_text(p: &egui::Painter, at: Pos2, half: bool, text: &str, size: f32, c: Color32) {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), gfont(size), c, f32::INFINITY);
    job.halign = egui::Align::Center;
    let g = p.layout_job(job);
    p.galley(Pos2::new(at.x, if half { at.y - g.size().y / 2.0 } else { at.y }), g, c);
}

/// The size at which this text is no wider than `room` (its own size when it fits).
pub(super) fn fit_size(p: &egui::Painter, text: &str, size: f32, room: f32) -> f32 {
    fit_font(p, text, gfont(size), room).size
}

/// The same in a font of its own.
pub(super) fn fit_font(p: &egui::Painter, text: &str, mut font: FontId, room: f32) -> FontId {
    let w = p.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x;
    if w > room {
        font.size *= (room / w).max(0.2);
    }
    font
}

/// A list (the heights of its `rows`, under a head) on a screen that may be small: how much smaller
/// all of it is drawn, and which rows show. All of them down to 0.6 of the size; then a part of the
/// list, of six rows or as many as there are. That part begins where it did (`from`) and moves only
/// as far as `sel` needs to be seen: a list that moves by itself runs away under the mouse. `sel`
/// None: it was turned by hand, and shows whatever is there.
pub(super) fn fit_rows(rows: &[f32], sel: Option<usize>, from: usize, head: f32, room: f32) -> (f32, std::ops::Range<usize>) {
    let n = rows.len();
    let whole = |h: f32| room / (head + h);
    // (the six highest: the size stays while the list moves)
    let six = rows.windows(n.clamp(1, 6)).map(|w| w.iter().sum::<f32>()).fold(0.0, f32::max);
    let k = whole(rows.iter().sum()).min(1.0).max(whole(six).min(0.6));
    if n == 0 {
        return (k, 0..0);
    }
    // where the part that begins at row `a` ends
    let end = |a: usize| {
        let mut left = room / k - head;
        let fit = rows[a..].iter().take_while(|h| { left -= **h; left >= -0.01 * **h }).count();
        a + fit.max(1)
    };
    let sel = sel.map(|s| s.min(n - 1));
    let mut a = from.min(sel.unwrap_or(n - 1));
    while sel.is_some_and(|s| end(a) <= s) {
        a += 1;
    }
    // (no empty place under the last row)
    while a > 0 && end(a - 1) == n {
        a -= 1;
    }
    (k, a..end(a))
}

/// How much higher a text is than its first line (0 for one line): what follows it begins as much lower.
pub(super) fn more_lines(p: &egui::Painter, text: &str, size: f32) -> f32 {
    let g = p.layout_no_wrap(text.to_string(), gfont(size), Color32::WHITE);
    let n = g.rows.len().max(1) as f32;
    g.size().y * (n - 1.0) / n
}

/// Small marks at the right of a list that has more rows above or below.
pub(super) fn more_rows(p: &egui::Painter, x: f32, top: f32, bottom: f32, z: f32, shown: &std::ops::Range<usize>, n: usize) {
    let s = 5.0 * z;
    for (on, y, d) in [(shown.start > 0, top + s, -s), (shown.end < n, bottom - s, s)] {
        if on {
            p.add(egui::Shape::convex_polygon(vec![Pos2::new(x - s, y - d / 2.0), Pos2::new(x + s, y - d / 2.0), Pos2::new(x, y + d / 2.0)], MUTED, Stroke::NONE));
        }
    }
}

pub(super) fn draw_bar(p: &egui::Painter, r: Rect, bar: &Bar, c: &Ctx) {
    let (v, m) = (bar.value.get(c).unwrap_or(0.0), bar.max.get(c).unwrap_or(0.0));
    let k = if m > 0.0 { (v / m).clamp(0.0, 1.0) as f32 } else { 0.0 };
    fill_bar(p, r, bar, k);
}

pub(super) fn fill_bar(p: &egui::Painter, r: Rect, bar: &Bar, k: f32) {
    p.rect_filled(r, 2, c32(bar.back));
    if k > 0.0 {
        p.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * k, r.height())), 2, c32(bar.color));
    }
}

/// Places the HUD items: 9 slots, 12 px from the edges; each slot's items stack in order.
pub(super) fn layout_hud(p: &egui::Painter, area: Rect, items: Vec<(Slot, Item, Option<Color32>)>, z: f32) {
    let (m, gap) = (12.0 * z, 6.0 * z);
    let mut slots: std::collections::BTreeMap<Slot, Vec<(Item, Option<Color32>)>> = Default::default();
    for (s, it, panel) in items {
        slots.entry(s).or_default().push((it, panel));
    }
    for (slot, list) in slots {
        // sizes first: a slot is placed as one column
        let label_w = |label: &Option<String>, size: f32| label.as_ref().map(|t| p.layout_no_wrap(t.clone(), gfont(size), Color32::WHITE).size())
            .unwrap_or(Vec2::ZERO);
        let sizes: Vec<Vec2> = list.iter().map(|(it, _)| match it {
            Item::Icons(label, size, _, _, max, _, px, _, _) => {
                let lw = label_w(label, *size);
                Vec2::new(lw.x + if lw.x > 0.0 { 8.0 * z } else { 0.0 } + *max as f32 * (px + 3.0 * z) - 3.0 * z, lw.y.max(*px))
            }
            Item::Text(t, size, _) => p.layout_no_wrap(t.clone(), gfont(*size), Color32::WHITE).size(),
            Item::Bar(label, size, _, b, _) => {
                let lw = label.as_ref().map(|t| p.layout_no_wrap(t.clone(), gfont(*size), Color32::WHITE).size())
                    .unwrap_or(Vec2::ZERO);
                Vec2::new(lw.x + if lw.x > 0.0 { 8.0 * z } else { 0.0 } + b.width.unwrap_or(160.0) * z, lw.y.max(b.height.max(10.0) * z))
            }
        }).collect();
        let total_h = sizes.iter().map(|s| s.y).sum::<f32>() + gap * (sizes.len().saturating_sub(1)) as f32;
        let (col, row) = match slot {
            Slot::TopLeft => (0, 0), Slot::Top => (1, 0), Slot::TopRight => (2, 0),
            Slot::Left => (0, 1), Slot::Center => (1, 1), Slot::Right => (2, 1),
            Slot::BottomLeft => (0, 2), Slot::Bottom => (1, 2), Slot::BottomRight => (2, 2),
        };
        let mut y = match row {
            0 => area.min.y + m,
            1 => area.center().y - total_h / 2.0,
            _ => area.max.y - m - total_h,
        };
        for ((it, panel), sz) in list.iter().zip(sizes) {
            let x = match col {
                0 => area.min.x + m,
                1 => area.center().x - sz.x / 2.0,
                _ => area.max.x - m - sz.x,
            };
            if let Some(c) = panel {
                p.rect_filled(Rect::from_min_size(Pos2::new(x, y), sz).expand2(Vec2::new(8.0, 4.0) * z), 6.0 * z, *c);
            }
            match it {
                Item::Icons(label, size, c, n, max, shape, px, fill, empty) => {
                    let mut ix = x;
                    if let Some(t) = label {
                        shadow_text(p, Pos2::new(x, y), egui::Align2::LEFT_TOP, t, *size, *c);
                        ix += label_w(label, *size).x + 8.0 * z;
                    }
                    for k in 0..*max {
                        let r = Rect::from_min_size(Pos2::new(ix + k as f32 * (px + 3.0 * z), y + (sz.y - px) / 2.0), Vec2::splat(*px));
                        draw_icon(p, r, *shape, if k < *n { *fill } else { *empty });
                    }
                }
                Item::Text(t, size, c) => shadow_text(p, Pos2::new(x, y), egui::Align2::LEFT_TOP, t, *size, *c),
                Item::Bar(label, size, c, b, k) => {
                    let mut bx = x;
                    if let Some(t) = label {
                        shadow_text(p, Pos2::new(x, y), egui::Align2::LEFT_TOP, t, *size, *c);
                        bx += p.layout_no_wrap(t.clone(), gfont(*size), Color32::WHITE).size().x + 8.0 * z;
                    }
                    let h = b.height.max(10.0) * z;
                    let r = Rect::from_min_size(Pos2::new(bx, y + (sz.y - h) / 2.0), Vec2::new(b.width.unwrap_or(160.0) * z, h));
                    fill_bar(p, r, b, *k);
                }
            }
            y += sz.y + gap;
        }
    }
}

/// Does this value of an entity's place or size name a field the entity does not have? x, y, w, h
/// and r alone are its own fields: a global called so is something else (a board's size, a cursor)
/// and is meant only as "g.w".
fn lacks(n: &Num, m: &Map<String, Value>) -> bool {
    static OWN: std::sync::LazyLock<[(&str, crate::expr::Path); 5]> =
        std::sync::LazyLock::new(|| ["x", "y", "w", "h", "r"].map(|f| (f, crate::expr::Path::parse(f).expect("a field name"))));
    matches!(n, Num::Path(p) if OWN.iter().any(|(f, own)| own == p && !m.contains_key(*f)))
}

/// A value of an entity's place or size (`m`: its fields, `c` sees them first): look.json's `n`, or
/// without one the field `d`.
fn own_num(n: Option<&Num>, d: &str, m: &Map<String, Value>, c: &Ctx) -> Option<f32> {
    let field;
    let n = match n {
        Some(n) => n,
        None => {
            field = Num::field(d);
            &field
        }
    };
    if lacks(n, m) { None } else { n.get(c).map(|v| v as f32) }
}

impl App {
    /// The ticks of a scripted picture, up to tick `to`, in steps as small as the window's own and
    /// with the camera going along: a picture of a moment whose player is gone is then the one a
    /// player sees, and what befell somebody taken out shows where they were.
    pub(super) fn run_for_picture(&mut self, to: i64) {
        loop {
            let t = self.play.s.tick();
            let n = (to - t).min(8);
            if n <= 0 {
                return;
            }
            self.advance(n, &|_| false);
            let counts = self.play.s.counts();
            self.play.follow(&Ctx::new(&self.play.s.snap, &counts));
            if self.play.s.tick() < t + n || self.shot_error.is_some() {
                return; // (the rules stopped there or left a command out, and it was said why)
            }
        }
    }
}

impl Play {
    /// What look.json's words and conditions see where no entity is named (the HUD, messages,
    /// menus, watch lines): the state, and the player's own fields.
    pub(super) fn player_ctx<'a>(&'a self, counts: &'a std::collections::BTreeMap<String, i64>) -> Ctx<'a> {
        let c = Ctx::new(&self.s.snap, counts);
        match self.s.player().and_then(|e| e.as_object()) {
            Some(m) => c.with(m),
            None => c,
        }
    }

    /// ... where a line names somebody (`of`; `selected`: who is chosen in the tools): the state and
    /// their fields, or the state alone when nobody like that is there.
    pub(super) fn ctx_of<'a>(&'a self, of: &Option<Of>, selected: Option<i64>, counts: &'a std::collections::BTreeMap<String, i64>) -> Ctx<'a> {
        let base = Ctx::new(&self.s.snap, counts);
        let e = match of {
            None => return self.player_ctx(counts),
            Some(Of::Id(id)) => self.s.entity(*id),
            Some(Of::Selected) => selected.and_then(|id| self.s.entity(id)),
            Some(Of::Kind(kind, cond)) => self.s.entities().find(|e| e["kind"] == kind.as_str() && e["alive"] != Value::Bool(false)
                && cond.as_ref().is_none_or(|k| e.as_object().is_some_and(|m| k.test(&base.with(m))))),
        };
        match e.and_then(|e| e.as_object()) {
            Some(m) => base.with(m),
            None => base,
        }
    }

    /// A mistake in look.json or in the draw code that shows only while playing: said once (until
    /// either is read again).
    pub(super) fn say_once(&self, msg: String) {
        if !self.tag_errors.borrow().contains(&msg) {
            self.tag_errors.borrow_mut().push(msg.clone());
            self.tex_errors.borrow_mut().push(msg);
        }
    }

    /// The game area, all from look.json: tiles, entities (by layer; controllable ones last, never
    /// hidden under an item they touch), the game's HUD, event effects and overlays. No developer
    /// information.
    pub(super) fn draw_game(&self, p: &egui::Painter, area: Rect) {
        let look = &self.look;
        p.rect_filled(area, 0, c32(look.background));
        let snap = &self.s.snap;
        let counts = self.s.counts();
        let base = Ctx::new(snap, &counts);
        let z = self.zoom;
        let unit = self.unit * z * self.world_zoom();
        // camera: on the followed entity, kept inside the bounds
        let bounds = self.bounds();
        let centre = self.follow(&base);
        let axis = |c: Option<f32>, lo: f32, hi: f32, view: f32| -> f32 {
            let size = hi - lo;
            match c {
                _ if size <= view => lo + (size - view) / 2.0,
                Some(c) => (c - view / 2.0).clamp(lo, hi - view),
                None => lo,
            }
        };
        let (vw, vh) = (area.width() / unit, area.height() / unit);
        // the game's draw code may place the camera itself: then no follow and no bounds
        let code = if self.canvas_ok { self.cam_code.and_then(|c| c.at) } else { None };
        let (cx, cy) = match (code, bounds) {
            (Some([x, y]), _) => (x - vw / 2.0, y - vh / 2.0),
            (None, Some([x0, y0, x1, y1])) => (axis(centre.map(|c| c.0), x0, x1, vw), axis(centre.map(|c| c.1), y0, y1, vh)),
            (None, None) => centre.map(|(x, y)| (x - vw / 2.0, y - vh / 2.0)).unwrap_or((0.0, 0.0)),
        };
        let mut o = area.min - Vec2::new(cx * unit, cy * unit);
        self.cam.set(Some((o, unit, area)));
        o += self.shake() * z;
        let to = |x: f32, y: f32| o + Vec2::new(x * unit, y * unit);
        // tiles
        if let Some(tile) = self.tile {
            let rows: Vec<&str> = self.s.scene["rows"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect();
            let px = tile * unit;
            for (ty, row) in rows.iter().enumerate() {
                for (tx, ch) in row.chars().enumerate() {
                    if let Some(t) = look.tiles.get(&ch.to_string()) {
                        let r = Rect::from_min_size(to(tx as f32 * tile, ty as f32 * tile), Vec2::splat(px));
                        if r.intersects(area) {
                            let covered = ty > 0 && rows[ty - 1].chars().nth(tx) == Some(ch);
                            let pic = if covered { t.under.as_ref().or(t.sprite.as_ref()) } else { t.sprite.as_ref() };
                            let drawn = pic.is_some_and(|sp| self.draw_sprite(p, r, sp, &base, Color32::WHITE, true));
                            if !drawn {
                                p.rect_filled(r, 0, c32(t.color));
                            }
                        }
                    }
                }
            }
        }
        if let (Some([x0, y0, x1, y1]), Some(c)) = (bounds, look.view.border) {
            p.rect_stroke(Rect::from_min_max(to(x0, y0), to(x1, y1)), 0, Stroke::new(2.0 * z, c32(c)), StrokeKind::Outside);
        }
        self.draw_canvas(p, crate::canvas::Layer::Under, o, unit, area);
        // entities
        let top: Vec<i64> = self.s.controllable();
        let mut order: Vec<(i32, bool, usize, &Value)> = self.s.entities().enumerate()
            .filter(|(_, e)| e["alive"] != Value::Bool(false))
            .map(|(i, e)| {
                let layer = look.kinds.get(e["kind"].as_str().unwrap_or("")).map(|k| k.layer).unwrap_or(0);
                (layer, e["id"].as_i64().is_some_and(|id| top.contains(&id)), i, e)
            }).collect();
        order.sort_by_key(|t| (t.0, t.1, t.2));
        for (_, _, _, e) in order {
            let Some(m) = e.as_object() else { continue };
            let c = base.with(m);
            let kl = look.kinds.get(e["kind"].as_str().unwrap_or(""));
            if (kl.is_none() && self.canvas_ok) || kl.is_some_and(|k| k.hide) {
                continue; // (the game draws this kind itself, or nobody does)
            }
            let mut colour = kl.map(|k| k.color).unwrap_or(Color::rgb(128, 128, 128));
            let Some(b) = self.ent_box(m, &base) else {
                // no size: a dot shows at least that it is there, and what look.json lacks is said
                self.say_box(kl, e["kind"].as_str().unwrap_or(""), m, &c);
                if let Some((x, y)) = self.ent_centre(e, &base) {
                    p.circle_filled(to(x, y), own_num(None, "r", m, &c).map_or(4.0 * z, |r| r * unit), c32(colour));
                }
                continue;
            };
            let mut hide = false;
            let mut tint = Color::rgb(255, 255, 255);
            for s in kl.map(|k| k.states.as_slice()).unwrap_or(&[]) {
                if s.cond.test(&c) {
                    colour = s.color.unwrap_or(colour);
                    tint = s.tint.unwrap_or(tint);
                    hide = s.hide;
                }
            }
            let r = Rect::from_min_size(to(b.x, b.y), Vec2::new(b.w * unit, b.h * unit));
            if hide || !r.expand(80.0 * z).intersects(area) {
                continue;
            }
            let drawn = kl.and_then(|k| k.sprite.as_ref()).is_some_and(|sp| self.draw_sprite(p, r, sp, &c, c32(tint), false));
            match b.shape {
                _ if drawn => {}
                Shape::Rect => {
                    p.rect_filled(r, 0, c32(colour));
                }
                Shape::Circle => {
                    p.circle_filled(r.center(), r.width() / 2.0, c32(colour));
                }
            }
            let Some(k) = kl else { continue };
            if let Some(oc) = k.outline {
                match b.shape {
                    Shape::Rect => {
                        p.rect_stroke(r, 0, Stroke::new(1.5 * z, c32(oc)), StrokeKind::Inside);
                    }
                    Shape::Circle => {
                        p.circle_stroke(r.center(), r.width() / 2.0, Stroke::new(1.5 * z, c32(oc)));
                    }
                }
            }
            if let Some([dx, dy]) = &k.dir {
                let (dx, dy) = (dx.get(&c).unwrap_or(0.0) as f32, dy.get(&c).unwrap_or(0.0) as f32);
                let n = (dx * dx + dy * dy).sqrt();
                if n > 0.0 {
                    let len = r.width().max(r.height()) * 0.8;
                    let end = r.center() + Vec2::new(dx / n, dy / n) * len;
                    p.line_segment([r.center(), end], Stroke::new(2.5 * z, c32(k.outline.unwrap_or(Color::rgb(255, 255, 255)))));
                }
            }
            if let Some(bar) = &k.bar {
                let w = bar.width.map(|w| w * z).unwrap_or(r.width().max(16.0 * z));
                let bh = bar.height * z;
                let at = Rect::from_min_size(Pos2::new(r.center().x - w / 2.0, r.min.y - bh - 3.0 * z), Vec2::new(w, bh));
                draw_bar(p, at, bar, &c);
            }
            if let Some(t) = &k.label {
                shadow_text(p, Pos2::new(r.center().x, r.max.y + 2.0 * z), egui::Align2::CENTER_TOP, &t.render(&c), 12.0 * z, Color32::WHITE);
            }
        }
        self.draw_canvas(p, crate::canvas::Layer::Over, o, unit, area);
        self.draw_canvas(p, crate::canvas::Layer::Screen, o, unit, area);
        // event effects at their place, and screen flashes. Those from before the game's pause wait in
        // it, but a flash would lie over the whole screen as long: none is drawn then
        let now = self.fx_now();
        let mut in_slots: Vec<(Slot, Item)> = Vec::new();
        for f in &self.fx {
            let k = f.age(now);
            if k >= 1.0 {
                continue;
            }
            let fade = |c: Color32| c.gamma_multiply(1.0 - k);
            if let Some(fl) = f.flash.filter(|_| !self.game_paused()) {
                p.rect_filled(area, 0, fade(fl));
            }
            let Some(text) = &f.text else { continue };
            match f.at {
                FxPlace::World(x, y) => {
                    shadow_text(p, to(x, y) - Vec2::new(0.0, 28.0 * k * z), egui::Align2::CENTER_BOTTOM, text, f.size * z, fade(f.color));
                }
                FxPlace::Slot(s) => in_slots.push((s, Item::Text(text.clone(), f.size * z, fade(f.color)))),
            }
        }
        // HUD: widgets by slot, in file order
        let mut items: Vec<(Slot, Item, Option<Color32>)> = Vec::new();
        for w in &look.hud.0 {
            let c = self.ctx_of(&w.of, None, &counts);
            if w.cond.as_ref().is_some_and(|k| !k.test(&c)) {
                continue;
            }
            let text = w.text.as_ref().map(|t| t.render(&c));
            let item = match (&w.bar, &w.icons) {
                (_, Some(ic)) => {
                    let n = ic.count.get(&c).unwrap_or(0.0).round().clamp(0.0, 40.0) as usize;
                    let max = ic.max.as_ref().and_then(|m| m.get(&c)).map(|m| m.round().clamp(0.0, 40.0) as usize).unwrap_or(n).max(n);
                    Item::Icons(text, w.size * z, c32(w.color), n, max, ic.shape, ic.size * z, c32(ic.color), c32(ic.empty))
                }
                (Some(b), None) => {
                    let (v, m) = (b.value.get(&c).unwrap_or(0.0), b.max.get(&c).unwrap_or(0.0));
                    Item::Bar(text, w.size * z, c32(w.color), b.clone(), if m > 0.0 { (v / m).clamp(0.0, 1.0) as f32 } else { 0.0 })
                }
                (None, None) => Item::Text(text.unwrap_or_default(), w.size * z, c32(w.color)),
            };
            items.push((w.slot, item, w.panel.map(c32)));
        }
        items.extend(in_slots.into_iter().map(|(s, i)| (s, i, None)));
        layout_hud(p, area, items, z);
        // overlays: the first whose condition holds
        // (conditions and texts see the player, like the HUD: "hp <= 0")
        let base = self.player_ctx(&counts);
        if let Some(ov) = look.overlays.iter().find(|o| o.cond.test(&base)) {
            if ov.dim {
                p.rect_filled(area, 0, Color32::from_black_alpha(140));
            }
            let fitted = |text: String, size: f32, c: Color32| {
                let size = fit_size(p, &text, size, area.width() - 36.0 * z);
                p.layout_no_wrap(text, gfont(size), c)
            };
            let g = fitted(ov.text.render(&base), 28.0 * z, c32(ov.color));
            let mut at = Pos2::new(area.center().x - g.size().x / 2.0, area.min.y + 64.0 * z);
            if ov.dim {
                at.y = area.center().y - g.size().y;
            }
            let sub = ov.sub.as_ref().map(|s| fitted(s.render(&base), 16.0 * z, Color32::from_gray(220)));
            let mut back = Rect::from_min_size(at, g.size());
            if let Some(s) = &sub {
                back = back.union(Rect::from_center_size(Pos2::new(area.center().x, at.y + g.size().y + 6.0 * z + s.size().y / 2.0), s.size()));
            }
            p.rect_filled(back.expand2(Vec2::new(14.0, 8.0) * z), 6.0 * z, Color32::from_rgb(20, 20, 20));
            let gy = g.size().y;
            p.galley(at, g, Color32::WHITE);
            if let Some(s) = sub {
                p.galley(Pos2::new(area.center().x - s.size().x / 2.0, at.y + gy + 6.0 * z), s, Color32::WHITE);
            }
        }
    }

    /// One sprite frame: filling `r` (tiles) or at the image's own pixel size times look.scale,
    /// centred on `r` (entities: pixel art keeps its pixels). False while the image is missing.
    pub(super) fn draw_sprite(&self, p: &egui::Painter, r: Rect, sp: &Sprite, c: &Ctx, tint: Color32, fill: bool) -> bool {
        let Some((id, [iw, ih])) = self.texture(p.ctx(), &sp.image, sp.smooth) else { return false };
        let meta = self.ase_of(&sp.image, sp.smooth);
        let [fw, fh] = sp.frame.or(meta.as_ref().map(|m| m.frame)).unwrap_or([iw as u32, ih as u32]);
        // a tag of an Aseprite file gives the frames and their speed
        let tagged = |tag: &Option<String>| tag.as_ref().and_then(|t| meta.as_ref().and_then(|m| {
            let found = m.tags.get(t);
            if found.is_none() {
                self.say_once(crate::say!("look.json 그림: {}에 태그 {t:?}가 없습니다 (있는 태그: {})", "look.json image: {} has no tag {t:?} (tags it has: {})", sp.image, m.tags.keys().cloned().collect::<Vec<_>>().join(", ")));
            }
            found
        }));
        let (frames, fps) = match sp.anims.iter().find(|a| a.cond.test(c)) {
            Some(a) => match tagged(&a.tag) {
                Some(t) => (&t.frames, a.fps.unwrap_or(t.fps)),
                None => (&a.frames, a.fps.unwrap_or(sp.fps)),
            },
            None => match tagged(&sp.tag) {
                Some(t) => (&t.frames, t.fps),
                None => match &meta {
                    Some(m) if sp.frames.is_empty() => (&m.all.frames, m.all.fps),
                    _ => (&sp.frames, sp.fps),
                },
            },
        };
        let n = if frames.is_empty() { 0 } else { frames[(self.anim_tick() as f32 * fps / 60.0) as usize % frames.len()] };
        let cols = (iw as u32 / fw.max(1)).max(1);
        let (x0, y0) = ((n % cols) * fw, (n / cols) * fh);
        let (iw, ih) = (iw as f32, ih as f32);
        let mut uv = Rect::from_min_max(Pos2::new(x0 as f32 / iw, y0 as f32 / ih),
                                        Pos2::new((x0 + fw) as f32 / iw, (y0 + fh) as f32 / ih));
        if sp.flip_x.as_ref().is_some_and(|k| k.test(c)) {
            std::mem::swap(&mut uv.min.x, &mut uv.max.x);
        }
        let k = self.look.scale * self.zoom * self.world_zoom();
        let at = match (fill, sp.fit, sp.size) {
            (true, _, _) | (_, Fit::Box, _) => r,
            (_, _, Some([w, h])) => Rect::from_center_size(r.center(), Vec2::new(w, h) * k),
            _ => Rect::from_center_size(r.center(), Vec2::new(fw as f32, fh as f32) * k),
        };
        p.image(id, at, uv, tint);
        true
    }

    /// How far the event effects shake the camera now, in game pixels (not at all in the game's
    /// pause, which would hold the picture out of its place).
    fn shake(&self) -> Vec2 {
        let now = self.fx_now();
        let amp: f32 = self.fx.iter().filter_map(|f| {
            let k = f.age(now);
            f.shake.filter(|_| k < 1.0).map(|a| a * (1.0 - k))
        }).fold(0.0, f32::max);
        if amp <= 0.0 || self.game_paused() {
            return Vec2::ZERO;
        }
        let t = now.0 as f32;
        Vec2::new((t * 1.9).sin() * amp, (t * 2.7).cos() * amp)
    }

    /// The world's scale from the game's own camera (1 without one).
    pub(super) fn world_zoom(&self) -> f32 {
        if self.canvas_ok { self.cam_code.map(|c| c.zoom).unwrap_or(1.0) } else { 1.0 }
    }

    pub(super) fn texture(&self, ctx: &egui::Context, image: &str, smooth: bool) -> Option<(egui::TextureId, [usize; 2])> {
        if let Some(name) = image.strip_prefix('@') {
            // a picture the game's draw code draws into
            if self.targets.iter().any(|t| t.name == name) {
                return self.gpu.borrow().as_ref().and_then(|g| g.target_of(name));
            }
            // a picture the game's draw code made
            let mut pics = self.code_pics.borrow_mut();
            let (pic, tex) = pics.get_mut(name)?;
            let t = tex.get_or_insert_with(|| {
                let img = egui::ColorImage::from_rgba_unmultiplied(pic.size, &pic.rgba);
                let opt = if pic.smooth { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
                ctx.load_texture(format!("@{name}"), img, opt)
            });
            return Some((t.id(), pic.size));
        }
        let mut cache = self.textures.borrow_mut();
        let key = format!("{image}#{}", if smooth { "smooth" } else { "sharp" });
        if !cache.contains_key(&key) {
            let dir = look_path(&self.args).parent().map(|d| d.to_path_buf()).unwrap_or_default();
            let r = load_image(&dir.join(image)).map(|(img, ase)| {
                let size = img.resolution();
                let opt = if smooth { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
                Tex { tex: ctx.load_texture(&key, img, opt), size, ase: ase.map(std::rc::Rc::new) }
            });
            if let Err(e) = &r {
                self.tex_errors.borrow_mut().push(crate::say!("look.json 그림: {e}", "look.json image: {e}"));
            }
            cache.insert(key.clone(), r);
        }
        cache.get(&key).and_then(|r| r.as_ref().ok()).map(|t| (t.tex.id(), t.size))
    }

    /// The Aseprite side of a loaded picture (after `texture`).
    pub(super) fn ase_of(&self, image: &str, smooth: bool) -> Option<std::rc::Rc<AseMeta>> {
        let key = format!("{image}#{}", if smooth { "smooth" } else { "sharp" });
        self.textures.borrow().get(&key).and_then(|r| r.as_ref().ok()).and_then(|t| t.ase.clone())
    }

    /// The followed entity (view.follow).
    pub(super) fn focus(&self) -> Option<&Value> {
        match self.look.view.follow.as_deref() {
            Some("none") => None,
            None | Some("controllable") => self.s.player(),
            Some(kind) => self.s.entities().find(|e| e["kind"] == kind && e["alive"] != Value::Bool(false)),
        }
    }

    /// The middle of what the camera follows. When that is gone (dead and taken out, or not made yet)
    /// the camera stays where it was.
    fn follow(&self, base: &Ctx) -> Option<(f32, f32)> {
        let centre = self.focus().and_then(|e| self.ent_centre(e, base))
            .or_else(|| self.last_centre.get().filter(|_| self.look.view.follow.as_deref() != Some("none")));
        self.last_centre.set(centre);
        centre
    }

    /// The world's extent in entity units (view.bounds, else the tile map).
    pub(super) fn bounds(&self) -> Option<[f32; 4]> {
        let arr = |v: &[f64]| match v {
            [w, h] => Some([0.0, 0.0, *w as f32, *h as f32]),
            [a, b, c, d] => Some([*a as f32, *b as f32, *c as f32, *d as f32]),
            _ => None,
        };
        match &self.look.view.bounds {
            Some(Bounds::Rect(v)) => arr(v),
            Some(Bounds::Meta(k)) => {
                let v: Vec<f64> = self.s.scene["meta"][k].as_array()?.iter().filter_map(|x| x.as_f64()).collect();
                arr(&v)
            }
            None => {
                let tile = self.tile?;
                let rows = self.s.scene["rows"].as_array()?;
                let cols = rows.iter().filter_map(|r| r.as_str()).map(|r| r.chars().count()).max().unwrap_or(0);
                Some([0.0, 0.0, cols as f32 * tile, rows.len() as f32 * tile])
            }
        }
    }

    /// Where an entity is, in entity units (its kind's x, y, w, h, r and anchor).
    pub(super) fn ent_box(&self, m: &Map<String, Value>, base: &Ctx) -> Option<EBox> {
        let c = base.with(m);
        let kl = self.look.kinds.get(m.get("kind").and_then(|k| k.as_str()).unwrap_or(""));
        let num = |n: Option<&Num>, d: &str| own_num(n, d, m, &c);
        let shape = kl.map(|k| k.shape).unwrap_or_default();
        let (x, y) = (num(kl.map(|k| &k.x), "x")?, num(kl.map(|k| &k.y), "y")?);
        let (w, h) = match shape {
            Shape::Circle => {
                let r = match kl.and_then(|k| k.r.as_ref()) {
                    Some(r) => num(Some(r), "r"),
                    None => num(kl.map(|k| &k.w), "w").map(|w| w / 2.0).or_else(|| num(None, "r")),
                }?;
                (2.0 * r, 2.0 * r)
            }
            Shape::Rect => (num(kl.map(|k| &k.w), "w")?, num(kl.map(|k| &k.h), "h")?),
        };
        let anchor = kl.and_then(|k| k.anchor).unwrap_or(if shape == Shape::Circle { Anchor::Center } else { Anchor::TopLeft });
        let (x, y) = if anchor == Anchor::Center { (x - w / 2.0, y - h / 2.0) } else { (x, y) };
        Some(EBox { x, y, w, h, shape })
    }

    /// The middle of an entity: of its box, or of one without a size its x, y.
    fn ent_centre(&self, e: &Value, base: &Ctx) -> Option<(f32, f32)> {
        let m = e.as_object()?;
        self.ent_box(m, base).map(|b| b.centre()).or_else(|| {
            let (kl, c) = (self.look.kinds.get(e["kind"].as_str().unwrap_or("")), base.with(m));
            Some((own_num(kl.map(|k| &k.x), "x", m, &c)?, own_num(kl.map(|k| &k.y), "y", m, &c)?))
        })
    }

    /// Which of a kind's place and size look.json names a value for that is not there. (A value
    /// that is there and null is a thing that is nowhere now: nothing to say.) `m`: the entity's fields.
    fn say_box(&self, k: Option<&crate::look::KindLook>, kind: &str, m: &Map<String, Value>, c: &Ctx) {
        let has = || m.keys().filter(|k| !matches!(k.as_str(), "id" | "kind" | "alive")).map(String::as_str).collect::<Vec<_>>().join(", ");
        let Some(k) = k else {
            let missing: Vec<&str> = ["x", "y", "w", "h"].into_iter().filter(|f| !m.contains_key(*f)).collect();
            if !missing.is_empty() {
                self.say_once(crate::say!("{kind}은(는) look.json의 kinds에 없고 필드 {}도 없어서 제대로 그리지 못합니다. kinds.{kind}에 자리와 크기를 적거나, \
                                       보이지 않을 것이면 \"hide\": true를 적어 주세요 (있는 필드: {})", "{kind} is not in look.json\'s kinds and has no field {}, so it cannot be drawn properly. Write its place and size in kinds.{kind}, \
                                       or \"hide\": true if it should not be seen (fields it has: {})", missing.join(", "), has()));
            }
            return;
        };
        let gone = |n: &Num| lacks(n, m) || matches!(n, Num::Path(p) if p.get(c).is_none());
        let circle = k.shape == Shape::Circle;
        let mut missing: Vec<&str> = [("x", &k.x), ("y", &k.y)].iter().filter(|(_, n)| gone(n)).map(|(f, _)| *f).collect();
        match &k.r {
            Some(r) if circle => missing.extend(gone(r).then_some("r")),
            _ if circle => missing.extend(gone(&k.w).then_some("r")),
            _ => missing.extend([("w", &k.w), ("h", &k.h)].iter().filter(|(_, n)| gone(n)).map(|(f, _)| *f)),
        }
        if !missing.is_empty() {
            self.say_once(crate::say!("look.json kinds.{kind}: {}를 알 수 없습니다. 숫자나 이 엔티티에 있는 필드 이름을 적어 주세요 (있는 필드: {})", "look.json kinds.{kind}: {} is not known. Write a number or the name of a field this entity has (fields it has: {})", missing.join(", "), has()));
        }
    }

    /// Where an entity is on screen this frame. One that look.json has no box for (drawn by the
    /// game's own code) counts as a small circle at its x, y (radius `r` when it has one).
    pub(super) fn screen_rect(&self, e: &Value, base: &Ctx) -> Option<Rect> {
        let (o, unit, _) = self.cam.get()?;
        let m = e.as_object()?;
        let to = |x: f32, y: f32| o + Vec2::new(x * unit, y * unit);
        if let Some(b) = self.ent_box(m, base) {
            return Some(Rect::from_min_size(to(b.x, b.y), Vec2::new(b.w * unit, b.h * unit)));
        }
        let r = own_num(None, "r", m, &base.with(m)).map(|r| r * unit).unwrap_or(0.0).max(8.0);
        let (x, y) = self.ent_centre(e, base)?;
        Some(Rect::from_center_size(to(x, y), Vec2::splat(2.0 * r)))
    }

    /// What is at this point of the window: the nearest living entity whose box holds it, else the
    /// place alone. Not one look.json hides: nobody sees it there. None outside the game area.
    pub(super) fn pick(&self, p: Pos2) -> Option<Pointed> {
        let (o, unit, area) = self.cam.get()?;
        if !area.contains(p) {
            return None;
        }
        let counts = self.s.counts();
        let base = Ctx::new(&self.s.snap, &counts);
        let mut best: Option<(f32, &Value)> = None;
        let hidden = |e: &Value| self.look.kinds.get(e["kind"].as_str().unwrap_or("")).is_some_and(|k| k.hide);
        for e in self.s.entities().filter(|e| e["alive"] != Value::Bool(false) && !hidden(e)) {
            let Some(r) = self.screen_rect(e, &base) else { continue };
            if r.expand(6.0).contains(p) {
                let d = r.center().distance(p);
                if best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, e));
                }
            }
        }
        let (x, y) = ((p.x - o.x) / unit, (p.y - o.y) / unit);
        Some(Pointed {
            entity: best.and_then(|(_, e)| e["id"].as_i64()),
            kind: best.and_then(|(_, e)| e["kind"].as_str()).unwrap_or("").to_string(),
            x, y,
            sx: (p.x - area.min.x) / self.zoom,
            sy: (p.y - area.min.y) / self.zoom,
            // the map cell, when the place is on the map
            tile: self.tile.map(|t| [(x / t).floor() as i64, (y / t).floor() as i64]).filter(|&[tx, ty]| {
                let row = usize::try_from(ty).ok().and_then(|r| self.s.scene["rows"][r].as_str());
                row.is_some_and(|r| usize::try_from(tx).is_ok_and(|c| c < r.chars().count()))
            }),
            tick: self.s.tick(),
        })
    }

    /// The mark on what the prompt points at: a frame round the entity (it follows), else a cross.
    pub(super) fn draw_pointed(&self, p: &egui::Painter, pt: &Pointed) {
        let Some((o, unit, _)) = self.cam.get() else { return };
        let counts = self.s.counts();
        let base = Ctx::new(&self.s.snap, &counts);
        let ent = pt.entity.and_then(|id| self.s.entity(id)).filter(|e| e["alive"] != Value::Bool(false));
        let s = Stroke::new(2.0, AMBER);
        match ent.and_then(|e| self.screen_rect(e, &base)) {
            Some(r) => {
                let r = r.expand(5.0);
                let k = (r.width().min(r.height()) / 3.0).max(5.0);
                for (c, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
                    p.line_segment([c, c + Vec2::new(k * dx, 0.0)], s);
                    p.line_segment([c, c + Vec2::new(0.0, k * dy)], s);
                }
                shadow_text(p, Pos2::new(r.center().x, r.min.y - 3.0), egui::Align2::CENTER_BOTTOM, &pt.label(), 12.0, AMBER);
            }
            None => {
                let c = o + Vec2::new(pt.x * unit, pt.y * unit);
                for d in [Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)] {
                    p.line_segment([c + d * 4.0, c + d * 12.0], s);
                }
                p.circle_stroke(c, 2.0, s);
            }
        }
    }

    /// An event that look.json "events" names becomes an effect for a moment.
    pub(super) fn add_fx(&mut self, ev: &Value) {
        let Some(m) = ev.as_object() else { return };
        let Some(fx) = self.look.events.get(m.get("type").and_then(|t| t.as_str()).unwrap_or("")) else { return };
        let snap = &self.s.snap;
        let counts = self.s.counts();
        let base = Ctx::new(snap, &counts);
        let c = base.with(m);
        let at = match fx.at {
            FxAt::Slot(s) => FxPlace::Slot(s),
            FxAt::Entity => {
                let xy = (m.get("x").and_then(|v| v.as_f64()), m.get("y").and_then(|v| v.as_f64()));
                let here = match xy {
                    (Some(x), Some(y)) => Some((x as f32, y as f32)),
                    // (one the rules took out in the same tick: where it was before)
                    _ => m.get("entity").and_then(|v| v.as_i64()).and_then(|id| self.s.entity(id).or_else(|| self.s.entity_before(id)))
                        .and_then(|e| self.ent_centre(e, &base)),
                };
                match here {
                    Some((x, y)) => FxPlace::World(x, y),
                    None => FxPlace::Slot(Slot::Top),
                }
            }
        };
        let now = self.fx_now();
        let t = m.get("tick").and_then(|t| t.as_i64()).unwrap_or(now.1);
        let in_pause = self.game_paused() && self.still_from.is_some_and(|from| t >= from);
        let born = if in_pause { t } else { self.unpaused(t) };
        let f = Fx { text: fx.text.as_ref().map(|t| t.render(&c)), color: c32(fx.color), size: fx.size, at,
                     born, in_pause, secs: fx.secs.max(0.05), flash: fx.flash.map(c32), shake: fx.shake };
        self.fx.retain(|f| f.age(now) < 1.0);
        if self.fx.len() < 200 {
            self.fx.push(f);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::testing::{frame, Shop, Stage, Thing, Vals, Win};
    use super::*;
    use dive_core::{Game, JsonScene, World};

    type W = World<Thing, Vals, JsonScene>;

    /// The stage with more commands: {"type": "take", "id"} takes that thing out (event "taken"), "break" is a mistake
    /// in the rules, and "time" is the clock, which this game asks for.
    struct Taking;

    impl Game for Taking {
        type E = Thing;
        type G = Vals;
        type Scene = JsonScene;
        const NAME: &'static str = "stage";
        const OUTSIDE: &'static [dive_core::outside::Outside] = &[dive_core::outside::Outside { source: "clock", command: "time", every: 60 }];
        fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Stage::scene(text, name) }
        fn new_globals() -> Vals { Stage::new_globals() }
        fn populate(w: &mut W) -> Result<(), String> { Stage::populate(w) }
        fn describe() -> Value { Stage::describe() }
        fn validate(w: &W, c: &Value) -> Result<(), String> {
            match c["type"].as_str() {
                Some("take") => w.get(c["id"].as_i64().unwrap()).map(|_| ()).ok_or("it is gone".into()),
                Some("break" | "time") => Ok(()),
                _ => Stage::validate(w, c),
            }
        }
        fn command(w: &mut W, c: &Value) {
            match c["type"].as_str() {
                Some("take") => {
                    let id = c["id"].as_i64().unwrap();
                    w.emit("taken", id, || json!({}));
                    w.despawn(id);
                }
                Some("break") => panic!("a mistake"),
                Some("time") => Stage::command(w, &json!({"type": "set", "what": "time", "to": c["unix"]})),
                _ => Stage::command(w, c),
            }
        }
        fn systems(_: &mut W) {}
    }

    /// The window over a game's level (testing.rs) with this look.json, its fonts there.
    pub fn game<GM: Game + 'static>(level: Value, look: Value) -> Win {
        let mut w = Win::on::<GM>(level, json!([{"name": "t", "parts": []}]));
        own::fonts(&w.ctx, None, "");
        w.frame(Vec::new()); // (they are there from the next frame on)
        w.app.play.set_look(Look::parse(&look.to_string()).unwrap()).unwrap();
        w
    }

    /// `n` ticks as the window runs them, a frame's at a time.
    pub fn run(w: &mut Win, n: i64) {
        for left in (1..=n).rev().step_by(8) {
            w.app.advance(left.min(8), &|_| false);
        }
    }

    /// The game's area, as large as its screen.
    pub fn area(w: &Win) -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::from(w.app.play.look.screen.size))
    }

    /// A frame of the game's window, in which `draw` draws on that area (into `Win::out`).
    pub fn show(w: &mut Win, events: Vec<egui::Event>, draw: impl Fn(&mut App, &egui::Painter, Rect)) {
        let area = area(w);
        let (ctx, app) = (&w.ctx, &mut w.app);
        w.out = frame(ctx, egui::RawInput { events, focused: true, screen_rect: Some(area), ..Default::default() }, |ui| draw(app, &ui.painter_at(area), area));
    }

    fn show_game(w: &mut Win) {
        show(w, Vec::new(), |app, p, area| app.play.draw_game(p, area));
    }

    fn hero(x: i64, y: i64) -> Value {
        json!({"entities": [{"kind": "hero", "x": x, "y": y, "w": 10, "h": 10}]})
    }

    #[test]
    fn a_long_list_fits_a_small_screen_and_shows_the_chosen_row() {
        let rows = |n: usize| vec![36.0; n];
        assert_eq!(fit_rows(&rows(5), Some(0), 0, 100.0, 540.0), (1.0, 0..5));
        // a little too long: smaller, all of it
        let (k, shown) = fit_rows(&rows(12), Some(0), 0, 100.0, 400.0);
        assert!((0.6..1.0).contains(&k) && shown == (0..12), "{k} {shown:?}");
        // a very small screen: a part of it, with the chosen row in it
        for sel in 0..12 {
            let (k, shown) = fit_rows(&rows(12), Some(sel), 0, 74.0, 144.0);
            assert!(shown.len() == 6 && shown.contains(&sel) && (74.0 + 36.0 * shown.len() as f32) * k <= 144.01, "{sel}: {k} {shown:?}");
        }
        // nothing at all fits: the rows there are, as small as it takes
        assert_eq!(fit_rows(&rows(3), Some(2), 0, 200.0, 20.0).1, 0..3);
        assert_eq!(fit_rows(&rows(0), Some(0), 0, 50.0, 300.0).1, 0..0);
    }

    #[test]
    fn a_part_of_a_list_moves_only_as_far_as_the_chosen_row_needs() {
        // a title and 8 rows on a screen of 320x180: six of them show
        let shown = |sel: Option<usize>, from: usize| fit_rows(&[36.0; 8], sel, from, 74.0, 164.0).1;
        for sel in 0..6 {
            assert_eq!(shown(Some(sel), 0), 0..6, "row {sel} is in sight");
        }
        assert_eq!(shown(Some(6), 0), 1..7);
        assert_eq!(shown(Some(7), 1), 2..8);
        assert_eq!(shown(Some(2), 2), 2..8);
        assert_eq!(shown(Some(1), 2), 1..7);
        // ... and around the ends
        assert_eq!((shown(Some(7), 0), shown(Some(0), 2)), (2..8, 0..6));
        // turned by hand: where it was put, and not past the last row
        assert_eq!((shown(None, 1), shown(None, 5)), (1..7, 2..8));
        // a row three times as high takes the place of three, and the size stays while the list moves
        let high = [36.0, 36.0, 36.0, 36.0, 36.0, 36.0, 36.0, 108.0];
        let (k, rows) = fit_rows(&high, Some(0), 0, 74.0, 164.0);
        assert!(rows == (0..8) || rows == (0..7), "{rows:?}");
        let (k2, rows) = fit_rows(&high, Some(7), 0, 74.0, 164.0);
        assert!(k2 == k && rows.end == 8 && (74.0 + high[rows.clone()].iter().sum::<f32>()) * k <= 164.01, "{k} {k2} {rows:?}");
    }

    #[test]
    fn a_global_is_not_an_entitys_own_place_or_size() {
        // a board of 8 by 8, a cursor, a radius: the crate has only a place, the coin not even that
        let level = json!({"w": 8, "h": 8, "x": 3, "y": 4, "r": 90,
                           "entities": [{"kind": "crate", "x": 50, "y": 60}, {"kind": "coin", "worth": 40}, {"kind": "hero", "x": 1, "y": 2, "w": 5, "h": 6}]});
        for kinds in [json!({}), json!({"crate": {}, "coin": {}, "hero": {}})] {
            let mut w = game::<Stage>(level.clone(), json!({"view": {"unit_px": 1}, "kinds": kinds}));
            show_game(&mut w);
            let play = &w.app.play;
            let counts = play.s.counts();
            let base = Ctx::new(&play.s.snap, &counts);
            let e = |kind: &str| play.s.entities().find(|e| e["kind"] == kind).unwrap();
            let size = |kind: &str| play.ent_box(e(kind).as_object().unwrap(), &base).map(|b| (b.w, b.h));
            assert_eq!((size("crate"), size("coin"), size("hero")), (None, None, Some((5.0, 6.0))));
            assert_eq!((play.ent_centre(e("crate"), &base), play.ent_centre(e("coin"), &base)), (Some((50.0, 60.0)), None));
            // the crate is a dot, not one of the board's radius, and what is missing is said of both
            let dots: Vec<f32> = w.out.shapes.iter().filter_map(|s| if let egui::Shape::Circle(c) = &s.shape { Some(c.radius) } else { None }).collect();
            assert_eq!(dots, [4.0]);
            assert_eq!(play.screen_rect(e("crate"), &base).unwrap().width(), 16.0);
            let said = play.tex_errors.borrow().join("\n");
            assert!(said.contains(" w, h") && said.contains(" x, y, w, h") && !said.contains("hero"), "{said}");
        }
        // meant so: the board's size
        let w = game::<Stage>(level, json!({"view": {"unit_px": 1}, "kinds": {"crate": {"w": "g.w", "h": "g.h"}}}));
        let counts = w.app.play.s.counts();
        let e = w.app.play.s.entities().find(|e| e["kind"] == "crate").unwrap().as_object().unwrap();
        assert_eq!(w.app.play.ent_box(e, &Ctx::new(&w.app.play.s.snap, &counts)).map(|b| (b.x, b.y, b.w, b.h)), Some((50.0, 60.0, 8.0, 8.0)));
    }

    #[test]
    fn what_look_json_hides_cannot_be_pointed_at() {
        let level = json!({"entities": [{"kind": "hero", "x": 100, "y": 100, "w": 10, "h": 10}, {"kind": "coin", "x": 200, "y": 100}, {"kind": "crate", "x": 206, "y": 95}]});
        let mut w = game::<Stage>(level, json!({"view": {"unit_px": 1}, "scale": 1, "kinds": {"crate": {"w": 10, "h": 10}, "coin": {"hide": true}}}));
        show_game(&mut w);
        let (o, unit, _) = w.app.play.cam.get().unwrap();
        let at = |x: f32, y: f32| w.app.play.pick(o + Vec2::new(x, y) * unit).unwrap();
        assert_eq!(at(201.0, 100.0).kind, "crate", "the one that shows there, though the hidden one is nearer");
        let p = at(194.0, 100.0);
        assert_eq!((p.entity, p.x, p.y), (None, 194.0, 100.0), "the place alone");
    }

    #[test]
    fn the_games_pause_holds_effects_shake_and_shader_time() {
        let look = json!({"view": {"unit_px": 1}, "events": {
            "played": {"text": "a card", "at": "top", "secs": 1.0, "flash": "#ff000080", "shake": 5}, "paused": {"text": "a break", "at": "top", "secs": 1.0}}});
        let mut w = game::<Shop>(json!({"entities": []}), look);
        // the texts there, is there a flash, how far the picture is shaken; the shaders' time
        let seen = |w: &mut Win| {
            show_game(w);
            let mut texts: Vec<String> = w.words().into_iter().map(|t| t.0).collect();
            texts.dedup(); // (each has a shadow)
            (texts, w.boxes().iter().any(|(r, c)| *r == area(w) && c.r() > c.g()), w.app.play.shake() != Vec2::ZERO)
        };
        let time = |w: &Win| w.app.play.space(&w.ctx, area(w)).time;
        let age = |w: &Win| w.app.play.fx[0].age(w.app.play.fx_now());
        run(&mut w, 10);
        w.app.play.s.dispatch(json!({"type": "play", "slot": 0})).unwrap();
        run(&mut w, 6);
        assert_eq!((seen(&mut w), age(&w)), ((vec!["a card".to_string()], true, true), 0.1));
        assert_eq!(time(&w), 16.0 / 60.0);
        // the game's own pause: its ticks go on, and the message is still to be read when it ends. What
        // comes in the pause itself does not stand there as long
        w.app.game_pause = true;
        run(&mut w, 30);
        assert_eq!((seen(&mut w), age(&w)), ((vec!["a card".to_string(), "a break".to_string()], false, false), 0.1));
        run(&mut w, 90);
        assert_eq!((w.app.play.s.tick(), w.app.play.game_paused()), (136, true));
        assert_eq!((seen(&mut w), age(&w)), ((vec!["a card".to_string()], false, false), 0.1));
        assert_eq!(time(&w), 16.0 / 60.0);
        // the game goes on, and the time with it
        w.app.game_pause = false;
        run(&mut w, 30);
        assert_eq!((seen(&mut w), age(&w)), ((vec!["a card".to_string()], true, true), 0.6));
        assert_eq!(time(&w), 46.0 / 60.0);
        // the timeline is taken hold of: the same moment, the same picture
        let shaken = w.app.play.shake();
        w.app.look(w.app.play.s.live_tick());
        assert_eq!((w.app.play.s.looking(), seen(&mut w), age(&w)), (true, (vec!["a card".to_string()], true, true), 0.6));
        assert_eq!(w.app.play.shake(), shaken);
    }

    #[test]
    fn frame_animations_go_on_from_a_loaded_save_and_from_a_moment_looked_at() {
        let mut w = game::<Stage>(hero(100, 50), json!({"view": {"unit_px": 1}}));
        run(&mut w, 40);
        assert!(w.app.save_game("a"));
        w.app.game_pause = true;
        run(&mut w, 80);
        w.app.game_pause = false;
        run(&mut w, 8);
        let ticks = |w: &Win| (w.app.play.s.tick(), w.app.play.anim_tick());
        assert_eq!(ticks(&w), (128, 48));
        // the pause seen again on the timeline is not counted again, and an earlier moment has its own time
        for t in [32, 40, 48, 56, 112, 120, 128] {
            w.app.look(t);
            assert_eq!(ticks(&w), (t, t));
        }
        w.app.look_end();
        assert_eq!(ticks(&w), (128, 48));
        // a save from before that pause: they do not stand until its time has come again
        assert!(w.app.load_game("a"));
        assert_eq!(ticks(&w), (40, 40));
        run(&mut w, 8);
        assert_eq!(ticks(&w), (48, 48));
    }

    #[test]
    fn a_picture_of_a_moment_without_a_player_is_the_one_a_player_sees() {
        let look = json!({"view": {"unit_px": 1, "bounds": [0, 0, 4000, 2000]}, "events": {"taken": {"text": "x", "secs": 2.0}}});
        let mut w = game::<Taking>(hero(2000, 1500), look);
        w.app.play.script = Some(vec![json!({"tick": 40, "cmd": {"type": "take", "id": 1}})]);
        w.app.run_for_picture(90);
        let play = &w.app.play;
        assert_eq!((play.s.tick(), play.s.player().is_none()), (90, true));
        let hero = (2005.0, 1505.0);
        assert_eq!(play.last_centre.get(), Some(hero), "the camera is where it was");
        assert!(matches!(play.fx[..], [Fx { at: FxPlace::World(x, y), .. }] if (x, y) == hero), "what befell it shows there");
        // a line that the rules refuse ends the run at its tick
        w.app.play.script = Some(vec![json!({"tick": 100, "cmd": {"type": "take", "id": 1}})]);
        w.app.run_for_picture(200);
        assert_eq!(w.app.play.s.tick(), 100);
    }

    /// A run from a file of these commands, for a picture of tick 60: what went wrong, and in which tick.
    fn pictured(script: Value, with: impl Fn(&mut Win)) -> (Win, Option<(String, i64)>) {
        let mut w = game::<Taking>(hero(2000, 1500), json!({"view": {"unit_px": 1}}));
        w.app.play.args.screenshot = Some(w.file("shot.png"));
        w.app.play.script = Some(serde_json::from_value(script).unwrap());
        with(&mut w);
        w.app.run_for_picture(60);
        let went = w.app.shot_error.take();
        (w, went)
    }

    #[test]
    fn a_picture_is_of_the_play_that_its_file_says_or_there_is_none() {
        let take = |tick: i64| json!({"tick": tick, "cmd": {"type": "take", "id": 1}});
        let went = |script: Value| pictured(script, |_| {}).1;
        assert_eq!(went(json!([take(20)])), None);
        // refused, in a later tick or by what came before it in the same one; and rules that fail: each with its own tick
        assert_eq!(went(json!([take(20), take(21)])), Some(("tick 21: it is gone".into(), 21)));
        assert_eq!(went(json!([take(20), take(20)])), Some(("tick 20: it is gone".into(), 20)));
        assert_eq!(went(json!([take(17), take(17), take(22)])), Some(("tick 17: it is gone".into(), 17)), "the first of two");
        for tick in [0, 15, 16, 47] {
            let (why, at) = went(json!([{"tick": tick, "cmd": {"type": "break"}}])).unwrap();
            assert!(at == tick && why.contains("a mistake"), "{at} {why}");
        }
        // (what is left out of somebody else's is not the file's)
        let (_, theirs) = pictured(json!([take(20)]), |w| {
            w.app.play.s.dispatch(json!({"type": "take", "id": 1})).unwrap();
            w.app.play.s.dispatch(json!({"type": "take", "id": 1})).unwrap();
        });
        assert_eq!(theirs, Some(("tick 20: it is gone".into(), 20)), "(the first of those took it out in tick 0)");
    }

    /// Rules in a process of their own that is gone in tick `at`: no answer to that request, nor to any after it.
    struct Gone {
        rules: crate::InProc<Taking>,
        at: i64,
        ended: Option<(Value, String)>,
    }

    impl crate::backend::Backend for Gone {
        fn request(&mut self, r: &Value) -> Result<Value, String> {
            if r["op"] == "run" && self.ended.is_none() {
                self.at -= r["ticks"].as_i64().unwrap();
                self.ended = (self.at < 0).then(|| (r.clone(), "the rules process exited".into()));
            }
            self.ended.as_ref().map_or_else(|| self.rules.request(r), |(_, e)| Err(e.clone()))
        }

        fn ended_in(&self) -> Option<&(Value, String)> {
            self.ended.as_ref()
        }

        fn label(&self) -> String {
            self.rules.label()
        }
    }

    /// (a loop that does not end: nobody can tell in which of the ticks of one step it was)
    #[test]
    fn a_picture_of_rules_that_are_gone_is_told_with_the_ticks_it_was_among() {
        for (at, among) in [(0, "0 to 7"), (23, "16 to 23"), (58, "56 to 59")] {
            let (w, went) = pictured(json!([]), |w| {
                w.app.new_rules(Box::new(Gone { rules: crate::InProc::new(), at, ended: None }), None).unwrap();
            });
            assert_eq!(went, Some((format!("the rules process exited (in one of the ticks {among})"), w.app.play.s.tick())));
        }
    }

    #[test]
    fn a_run_from_a_file_has_the_time_that_was_asked_for() {
        let time = |clock: Option<i64>, script: Value| {
            let (w, went) = pictured(script, |w| w.app.play.args.clock = clock);
            assert_eq!(went, None);
            w.app.play.s.snap["time"].clone()
        };
        let asked = crate::clock::parse("2026-12-31 23:59").unwrap();
        assert_eq!(time(None, json!([])), Value::Null, "(a bug report's own commands hold its time)");
        assert_eq!(time(Some(asked), json!([])), json!(crate::clock::now(Some(asked), 0).0));
    }

    #[test]
    fn a_menu_stops_the_game_of_a_picture_unless_its_commands_come_from_a_file() {
        for (script, stopped) in [(Some(json!([])), false), (None, true)] {
            let mut w = game::<Taking>(hero(2000, 1500), json!({"view": {"unit_px": 1}, "menus": {"stop": {"items": [{"text": "go on", "do": "resume"}]}}}));
            w.app.play.args.screenshot = Some(w.file("shot.png"));
            w.app.play.script = script.map(|s| serde_json::from_value(s).unwrap());
            w.app.open_menu("stop"); // (`--menu stop`)
            w.app.run_for_picture(60);
            // (the ticks go on in the game's pause)
            assert_eq!((w.app.play.s.tick(), w.app.play.game_paused(), w.app.menu.as_ref().map(|m| m.0.as_str())), (60, stopped, Some("stop")));
        }
    }

    #[test]
    fn a_picture_of_a_tick_that_a_play_does_not_have_is_none_of_another() {
        let (mut w, _) = pictured(json!([]), |_| {});
        assert_eq!((w.app.look_for_picture(30), w.app.play.s.tick()), (Ok(()), 30));
        assert_eq!((w.app.look_for_picture(60), w.app.play.s.tick()), (Ok(()), 60));
        for none in [61, 500, -7] {
            assert_eq!(w.app.look_for_picture(none), Err(format!("--look-at {none}: this play has the ticks 0 to 60\nno picture was made")));
        }
    }

    #[test]
    fn a_game_for_players_has_the_key_its_own_text_names() {
        // (without the developer's keys: R starts again only where look.json gives it)
        let look = concat!(env!("CARGO_MANIFEST_DIR"), "/../../games/swarm/look.json");
        assert!(std::fs::read_to_string(look).unwrap().contains("R로 다시 시작"));
        let args = crate::parse_args(&["swarm", "level.json", "--look", look].map(String::from)).unwrap();
        let look = read_look(&Args { exported: true, ..args }).unwrap();
        assert_eq!(look.window_keys.restart.as_deref(), Some("R"));
    }
}
