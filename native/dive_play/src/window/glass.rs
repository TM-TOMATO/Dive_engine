//! The developer window's background as dark glass: what is behind the window shows through,
//! blurred and a little more colourful, under a black tint, with light on the top. The window is
//! an ordinary one (title bar, frame, the user's to place and size); the glass is what it draws
//! in its own area.
//!
//! The blur is made here. Windows has one for other programs' windows, but it draws plain black
//! on some machines (it did on the one this was written on) and turns into a plain colour while
//! the window is not the active one, which the tools often are not during play. So a thread reads
//! the screen without the tools' windows (the Magnification API can leave windows out, and the
//! tools still show in screenshots and recordings), shrinks and blurs it, and the windows paint it
//! as their background. Windows only: elsewhere the tint is stronger instead, so the text stays
//! readable.

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2, ViewportId};
use std::collections::HashMap;
use std::time::Instant;

/// Black over what is behind, where there is no blur.
const CLEAR_TINT: u8 = 205;
/// With the blur: over a dark and over a bright background (white text must stay readable).
const TINT: (f32, f32) = (92.0, 180.0);
/// Screen pixels read around a window: the blur at its edge, and room while it moves.
#[cfg(windows)]
const MARGIN: i32 = 96;
/// Screen pixels to one pixel of the blurred picture, and the blur's reach in those.
const SHRINK: usize = 6;
const REACH: usize = 3;
const VIVID: f32 = 1.5;
/// The far blur: pixels of the blurred picture to one of it.
const FAR: usize = 40;
/// Seconds a window counts as moving after it moved, and the change between the blurs takes.
const SETTLE: f32 = 0.12;
const FADE: f32 = 0.18;

/// The window of this title among this thread's, as the system knows it (Windows).
pub(super) fn handle_of(title: &str) -> Option<isize> {
    sys::Window::find(title).map(|w| w.handle())
}

/// What is behind a window, blurred.
struct Behind {
    image: ColorImage,
    /// the part of the screen it shows: x0, y0, x1, y1
    place: [i32; 4],
    /// how bright it is, 0-1
    light: f32,
}

/// The blur as it is shown.
struct Shown {
    near: TextureHandle,
    /// the same, blurred very far: for while the window moves
    far: TextureHandle,
    place: [i32; 4],
    light: f32,
}

struct Pane {
    win: sys::Window,
    shown: Option<Shown>,
    /// where the window was at the last look (screen pixels), and when that last changed
    target: Option<(i32, i32)>,
    moved: Option<Instant>,
    /// 0 while the window moves, 1 while it is still
    still: f32,
}

#[derive(Default)]
pub(super) struct Glass {
    panes: HashMap<ViewportId, Pane>,
    reader: Option<sys::Reader>,
    sheen: Option<TextureHandle>,
    /// A scripted run: nothing is read off the screen and the plain tint stands for the glass. Its
    /// pictures are then the same whatever is behind the window, and whenever they are taken.
    pub off: bool,
    /// no light on the top: the panels beside the game's window are flat, as designed
    pub flat: bool,
}

impl Glass {
    /// Each frame a glass window is drawn: find the window when it is new, take the latest blur.
    ///
    /// A window is moved by the system at once, and what is drawn for its new place is on the
    /// screen some frames later: until then the blur is off by as much as the window moved, and
    /// it would shake. So while the window moves a blur shows that is too far to tell (`far`).
    pub fn follow(&mut self, ctx: &egui::Context, title: &str) {
        if self.off {
            return;
        }
        let id = ctx.viewport_id();
        if !self.panes.contains_key(&id) {
            let Some(win) = sys::Window::find(title) else { return };
            self.reader.get_or_insert_with(|| sys::Reader::start(ctx.clone())).watch(id, &win);
            self.panes.insert(id, Pane { win, shown: None, target: None, moved: None, still: 1.0 });
        }
        let (Some(p), Some(reader)) = (self.panes.get_mut(&id), &self.reader) else { return };
        let target = p.win.place().map(|r| (r[0], r[1]));
        if target != p.target {
            if p.target.is_some() && target.is_some() {
                p.moved = Some(Instant::now());
            }
            p.target = target;
        }
        let moving = p.moved.is_some_and(|t| t.elapsed().as_secs_f32() < SETTLE);
        let step = ctx.input(|i| i.stable_dt).min(0.1) / FADE;
        p.still = if moving { (p.still - step).max(0.0) } else { (p.still + step).min(1.0) };
        if moving || p.still < 1.0 {
            ctx.request_repaint();
        }
        if let Some(b) = reader.take(id) {
            let far = far(&b.image);
            match &mut p.shown {
                Some(s) => {
                    s.near.set(b.image, TextureOptions::LINEAR);
                    s.far.set(far, TextureOptions::LINEAR);
                    (s.place, s.light) = (b.place, b.light);
                }
                None => p.shown = Some(Shown {
                    near: ctx.load_texture("glass", b.image, TextureOptions::LINEAR),
                    far: ctx.load_texture("glass_far", far, TextureOptions::LINEAR),
                    place: b.place,
                    light: b.light,
                }),
            }
        }
    }

    /// The window is closed.
    pub fn close(&mut self, id: ViewportId) {
        if self.panes.remove(&id).is_some() {
            if let Some(r) = &self.reader {
                r.forget(id);
            }
        }
    }

    /// The glass over `rect`, all that the window draws in.
    pub fn paint(&mut self, ui: &egui::Ui, rect: Rect) {
        const RADIUS: u8 = 0; // (the frame is the system's)
        let p = ui.painter();
        let pane = self.panes.get(&ui.ctx().viewport_id());
        let blur = pane.and_then(|p| Some((p.shown.as_ref()?, p.win.place()?, p.still)));
        let tint = match blur {
            Some((s, at, still)) => {
                // where the window is, in a picture made a moment ago
                let of = s.place;
                let uv = |v: i32, n: usize| ((v - of[n]) as f32 / (of[n + 2] - of[n]).max(1) as f32).clamp(0.0, 1.0);
                let uv = Rect::from_min_max(Pos2::new(uv(at[0], 0), uv(at[1], 1)), Pos2::new(uv(at[2], 0), uv(at[3], 1)));
                p.add(egui::epaint::RectShape::filled(rect, RADIUS, Color32::WHITE).with_texture(s.far.id(), uv));
                if still > 0.0 {
                    let a = Color32::from_white_alpha((still * 255.0) as u8);
                    p.add(egui::epaint::RectShape::filled(rect, RADIUS, a).with_texture(s.near.id(), uv));
                }
                (TINT.0 + (TINT.1 - TINT.0) * s.light) as u8
            }
            None => CLEAR_TINT,
        };
        p.rect_filled(rect, RADIUS, Color32::from_black_alpha(tint));
        if self.flat {
            return;
        }
        // light falling on the top
        let sheen = self.sheen.get_or_insert_with(|| {
            let rows = (0..64).map(|y| Color32::from_white_alpha((34.0 * (1.0 - y as f32 / 63.0).powi(2)) as u8)).collect();
            ui.ctx().load_texture("glass_sheen", ColorImage::new([1, 64], rows), TextureOptions::LINEAR)
        });
        let top = Rect::from_min_size(rect.min, Vec2::new(rect.width(), rect.height().min(180.0)));
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        p.add(egui::epaint::RectShape::filled(top, RADIUS, Color32::WHITE).with_texture(sheen.id(), uv));
    }
}

/// Shrink, blur and colour a picture of the screen (`bgrx`, `stride` bytes to a row).
#[cfg_attr(not(windows), allow(dead_code))]
fn blurred(bgrx: &[u8], w: usize, h: usize, stride: usize) -> (ColorImage, f32) {
    let (cw, ch) = (w.div_ceil(SHRINK), h.div_ceil(SHRINK));
    let mut px = vec![[0f32; 3]; cw * ch];
    for (cy, row) in px.chunks_mut(cw).enumerate() {
        for (cx, c) in row.iter_mut().enumerate() {
            let (ys, xs) = (cy * SHRINK..((cy + 1) * SHRINK).min(h), cx * SHRINK..((cx + 1) * SHRINK).min(w));
            let n = (ys.len() * xs.len()) as f32;
            for y in ys {
                for p in bgrx[y * stride + xs.start * 4..y * stride + xs.end * 4].chunks(4) {
                    for k in 0..3 {
                        c[k] += p[2 - k] as f32 / n;
                    }
                }
            }
        }
    }
    // three box blurs each way are close to a Gaussian one
    for _ in 0..3 {
        px = box_blur(&px, cw, ch, 1, cw);
        px = box_blur(&px, ch, cw, cw, 1);
    }
    let mut light = 0.0;
    let out: Vec<Color32> = px.iter().map(|c| {
        let y = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        light += y / 255.0;
        let v = |k: usize| (y + (c[k] - y) * VIVID).clamp(0.0, 255.0) as u8;
        Color32::from_rgb(v(0), v(1), v(2))
    }).collect();
    let light = light / out.len().max(1) as f32;
    (ColorImage::new([cw, ch], out), light)
}

/// The blurred picture in a few pixels: drawn large, a blur too far to see a shift of some pixels in.
fn far(image: &ColorImage) -> ColorImage {
    let [w, h]: [usize; 2] = image.resolution();
    let (fw, fh) = (w.div_ceil(FAR).max(2), h.div_ceil(FAR).max(2));
    let mut out = Vec::with_capacity(fw * fh);
    for fy in 0..fh {
        for fx in 0..fw {
            // each from twice its share of the picture, so that neighbours overlap
            let (y0, y1) = ((fy * h / fh).saturating_sub(FAR / 2), (((fy + 1) * h).div_ceil(fh) + FAR / 2).min(h));
            let (x0, x1) = ((fx * w / fw).saturating_sub(FAR / 2), (((fx + 1) * w).div_ceil(fw) + FAR / 2).min(w));
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for y in y0..y1 {
                for c in &image.pixels()[y * w + x0..y * w + x1] {
                    sum = [sum[0] + c.r() as u32, sum[1] + c.g() as u32, sum[2] + c.b() as u32];
                    n += 1;
                }
            }
            let n = n.max(1);
            out.push(Color32::from_rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8));
        }
    }
    ColorImage::new([fw, fh], out)
}

/// Average over `REACH` pixels to both sides along lines of `n` pixels `step` apart; the lines
/// start `next` apart. The edge pixels repeat outward.
#[cfg_attr(not(windows), allow(dead_code))]
fn box_blur(px: &[[f32; 3]], n: usize, lines: usize, step: usize, next: usize) -> Vec<[f32; 3]> {
    let mut out = px.to_vec();
    let d = (2 * REACH + 1) as f32;
    for l in 0..lines {
        let at = |i: isize| px[l * next + i.clamp(0, n as isize - 1) as usize * step];
        let r = REACH as isize;
        let mut sum = [0f32; 3];
        for i in -r..=r {
            (0..3).for_each(|k| sum[k] += at(i)[k]);
        }
        for i in 0..n as isize {
            out[l * next + i as usize * step] = sum.map(|s| s / d);
            (0..3).for_each(|k| sum[k] += at(i + r + 1)[k] - at(i - r)[k]);
        }
    }
    out
}

#[cfg(not(windows))]
mod sys {
    use super::*;
    pub struct Window;
    impl Window {
        pub fn find(_title: &str) -> Option<Window> {
            None
        }
        pub fn place(&self) -> Option<[i32; 4]> {
            None
        }
        pub fn handle(&self) -> isize {
            0
        }
    }
    pub struct Reader;
    impl Reader {
        pub fn start(_ctx: egui::Context) -> Reader {
            Reader
        }
        pub fn watch(&self, _id: ViewportId, _w: &Window) {}
        pub fn forget(&self, _id: ViewportId) {}
        pub fn take(&self, _id: ViewportId) -> Option<Behind> {
            None
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::cell::RefCell;
    use std::collections::hash_map::Entry;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::Duration;
    type Hwnd = *mut c_void;

    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(thread: u32, f: unsafe extern "system" fn(Hwnd, isize) -> i32, arg: isize) -> i32;
        fn GetWindowTextW(w: Hwnd, buf: *mut u16, n: i32) -> i32;
        fn GetWindowRect(w: Hwnd, r: *mut [i32; 4]) -> i32;
        fn GetClientRect(w: Hwnd, r: *mut [i32; 4]) -> i32;
        fn ClientToScreen(w: Hwnd, at: *mut [i32; 2]) -> i32;
        fn IsIconic(w: Hwnd) -> i32;
        fn IsWindowVisible(w: Hwnd) -> i32;
        fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, cx: i32, cy: i32,
                           parent: Hwnd, menu: *mut c_void, inst: *mut c_void, arg: *mut c_void) -> Hwnd;
        fn DestroyWindow(w: Hwnd) -> i32;
        fn SetWindowPos(w: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn SetLayeredWindowAttributes(w: Hwnd, key: u32, alpha: u8, flags: u32) -> i32;
        fn GetSystemMetrics(i: i32) -> i32;
        fn PeekMessageW(m: *mut Msg, w: Hwnd, lo: u32, hi: u32, remove: u32) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(w: Hwnd, attr: u32, v: *const c_void, size: u32) -> i32;
    }
    #[link(name = "magnification")]
    extern "system" {
        fn MagInitialize() -> i32;
        fn MagUninitialize() -> i32;
        fn MagSetWindowSource(w: Hwnd, r: Place) -> i32;
        fn MagSetWindowFilterList(w: Hwnd, mode: u32, n: i32, list: *const Hwnd) -> i32;
        fn MagSetImageScalingCallback(w: Hwnd, f: Scaling) -> i32;
    }
    type Scaling = unsafe extern "system" fn(Hwnd, *const u8, Header, *mut c_void, Header, Place, Place, *mut c_void) -> i32;

    /// RECT, where it goes by value.
    #[repr(C)]
    struct Place([i32; 4]);
    #[repr(C)]
    struct Header {
        width: u32,
        height: u32,
        format: [u8; 16],
        stride: u32,
        offset: u32,
        size: usize,
    }
    /// MSG, and room to spare.
    #[repr(C, align(8))]
    struct Msg([u8; 64]);

    struct Find {
        title: Vec<u16>,
        found: Hwnd,
    }

    unsafe extern "system" fn each(w: Hwnd, arg: isize) -> i32 {
        let f = &mut *(arg as *mut Find);
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(w, buf.as_mut_ptr(), 256).max(0) as usize;
        if buf[..n] == f.title[..] {
            f.found = w;
            return 0;
        }
        1
    }

    /// Where a window is on the screen, frame and all. None while it is hidden or made small.
    fn place_of(w: Hwnd) -> Option<[i32; 4]> {
        let mut r = [0i32; 4];
        // SAFETY: a closed window only makes the calls fail
        unsafe { (IsWindowVisible(w) != 0 && IsIconic(w) == 0 && GetWindowRect(w, &mut r) != 0).then_some(r) }
    }

    /// One of the tools' windows.
    pub struct Window(Hwnd);

    impl Window {
        /// None: there is no window of this title yet.
        pub fn find(title: &str) -> Option<Window> {
            let mut f = Find { title: title.encode_utf16().take(255).collect(), found: null_mut() };
            // SAFETY: plain Win32 calls on this thread's own windows; every pointer lives through its call
            unsafe {
                EnumThreadWindows(GetCurrentThreadId(), each, &mut f as *mut Find as isize);
                if f.found.is_null() {
                    return None;
                }
                // a dark title bar over the dark glass, whatever the system's theme
                let on = 1u32;
                DwmSetWindowAttribute(f.found, 20, &on as *const u32 as *const c_void, 4); // DWMWA_USE_IMMERSIVE_DARK_MODE
            }
            Some(Window(f.found))
        }

        pub fn handle(&self) -> isize {
            self.0 as isize
        }

        /// Where the window draws (inside its frame), on the screen.
        pub fn place(&self) -> Option<[i32; 4]> {
            let (mut r, mut at) = ([0i32; 4], [0i32; 2]);
            // SAFETY: as in `find`
            let ok = unsafe { IsWindowVisible(self.0) != 0 && IsIconic(self.0) == 0 && GetClientRect(self.0, &mut r) != 0 && ClientToScreen(self.0, &mut at) != 0 };
            (ok && r[2] > 0 && r[3] > 0).then(|| [at[0], at[1], at[0] + r[2], at[1] + r[3]])
        }
    }

    #[derive(Default)]
    struct Shared {
        /// the tools' windows (handles as numbers: the thread only asks where they are)
        windows: Vec<(ViewportId, isize)>,
        fresh: HashMap<ViewportId, Behind>,
    }

    /// The thread that reads the screen; it ends when this is dropped.
    pub struct Reader(Arc<Mutex<Shared>>);

    impl Reader {
        pub fn start(ctx: egui::Context) -> Reader {
            let shared = Arc::new(Mutex::new(Shared::default()));
            let weak = Arc::downgrade(&shared);
            let _ = std::thread::Builder::new().name("glass".into()).spawn(move || read(weak, ctx));
            Reader(shared)
        }

        pub fn watch(&self, id: ViewportId, w: &Window) {
            self.0.lock().unwrap().windows.push((id, w.0 as isize));
        }

        pub fn forget(&self, id: ViewportId) {
            let mut s = self.0.lock().unwrap();
            s.windows.retain(|w| w.0 != id);
            s.fresh.remove(&id);
        }

        pub fn take(&self, id: ViewportId) -> Option<Behind> {
            self.0.lock().unwrap().fresh.remove(&id)
        }
    }

    thread_local! {
        /// the picture `scaled` was given: bgrx, width, height, stride
        static GOT: RefCell<Option<(Vec<u8>, usize, usize, usize)>> = const { RefCell::new(None) };
    }

    /// The magnifier hands over what it read, inside MagSetWindowSource.
    unsafe extern "system" fn scaled(_w: Hwnd, src: *const u8, h: Header, _d: *mut c_void, _dh: Header, _a: Place, _b: Place, _c: *mut c_void) -> i32 {
        let (w, rows, stride) = (h.width as usize, h.height as usize, h.stride as usize);
        if !src.is_null() && w > 0 && stride >= w * 4 && h.size >= stride * rows {
            let b = std::slice::from_raw_parts(src.add(h.offset as usize), stride * rows).to_vec();
            GOT.with(|g| *g.borrow_mut() = Some((b, w, rows, stride)));
        }
        1
    }

    /// A magnifier in a host window that is never shown.
    struct Lens {
        host: Hwnd,
        mag: Hwnd,
        size: (i32, i32),
    }

    impl Lens {
        unsafe fn new() -> Option<Lens> {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let host = CreateWindowExW(0x80000 | 0x80 | 0x0800_0000 | 0x20, wide("STATIC").as_ptr(), null(), 0x8000_0000, 0, 0, 1, 1,
                                       null_mut(), null_mut(), null_mut(), null_mut());
            SetLayeredWindowAttributes(host, 0, 255, 2);
            let mag = CreateWindowExW(0, wide("Magnifier").as_ptr(), null(), 0x5000_0000, 0, 0, 1, 1, host, null_mut(), null_mut(), null_mut());
            let l = Lens { host, mag, size: (1, 1) };
            (!mag.is_null() && MagSetImageScalingCallback(mag, scaled) != 0).then_some(l)
        }

        /// True: the size is new, and what it reads right now is not to be trusted.
        unsafe fn resize(&mut self, cx: i32, cy: i32) -> bool {
            if self.size == (cx, cy) {
                return false;
            }
            self.size = (cx, cy);
            for h in [self.host, self.mag] {
                SetWindowPos(h, null_mut(), 0, 0, cx, cy, 0x04 | 0x10 | 0x02);
            }
            true
        }

        /// The screen at `place` without the windows `out`.
        unsafe fn read(&self, place: [i32; 4], out: &[Hwnd]) -> Option<(Vec<u8>, usize, usize, usize)> {
            let ok = MagSetWindowFilterList(self.mag, 0, out.len() as i32, out.as_ptr()) != 0 && MagSetWindowSource(self.mag, Place(place)) != 0;
            GOT.with(|g| g.borrow_mut().take()).filter(|_| ok)
        }
    }

    impl Drop for Lens {
        fn drop(&mut self) {
            // SAFETY: made by this thread in `new`; the magnifier is its child
            unsafe { DestroyWindow(self.host) };
        }
    }

    /// Read what is behind each window, often while it changes and seldom while it does not.
    fn read(shared: Weak<Mutex<Shared>>, ctx: egui::Context) {
        const OFTEN: Duration = Duration::from_millis(16);
        const SELDOM: Duration = Duration::from_millis(250);
        // SAFETY: the magnifiers are made, used and destroyed on this thread; every pointer lives
        // through its call
        unsafe {
            if MagInitialize() == 0 {
                return;
            }
            // one for each window: while a magnifier changes its size it reads black
            let mut lenses: HashMap<ViewportId, Lens> = HashMap::new();
            let mut last: HashMap<ViewportId, (Vec<Color32>, [i32; 4])> = HashMap::new();
            loop {
                let mut m = Msg([0; 64]);
                while PeekMessageW(&mut m, null_mut(), 0, 0, 1) != 0 {
                    DispatchMessageW(&m);
                }
                let Some(s) = shared.upgrade() else { break };
                let windows = s.lock().unwrap().windows.clone();
                last.retain(|id, _| windows.iter().any(|w| w.0 == *id));
                lenses.retain(|id, _| windows.iter().any(|w| w.0 == *id));
                let out: Vec<Hwnd> = windows.iter().map(|w| w.1 as Hwnd).collect();
                let mut changed = false;
                {
                    for (id, w) in &windows {
                        let Some(r) = place_of(*w as Hwnd) else { continue };
                        // around the window, as far as there is a screen
                        let (x, y) = (GetSystemMetrics(76), GetSystemMetrics(77));
                        let (x1, y1) = (x + GetSystemMetrics(78), y + GetSystemMetrics(79));
                        // on a grid that stays where it is on the screen, or the blur would shimmer
                        // as the window moves; and of one size, as a new size reads black once
                        let g = SHRINK as i32;
                        let (down, up) = (|v: i32| v.div_euclid(g) * g, |v: i32| (v + g - 1).div_euclid(g) * g);
                        let (px, py) = (down(r[0] - MARGIN), down(r[1] - MARGIN));
                        let (pw, ph) = (up(r[2] - r[0] + 2 * MARGIN) + g, up(r[3] - r[1] + 2 * MARGIN) + g);
                        let place = [px.max(up(x)), py.max(up(y)), (px + pw).min(down(x1)), (py + ph).min(down(y1))];
                        let (cx, cy) = (place[2] - place[0], place[3] - place[1]);
                        if cx < 1 || cy < 1 {
                            continue;
                        }
                        let lens = match lenses.entry(*id) {
                            Entry::Occupied(e) => e.into_mut(),
                            Entry::Vacant(e) => match Lens::new() {
                                Some(l) => e.insert(l),
                                None => continue,
                            },
                        };
                        if lens.resize(cx, cy) {
                            changed = true; // look again soon
                            continue;
                        }
                        let Some((b, w, h, stride)) = lens.read(place, &out) else { continue };
                        let (image, light) = blurred(&b, w, h, stride);
                        if last.get(id).is_some_and(|l| l.1 == place && l.0[..] == image.pixels()[..]) {
                            continue;
                        }
                        last.insert(*id, (image.pixels().to_vec(), place));
                        let mut s = s.lock().unwrap();
                        if s.windows.iter().any(|w| w.0 == *id) {
                            s.fresh.insert(*id, Behind { image, place, light });
                            changed = true;
                        }
                    }
                }
                drop(s);
                if changed {
                    ctx.request_repaint_of(ViewportId::ROOT); // it draws the tools' windows too
                }
                std::thread::sleep(if changed || out.is_empty() { OFTEN } else { SELDOM });
            }
            lenses.clear();
            MagUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_keeps_a_plain_colour_and_softens_an_edge() {
        let (w, h, stride) = (120usize, 60usize, 120 * 4 + 16); // rows may be padded
        let picture = |f: &dyn Fn(usize) -> [u8; 4]| {
            let mut b = vec![0u8; stride * h];
            for y in 0..h {
                for x in 0..w {
                    b[y * stride + x * 4..][..4].copy_from_slice(&f(x));
                }
            }
            blurred(&b, w, h, stride)
        };
        let (plain, light) = picture(&|_| [100, 100, 100, 0]);
        assert_eq!(plain.resolution(), [20, 10]);
        assert!(plain.pixels().iter().all(|c| c.r().abs_diff(100) <= 1 && c.is_opaque()));
        assert!((light - 100.0 / 255.0).abs() < 0.01);
        let (edge, _) = picture(&|x| if x < w / 2 { [0; 4] } else { [255; 4] });
        let row: Vec<u8> = edge.pixels()[..20].iter().map(|c| c.r()).collect();
        assert!(row.windows(2).all(|p| p[0] <= p[1]) && row[0] < 5 && row[19] > 250 && (90..165).contains(&row[9]), "{row:?}");
    }
}
