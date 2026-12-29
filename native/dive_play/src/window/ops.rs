//! The game's own drawing (Game::draw, docs/dev/draw_hook.md): its operations, their layers, pictures drawn
//! into, blends and shaders.

use super::*;

/// What `paint` draws, as shapes and not on the screen.
pub(super) fn capture(ctx: &egui::Context, clip: Rect, paint: impl FnOnce(&egui::Painter)) -> Vec<egui::epaint::ClippedShape> {
    let layer = egui::LayerId::new(egui::Order::Background, Id::unique("dive_capture"));
    // (a capture may be inside another: only what is added from here on)
    let start = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
    let mut p = ctx.layer_painter(layer);
    p.set_clip_rect(clip); // (with_clip_rect would cut it to the window: a picture drawn into may be larger)
    paint(&p);
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        let out: Vec<_> = list.all_entries().skip(start).cloned().collect();
        for i in start..start + out.len() {
            list.reset_shape(egui::layers::ShapeIdx(i));
        }
        out
    })
}

impl Play {
    /// Asks the game for its drawing when the moment changed. Returns a new error to show, once.
    pub(super) fn refresh_canvas(&mut self) -> Option<String> {
        if !self.s.custom_draw && self.canvas_script.is_none() {
            self.canvas.clear();
            self.canvas_ok = false;
            self.cam_code = None;
            self.targets.clear();
            self.screen_shader = None;
            return None;
        }
        let [sw, sh] = self.look.screen.size;
        let key = (self.s.tick(), self.s.generation, [sw as u32, sh as u32]);
        if self.canvas_for == Some(key) {
            return None;
        }
        self.canvas_for = Some(key);
        let ops = match &self.canvas_script {
            Some(ops) => Ok(ops.clone()),
            None => self.s.draw_ops([sw, sh]),
        };
        if let (true, Ok(v)) = (self.look.style.any(), &ops) {
            self.look.style.check_ops(v, &mut self.strays);
        }
        match ops.and_then(crate::canvas::parse_owned) {
            Ok(d) => {
                for what in &d.left_out {
                    self.say_once(crate::say!("그리기 코드: {what}의 수가 없거나(0으로 나눔 등) 너무 커서 그것만 빼고 그립니다", "draw code: a number of {what} is missing (a division by 0?) or too large; drawn without it"));
                }
                self.canvas = d.ops;
                self.cam_code = d.camera;
                let mut pics = self.code_pics.borrow_mut();
                // (pictures the code no longer makes are let go)
                pics.retain(|name, _| d.pictures.iter().any(|p| &p.name == name));
                for pic in d.pictures {
                    // the same picture again keeps its texture
                    if pics.get(&pic.name).is_none_or(|(old, _)| *old != pic) {
                        pics.insert(pic.name.clone(), (pic, None));
                    }
                }
                drop(pics);
                self.canvas_ok = true;
                self.canvas_error = None;
                self.screen_shader = d.screen_shader;
                self.targets = d.targets;
                self.targets_drawn.set(false);
                let mut wrong = Vec::new();
                if let Some(g) = self.gpu.borrow_mut().as_mut() {
                    wrong = g.set_shaders(&d.shaders); // (told once; the drawing goes on without that shader)
                    g.keep_targets(|n| n == SCREEN || self.targets.iter().any(|t| t.name == n));
                    for t in &self.targets {
                        g.target(&t.name, t.w, t.h, t.smooth);
                    }
                }
                let e = wrong.join("\n");
                (!wrong.is_empty()).then(|| crate::say!("그리기 코드 오류, 그 셰이더 없이 그림: {e}", "Drawing code error, drawn without that shader: {e}"))
            }
            Err(e) => {
                self.canvas.clear();
                self.canvas_ok = false;
                self.cam_code = None;
                self.targets.clear();
                self.screen_shader = None;
                let new = self.canvas_error.as_deref() != Some(e.as_str());
                self.canvas_error = Some(e.clone());
                new.then(|| crate::say!("그리기 코드 오류, look.json으로 그림: {e}", "Drawing code error, drawn from look.json: {e}"))
            }
        }
    }

    /// One layer of the game's own drawing. `to`: world units -> screen; `area`: the game area.
    pub(super) fn draw_canvas(&self, p: &egui::Painter, layer: crate::canvas::Layer, o: Pos2, unit: f32, area: Rect) {
        use crate::canvas::Layer;
        let z = self.zoom;
        // world layers: entity units from the camera origin; the screen layer: game-screen pixels
        let (org, k) = if layer == Layer::Screen { (area.min, z) } else { (o, unit) };
        // the world's zoom from the game's camera: pictures in the world grow with it
        let wz = if layer == Layer::Screen { 1.0 } else { self.world_zoom() };
        let ops: Vec<&crate::canvas::Op> = self.canvas.iter().filter(|op| op.l == layer && op.into.is_none()).collect();
        let at = Place { org, k, z, pic: self.look.scale * z * wz };
        self.paint_grouped(p, &ops, at, self.space(p.ctx(), area), None);
    }

    /// What shaders and the window's own drawing need to know of the game area.
    pub(super) fn space(&self, ctx: &egui::Context, area: Rect) -> gpu::Space {
        gpu::Space { rect: area, size: self.look.screen.size, time: self.anim_tick() as f32 / 60.0, pixels_per_point: ctx.pixels_per_point() }
    }

    /// Operations in their order: the plain ones as egui shapes, each stretch with a multiply
    /// blend or a shader as a part the window draws itself, at its place among them.
    pub(super) fn paint_grouped(&self, p: &egui::Painter, ops: &[&crate::canvas::Op], at: Place, space: gpu::Space, into: Option<&str>) {
        let effect = |op: &crate::canvas::Op| gpu::Effect { multiply: op.b == crate::canvas::Blend::Multiply, shader: op.s.clone().map(|s| (s, op.sv)) };
        for stretch in ops.chunk_by(|a, b| effect(a) == effect(b)) {
            let e = effect(stretch[0]);
            if !e.is_plain() && self.gpu.borrow().is_some() {
                let shapes = capture(p.ctx(), p.clip_rect(), |sp| self.paint_ops(sp, stretch, at));
                let mut g = self.gpu.borrow_mut();
                let g = g.as_mut().expect("checked");
                if let Some(run) = g.run(p.ctx(), shapes, space, &e, into) {
                    p.add(g.shape(run, space.rect));
                    continue;
                }
            }
            self.paint_ops(p, stretch, at);
        }
    }

    /// The pictures the game's draw code draws into, once for each moment, before the screen.
    pub(super) fn draw_targets(&self, ctx: &egui::Context) {
        if self.targets_drawn.get() || self.gpu.borrow().is_none() {
            return;
        }
        let mut all = true;
        for t in &self.targets {
            let ops: Vec<&crate::canvas::Op> = self.canvas.iter().filter(|op| op.into.as_ref() == Some(&t.name)).collect();
            // one picture pixel is one pixel of the screen's, whatever the display's scale: text is
            // laid out for that scale, and would be soft at another
            let ppp = ctx.pixels_per_point();
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(t.w as f32, t.h as f32) / ppp);
            let space = gpu::Space { rect, size: [t.w as f32, t.h as f32], time: self.anim_tick() as f32 / 60.0, pixels_per_point: ppp };
            let at = Place { org: Pos2::ZERO, k: 1.0 / ppp, z: 1.0 / ppp, pic: 1.0 / ppp };
            let shapes = capture(ctx, rect, |sp| self.paint_grouped(sp, &ops, at, space, Some(&t.name)));
            let mut g = self.gpu.borrow_mut();
            let g = g.as_mut().expect("checked");
            if let Some(run) = g.run(ctx, shapes, space, &gpu::Effect::default(), Some(&t.name)) {
                let clear = t.clear.map(|c| {
                    let [r, g, b, a] = c32(c).to_array().map(|v| v as f64 / 255.0);
                    [r, g, b, a]
                });
                g.draw_into(&t.name, clear, &run);
            }
            all &= !g.missed();
        }
        // (what was not on the graphics card is there in the next frame: draw again then)
        self.targets_drawn.set(all);
    }

    /// The game area. With a screen shader the whole of it is drawn into a picture first, and
    /// that picture goes on the screen through the shader.
    pub(super) fn draw(&self, p: &egui::Painter, area: Rect) {
        let ctx = p.ctx();
        if let Some(g) = self.gpu.borrow_mut().as_mut() {
            g.begin_frame();
        }
        self.draw_targets(ctx);
        let shader = self.screen_shader.clone().filter(|_| self.canvas_ok && self.gpu.borrow().is_some());
        let Some(shader) = shader else { return self.draw_game(p, area) };
        let space = self.space(ctx, area);
        let shapes = capture(ctx, area, |sp| self.draw_game(sp, area));
        let px = |v: f32| ((v * space.pixels_per_point).round() as u32).clamp(1, 4096);
        let done = {
            let mut g = self.gpu.borrow_mut();
            let g = g.as_mut().expect("checked");
            g.target(SCREEN, px(area.width()), px(area.height()), true);
            let scene = g.run(ctx, shapes, space, &gpu::Effect::default(), Some(SCREEN));
            let last = g.picture_run(SCREEN, area, space, &gpu::Effect { multiply: false, shader: Some(shader) });
            match (scene, last) {
                (Some(scene), Some(last)) => {
                    g.draw_into(SCREEN, Some([0.0; 4]), &scene);
                    p.add(g.shape(last, area));
                    true
                }
                _ => false,
            }
        };
        if !done {
            self.draw_game(p, area);
        }
    }

    /// Operations as egui shapes.
    pub(super) fn paint_ops(&self, p: &egui::Painter, ops: &[&crate::canvas::Op], place: Place) {
        use crate::canvas::Shape as S;
        let Place { org, k, z, pic } = place;
        let at = |x: f32, y: f32| org + Vec2::new(x * k, y * k);
        let clip = p.clip_rect();
        for op in ops.iter().copied() {
            // additive: with premultiplied colours, alpha 0 adds the colour to what is there
            let add = op.b == crate::canvas::Blend::Add;
            let c32 = |c: Color| -> Color32 {
                if add {
                    let a = c.0[3] as u32;
                    let m = |v: u8| ((v as u32 * a + 127) / 255) as u8;
                    Color32::from_rgba_premultiplied(m(c.0[0]), m(c.0[1]), m(c.0[2]), 0)
                } else {
                    c32(c)
                }
            };
            match &op.shape {
                S::Rect { x, y, w, h, c, width } => {
                    let r = Rect::from_min_size(at(*x, *y), Vec2::new(w * k, h * k));
                    match width {
                        Some(wd) => { p.rect_stroke(r, 0, Stroke::new(wd * z, c32(*c)), StrokeKind::Inside); }
                        None => { p.rect_filled(r, 0, c32(*c)); }
                    }
                }
                S::Circle { x, y, r, c, width } => match width {
                    Some(wd) => { p.circle_stroke(at(*x, *y), r * k, Stroke::new(wd * z, c32(*c))); }
                    None => { p.circle_filled(at(*x, *y), r * k, c32(*c)); }
                },
                S::Line { pts, c, width, closed } => {
                    let pts: Vec<Pos2> = pts.iter().map(|q| at(q[0], q[1])).collect();
                    let st = Stroke::new(width * z, c32(*c));
                    p.add(if *closed { egui::Shape::closed_line(pts, st) } else { egui::Shape::line(pts, st) });
                }
                S::Poly { pts, c } => {
                    let pts: Vec<Pos2> = pts.iter().map(|q| at(q[0], q[1])).collect();
                    p.add(egui::Shape::convex_polygon(pts, c32(*c), Stroke::NONE));
                }
                S::Text { x, y, text, size, c, left } => {
                    let align = if *left { egui::Align2::LEFT_TOP } else { egui::Align2::CENTER_CENTER };
                    // (in steps: every size has letters of its own, and for a text that breathes all letters would be sent to the
                    // graphics card in every frame, Gpu::send_letters. Eighths of a pixel, for in quarters a long line jumps; large
                    // letters in quarters, for all sizes of a title are tens of megabytes, and in eighths it stuttered for ten seconds)
                    let ppp = p.ctx().pixels_per_point();
                    let q = (if size * z * ppp > 48.0 { 4.0 } else { 8.0 }) * ppp;
                    let size = (size * z * q).round() / q;
                    if size > 0.0 {
                        p.text(at(*x, *y), align, text, gfont(size), c32(*c));
                    }
                }
                // many at once: one mesh for all of them
                S::Rects { c, n } => {
                    let col = c32(*c);
                    let mut mesh = egui::Mesh::default();
                    for q in n.chunks_exact(4) {
                        let r = Rect::from_min_size(at(q[0], q[1]), Vec2::new(q[2] * k, q[3] * k));
                        if r.intersects(clip) {
                            mesh.add_colored_rect(r, col);
                        }
                    }
                    p.add(egui::Shape::mesh(mesh));
                }
                S::Circles { c, n } => {
                    // a fan of triangles each; fewer sides for small ones
                    let col = c32(*c);
                    let mut mesh = egui::Mesh::default();
                    for q in n.chunks_exact(3) {
                        let (o, r) = (at(q[0], q[1]), q[2] * k);
                        if !Rect::from_center_size(o, Vec2::splat(r * 2.0)).intersects(clip) {
                            continue;
                        }
                        let sides = ((r * 1.5) as u32).clamp(8, 32);
                        let base = mesh.vertices.len() as u32;
                        mesh.colored_vertex(o, col);
                        for s in 0..sides {
                            let a = s as f32 / sides as f32 * std::f32::consts::TAU;
                            mesh.colored_vertex(o + Vec2::new(a.cos(), a.sin()) * r, col);
                        }
                        for s in 0..sides {
                            mesh.add_triangle(base, base + 1 + s, base + 1 + (s + 1) % sides);
                        }
                    }
                    p.add(egui::Shape::mesh(mesh));
                }
                S::Sprites { image, frame, frame_size, scale, flip_x, tint, smooth, n } => {
                    let Some((id, [iw, ih])) = self.texture(p.ctx(), image, *smooth) else { continue };
                    let [fw, fh] = frame_size.or(self.ase_of(image, *smooth).map(|m| m.frame)).unwrap_or([iw as u32, ih as u32]);
                    let cols = (iw as u32 / fw.max(1)).max(1);
                    let f = frame.unwrap_or(0);
                    let (x0, y0) = ((f % cols) as f32 * fw as f32 / iw as f32, (f / cols) as f32 * fh as f32 / ih as f32);
                    let (x1, y1) = (x0 + fw as f32 / iw as f32, y0 + fh as f32 / ih as f32);
                    let (ua, ub) = if *flip_x { (x1, x0) } else { (x0, x1) };
                    let half = Vec2::new(fw as f32, fh as f32) * (pic * scale / 2.0);
                    let col = c32(tint.unwrap_or(Color([255; 4])));
                    let mut mesh = egui::Mesh::with_texture(id);
                    for q in n.chunks_exact(4) {
                        let (centre, h) = (at(q[0], q[1]), half * q[3]);
                        if !Rect::from_center_size(centre, Vec2::splat(h.length() * 2.0)).intersects(clip) {
                            continue;
                        }
                        let (sn, cs) = q[2].sin_cos();
                        let base = mesh.vertices.len() as u32;
                        for (dx, dy, u, v) in [(-1.0, -1.0, ua, y0), (1.0, -1.0, ub, y0), (1.0, 1.0, ub, y1), (-1.0, 1.0, ua, y1)] {
                            let pos = centre + Vec2::new(dx * h.x * cs - dy * h.y * sn, dx * h.x * sn + dy * h.y * cs);
                            mesh.vertices.push(egui::epaint::Vertex { pos, uv: Pos2::new(u, v), color: col });
                        }
                        mesh.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
                    }
                    p.add(egui::Shape::mesh(mesh));
                }
                S::Sprite { x, y, image, frame, frame_size, scale, rotate, flip_x, tint, smooth, size } => {
                    let Some((id, [iw, ih])) = self.texture(p.ctx(), image, *smooth) else { continue };
                    let [fw, fh] = frame_size.or(self.ase_of(image, *smooth).map(|m| m.frame)).unwrap_or([iw as u32, ih as u32]);
                    let cols = (iw as u32 / fw.max(1)).max(1);
                    let n = frame.unwrap_or(0);
                    let (x0, y0) = ((n % cols) as f32 * fw as f32 / iw as f32, (n / cols) as f32 * fh as f32 / ih as f32);
                    let (x1, y1) = (x0 + fw as f32 / iw as f32, y0 + fh as f32 / ih as f32);
                    let (ua, ub) = if *flip_x { (x1, x0) } else { (x0, x1) };
                    let half = match size {
                        Some([w, h]) => Vec2::new(*w, *h) * (k / 2.0),
                        None => Vec2::new(fw as f32, fh as f32) * (pic * scale / 2.0),
                    };
                    let (sn, cs) = rotate.sin_cos();
                    let centre = at(*x, *y);
                    let corner = |dx: f32, dy: f32| centre + Vec2::new(dx * half.x * cs - dy * half.y * sn, dx * half.x * sn + dy * half.y * cs);
                    let col = c32(tint.unwrap_or(Color([255; 4])));
                    let mut mesh = egui::Mesh::with_texture(id);
                    for (dx, dy, u, v) in [(-1.0, -1.0, ua, y0), (1.0, -1.0, ub, y0), (1.0, 1.0, ub, y1), (-1.0, 1.0, ua, y1)] {
                        mesh.vertices.push(egui::epaint::Vertex { pos: corner(dx, dy), uv: Pos2::new(u, v), color: col });
                    }
                    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
                    p.add(egui::Shape::mesh(mesh));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::draw::tests::{area, game};
    use super::super::testing::{Stage, Win};
    use super::*;

    /// A small window with a graphics card, as its first frame leaves it. None: this machine has no card.
    fn win() -> Option<Win> {
        let mut g = gpu::Gpu::of_the_machine()?;
        let w = game::<Stage>(json!({"entities": []}), json!({"screen": {"size": [320, 180]}, "view": {"unit_px": 1}}));
        let mut letters = egui::TexturesDelta::default();
        letters.push(Default::default(), egui::epaint::ImageDelta::full(w.ctx.fonts(|f| f.image()), egui::TextureOptions::LINEAR));
        g.frame_ends(letters);
        *w.app.play.gpu.borrow_mut() = Some(g);
        Some(w)
    }

    /// A frame at a new moment, in which the game's code draws these.
    fn draws(w: &mut Win, ops: Value) {
        draws_then(w, ops, |_| ());
    }

    /// ... and in which this comes after the drawing, as what the developer window says does (`far_frame`). Are all
    /// the pictures there that the frame has?
    fn draws_then(w: &mut Win, ops: Value, then: impl Fn(&mut App)) -> bool {
        w.app.play.canvas_script = Some(ops);
        w.app.play.canvas_for = None;
        let area = area(w);
        let out = w.ctx.run_ui(egui::RawInput { screen_rect: Some(area), ..Default::default() }, |ui| {
            assert_eq!(w.app.play.refresh_canvas(), None);
            w.app.play.draw(&ui.painter_at(area), area);
            assert!(w.app.play.targets_drawn.get());
            then(&mut w.app);
        });
        let mut g = w.app.play.gpu.borrow_mut();
        let g = g.as_mut().unwrap();
        g.frame_ends(out.textures_delta);
        w.ctx.tessellate(out.shapes, out.pixels_per_point).iter().all(|p| !matches!(&p.primitive, egui::epaint::Primitive::Mesh(m) if !g.has(m.texture_id)))
    }

    fn pixels(w: &Win, name: &str) -> Vec<[u8; 4]> {
        w.app.play.gpu.borrow().as_ref().unwrap().pixels(name)
    }

    fn picture(size: i32, clear: Value) -> Value {
        json!({"op": "target", "name": "t", "w": size, "h": size, "clear": clear})
    }

    fn rect(at: i32, size: i32, colour: &str) -> Value {
        json!({"op": "rect", "l": "over", "into": "t", "x": at, "y": at, "w": size, "h": size, "c": colour})
    }

    fn text(at: i32, text: &str) -> Value {
        json!({"op": "text", "l": "over", "into": "t", "x": at, "y": at, "text": text, "size": 24, "c": "#ffffff"})
    }

    #[test]
    fn a_picture_larger_than_the_window_is_drawn_to_its_edges() {
        let Some(mut w) = win() else { return };
        let mut grey = rect(900, 124, "#808080");
        grey["b"] = json!("multiply");
        draws(&mut w, json!([picture(1024, json!("#000000")), rect(0, 1024, "#ff0000"), grey, text(700, "far")]));
        let all = pixels(&w, "t");
        let wrong = |x: usize, y: usize| if x >= 900 && y >= 900 { [128, 0, 0, 255] } else { [255, 0, 0, 255] };
        let other: Vec<(usize, usize)> = (0..all.len()).map(|i| (i % 1024, i / 1024)).filter(|(x, y)| {
            all[y * 1024 + x].iter().zip(wrong(*x, *y)).any(|(a, b)| a.abs_diff(b) > 1)
        }).collect();
        assert!(!other.is_empty() && other.iter().all(|(x, y)| (660..740).contains(x) && (680..720).contains(y)),
                "all of it, and the word in it: {} others, {:?}", other.len(), other.first());
    }

    #[test]
    fn letters_nobody_used_before_are_in_a_picture_at_once() {
        let Some(mut w) = win() else { return };
        draws(&mut w, json!([picture(64, json!("#000000")), text(32, "a")]));
        for t in ["5", "8.", "Q&", "\u{ac00}"] {
            // (a picture that stays is drawn into once: what is missing then never comes)
            draws(&mut w, json!([picture(64, json!("#000000")), text(32, t)]));
            let first = pixels(&w, "t");
            draws(&mut w, json!([picture(64, json!("#000000")), text(32, t)]));
            assert!(first.contains(&[255; 4]) && first == pixels(&w, "t"), "{t}");
        }
        // ... and in the picture that the whole screen is drawn into for its shader
        let over = |t: &str| json!([{"op": "shader", "name": "s", "code": "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv); }"},
            {"op": "screen_shader", "name": "s", "v": [0, 0, 0, 0]}, {"op": "text", "l": "screen", "x": 100, "y": 90, "text": t, "size": 24, "c": "#ffffff"}]);
        draws(&mut w, over("\u{b098}"));
        let first = pixels(&w, SCREEN);
        draws(&mut w, over("\u{b098}"));
        assert!(first == pixels(&w, SCREEN) && first.iter().any(|p| *p != first[0]));
    }

    /// (egui sends the pictures that were read in a frame when it ends. The first frame of every new play was without any.)
    #[test]
    fn a_new_play_has_its_sprites_in_its_first_frame() {
        let Some(mut w) = win() else { return };
        write_png(&w.file("hero.png"), &egui::ColorImage::filled([4, 4], Color32::RED)).unwrap();
        let hero = |l: &str, into: Option<&str>| json!({"op": "sprite", "l": l, "into": into, "x": 32, "y": 32, "image": "hero.png", "scale": 4});
        let shown = [(SCREEN, json!([{"op": "shader", "name": "s", "code": "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv); }"},
                          {"op": "screen_shader", "name": "s", "v": [0, 0, 0, 0]}, hero("screen", None)])),
                     ("t", json!([picture(64, json!("#000000")), hero("over", Some("t"))]))];
        for (name, ops) in shown {
            let whole = ["open", "restart"].map(|begins| {
                match begins {
                    "open" => w.ctx = egui::Context::default(),
                    _ => w.app.restart(),
                }
                draws(&mut w, ops.clone());
                let first = pixels(&w, name);
                draws(&mut w, ops.clone());
                first == pixels(&w, name) && first.contains(&[255, 0, 0, 255])
            });
            assert_eq!(whole, [true, true], "{name}: the window opens, a restart");
        }
    }

    #[test]
    fn a_picture_that_the_code_makes_anew_at_every_moment_is_seen_and_the_one_before_goes() {
        let Some(mut w) = win() else { return };
        let ids = ["ff0000ff", "00ff00ff", "0000ffff"].map(|px| {
            draws(&mut w, json!([{"op": "picture", "name": "fog", "w": 1, "h": 1, "px": px, "smooth": false},
                {"op": "shader", "name": "s", "code": "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv); }"},
                {"op": "screen_shader", "name": "s", "v": [0, 0, 0, 0]}, {"op": "sprite", "l": "screen", "x": 160, "y": 90, "image": "@fog", "scale": 40}]));
            assert!(pixels(&w, SCREEN).contains(&u32::from_str_radix(px, 16).unwrap().to_be_bytes()), "{px}");
            w.app.play.code_pics.borrow()["fog"].1.as_ref().unwrap().id()
        });
        let g = w.app.play.gpu.borrow();
        assert_eq!(ids.map(|id| g.as_ref().unwrap().has(id)), [false, true, true], "(the last but one goes as the next frame begins)");
    }

    #[test]
    fn a_text_that_breathes_has_a_fixed_number_of_letters() {
        let Some(mut w) = win() else { return };
        let mut breath = |first: i32| {
            for t in first..first + 126 {
                let size = 24.0 + 2.0 * (t as f64 * 0.05).sin();
                draws(&mut w, json!([{"op": "text", "l": "screen", "x": 160, "y": 90, "text": "breathes", "size": size, "c": "#ffffff"}]));
            }
            w.ctx.fonts(|f| f.font_atlas_fill_ratio())
        };
        assert_eq!(breath(0), breath(126), "the second breath needs none that the first has not made");
    }

    /// (For every new size all letters are sent again, and those of a large title are tens of megabytes.)
    #[test]
    fn a_large_title_that_breathes_has_letters_for_every_quarter_of_a_pixel_and_no_more() {
        let Some(mut w) = win() else { return };
        let mut grows = |steps: i32| {
            for n in 0..=4 * steps {
                let size = 128.0 + n as f64 / steps as f64;
                draws(&mut w, json!([{"op": "text", "l": "screen", "x": 160, "y": 90, "text": "OVER", "size": size, "c": "#ffffff"}]));
            }
            w.ctx.fonts(|f| f.font_atlas_fill_ratio())
        };
        assert_eq!(grows(4), grows(16));
    }

    #[test]
    fn a_long_line_that_breathes_grows_by_a_few_pixels_at_a_time() {
        let Some(mut w) = win() else { return };
        let mut wide = |t: i32| {
            let mut line = text(256, "the lanterns go out one after the other");
            line["size"] = json!(16.0 + 0.5 * (t as f64 * 0.05).sin());
            draws(&mut w, json!([picture(512, json!("#000000")), line]));
            let all = pixels(&w, "t");
            let ink: Vec<usize> = (0..512).filter(|x| (240..272).any(|y| all[y * 512 + x][0] > 60)).collect();
            ink[ink.len() - 1] - ink[0]
        };
        let all: Vec<usize> = (0..63).map(&mut wide).collect();
        let most = all.windows(2).map(|w| w[0].abs_diff(w[1])).max();
        assert!(most <= Some(3), "{most:?}: {all:?}");
    }

    #[test]
    fn a_text_too_small_to_be_seen_is_left_out() {
        let Some(mut w) = win() else { return };
        for size in [0.05, 0.0, -3.0] {
            draws(&mut w, json!([{"op": "text", "l": "screen", "x": 160, "y": 90, "text": "grows", "size": size, "c": "#ffffff"}]));
        }
    }

    /// (Somebody mends the draw code: "New rules applied" as the last word passed for the mend.)
    #[test]
    fn what_is_still_wrong_with_the_draw_code_is_told_again_by_new_rules() {
        let Some(mut w) = win() else { return };
        let mut told = |ops: Value| {
            w.app.new_rules(Box::new(crate::InProc::<Stage>::new()), None).unwrap();
            w.app.play.canvas_script = Some(ops);
            let e = w.app.play.refresh_canvas().unwrap_or_default();
            ["shader \"a\"", "shader \"b\"", "look.json"].map(|what| e.contains(what))
        };
        let shaders = |a: &str, b: &str| {
            let shader = |name: &str, code: &str| json!({"op": "shader", "name": name, "code": format!("fn effect(p: Px) -> vec4<f32> {{ return {code}; }}")});
            json!([shader("a", a), shader("b", b)])
        };
        let (wrong, right) = ("pixel(p.uv) * u.w", "pixel(p.uv)");
        assert_eq!(told(shaders(wrong, wrong)), [true, true, false]);
        assert_eq!(told(shaders(wrong, wrong)), [true, true, false], "nothing was mended");
        assert_eq!(told(shaders(right, wrong)), [false, true, false], "one of the two was");
        assert_eq!(told(shaders(right, right)), [false; 3]);
        assert_eq!([0, 1].map(|_| told(json!([{"op": "no such thing"}]))), [[false, false, true]; 2], "code that cannot be drawn at all");
    }

    #[test]
    fn what_is_wrong_with_a_shader_is_told_once() {
        let Some(mut w) = win() else { return };
        let mut told = |code: &str| {
            let shader = json!({"op": "shader", "name": "s", "code": format!("fn effect(p: Px) -> vec4<f32> {{ return {code}; }}")});
            w.app.play.canvas_script = Some(if code.is_empty() { json!([]) } else { json!([shader]) }); // ("": a moment without it)
            w.app.play.canvas_for = None;
            w.app.play.refresh_canvas().is_some()
        };
        let (wrong, right) = ("pixel(p.uv) * u.w", "pixel(p.uv)");
        assert_eq!([wrong, wrong, wrong].map(&mut told), [true, false, false], "not at every new moment");
        assert_eq!(["", wrong, "", wrong].map(&mut told), [false; 4], "... nor each time that it comes back");
        assert_eq!([right, right, wrong, wrong].map(&mut told), [false, false, true, false], "... nor once it is right, and again when it is wrong again");
    }

    #[test]
    fn a_picture_that_stays_begins_empty_in_a_loaded_game() {
        let Some(mut w) = win() else { return };
        let marked = |w: &Win| [4, 24, 44].map(|at| pixels(w, "t")[at * 64 + at] == [255; 4]);
        draws(&mut w, json!([picture(64, Value::Null), rect(0, 10, "#ffffff")]));
        assert!(w.app.save_game("1"));
        draws(&mut w, json!([picture(64, Value::Null), rect(20, 10, "#ffffff")]));
        assert_eq!(marked(&w), [true, true, false], "it stays");
        w.app.moment_changed(false);
        draws(&mut w, json!([picture(64, Value::Null)]));
        assert_eq!(marked(&w), [true, true, false], "... when an earlier moment was looked at, too");
        assert!(w.app.load_game("1"));
        draws(&mut w, json!([picture(64, Value::Null), rect(40, 10, "#ffffff")]));
        assert_eq!(marked(&w), [false, false, true]);
    }

    /// (What the developer window says is heard after the drawing. What stayed after a restart stayed for good, a whole
    /// screen of it for each one in a game with a screen shader.)
    #[test]
    fn a_picture_is_there_to_the_end_of_the_frame_in_which_another_moment_or_play_begins_and_goes_then() {
        for begins in [App::play_from_look, App::restart] {
            let Some(mut w) = win() else { return };
            let ops = || json!([picture(64, json!("#ff0000")), {"op": "sprite", "l": "over", "x": 100, "y": 90, "image": "@t", "scale": 1}]);
            w.app.advance(3, &|_| false);
            w.app.look(1);
            assert!(draws_then(&mut w, ops(), |_| ()) && w.app.play.s.looking());
            let id = w.app.play.gpu.borrow().as_ref().unwrap().target_of("t").unwrap().0;
            assert!(draws_then(&mut w, ops(), begins) && !w.app.play.s.looking());
            assert!(draws_then(&mut w, ops(), |_| ()));
            assert!(!w.app.play.gpu.borrow().as_ref().unwrap().has(id));
        }
    }
}
