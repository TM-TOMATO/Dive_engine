//! What goes with a prompt: the game window's picture at that moment, pictures the user pastes
//! (Ctrl+V), and picture or text files dropped on a window or picked. They are saved beside the
//! bug report, rNNN_screen.png, rNNN_1.png, rNNN_2_name.txt ..., where the launcher and the MCP
//! gateway find them by the report's name.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// The longest side a pasted or captured picture keeps (a larger one is made smaller).
const MAX_SIDE: usize = 1568;
/// The largest picture file taken (the AI takes 5 MB in base64).
const MAX_BYTES: usize = 3_700_000;
/// The largest text file taken.
const MAX_TEXT: usize = 200_000;
const MAX_COUNT: usize = 5;
const KINDS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

pub(super) struct Attached {
    /// its name after "rNNN_N" (".png", "_ref.png")
    file: String,
    bytes: Vec<u8>,
    pub label: String,
}

/// A prompt on its way: it waits for the picture of the game window.
struct Out {
    msg: Option<Value>,
    path: PathBuf,
    pointed: Option<Pointed>,
    /// when its picture was asked for, and in which frame
    asked: Option<(Instant, u64)>,
    /// the frame that is in the picture is over
    drawn: bool,
    done: Arc<AtomicBool>,
}

pub(super) struct Attach {
    /// send the game window's picture with the prompt
    pub screen: bool,
    pub files: Vec<Attached>,
    out: Option<Out>,
    /// control message "do_prompt" {text, files, send} (scripts), done after the first tick
    pub script: Option<Value>,
}

impl Default for Attach {
    fn default() -> Self {
        Attach { screen: true, files: Vec::new(), out: None, script: None }
    }
}

/// Smaller by whole steps (a box of pixels becomes their mean) until the longest side fits.
pub(super) fn fit(img: &egui::ColorImage) -> egui::ColorImage {
    let [w, h] = img.resolution();
    let k = w.max(h).div_ceil(MAX_SIDE).max(1);
    if k == 1 {
        return img.clone();
    }
    let (nw, nh) = ((w / k).max(1), (h / k).max(1));
    let px = img.pixels();
    let mut out = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for yy in y * k..((y + 1) * k).min(h) {
                for xx in x * k..((x + 1) * k).min(w) {
                    for (s, v) in sum.iter_mut().zip(px[yy * w + xx].to_array()) {
                        *s += v as u32;
                    }
                    n += 1;
                }
            }
            let [r, g, b, a] = sum.map(|s| (s / n) as u8);
            out.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    egui::ColorImage::new([nw, nh], out)
}

/// Whether the AI will be able to read the picture: a broken one makes it lose all of them. PNG is
/// read through; of the others the first bytes must be right.
fn sound_picture(b: &[u8]) -> bool {
    if b.starts_with(b"\x89PNG") {
        let read = || -> Option<()> {
            let mut r = png::Decoder::new(std::io::Cursor::new(b)).read_info().ok()?;
            // (a small file may claim a huge picture)
            if r.info().width > 8192 || r.info().height > 8192 {
                return None;
            }
            let mut buf = vec![0; r.output_buffer_size()?];
            r.next_frame(&mut buf).ok()?;
            Some(())
        };
        return read().is_some();
    }
    picture_kind(b).is_some()
}

/// What kind of picture the bytes are, as a file extension.
fn picture_kind(b: &[u8]) -> Option<&'static str> {
    match b {
        _ if b.starts_with(b"\x89PNG") => Some("png"),
        _ if b.starts_with(&[0xFF, 0xD8, 0xFF]) => Some("jpg"),
        _ if b.starts_with(b"GIF8") => Some("gif"),
        _ if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") => Some("webp"),
        _ => None,
    }
}

/// The files saved with a report: rNNN_screen.png, rNNN_1.png, rNNN_2_name.txt ...
fn saved(dir: &std::path::Path, rid: &str) -> Vec<PathBuf> {
    let head = format!("{rid}_");
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&head)))
        .collect()
}

impl App {
    /// Pictures pasted into and files dropped on a window (the game's or the tools').
    pub(super) fn take_files(&mut self, ctx: &egui::Context) {
        let (pasted, dropped) = ctx.input(|i| {
            let p: Vec<Arc<egui::ColorImage>> = i.events.iter().filter_map(|e| match e {
                egui::Event::PasteImage(img) => Some(img.clone()),
                _ => None,
            }).collect();
            (p, i.raw.dropped_files.clone())
        });
        for img in pasted {
            let Some(bytes) = encode_png(&fit(&img)) else { continue };
            self.add_bytes(bytes, None);
        }
        for f in dropped {
            let path = f.path().to_path_buf();
            self.add_file(&path);
        }
    }

    pub(super) fn add_file(&mut self, path: &std::path::Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let picture = KINDS.contains(&ext.as_str());
        // (before reading it: a file of any size can be dropped on the window)
        let most = if picture { MAX_BYTES } else { MAX_TEXT } as u64;
        if std::fs::metadata(path).is_ok_and(|m| m.len() > most) {
            self.notice(crate::say!("{name}: 너무 큽니다 (그림은 3.7 MB, 글 파일은 200 KB까지)", "{name}: too large (pictures up to 3.7 MB, text files up to 200 KB)"));
            return;
        }
        match std::fs::read(path) {
            Ok(b) if !picture && (b.len() > MAX_TEXT || std::str::from_utf8(&b).is_err()) =>
                self.notice(crate::say!("{name}: 그림(png, jpg, webp, gif)이나 200 KB까지의 글 파일만 붙일 수 있습니다", "{name}: only pictures (png, jpg, webp, gif) and text files up to 200 KB can be attached")),
            Ok(b) if picture && !sound_picture(&b) => self.notice(crate::say!("{name}: 그림을 읽을 수 없습니다 (깨졌거나 다른 형식)", "{name}: the picture cannot be read (broken, or another format)")),
            Ok(b) => {
                // the name says what the bytes are (a PNG named .jpg would be refused by the AI's service)
                let real = picture_kind(&b).filter(|_| picture).filter(|k| !(*k == ext || (*k == "jpg" && ext == "jpeg")));
                let name = match real {
                    Some(k) => format!("{}.{k}", path.file_stem().unwrap_or_default().to_string_lossy()),
                    None => name,
                };
                self.add_bytes(b, Some(name))
            }
            Err(e) => self.notice(crate::say!("{name}: 읽지 못했습니다: {e}", "{name}: could not be read: {e}")),
        }
    }

    pub(super) fn run_script(&mut self) {
        if self.play.s.tick() == 0 {
            return; // nothing recorded yet to make a report of
        }
        let Some(m) = self.attach.script.take() else { return };
        for f in m["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
            self.add_file(std::path::Path::new(f));
        }
        self.prompt = m["text"].as_str().unwrap_or("").to_string();
        if m["send"].as_bool() != Some(false) {
            self.send_report();
        }
    }

    fn add_bytes(&mut self, bytes: Vec<u8>, name: Option<String>) {
        if self.attach.files.len() == MAX_COUNT {
            self.notice(crate::say!("파일은 한 번에 {MAX_COUNT}개까지 붙일 수 있습니다", "at most {MAX_COUNT} files can be attached at once"));
            return;
        }
        if bytes.len() > MAX_BYTES {
            self.notice(crate::lang::t("그림이 너무 큽니다 (3.7 MB까지)", "the picture is too large (up to 3.7 MB)"));
            return;
        }
        let file = name.as_ref().map_or(".png".to_string(), |n| format!("_{n}"));
        let label = name.unwrap_or_else(|| crate::lang::t("붙인 그림", "pasted picture").into());
        self.attach.files.push(Attached { file, bytes, label });
        self.focus_prompt = true;
    }

    /// The report `rid` was saved: its pictures beside it, then `msg` to the launcher, once the
    /// game window's picture is there too.
    pub(super) fn send_with_files(&mut self, rid: &str, msg: Option<Value>, pointed: Option<Pointed>) {
        self.finish_out(true); // one before this still waits: let it go as it is
        let dir = self.play.args.home.join("bug_reports");
        for old in saved(&dir, rid) {
            let _ = std::fs::remove_file(old); // of a report of the same name that was deleted
        }
        let files = std::mem::take(&mut self.attach.files);
        self.save_attached(rid, files);
        if self.attach.screen {
            self.attach.out = Some(Out { msg, path: dir.join(format!("{rid}_screen.png")), pointed, asked: None, drawn: false, done: Default::default() });
        } else if let Some(m) = msg {
            self.ask_launcher(m);
        }
    }

    /// The files of the prompt, beside the report `rid`.
    pub(super) fn save_attached(&mut self, rid: &str, files: Vec<Attached>) {
        let dir = self.play.args.home.join("bug_reports");
        for (n, p) in files.into_iter().enumerate() {
            if let Err(e) = crate::session::write_whole(&dir.join(format!("{rid}_{}{}", n + 1, p.file)), &p.bytes) {
                self.notice(crate::say!("{}: 저장하지 못해 빼고 보냅니다: {e}", "{}: could not be saved, sent without it: {e}", p.label));
            }
        }
    }

    /// The developer window's prompt (it is another process): the report is filed here, where
    /// the recording is, with what is pointed at; the game's picture is taken if `screen`; then
    /// the developer window is told (`filed`), and sends the prompt on with its own files.
    pub(super) fn far_report(&mut self, comment: &str, screen: bool) {
        self.finish_out(true);
        self.reporting = false;
        self.picking = false;
        let pointed = self.pointed.take();
        let Some(rid) = self.file_report(comment, pointed.as_ref()) else {
            self.pointed = pointed;
            return self.far_filed(json!({"t": "filed"}));
        };
        let dir = self.play.args.home.join("bug_reports");
        for old in saved(&dir, &rid) {
            let _ = std::fs::remove_file(old); // of a report of the same name that was deleted
        }
        let msg = json!({"t": "filed", "rid": rid, "tick": self.play.s.tick(), "about": pointed.as_ref().map(|p| p.label()),
                         "note": pointed.as_ref().map(|p| crate::say!("(화면에서 가리킨 것: {}, 틱 {}. 리포트의 pointed 참고)", "(pointed at on the screen: {}, tick {}. See pointed in the report)", p.label(), p.tick))});
        if screen {
            self.attach.out = Some(Out { msg: Some(msg), path: dir.join(format!("{rid}_screen.png")), pointed, asked: None, drawn: false, done: Default::default() });
        } else {
            self.far_filed(msg);
        }
    }

    /// Files dropped on the game's window: the prompt is the developer window's, they go there.
    pub(super) fn far_files(&mut self, ctx: &egui::Context) {
        let paths: Vec<String> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_string_lossy().into_owned()).collect());
        if !paths.is_empty() {
            self.dev_open = true;
            self.far_pass(&json!({"t": "picked", "files": paths}));
        }
    }

    /// A frame begins. (What is asked for in a frame is a picture of the next one: nothing has moved in that, and what
    /// the prompt points at is marked in it. By their numbers: egui may lay out one frame twice.)
    pub(super) fn out_frame(&mut self, ctx: &egui::Context) {
        if let Some(o) = &mut self.attach.out {
            o.drawn = o.asked.is_some_and(|(_, n)| ctx.cumulative_frame_nr() > n + 1);
        }
    }

    /// The picture is still to be drawn: the game holds until it is.
    pub(super) fn out_holds(&self) -> bool {
        self.attach.out.as_ref().is_some_and(|o| !o.drawn)
    }

    /// What a prompt on its way points at (marked in its picture).
    pub(super) fn out_pointed(&self) -> Option<&Pointed> {
        self.attach.out.as_ref().filter(|o| !o.drawn).and_then(|o| o.pointed.as_ref())
    }

    /// After the game window is drawn: ask for its picture for the waiting prompt.
    pub(super) fn shoot_out(&mut self, ctx: &egui::Context) {
        let Some(o) = self.attach.out.as_mut().filter(|o| o.asked.is_none()) else { return };
        o.asked = Some((Instant::now(), ctx.cumulative_frame_nr()));
        let (path, done) = (o.path.clone(), o.done.clone());
        ctx.request_screenshot(move |img| {
            save_png(&path, &fit(&img));
            done.store(true, Ordering::SeqCst);
        });
    }

    /// The prompt goes once its picture is saved; after two seconds (or `now`) without it.
    pub(super) fn finish_out(&mut self, now: bool) {
        let ready = self.attach.out.as_ref().is_some_and(|o| {
            now || o.done.load(Ordering::SeqCst) || o.asked.is_some_and(|(t, _)| t.elapsed().as_secs_f32() > 2.0)
        });
        if ready {
            match self.attach.out.take().and_then(|o| o.msg) {
                Some(m) if m["t"] == "filed" => self.far_filed(m), // (the developer window's prompt)
                Some(m) => self.ask_launcher(m),
                None => {}
            }
        }
    }

    /// Stop was pressed before the prompt left: it does not go. True if there was one.
    pub(super) fn drop_out(&mut self) -> bool {
        self.attach.out.as_mut().is_some_and(|o| o.msg.take().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{frame, Win};
    use super::*;

    #[test]
    fn a_report_that_cannot_be_written_leaves_no_empty_one_behind() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let dir = w.app.play.args.home.join("bug_reports");
        let there = || std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count();
        let in_the_way = dir.join(format!("r001.json.{}.tmp", std::process::id()));
        std::fs::create_dir_all(&in_the_way).unwrap();
        assert_eq!((w.app.file_report("a", None), there()), (None, 0));
        std::fs::remove_dir(in_the_way).unwrap();
        assert_eq!((w.app.file_report("a", None).as_deref(), there()), (Some("r001"), 1));
    }

    #[test]
    fn a_prompts_picture_is_of_the_moment_it_was_sent_with_what_it_points_at_marked() {
        for twice in [false, true] {
            let mut w = Win::new(json!([{"name": "t", "parts": []}]));
            w.app.pointed = Some(Pointed { entity: None, kind: String::new(), x: 3.0, y: 4.0, sx: 3.0, sy: 4.0, tile: None, tick: 0 });
            w.app.far_report("here", true);
            let rid = w.app.attach.out.as_ref().unwrap().path.clone();
            // of each frame: does the game wait in it, is the place marked in it, and the pictures asked for
            let mut go = || {
                let (mut drawn, mut passes) = ((false, false), 0);
                let out = frame(&w.ctx, egui::RawInput::default(), |ui| {
                    w.app.out_frame(ui.ctx());
                    drawn = (w.app.out_holds(), w.app.out_pointed().is_some());
                    w.app.shoot_out(ui.ctx());
                    passes += 1;
                    if twice && passes == 1 {
                        ui.ctx().request_discard("a frame that is laid out twice");
                    }
                });
                assert_eq!(passes, 1 + twice as i32);
                (drawn, out.viewport_output[&egui::ViewportId::ROOT].commands.clone())
            };
            let (first, mut asked) = go();
            assert_eq!((first, asked.len()), ((true, true), 1));
            // eframe takes it when the next frame is drawn
            assert_eq!(go(), ((true, true), vec![]));
            let egui::ViewportCommand::Screenshot(s) = asked.pop().unwrap() else { panic!("a picture") };
            s.complete(Arc::new(egui::ColorImage::filled([2, 2], Color32::RED)));
            assert_eq!(go(), ((false, false), vec![]));
            assert!(rid.is_file());
            w.app.finish_out(false);
            assert!(w.app.attach.out.is_none(), "the prompt goes");
        }
    }
}
