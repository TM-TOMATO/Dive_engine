//! The tabs on the developer panels' edges (magnet.rs): a click folds a panel away or brings it
//! back. They are windows of the system's own, not egui's: a few pixels thick, never taking the
//! keyboard from the game, and in a shape of their own.

/// The edge of a tab that is rounded (the one away from what it hangs on).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Round {
    Left,
    Right,
    Top,
    Bottom,
}

/// The fill (almost solid, the panels' dark), its edge and the bar in its middle.
const FILL: (u32, u32) = (235, 15);
const EDGE: (u32, u32) = (245, 38);
const BAR: (u32, u32) = (255, 222);

/// A tab's picture, `w` x `h`, row by row as the system takes it (alpha, then colour already
/// times alpha): rounded by `radius` at the two corners of `round`, with a bar `long` pixels
/// long and `thick` wide along its length.
pub(super) fn pixels(w: usize, h: usize, round: Round, radius: f32, long: usize, thick: usize) -> Vec<u32> {
    let upright = h > w;
    let (bar_w, bar_h) = if upright { (thick, long) } else { (long, thick) };
    let (bx, by) = (w.saturating_sub(bar_w) / 2, h.saturating_sub(bar_h) / 2);
    let mut out = vec![0; w * h];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // how far inside the shape this pixel's middle is (the corners are circles)
            let left = if matches!(round, Round::Left | Round::Top | Round::Bottom) { px < radius } else { false };
            let right = matches!(round, Round::Right | Round::Top | Round::Bottom) && px > w as f32 - radius;
            let top = matches!(round, Round::Top | Round::Left | Round::Right) && py < radius;
            let bottom = matches!(round, Round::Bottom | Round::Left | Round::Right) && py > h as f32 - radius;
            let cx = if left && round != Round::Right { Some(radius) } else if right && round != Round::Left { Some(w as f32 - radius) } else { None };
            let cy = if top && round != Round::Bottom { Some(radius) } else if bottom && round != Round::Top { Some(h as f32 - radius) } else { None };
            let inside = match (cx, cy) {
                (Some(cx), Some(cy)) => radius - ((px - cx).powi(2) + (py - cy).powi(2)).sqrt(),
                _ => px.min(py).min(w as f32 - px).min(h as f32 - py),
            };
            let cover = (inside + 0.5).clamp(0.0, 1.0);
            let bar = x >= bx && x < bx + bar_w && y >= by && y < by + bar_h;
            let (a, c) = if bar { BAR } else if inside < 1.0 { EDGE } else { FILL };
            let a = (a as f32 * cover) as u32;
            let c = c * a / 255;
            out[y * w + x] = a << 24 | c << 16 | c << 8 | c;
        }
    }
    out
}

#[cfg(windows)]
pub(super) use sys::{clicked, pump, Tab};

#[cfg(not(windows))]
mod none {
    use super::Round;
    pub struct Tab;
    impl Tab {
        pub fn new(_which: usize, _title: &str) -> Option<Tab> {
            None
        }
        pub fn hwnd(&self) -> isize {
            0
        }
        pub fn show(&mut self, _at: [i32; 4], _round: Round, _scale: f32) {}
        pub fn hide(&mut self) {}
    }
    pub fn clicked() -> usize {
        0
    }
    pub fn pump() {}
}
#[cfg(not(windows))]
pub(super) use none::{clicked, pump, Tab};

#[cfg(windows)]
mod sys {
    use super::{pixels, Round};
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Once;
    type Hwnd = *mut c_void;

    /// the tabs clicked since the last look, one bit each
    static CLICKED: AtomicUsize = AtomicUsize::new(0);

    #[repr(C)]
    struct Class {
        style: u32,
        proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
        class_extra: i32,
        window_extra: i32,
        instance: *mut c_void,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu: *const u16,
        name: *const u16,
    }

    /// room for the system's message (as glass.rs declares it)
    #[repr(C, align(8))]
    struct Msg([u8; 64]);

    #[repr(C)]
    struct BitmapHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bits: u16,
        compression: u32,
        image: u32,
        per_metre: [i32; 2],
        used: u32,
        important: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }
    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(c: *const Class) -> u16;
        #[allow(clippy::too_many_arguments)]
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
                           parent: Hwnd, menu: *mut c_void, instance: *mut c_void, param: *mut c_void) -> Hwnd;
        fn DefWindowProcW(w: Hwnd, message: u32, wp: usize, lp: isize) -> isize;
        fn SetWindowLongPtrW(w: Hwnd, index: i32, v: isize) -> isize;
        fn GetWindowLongPtrW(w: Hwnd, index: i32) -> isize;
        fn ShowWindow(w: Hwnd, how: i32) -> i32;
        fn IsWindowVisible(w: Hwnd) -> i32;
        fn LoadCursorW(instance: *mut c_void, name: usize) -> *mut c_void;
        fn SetCursor(c: *mut c_void) -> *mut c_void;
        fn PeekMessageW(m: *mut Msg, w: Hwnd, low: u32, high: u32, how: u32) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn UpdateLayeredWindow(w: Hwnd, screen: *mut c_void, at: *const [i32; 2], size: *const [i32; 2], from: *mut c_void,
                               origin: *const [i32; 2], key: u32, blend: *const [u8; 4], flags: u32) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
        fn CreateDIBSection(dc: *mut c_void, header: *const BitmapHeader, usage: u32, bits: *mut *mut u32, section: *mut c_void, offset: u32) -> *mut c_void;
        fn SelectObject(dc: *mut c_void, object: *mut c_void) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
        fn DeleteDC(dc: *mut c_void) -> i32;
    }

    // (runs on the thread that made the tab; it touches nothing but the atomic)
    unsafe extern "system" fn proc(w: Hwnd, message: u32, wp: usize, lp: isize) -> isize {
        match message {
            0x0202 => {
                CLICKED.fetch_or(1 << GetWindowLongPtrW(w, -21), Ordering::SeqCst); // the button came up
                0
            }
            0x0020 => {
                SetCursor(LoadCursorW(null_mut(), 32649)); // the pointing hand
                1
            }
            0x0021 => 3, // MA_NOACTIVATE
            _ => DefWindowProcW(w, message, wp, lp),
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub struct Tab {
        window: isize,
        /// what is on the screen: the place and the rounded edge
        drawn: Option<([i32; 4], Round)>,
    }

    impl Tab {
        pub fn new(which: usize, title: &str) -> Option<Tab> {
            static REGISTER: Once = Once::new();
            let class = wide("DivePanelTab");
            // SAFETY: the class and the window get pointers that live through the calls; the
            // procedure is a function of this program
            unsafe {
                let instance = GetModuleHandleW(null());
                REGISTER.call_once(|| {
                    let c = Class { style: 0, proc, class_extra: 0, window_extra: 0, instance, icon: null_mut(), cursor: null_mut(),
                                    background: null_mut(), menu: null(), name: class.as_ptr() };
                    RegisterClassW(&c);
                });
                // layered (its own shape), a tool window (no taskbar, no Alt+Tab), never active
                let ex = 0x0008_0000 | 0x0000_0080 | 0x0800_0000;
                let w = CreateWindowExW(ex, class.as_ptr(), wide(title).as_ptr(), 0x8000_0000, 0, 0, 1, 1, null_mut(), null_mut(), instance, null_mut());
                if w.is_null() {
                    return None;
                }
                SetWindowLongPtrW(w, -21, which as isize);
                Some(Tab { window: w as isize, drawn: None })
            }
        }

        pub fn hwnd(&self) -> isize {
            self.window
        }

        /// Put it at `at` (left, top, right, bottom in pixels) with `round` its rounded edge.
        pub fn show(&mut self, at: [i32; 4], round: Round, scale: f32) {
            let w = self.window as Hwnd;
            let (width, height) = ((at[2] - at[0]).max(1), (at[3] - at[1]).max(1));
            if self.drawn != Some((at, round)) {
                let (long, thick) = ((width.max(height) as f32 * 0.55).min(82.0 * scale), (2.0 * scale).round().max(2.0));
                let picture = pixels(width as usize, height as usize, round, 8.0 * scale, long as usize, thick as usize);
                let header = BitmapHeader { size: std::mem::size_of::<BitmapHeader>() as u32, width, height: -height, planes: 1, bits: 32,
                                            compression: 0, image: 0, per_metre: [0; 2], used: 0, important: 0 };
                // SAFETY: the bitmap is width x height of 32 bits, as large as the picture copied
                // into it; every object made here is let go before the end
                unsafe {
                    let dc = CreateCompatibleDC(null_mut());
                    let mut bits: *mut u32 = null_mut();
                    let bitmap = CreateDIBSection(dc, &header, 0, &mut bits, null_mut(), 0);
                    if !bitmap.is_null() && !bits.is_null() {
                        std::ptr::copy_nonoverlapping(picture.as_ptr(), bits, picture.len());
                        let old = SelectObject(dc, bitmap);
                        UpdateLayeredWindow(w, null_mut(), &[at[0], at[1]], &[width, height], dc, &[0, 0], 0, &[0, 0, 255, 1], 2);
                        SelectObject(dc, old);
                        DeleteObject(bitmap);
                        self.drawn = Some((at, round));
                    }
                    DeleteDC(dc);
                }
            }
            unsafe {
                if IsWindowVisible(w) == 0 {
                    ShowWindow(w, 4); // shown, not made active
                }
            }
        }

        pub fn hide(&mut self) {
            let w = self.window as Hwnd;
            unsafe {
                if IsWindowVisible(w) != 0 {
                    ShowWindow(w, 0);
                }
            }
        }
    }

    pub fn clicked() -> usize {
        CLICKED.swap(0, Ordering::SeqCst)
    }

    /// The messages of this thread's windows (the thread that made the tabs asks now and then).
    pub fn pump() {
        let mut m = Msg([0; 64]);
        unsafe {
            while PeekMessageW(&mut m, null_mut(), 0, 0, 1) != 0 {
                DispatchMessageW(&m);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_round_on_its_outer_edge_and_has_a_bar_in_its_middle() {
        let (w, h) = (14, 148);
        let p = pixels(w, h, Round::Left, 8.0, 82, 2);
        let alpha = |x: usize, y: usize| p[y * w + x] >> 24;
        assert_eq!((alpha(0, 0), alpha(0, h - 1)), (0, 0), "the outer corners are cut");
        assert!(alpha(w - 1, 0) > 200 && alpha(w - 1, h - 1) > 200, "the inner ones are square");
        assert_eq!(p[h / 2 * w + w / 2] & 0xff, 222, "the bar");
        assert!(p[10 * w + w / 2] & 0xff < 40, "beside the bar: dark");
        let p = pixels(216, 13, Round::Top, 8.0, 82, 2);
        assert_eq!(p[0] >> 24, 0);
        assert!(p[12 * 216] >> 24 > 200);
        assert_eq!(p[6 * 216 + 108] & 0xff, 222);
    }
}
