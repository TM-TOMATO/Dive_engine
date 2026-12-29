//! A picture of the game's window for the AI that works on the game (the gateway's look_at_game): the
//! launcher asks, {"t": "picture", "id", "path"}, and is told what the picture shows once it is saved there.
//! The game goes on meanwhile, and nothing is drawn for it.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// So many frames after the line it is taken: a font, a picture or a window size that was changed right before
/// is there by then. And so many later once more, as long as it has not come (as for `save_window`).
const FIRST: u32 = 7;
const AGAIN: u32 = 90;

pub(super) struct Picture {
    id: String,
    /// in a folder that is there as long as somebody waits for it
    path: PathBuf,
    frames: u32,
    /// for each time it was asked for: what the window showed in the frame it was then taken of
    shows: Vec<Value>,
    /// the time that the first one to come is of, counted from 1 (a slow one comes after the next was asked for)
    came: Arc<AtomicUsize>,
}

impl Picture {
    fn take(&self, ctx: &egui::Context) {
        let (path, came, time) = (self.path.clone(), self.came.clone(), self.shows.len() + 1);
        ctx.request_screenshot(move |img| {
            if came.load(Ordering::SeqCst) != 0 {
                return; // (one has come, and what is said is of that one)
            }
            // (aside, then under its name: nobody reads half a picture)
            let aside = path.with_extension("part");
            let Some(png) = encode_png(&attach::fit(&img)) else { return };
            if std::fs::write(&aside, png).and_then(|_| std::fs::rename(&aside, &path)).is_ok() {
                came.store(time, Ordering::SeqCst);
            }
        });
    }
}

impl App {
    /// The launcher asks for one.
    pub(super) fn picture_asked(&mut self, m: &Value) {
        if let (Some(id), Some(path)) = (m["id"].as_str(), m["path"].as_str()) {
            self.pictures.push(Picture { id: id.into(), path: path.into(), frames: 0, shows: Vec::new(), came: Default::default() });
        }
    }

    /// Each frame, after the game is drawn. What is to be said to the launcher: the pictures that have come.
    pub(super) fn take_pictures(&mut self, ctx: &egui::Context) -> Vec<Value> {
        let mut said = Vec::new();
        let mut all = std::mem::take(&mut self.pictures);
        all.retain_mut(|p| {
            match p.frames % AGAIN {
                FIRST => p.take(ctx),
                // (one that is asked for in a frame is of the next)
                n if n == FIRST + 1 => p.shows.push(self.shown(&p.id)),
                _ => {}
            }
            p.frames += 1;
            if let Some(n) = p.came.load(Ordering::SeqCst).checked_sub(1) {
                said.push(p.shows.swap_remove(n));
                return false;
            }
            p.path.parent().is_some_and(|d| d.is_dir())
        });
        self.pictures = all;
        if !said.is_empty() {
            self.notice(crate::lang::t("AI가 게임 창의 화면을 봤습니다", "The AI looked at the game window's screen"));
        }
        said
    }

    /// What the window shows now: which moment, and what is so beside the game being played.
    fn shown(&mut self, id: &str) -> Value {
        let mut m = json!({"t": "picture", "id": id, "level": self.play.s.level_name, "tick": self.play.s.tick()});
        if self.play.s.looking() {
            m["live_tick"] = json!(self.play.s.live_tick());
        }
        if self.stopped() || self.reporting || self.play.game_paused() {
            m["paused"] = json!(true);
        }
        if let Some((name, _)) = &self.menu {
            m["menu"] = json!(if self.remap.is_some() { "keys" } else { name });
        }
        if let Some(e) = &self.build_error {
            m["build_error"] = json!(e);
        }
        let waits = [("level", crate::lang::t("바뀐 레벨은 아직 시작하지 않았습니다: 사용자가 이 순간의 리포트를 쓰고 있습니다. 보내거나 그만두면 새 레벨로 시작합니다", "The changed level has not started yet: the user is writing a report of this moment. Once it is sent or given up the new level starts")),
                     ("swap", crate::lang::t("새 규칙은 아직 적용하지 않았습니다: 사용자가 이 순간의 리포트를 쓰고 있습니다. 보내거나 그만두면 새 규칙으로 이어 갑니다", "The new rules are not applied yet: the user is writing a report of this moment. Once it is sent or given up the play goes on with the new rules"))];
        let waits = waits.into_iter().filter(|(t, _)| self.control_held.iter().any(|m| m["t"] == *t)).map(|(_, words)| words);
        let refused: Vec<&str> = [&self.level_refused, &self.rules_refused].into_iter().flatten().map(String::as_str).chain(waits).collect();
        if !refused.is_empty() {
            m["refused"] = json!(refused.join("\n"));
        }
        if let Some(why) = self.play.s.failed() {
            m["rules_failed"] = json!(why);
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{frame, Stage, Win};
    use super::*;
    use egui::ViewportCommand as Cmd;

    /// Someone waits for a picture, and the launcher says so.
    fn ask(w: &Win, id: &str) -> PathBuf {
        let path = w.file(id).join("game.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        w.say(json!({"t": "picture", "id": id, "path": path}));
        path
    }

    /// A frame of the game's window as far as its pictures go: what is asked of the system, and what is said
    /// to the launcher.
    fn go(w: &mut Win) -> (Vec<Cmd>, Vec<Value>) {
        w.app.control();
        let mut said = Vec::new();
        let mut out = frame(&w.ctx, egui::RawInput::default(), |ui| said = w.app.take_pictures(ui.ctx()));
        (std::mem::take(&mut out.viewport_output.get_mut(&egui::ViewportId::ROOT).unwrap().commands), said)
    }

    /// The pictures asked for come, all of this size and colour.
    fn come(asked: Vec<Cmd>, size: [usize; 2], colour: Color32) {
        for c in asked {
            let Cmd::Screenshot(s) = c else { panic!("{c:?}") };
            s.complete(Arc::new(egui::ColorImage::filled(size, colour)));
        }
    }

    /// What is said of a picture taken of the window as it is, but for what is always said.
    fn shown(w: &mut Win) -> Value {
        ask(w, "a");
        for _ in 0..FIRST {
            go(w);
        }
        come(go(w).0, [2, 2], Color32::RED);
        let mut m = go(w).1.pop().expect("a picture");
        for k in ["t", "id", "level"] {
            m.as_object_mut().unwrap().remove(k);
        }
        m
    }

    #[test]
    fn a_picture_is_taken_some_frames_after_the_line_and_again_as_long_as_none_comes() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let path = ask(&w, "a");
        let (mut asked, mut cmds) = (Vec::new(), Vec::new());
        for n in 0..200 {
            w.app.advance(1, &|_| false);
            let (new, said) = go(&mut w);
            assert!(said.is_empty());
            asked.extend(new.iter().map(|_| n));
            cmds.extend(new);
        }
        assert_eq!(asked, [7, 97, 187]);
        assert!(!w.app.paused && w.app.notices.is_empty() && !path.exists());
        // the first comes only now: what is said is of the frame that is in it. The later ones are not wanted
        let late = cmds.split_off(1);
        come(cmds, [3200, 2], Color32::RED);
        assert_eq!(go(&mut w).1, [json!({"t": "picture", "id": "a", "level": "level", "tick": 9})]);
        come(late, [2, 2], Color32::BLUE);
        assert_eq!(std::fs::read(&path).unwrap(), encode_png(&egui::ColorImage::filled([1066, 1], Color32::RED)).unwrap(), "small enough for an AI");
        assert_eq!(w.app.notices.iter().map(|n| &n.1).collect::<Vec<_>>(), ["AI가 게임 창의 화면을 봤습니다"]);
        assert!((0..100).all(|_| { let (cmds, said) = go(&mut w); cmds.is_empty() && said.is_empty() }), "that was all");
    }

    #[test]
    fn two_who_ask_both_get_one_and_who_waits_no_longer_gets_none() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let a = ask(&w, "a");
        let gone = ask(&w, "gone");
        go(&mut w);
        let b = ask(&w, "b");
        std::fs::remove_dir_all(gone.parent().unwrap()).unwrap();
        let (mut asked, mut said) = (Vec::new(), Vec::new());
        for _ in 0..12 {
            let (cmds, news) = go(&mut w);
            asked.push(cmds.len());
            come(cmds, [2, 2], Color32::BLUE);
            said.extend(news.into_iter().map(|m| m["id"].clone()));
        }
        assert_eq!((said, asked.iter().sum::<usize>()), (vec![json!("a"), json!("b")], 2));
        assert!(a.is_file() && b.is_file() && !gone.exists());
    }

    #[test]
    fn what_is_not_simply_the_game_being_played_is_said() {
        let tabs = json!([{"name": "t", "parts": []}]);
        let new = || {
            let mut w = Win::over::<Stage>(tabs.clone());
            let menus = json!({"stop": {"items": [{"text": "go", "do": "resume"}]}});
            std::fs::write(w.file("look.json"), json!({"view": {"unit_px": 1}, "menus": menus}).to_string()).unwrap();
            w.say(json!({"t": "look"}));
            w.app.control();
            w.app.advance(5, &|_| false);
            w
        };
        assert_eq!(shown(&mut new()), json!({"tick": 5}));
        let mut w = new();
        w.app.paused = true;
        assert_eq!(shown(&mut w), json!({"tick": 5, "paused": true}));
        let mut w = new();
        w.app.reporting = true;
        assert_eq!(shown(&mut w), json!({"tick": 5, "paused": true}));
        // the game's own pause; and a menu over the game, or the screen of the keys
        let mut w = new();
        w.app.pause_key();
        w.app.advance(1, &|_| false);
        assert_eq!(shown(&mut w), json!({"tick": 6, "paused": true}));
        let mut w = new();
        w.app.open_menu("stop");
        assert_eq!(shown(&mut w), json!({"tick": 5, "menu": "stop"}));
        w.app.remap = Some((0, false));
        assert_eq!(shown(&mut w), json!({"tick": 5, "menu": "keys"}));
        // an earlier moment is looked at
        let mut w = new();
        w.app.look(2);
        assert_eq!(shown(&mut w), json!({"tick": 2, "live_tick": 5, "paused": true}));
        // the shop fails: there is no such card. That is so whichever moment is looked at
        let mut w = Win::new(tabs);
        w.app.advance(3, &|_| false);
        w.app.play.s.dispatch(json!({"type": "sell", "slot": 9})).unwrap();
        w.app.advance(1, &|_| false);
        let m = shown(&mut w);
        assert!(m["paused"] == true && m["rules_failed"].as_str().unwrap().contains("the rules failed"), "{m}");
        w.app.look(1);
        assert_eq!(shown(&mut w), json!({"tick": 1, "live_tick": 3, "paused": true, "rules_failed": m["rules_failed"]}));
    }

    #[test]
    fn what_is_on_the_disk_and_does_not_play_is_said_as_long_as_it_is_so() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let whole = std::fs::read(w.file("level.json")).unwrap();
        let swap = json!({"t": "swap", "exe": w.file("no such rules"), "build_id": "b"});
        let (wrong, level) = (json!({"t": "build_failed", "error": "src/lib.rs:3:1: error: no"}), json!({"t": "level", "name": "level"}));
        // (the words of the window's own notice)
        let words = |w: &Win, what: &str| w.app.notices.iter().rev().map(|n| &n.1).find(|n| n.starts_with(what)).expect(what).clone();
        // rules that build again, but cannot be taken up; and a level that is cut off
        w.say(wrong.clone());
        w.say(swap.clone());
        let m = shown(&mut w);
        let rules = words(&w, "새 규칙 적용 실패");
        assert_eq!(m, json!({"tick": 0, "refused": rules}));
        std::fs::write(w.file("level.json"), &whole[..9]).unwrap();
        w.say(level.clone());
        let m = shown(&mut w);
        let cut = words(&w, "다시 시작 실패");
        assert_eq!(m, json!({"tick": 0, "refused": format!("{cut}\n{rules}")}));
        // other rules, which do not build
        w.say(wrong);
        assert_eq!(shown(&mut w), json!({"tick": 0, "refused": cut, "build_error": "src/lib.rs:3:1: error: no"}));
        // ... which play, after some that did not; and the level is whole again
        w.say(swap.clone());
        w.app.control();
        w.app.new_rules((w.app.make)().unwrap(), None).unwrap();
        assert_eq!(shown(&mut w), json!({"tick": 0, "refused": cut}));
        std::fs::write(w.file("level.json"), whole).unwrap();
        w.say(level.clone());
        assert_eq!(shown(&mut w), json!({"tick": 0}));
        // a level and rules that wait for a report somebody writes
        w.app.reporting = true;
        for (line, what) in [(level, "바뀐 레벨"), (swap, "새 규칙")] {
            w.say(line);
            let m = shown(&mut w);
            let said: Vec<&str> = m["refused"].as_str().unwrap().split('\n').collect();
            assert!(said.last().unwrap().starts_with(what) && said.iter().all(|s| s.contains("리포트")), "{m}");
        }
        w.app.reporting = false;
        assert!(!shown(&mut w)["refused"].as_str().unwrap().contains("리포트"));
    }

    #[test]
    fn an_exported_game_takes_no_picture() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        w.app.play.args.exported = true;
        ask(&w, "a");
        assert!((0..100).all(|_| { let (cmds, said) = go(&mut w); cmds.is_empty() && said.is_empty() }));
    }
}
