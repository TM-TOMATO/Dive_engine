//! Control lines from the launcher (rebuilt rules, look.json, levels, scripts) and restarting.

use super::tools::Again;
use super::*;

/// What the tools say when the launcher has ended.
pub(super) fn launcher_gone() -> &'static str {
    crate::lang::t("실행기가 끝났습니다: 고친 것이 반영되지 않습니다. 창을 닫고 다시 여세요", "The launcher has ended: what is changed no longer shows. Close the window and open it again")
}

/// Control lines on stdin (live mode): read on a thread, taken each frame.
pub(super) fn control_lines() -> Receiver<Value> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || lines_until_gone(std::io::stdin().lock(), &tx));
    rx
}

/// What the launcher says; and where that ends the launcher has ended, which the tools say: no chat is
/// connected any more, and no AI at work.
fn lines_until_gone(from: impl std::io::BufRead, to: &std::sync::mpsc::Sender<Value>) {
    let said = from.lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok());
    let end = [json!({"t": "link", "who": null, "fallback": null}), json!({"t": "agent", "kind": "error", "text": launcher_gone()})];
    for m in said.chain(end) {
        if to.send(m).is_err() {
            return;
        }
    }
}

impl App {
    pub(super) fn backend(&self) -> Result<Box<dyn Backend>, String> {
        match &self.live_exe {
            Some(exe) => Ok(Box::new(Remote::spawn(exe)?)),
            None => (self.make)(),
        }
    }

    /// Control lines from the launcher (live mode): rebuilt rules, look.json or level changes.
    pub(super) fn control(&mut self) {
        let mut msgs: Vec<Value> = std::mem::take(&mut self.control_held);
        match (self.far_lines(), &self.control) {
            (Some(lines), _) => msgs.extend(lines), // (the developer window: the game's window says them)
            (None, Some(rx)) => msgs.extend(rx.try_iter()),
            (None, None) => return,
        }
        let mut waits = false;
        for mut m in msgs {
            if m["at"].as_i64().is_some_and(|t| t > self.play.s.tick()) {
                self.control_held.push(m);
                continue;
            }
            // (a script's press goes by what this window shows, as a hand's does: first it shows what came of the one
            // before. And what is said after that press comes after it)
            let t = m["t"].as_str().unwrap_or("");
            waits |= matches!(t, "do_dev" | "do_choose") && self.far_unsure() || t == "choices" && self.choose_new.is_some();
            if waits && (t.starts_with("do_") || t == "choices") {
                self.control_held.push(m);
                continue;
            }
            // the tools' lines go to the developer window; what only it is told, it takes here
            if self.far_pass(&m) || (self.far_tools() && self.far_heard(&m)) {
                continue;
            }
            // an exported game takes the script lines of what a player can do, nothing else
            // (other rules, a prompt, a drawing: those are the developer's window)
            if self.play.args.exported && !matches!(m["t"].as_str(), Some("do_setting" | "do_report" | "notice")) {
                continue;
            }
            match m["t"].as_str() {
                Some("building") => {
                    self.building = true;
                    self.notice(crate::lang::t("코드 변경 감지: 빌드 중 (그동안 이전 규칙으로 계속)", "Code changed: building (the old rules keep running meanwhile)"));
                }
                Some("build_failed") => {
                    self.building = false;
                    self.rules_refused = None; // (those are no longer on the disk)
                    let err = m["error"].as_str().unwrap_or("").to_string();
                    self.notice(crate::lang::t("빌드 실패: 이전 규칙으로 계속합니다", "Build failed: the old rules keep running"));
                    for line in err.lines().take(40) {
                        self.push_log(RED, line.to_string());
                    }
                    self.build_error = Some(err);
                }
                Some("swap") => {
                    let waited = m["waited"] == true;
                    self.building &= waited;
                    // (these do build. Others may have been written while they waited, which do not)
                    let error = self.build_error.take().filter(|_| waited);
                    if self.report_open() {
                        // (they would begin the recording of the moment that is reported again. Only the last ones are wanted)
                        self.control_held.retain(|h| h["waited"] != true);
                        if !waited {
                            self.notice(crate::lang::t("새 규칙은 리포트를 마치면 적용합니다", "The new rules are applied once the report is done"));
                        }
                        m["waited"] = json!(true);
                        self.control_held.push(m);
                    } else {
                        let exe = PathBuf::from(m["exe"].as_str().unwrap_or(""));
                        match Remote::spawn(&exe).and_then(|be| self.new_rules(Box::new(be), m["build_id"].as_str())) {
                            Ok(()) => self.live_exe = Some(exe),
                            Err(e) => {
                                let words = crate::say!("새 규칙 적용 실패, 이전 규칙으로 계속: {e}", "The new rules could not be applied, the old ones keep running: {e}");
                                self.rules_refused = Some(words.clone());
                                self.notice(words);
                            }
                        }
                    }
                    self.build_error = error;
                }
                Some("look") => {
                    let error = self.look_again(&m).err();
                    // (the notice is for the person: the chat that wrote it hears of it by the launcher)
                    if self.play.args.live && !self.far_tools() {
                        self.ask_launcher(json!({"t": "look", "error": error}));
                    }
                }
                // (another level of the game than the one played: nothing to do until it is)
                Some("level") if m["name"].as_str().is_some_and(|n| n != self.play.s.level_name) => {}
                Some("level") if self.level_own() => {} // (written by a tool screen: started again then)
                // (a report is being written of the moment that is on the screen: the level begins again after it)
                Some("level") if self.report_open() => {
                    if !self.control_held.contains(&m) {
                        self.control_held.push(m);
                    }
                }
                Some("level") => {
                    if !self.restart_with(self.play.args.clone()) {
                        self.level_refused = self.last_notice.as_ref().map(|n| n.1.clone());
                    }
                }
                Some("notice") => self.notice(m["text"].as_str().unwrap_or("").to_string()),
                Some("picture") => self.picture_asked(&m),
                Some("changes") => self.review_set(&m),
                Some("hunt") => self.hunt_said(&m),
                Some("reports") => self.load_reports(),
                Some("similar") => self.alike_set(&m),
                Some("ai") => self.ai_set(m),
                // the launcher's file dialog
                Some("picked") => {
                    for f in m["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
                        self.add_file(std::path::Path::new(f));
                    }
                }
                // (scripts: the prompt's + pressed)
                Some("do_menu") => self.attach_menu_open(true),
                // (scripts: a panel beside the game's window dragged and let go)
                Some("do_panel") => self.panel_script(&m),
                Some("do_notices") => self.notices_open = true, // (a click on the line of notices)
                // (scripts: the developer window's close button and the report key that brings it
                // back; and, as a hand on its buttons: "pause", "step", "look" with "tick", "now",
                // "play", "restart", "speed" with "value")
                Some("do_dev") => match m["do"].as_str() {
                    Some("close") => self.far_close(),
                    None | Some("open") => self.dev_open = true,
                    Some(what) => self.far_press(what, &m),
                },
                Some("do_pause") => self.pause_key(),
                Some("do_tune") => self.tune_script(&m),
                Some("do_setting") => self.setting_script(&m),
                Some("do_report") => self.player_report_script(&m),
                Some("do_choose") => self.choose_new = Some(m["n"].as_u64().map(|n| n as usize)),
                Some("choices") => self.choices_new = Some(m),
                Some("direction") => self.no_direction = m["has"] == Value::Bool(false),
                // (scripts: this drawing in place of the game's own)
                Some("do_canvas") => {
                    self.play.canvas_script = Some(m["ops"].clone());
                    self.play.canvas_for = None;
                }
                // (scripts: a prompt typed and sent, with picture files dropped on the window)
                Some("do_prompt") => self.attach.script = Some(m),
                // (scripts: the buttons of the review list)
                // (scripts: open a tab of the tools, as look.json tools.open names them)
                // {"tab": "reports" | "review" | "entities" | ...} or {"name": one of the game's own tabs}
                Some("do_tab") => match (m["name"].as_str(), serde_json::from_value::<Detail>(m["tab"].clone()).ok()) {
                    (Some(name), _) => {
                        self.detail = Some(Detail::Watch);
                        self.look_tab = self.play.look.tools.made.iter().position(|t| t.name == name).unwrap_or(0);
                        // ("window": true takes it out into a window of its own, false brings it back)
                        match m["window"].as_bool() {
                            Some(true) => self.detach(name),
                            Some(false) => self.attach(name),
                            None => {}
                        }
                    }
                    (None, Some(d)) => self.open_look(d),
                    (None, None) => self.detail = None,
                },
                Some("do_tool") => self.tool_script(&m),
                Some("do_tidy") => self.tidy_do(m["id"].as_str().unwrap_or("")),
                Some("do_ai") => self.ai_do(m["do"].as_str().unwrap_or("")),
                Some("do_hunt") => self.hunt_do(m["do"].as_str().unwrap_or("start")),
                Some("do_candidate") => self.candidate_do(m["id"].as_str().unwrap_or(""), m["do"].as_str().unwrap_or("")),
                Some("do_change") => self.review_do(m["id"].as_str().unwrap_or(""), m["do"].as_str().unwrap_or("")),
                Some("link") => {
                    let who = m["who"].as_str().map(str::to_string);
                    if who.is_some() && self.link_who.is_none() {
                        self.notice(crate::lang::t("대화창 연결됨: 프롬프트가 대화창 에이전트로 갑니다", "Chat connected: prompts go to the agent in the chat"));
                    } else if who.is_none() && self.link_who.is_some() {
                        self.notice(crate::lang::t("대화창 연결 끊김", "Chat disconnected"));
                    }
                    self.link_who = who;
                    self.link_fallback = m["fallback"].as_str().map(str::to_string);
                }
                Some("attention") => {
                    self.attention = m["text"].as_str().map(|t| (m["sure"].as_bool().unwrap_or(false), t.to_string()));
                    if self.attention.is_none() {
                        self.attention_closed = None;
                    }
                }
                Some("agent") => {
                    let text = m["text"].as_str().unwrap_or("").to_string();
                    match m["kind"].as_str() {
                        Some("step") => self.ai_step(MUTED, format!("· {text}")),
                        Some("text") => self.ai_step(TEXT, text),
                        Some("done") => {
                            self.ai_busy = false;
                            self.ai_step(GREEN, if text.is_empty() { crate::lang::t("끝: 바뀐 것은 이 창에 바로 반영됩니다", "Done: what changed is already in this window").into() } else { text });
                            self.notice(crate::lang::t("AI 작업 끝", "The AI is done"));
                            self.load_reports();
                        }
                        _ => {
                            self.ai_busy = false;
                            self.ai_step(RED, text.clone());
                            self.notice(text);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// look.json is read again. Err: what is wrong with it; the look stays as it was.
    fn look_again(&mut self, m: &Value) -> Result<(), String> {
        // (scripts: "file", another look.json, as if that had been written into this one)
        if let Some(f) = m["file"].as_str() {
            self.play.args.look = Some(PathBuf::from(f));
        }
        // (the developer window reads it too: the game's window says what came of it)
        self.far.hush = self.far_tools();
        let before = self.play.look.tools.made.clone();
        let read = read_look(&self.play.args).and_then(|l| self.play.set_look(l));
        match &read {
            Ok(()) => {
                self.play.input.forget(); // (its keys are read anew: what is held now is said again)
                let bad: Vec<String> = self.tool_tab_names().into_iter().filter(|t| t.1).map(|t| t.0).collect();
                self.notice(if bad.is_empty() { crate::lang::t("look.json 적용", "look.json applied").into() } else { crate::say!("look.json 적용. 읽지 못한 부품이 있는 도구 탭: {}", "look.json applied. Tool tabs with parts that could not be read: {}", bad.join(", ")) });
                self.tools_again(&before, Again::Look);
                self.look_new = true;
                // (a level whose file changed could not begin while this one did not read: now it can)
                if self.level_refused.is_some() {
                    self.control_held.push(json!({"t": "level"}));
                }
            }
            Err(e) => self.notice(crate::say!("look.json 오류, 이전 모습 유지: {e}", "look.json error, the old look is kept: {e}")),
        }
        self.far.hush = false;
        self.far_also(m);
        read
    }

    /// The game goes on by these rules from where it is.
    pub(super) fn new_rules(&mut self, be: Box<dyn Backend>, build: Option<&str>) -> Result<(), String> {
        self.see_chosen(); // (played again by the new rules, the game may have come this far without it)
        let how = match self.play.s.swap(be)? {
            crate::session::Carried::Snapshot => crate::lang::t("상태 그대로", "state carried over"),
            crate::session::Carried::Replayed => crate::lang::t("입력을 다시 돌려 같은 순간까지 따라잡음", "inputs played again up to the same moment"),
        };
        self.drop_chosen();
        self.well_again();
        self.build_error = None;
        self.rules_refused = None;
        // (its draw code is another now: what is wrong with it is said again if still so)
        self.play.tag_errors.borrow_mut().clear();
        self.play.canvas_error = None;
        if let Some(g) = self.play.gpu.borrow_mut().as_mut() {
            g.tell_again();
        }
        if let Some(b) = build {
            self.play.args.build_id = Some(b.to_string());
        }
        self.notice(crate::say!("새 규칙 적용 (틱 {}, {how})", "New rules applied (tick {}, {how})", self.play.s.tick()));
        let tabs = self.play.look.tools.made.clone();
        self.tools_again(&tabs, Again::Rules);
        self.far.rules += 1;
        // (what the game is may have changed. One that started over in this same go is still to be told so)
        self.far.hello = Some(self.far.hello == Some(true));
        Ok(())
    }

    /// The rules had failed, and are others now or go on from a moment that is well: a game that stood for that
    /// alone runs again.
    pub(super) fn well_again(&mut self) {
        self.failed_said = None;
        if std::mem::take(&mut self.failed_run) {
            self.paused = false;
        }
    }

    /// Somebody writes a report, or its picture is still to be made: nothing begins again meanwhile.
    pub(super) fn report_open(&self) -> bool {
        self.reporting || self.out_holds()
    }

    pub(super) fn restart(&mut self) {
        self.restart_with(self.play.args.clone());
    }

    /// Start anew with these arguments (another level). False, and nothing changed, if that fails.
    pub(super) fn restart_with(&mut self, args: Args) -> bool {
        if self.far_tools() {
            self.far_do(json!({"do": "restart", "replay": args.replay, "look_at": args.look_at}));
            return true;
        }
        match self.backend().and_then(|be| Play::load(args, be)) {
            Ok(mut p) => {
                crate::trace::note(json!({"t": "level", "level": p.s.level_name, "tick": self.play.s.tick()}));
                // keep the speakers; the new look's sounds, and its music from the beginning
                if let Some(mut a) = self.play.audio.take() {
                    let dir = look_path(&p.args).parent().map(PathBuf::from).unwrap_or_default();
                    let errs = a.set_look(&p.look, &dir);
                    a.mixer.lock().unwrap().begin();
                    p.tex_errors.borrow_mut().extend(errs.into_iter().map(|e| crate::say!("소리 파일 오류: {e}", "Sound file error: {e}")));
                    p.audio = Some(a);
                }
                p.gpu = self.play.gpu.take().map(gpu::Gpu::anew).into();
                p.s.count_from(self.play.s.queue().last);
                self.level_refused = None;
                let before = std::mem::replace(&mut self.play, p).look.tools.made;
                self.far_over();
                self.game_pause = false;
                self.well_again();
                self.tools_again(&before, Again::Over);
                self.look_new = true; // its font, its style's strays, the values set in the tools
                self.moment_changed(true);
                self.reporting = false;
                self.picking = false;
                self.tl_play = false;
                if self.play.args.replay.is_some() {
                    self.look(self.play.args.look_at.unwrap_or(i64::MIN / 2));
                    self.notice(crate::say!("리포트 다시 보기: 틱 {}–{}", "Report replay: ticks {}–{}", self.play.s.tick(), self.play.s.live_tick()));
                } else {
                    self.notice(crate::lang::t("다시 시작 (레벨과 look.json을 새로 읽음)", "Restarted (level and look.json read again)"));
                }
                true
            }
            Err(e) => {
                self.notice(crate::say!("다시 시작 실패: {e}", "Restart failed: {e}"));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Win;
    use super::*;

    /// (else the window goes on as if somebody were there: a prompt sent would be at work for ever)
    #[test]
    fn a_launcher_that_has_ended_is_told_and_no_ai_is_at_work_any_more() {
        let (tx, rx) = std::sync::mpsc::channel();
        lines_until_gone(&b"{\"t\": \"link\", \"who\": \"Claude Code\"}\nno json\n"[..], &tx);
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        w.app.tools = false; // (or it passes the lines on to a developer window, which does the same with them)
        w.say(rx.recv().unwrap());
        w.frame(Vec::new());
        w.app.ai_busy = true;
        assert_eq!(w.app.link_who.as_deref(), Some("Claude Code"));
        rx.try_iter().for_each(|m| w.say(m));
        w.frame(Vec::new());
        assert_eq!((w.app.ai_busy, &w.app.link_who), (false, &None));
        assert_eq!(w.app.ai_steps.back().unwrap().1, launcher_gone());
    }

    #[test]
    fn what_is_wrong_with_a_look_is_given_back() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        let good = std::fs::read_to_string(w.file("look.json")).unwrap();
        std::fs::write(w.file("look.json"), good.replacen("\"view\"", "\"wiew\"", 1)).unwrap();
        let wrong = w.app.look_again(&json!({"t": "look"})).unwrap_err();
        assert!(wrong.contains("wiew"), "{wrong}");
        std::fs::write(w.file("look.json"), good).unwrap();
        assert_eq!(w.app.look_again(&json!({"t": "look"})), Ok(()));
    }
}
