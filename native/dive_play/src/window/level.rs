//! The level's own file changed by hand from a tool screen (dive_core::Tool::tile, shift, level, undo).
//! The game's code says what to change; the window checks that the rules can read what comes of it,
//! writes the file and starts the level again. What is painted between pressing a mouse button and
//! letting it go is one change (`ToolState::stroke`), and one step to take back.

use super::*;

/// Changes that can be taken back, at most.
const STEPS: usize = 200;

/// One change of a level's file: which, and what it held before and after.
pub(super) struct Change {
    path: PathBuf,
    before: String,
    after: String,
}

/// Is this an answer of `Game::tool_input` (or a button's command) that is about the level's file?
pub(super) fn is_level(c: &Value) -> bool {
    matches!(c["tool"].as_str(), Some("tile" | "shift" | "level" | "undo"))
}

/// Put a change behind those of the same stroke: a cell painted twice holds the last.
pub(super) fn join(stroke: &mut Vec<Value>, c: Value) {
    if stroke.last() == Some(&c) {
        return; // (a mouse that stands still on a cell asks for the same in every frame)
    }
    if c["tool"] == "tile" && stroke.iter().all(|s| s["tool"] == "tile") {
        stroke.retain(|s| s["at"] != c["at"]);
    } else if c["tool"] == "level" {
        stroke.clear(); // (the whole text: it takes the place of what was asked before)
    }
    stroke.push(c);
}

/// A level's text as it is played: without the mark that some editors put before it (`pack::read_to_string`
/// takes it off).
fn unmarked(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

impl App {
    /// What was asked of the level's file, from the developer window or from this one. `level`: the file of
    /// the level it was asked of. Err: nothing changed.
    pub(super) fn level_change(&mut self, level: &std::path::Path, edits: Vec<Value>) -> Result<(), String> {
        if self.far_tools() {
            return self.play.s.level_call(level, &edits);
        }
        if self.level_write(level, &edits)? {
            self.restart();
        }
        Ok(())
    }

    /// ... the writing alone (the game's window answers before it starts the level again). False: nothing
    /// was written, for the level is as it was asked to be already, or another one began meanwhile.
    pub(super) fn level_write(&mut self, level: &std::path::Path, edits: &[Value]) -> Result<bool, String> {
        if self.play.s.looking() {
            return Err(crate::lang::t("되감아 보는 중에는 레벨을 고칠 수 없습니다 (Esc로 지금으로)", "The level cannot be changed while looking back (Esc returns to now)").into());
        }
        if self.play.args.replay.is_some() {
            return Err(crate::lang::t("리포트를 다시 보는 중에는 레벨을 고칠 수 없습니다", "The level cannot be changed while a report is replayed").into());
        }
        // (the report is of the moment on the screen, and a changed level begins at its start)
        if self.report_open() {
            return Err(crate::lang::t("리포트를 쓰는 중에는 레벨을 고칠 수 없습니다 (보내거나 Esc로 그만둔 뒤에)", "The level cannot be changed while a report is being written (send it, or give it up with Esc)").into());
        }
        let path = self.play.args.level.clone();
        if level != path {
            // (a notice: the screen it was painted on may be gone too)
            self.notice(crate::say!("다른 레벨로 넘어가서 레벨 수정을 저장하지 않았습니다 ({})", "Another level began, so the level edit was not saved ({})", level.file_name().unwrap_or_default().to_string_lossy()));
            return Ok(false);
        }
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let undo = edits.iter().any(|e| e["tool"] == "undo");
        // (what is played was read from this file, and the file was written since: the level begins again with that
        // as soon as the launcher has seen it. A cell painted a moment before is a cell there too)
        let newer = self.play.level_read == self.play.s.level_text && edits.iter().all(|e| e["tool"] == "tile");
        let now = if undo {
            let c = self.level_was.last().ok_or(crate::lang::t("되돌릴 레벨 수정이 없습니다", "There is no level edit to take back"))?;
            if c.path != path {
                return Err(crate::say!("마지막으로 고친 것은 다른 레벨입니다: {}", "The last edit was to another level: {}", c.path.file_stem().unwrap_or_default().to_string_lossy()));
            }
            if c.after != text {
                return Err(crate::lang::t("레벨 파일이 그 뒤로 다른 곳에서 바뀌어 되돌리지 않았습니다", "The level file was changed elsewhere since, so the edit was not taken back").into());
            }
            c.before.clone()
        } else if (unmarked(&text) != self.play.s.level_text && !newer) || path.file_stem().is_none_or(|n| n.to_string_lossy() != self.play.s.level_name) {
            // (a save may be of a level whose file lies elsewhere, or from before its file was changed: what was
            // painted on is not what this file holds)
            return Err(crate::say!("지금 하는 판({})은 레벨 파일({})에 있는 것과 다릅니다. 다시 시작한 뒤에 고쳐 주세요", "What is being played ({}) is not what the level file ({}) holds: restart, then edit",
                                   self.play.s.level_name, path.file_name().unwrap_or_default().to_string_lossy()));
        } else if let Some(all) = edits.iter().rev().find(|e| e["tool"] == "level") {
            all["text"].as_str().ok_or(crate::lang::t("Tool::level에 글이 없습니다", "Tool::level carries no text"))?.to_string()
        } else {
            let name = self.play.s.level_name.clone();
            dive_core::level_text::edit(&text, &self.play.s.scene_of(&text, &name)?, edits)?
        };
        if now == text {
            return Ok(false);
        }
        // (a level the rules cannot read is never written: the window could not start it again)
        self.play.s.can_start(&now)?;
        crate::session::write_whole(&path, &now).map_err(|e| format!("{}: {e}", path.display()))?;
        self.level_wrote = Some(now.clone());
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if undo {
            self.level_was.pop();
            self.notice(crate::say!("레벨 수정을 되돌렸습니다 ({file})", "Level edit taken back ({file})"));
        } else {
            if self.level_was.len() == STEPS {
                self.level_was.remove(0);
            }
            self.level_was.push(Change { path, before: text, after: now });
            self.notice(crate::say!("레벨 파일에 저장했습니다 ({file})", "Saved to the level file ({file})"));
        }
        self.by_hand(json!({"what": if undo { "level_undo" } else { "level" }, "name": file, "path": self.play.args.level.to_string_lossy()}));
        Ok(true)
    }

    /// The launcher says that the level's file changed: is that what was written here? (The level has
    /// started again already.)
    pub(super) fn level_own(&self) -> bool {
        self.level_wrote.as_ref().is_some_and(|t| unmarked(t) == self.play.s.level_text && std::fs::read_to_string(&self.play.args.level).is_ok_and(|now| now == *t))
    }

    /// Something its maker did by hand that stays in the game: for the work log, beside what the AI did.
    pub(super) fn by_hand(&mut self, mut what: Value) {
        if self.play.args.live {
            what["t"] = json!("by_hand");
            self.ask_launcher(what);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::testing::{rect, Thing, Vals, Win};
    use super::*;
    use dive_core::{Game, TileMap, TileScene, TileSet, Tool, World};

    /// A map with one hero (P) and coins, painted on the screen "map": the left button writes the
    /// tab's "brush", the right one takes away, the middle one asks for a level without a hero.
    pub(in crate::window) struct Field;
    type W = World<Thing, Vals, TileScene>;

    impl Game for Field {
        type E = Thing;
        type G = Vals;
        type Scene = TileScene;
        const NAME: &'static str = "field";
        fn scene(text: &str, name: &str) -> Result<TileScene, String> {
            let sc = TileScene::parse(text, name, &TileSet { tiles: &[(b'.', "empty"), (b'#', "solid")], glyphs: b"Pc", edge_x: None, edge_y: None })?;
            if sc.spawns.iter().filter(|s| s.0 == b'P').count() != 1 {
                return Err("level needs exactly one P".into());
            }
            Ok(sc)
        }
        fn new_globals() -> Vals { Vals::default() }
        fn populate(_: &mut W) -> Result<(), String> { Ok(()) }
        fn describe() -> Value { json!({"config": {"tile": 16}, "commands": [], "prefabs": [], "globals": {}}) }
        fn validate(_: &W, cmd: &Value) -> Result<(), String> { Err(format!("no command {cmd}")) }
        fn command(_: &mut W, _: &Value) {}
        fn systems(_: &mut W) {}
        fn tool_draw(w: &W, t: &Tool, c: &mut dive_core::Canvas) {
            TileMap::new(&w.scene, 16, t).tiles(&w.scene, c, |k| if k == b'#' { "#ff0000" } else { "#0000ff" });
        }
        fn tool_input(w: &W, t: &Tool) -> Vec<Value> {
            let Some(m) = t.input.mouse else { return Vec::new() };
            let to = if m.left.down { t.text("brush").chars().next().unwrap_or('#') } else if m.right.down { '.' } else if m.middle.down { 'P' } else { return Vec::new() };
            TileMap::new(&w.scene, 16, t).passed(t).into_iter().map(|at| Tool::tile(at, to)).collect()
        }
    }

    const MAP: &str = "{\"name\": \"a\"}\n---\n....\nP..c\n####\n";

    pub fn tabs() -> Value {
        json!([{"name": "맵", "parts": [{"part": "select", "label": "붓", "name": "brush", "choices": ["#", "c"]}, {"part": "screen", "name": "map", "size": [80, 74]},
                                       {"part": "button", "label": "되돌리기", "command": {"tool": "undo"}}]}])
    }

    fn field() -> Win {
        field_of(MAP)
    }

    fn field_of(text: &str) -> Win {
        let mut w = Win::new(tabs());
        go(&mut w, "map.txt", text);
        w.frame(Vec::new());
        w
    }

    /// The window plays this level of the game, written into this file.
    pub fn go(w: &mut Win, name: &str, text: &str) {
        std::fs::create_dir_all(w.file(name).parent().unwrap()).unwrap();
        std::fs::write(w.file(name), text).unwrap();
        w.app.make = Box::new(|| Ok(Box::new(crate::backend::InProc::<Field>::new())));
        let args = Args { level: w.file(name), ..w.app.play.args.clone() };
        assert!(w.app.restart_with(args));
    }

    /// Where a cell of the map is on the window.
    fn cell(w: &Win, x: f32, y: f32) -> Pos2 {
        cell_on(rect(&w.part("map")["rect"]), x, y)
    }

    /// ... if this is where the screen stands. (A cell is 20 units; the words above the map 14.)
    pub fn cell_on(r: Rect, x: f32, y: f32) -> Pos2 {
        r.min + Vec2::new((x + 0.5) * 20.0, 14.0 + (y + 0.5) * 20.0) * (r.width() / 80.0)
    }

    fn file(w: &Win) -> String {
        std::fs::read_to_string(w.file("map.txt")).unwrap()
    }

    #[test]
    fn a_stroke_is_written_when_the_button_is_let_go_and_taken_back_as_one() {
        let mut w = field();
        w.ticks(5);
        let red = |w: &Win, x: f32| w.boxes().into_iter().rfind(|b| b.1 != Color32::TRANSPARENT && b.0.contains(cell(w, x, 0.0))).map(|b| b.1) == Some(Color32::from_rgb(255, 0, 0));
        w.mouse(cell(&w, 0.0, 0.0), Some(true));
        w.mouse(cell(&w, 1.0, 0.0), None);
        w.mouse(cell(&w, 2.0, 0.0), None);
        w.frame(Vec::new());
        assert_eq!((file(&w), w.app.play.s.tick()), (MAP.to_string(), 5), "still being painted");
        assert!(red(&w, 0.0) && red(&w, 2.0) && !red(&w, 3.0), "seen while it is painted");
        w.mouse(cell(&w, 2.0, 0.0), Some(false));
        assert_eq!(file(&w), MAP.replace("....", "###."));
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.tick(), 0, "the level starts again");
        assert_eq!(w.app.play.s.level_text, file(&w));
        // the launcher sees the file change: nothing more to do
        w.ticks(3);
        w.say(json!({"t": "level", "name": "map"}));
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.tick(), 3);
        // ... but a change from elsewhere starts it again
        std::fs::write(w.file("map.txt"), MAP).unwrap();
        w.say(json!({"t": "level", "name": "map"}));
        w.frame(Vec::new());
        assert_eq!((w.app.play.s.tick(), w.app.play.s.level_text.as_str()), (0, MAP));
        w.press("되돌리기");
        assert!(w.says("되돌리기")[0].contains("다른 곳에서 바뀌어"), "{:?}", w.says("되돌리기"));
        assert_eq!(file(&w), MAP);
    }

    #[test]
    fn a_level_is_not_changed_under_a_report_that_is_being_written() {
        let mut w = field();
        w.ticks(5);
        w.app.reporting = true; // (F12)
        w.frame(Vec::new());
        w.mouse(cell(&w, 0.0, 0.0), Some(true));
        w.mouse(cell(&w, 0.0, 0.0), Some(false));
        w.frame(Vec::new());
        assert_eq!((file(&w), w.app.play.s.tick(), w.app.reporting), (MAP.to_string(), 5, true), "the report is of this moment");
        assert!(w.says("map")[0].contains("리포트를 쓰는 중"), "{:?}", w.says("map"));
        w.app.reporting = false; // (sent, or given up)
        w.mouse(cell(&w, 0.0, 0.0), Some(true));
        w.mouse(cell(&w, 0.0, 0.0), Some(false));
        assert_eq!(file(&w), MAP.replace("....", "#..."));
    }

    #[test]
    fn a_stroke_is_written_though_its_screen_is_gone() {
        let mut parts = tabs()[0]["parts"].clone();
        for what in ["another name", "its if"] {
            let mut w = field();
            if what == "its if" {
                parts[1]["if"] = json!("tick < 3");
                w.write(json!([{"name": "맵", "parts": parts}]));
            }
            w.mouse(cell(&w, 0.0, 0.0), Some(true));
            let next = cell(&w, 1.0, 0.0);
            w.mouse(next, None);
            if what == "its if" {
                w.ticks(5);
                assert_eq!(w.tab["hidden"], json!(["맵/screen map"]), "it holds no more");
            } else {
                w.write(json!([{"name": "그리기", "parts": parts}]));
            }
            assert_eq!(file(&w), MAP, "{what}: still being painted");
            w.mouse(next, Some(false));
            assert_eq!(file(&w), MAP.replace("....", "##.."), "{what}");
        }
    }

    #[test]
    fn a_quick_hand_leaves_no_holes() {
        // (two rows of 100 cells, each 0.8 units wide: the hand goes over the lower one in so many frames)
        let wide = format!("P{0}\n.{0}\n", ".".repeat(99));
        for frames in [99, 20, 1, 0] {
            let mut w = field_of(&wide);
            let r = rect(&w.part("map")["rect"]);
            let at = |n: usize| r.min + Vec2::new((99.0 * n as f32 / frames.max(1) as f32 + 0.5) * 0.8, 44.4) * (r.width() / 80.0);
            if frames == 0 {
                // (it presses and is there already)
                let press = egui::Event::PointerButton { pos: at(0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
                w.frame(vec![egui::Event::PointerMoved(at(0)), press, egui::Event::PointerMoved(at(1))]);
            } else {
                w.mouse(at(0), Some(true));
            }
            (1..=frames).for_each(|n| w.mouse(at(n), None));
            w.mouse(at(frames.max(1)), Some(false));
            assert_eq!(file(&w), format!("P{}\n{}\n", ".".repeat(99), "#".repeat(100)), "in {frames} frames");
        }
    }

    #[test]
    fn only_the_level_that_is_played_is_changed() {
        let mut w = field();
        // a save of a level that lies in another folder, where the window does not look for it (a copy of this one)
        go(&mut w, "rooms/cave.txt", MAP);
        assert!(w.app.save_game("quick"));
        go(&mut w, "map.txt", MAP);
        assert!(w.app.load_game("quick"));
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.level_name, "cave");
        w.click(cell(&w, 1.0, 1.0));
        assert!(w.says("map")[0].contains("지금 하는 판(cave)은 레벨 파일(map.txt)에 있는 것과 다릅니다. 다시 시작한 뒤에"), "{:?}", w.says("map"));
        assert_eq!((file(&w).as_str(), std::fs::read_to_string(w.file("rooms/cave.txt")).unwrap().as_str(), w.app.play.s.level_name.as_str()), (MAP, MAP, "cave"));
        // (as it says: started again it is the level of the file)
        w.app.restart();
        assert!(w.app.save_game("quick"));
        w.frame(Vec::new());
        w.click(cell(&w, 1.0, 1.0));
        let first = MAP.replace("P..c", "P#.c");
        assert_eq!(file(&w), first);
        // a save of the level as it was before that
        assert!(w.app.load_game("quick"));
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.level_text, MAP);
        w.click(cell(&w, 2.0, 1.0));
        assert!(w.says("map")[0].contains("지금 하는 판(map)은 레벨 파일(map.txt)에"), "{:?}", w.says("map"));
        assert!(w.app.level_change(&w.file("map.txt"), vec![Tool::level(MAP.replace("...", "cc."))]).is_err(), "a whole text made of the old one");
        assert_eq!(file(&w), first);
        w.press("되돌리기"); // (that is of the file, whatever is played)
        assert_eq!((file(&w), w.app.play.s.level_text.as_str()), (MAP.to_string(), MAP));
    }

    /// (the launcher looks at the files every 0.4 s, and not while it builds rules)
    #[test]
    fn a_stroke_goes_into_what_somebody_else_wrote_meanwhile() {
        let mut w = field();
        let theirs = MAP.replace("P..c", "Pc.c");
        w.mouse(cell(&w, 0.0, 0.0), Some(true));
        std::fs::write(w.file("map.txt"), &theirs).unwrap();
        w.mouse(cell(&w, 1.0, 0.0), None);
        w.mouse(cell(&w, 1.0, 0.0), Some(false));
        let both = theirs.replace("....", "##..");
        assert_eq!((file(&w), w.app.play.s.level_text.as_str()), (both.clone(), both.as_str()), "{:?}", w.says("map"));
        // now the launcher has seen it: nothing more to do
        w.ticks(3);
        w.say(json!({"t": "level", "name": "map"}));
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.tick(), 3);
        w.press("되돌리기");
        assert_eq!(file(&w), theirs);
        // (what was made of the whole level as it was does not fit the new one)
        std::fs::write(w.file("map.txt"), MAP).unwrap();
        for e in [Tool::shift((0, 1), (1, 1)), Tool::level(theirs.replace('c', "."))] {
            assert!(w.app.level_change(&w.file("map.txt"), vec![e]).is_err());
        }
        assert_eq!(file(&w), MAP);
    }

    /// Somebody's own work is in the file, written in whatever way: tried on many levels, each of its own seed.
    #[test]
    fn only_the_cell_changes_in_any_level_and_an_undo_gives_every_byte_back() {
        /// The map as it is played, the things in it too.
        fn cells(text: &str) -> Vec<Vec<char>> {
            let sc = Field::scene(text, "map").unwrap();
            let mut all: Vec<Vec<char>> = sc.rows.iter().map(|r| r.iter().map(|c| *c as char).collect()).collect();
            sc.spawns.iter().for_each(|s| all[s.2 as usize][s.1 as usize] = s.0 as char);
            all
        }
        let mut w = field();
        let level = w.file("map.txt");
        for seed in 0..120 {
            let mut r = dive_core::Pcg32::new(seed);
            let mut any = |all: &[&'static str]| all[r.below(all.len() as i64) as usize];
            // (a row may be short or blank, and every line has an end of its own)
            let mut rows = [(); 4].map(|_| any(&["", " ", "\t ", "#", "c.", "#..c", ".##.c"]));
            rows[any(&["0", "1", "2", "3"]).parse::<usize>().unwrap()] = "#P";
            let text = [any(&["", "\u{feff}"]), any(&["", "---\n", "{\"name\": \"a\"}\n---\n", "{\n \"b\": 1\n}\n--- \n"]), any(&["", "\n", " \n\n"]), &rows.join("\n"), any(&["", "\n", "\n\n"])].concat();
            let text: String = text.split_inclusive('\n').map(|l| l.replace('\n', any(&["\n", "\r\n"]))).collect();
            std::fs::write(&level, &text).unwrap();
            w.app.restart();
            let mut want = cells(&text);
            let (x, y) = (r.below(want[0].len() as i64), r.below(want.len() as i64));
            let to = ['#', 'c', '.'][r.below(3) as usize];
            let what = format!("{seed}: {to} at {x}, {y} of {text:?}");
            let was = std::mem::replace(&mut want[y as usize][x as usize], to);
            if was == 'P' {
                continue; // (no level any more)
            }
            w.app.level_change(&level, vec![Tool::tile((x, y), to)]).expect(&what);
            let now = file(&w);
            assert_eq!(cells(&now), want, "{what}: {now:?}");
            let (a, b): (Vec<&str>, Vec<&str>) = (text.split('\n').collect(), now.split('\n').collect());
            let other: Vec<_> = a.iter().zip(&b).filter(|(a, b)| a != b).collect();
            assert!(a.len() == b.len() && other.len() == (was != to) as usize && other.iter().all(|(a, b)| a.ends_with('\r') == b.ends_with('\r')), "{what}: another line is another: {now:?}");
            if was != to {
                assert!(w.app.level_own(), "{what}: its own write is not known");
                w.app.level_change(&level, vec![Tool::undo()]).expect(&what);
            }
            assert_eq!(file(&w), text, "{what}: taken back");
        }
    }

    /// (a level that begins reads look.json too, and an AI may be in the middle of that one)
    #[test]
    fn what_was_painted_while_look_json_did_not_read_is_played_once_it_does() {
        let mut w = field();
        std::fs::write(w.file("look.json"), "{\"view\": ").unwrap();
        w.say(json!({"t": "look"}));
        w.frame(Vec::new());
        w.click(cell(&w, 0.0, 0.0));
        w.say(json!({"t": "level", "name": "map"})); // (the launcher has seen the file)
        w.frame(Vec::new());
        let first = MAP.replace("....", "#...");
        assert_eq!((file(&w).as_str(), w.app.play.s.level_text.as_str()), (first.as_str(), MAP));
        w.write(tabs());
        w.frame(Vec::new());
        assert_eq!(w.app.play.s.level_text, first);
        w.click(cell(&w, 1.0, 0.0));
        assert_eq!(file(&w), MAP.replace("....", "##.."), "{:?}", w.says("map"));
    }

    #[test]
    fn a_change_is_taken_back_step_by_step() {
        let mut w = field();
        let first = MAP.replace("....", "#...");
        w.click(cell(&w, 0.0, 0.0));
        assert_eq!(file(&w), first);
        w.click(cell(&w, 3.0, 0.0));
        assert_eq!(file(&w), MAP.replace("....", "#..#"));
        w.press("되돌리기");
        assert_eq!(file(&w), first);
        w.press("되돌리기");
        assert_eq!((file(&w), w.app.play.s.level_text.clone()), (MAP.to_string(), MAP.to_string()));
        w.press("되돌리기");
        assert!(w.says("되돌리기")[0].contains("되돌릴 레벨 수정이 없습니다"), "{:?}", w.says("되돌리기"));
    }

    #[test]
    fn a_level_the_rules_cannot_start_is_not_written() {
        let mut w = field();
        w.ticks(4);
        w.click(cell(&w, 0.0, 1.0)); // (the hero is painted over)
        assert!(w.says("map").iter().any(|s| s.contains("exactly one P")), "{:?}", w.says("map"));
        assert_eq!((file(&w), w.app.play.s.tick()), (MAP.to_string(), 4));
        w.click(cell(&w, 0.0, 2.0)); // (a wall already: nothing to write, no word, and the play goes on)
        assert_eq!((w.says("map").len(), file(&w), w.app.play.s.tick()), (0, MAP.to_string(), 4));
        w.click(cell(&w, 1.0, 0.0));
        assert!(w.says("map").is_empty(), "{:?}", w.says("map"));
        assert_eq!(file(&w), MAP.replace("....", ".#.."));
    }

    #[test]
    fn a_script_paints_too() {
        let mut w = field();
        w.app.tool_script(&json!({"tab": "맵", "part": "붓", "value": "c"}));
        w.app.tool_script(&json!({"tab": "맵", "part": "map", "click": [30, 24]}));
        assert_eq!(file(&w), MAP.replace("....", ".c.."));
        w.app.tool_script(&json!({"tab": "맵", "part": "되돌리기"}));
        assert_eq!(file(&w), MAP);
    }

    #[test]
    fn a_cell_painted_twice_in_a_stroke_holds_the_last() {
        let mut s = Vec::new();
        for (x, to) in [(0, '#'), (0, '#'), (1, '#'), (0, 'c')] {
            join(&mut s, Tool::tile((x, 0), to));
        }
        assert_eq!(s, [Tool::tile((1, 0), '#'), Tool::tile((0, 0), 'c')]);
        join(&mut s, Tool::shift((0, 0), (1, 0)));
        join(&mut s, Tool::tile((0, 0), '#')); // (after a move the order counts)
        assert_eq!(s.len(), 4);
        for text in ["a", "b", "b"] {
            join(&mut s, Tool::level(text));
        }
        assert_eq!(s, [Tool::level("b")], "a whole text takes the place of all before it");
    }
}
