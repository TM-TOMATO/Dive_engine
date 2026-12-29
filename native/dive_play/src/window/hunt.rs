//! The automatic hunt in the developer tools (M6-1, dive/hunt.py): starting it, how it goes, and
//! what it found. The launcher runs the hunt and keeps the candidates (<home>/candidates/); this
//! asks ({"t": "hunt", "do": "start" | "stop"}, {"t": "candidate", "id", "do": "promote" |
//! "dismiss"}), shows what the launcher says ({"t": "hunt", "state", "text"}) and reads the
//! candidates anew when told ({"t": "reports"}). A candidate is a report: ▶ plays it on the
//! timeline like one.
//!
//! Also the look-alikes (M6-2, dive/similar.py): the launcher says which reports and candidates may
//! be about the same thing ({"t": "similar", "of": {id: [{"id", "why": [..]}]}}); a line under
//! each says so. A hint: nothing is closed or merged on it.
//!
//! And the engine's own AI calls (M6-3, dive/ai.py): off until the user turns them on here; the
//! launcher says what today's came to ({"t": "ai", "enabled", "claude", "calls", "limit", "tokens",
//! "agent_runs", "agent_tokens"}) and is asked {"t": "ai", "do": "on" | "off"}. With them on, a new
//! report is tidied by itself (M6-4, dive/tidy.py); an older one on its "정리" button ({"t": "tidy", "id"}).

use super::*;

#[derive(Default)]
pub(super) struct Hunt {
    running: bool,
    /// the last thing said about it
    said: String,
    candidates: Vec<Report>,
    /// report or candidate id -> the line that names its look-alikes
    alike: std::collections::HashMap<String, String>,
    /// what the launcher last said of the engine's AI calls
    ai: Option<Value>,
}

fn tokens(n: i64) -> String {
    if n >= 1000 { format!("{}k", (n + 500) / 1000) } else { n.to_string() }
}

/// The line about the engine's own AI calls, and whether they are on.
pub(super) fn ai_line(m: &Value) -> (String, bool) {
    let on = m["enabled"] == Value::Bool(true);
    let n = |k: &str| m[k].as_i64().unwrap_or(0);
    let mut s = if m["claude"] == Value::Bool(false) {
        crate::lang::t("AI 도움: claude 명령이 없어 쓸 수 없음", "AI help: not available (no claude command)").to_string()
    } else if on {
        crate::say!("AI 도움 켜짐 · 오늘 {}/{}회 · 토큰 {}", "AI help on · today {}/{} calls · {} tokens", n("calls"), n("limit"), tokens(n("tokens")))
    } else {
        crate::lang::t("AI 도움 꺼짐", "AI help off").to_string()
    };
    if n("agent_runs") > 0 {
        s += &crate::say!(" · 프롬프트 자동 실행 {}회, 토큰 {}", " · prompt runs {}, {} tokens", n("agent_runs"), tokens(n("agent_tokens")));
    }
    (s, on)
}

/// "r002 (같은 레벨, 신고문이 비슷함) · h001 (…)" for each id the launcher named look-alikes for.
pub(super) fn alike_lines(m: &Value) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for (id, row) in m["of"].as_object().into_iter().flatten() {
        let parts: Vec<String> = row.as_array().into_iter().flatten().filter_map(|x| {
            let why: Vec<&str> = x["why"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).collect();
            x["id"].as_str().map(|other| if why.is_empty() { other.to_string() } else { format!("{other} ({})", why.join(", ")) })
        }).collect();
        if !parts.is_empty() {
            out.insert(id.clone(), parts.join(" · "));
        }
    }
    out
}

impl App {
    /// The candidates of this game still to be decided, newest first.
    pub(super) fn load_candidates(&mut self) {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.play.args.home.join("candidates")) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_none_or(|x| x != "json") {
                    continue;
                }
                let v: Value = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
                if v["status"] == "candidate" && v["game"].as_str() == Some(self.play.s.game.as_str()) {
                    out.push(Report {
                        path: p,
                        id: v["id"].as_str().unwrap_or("?").to_string(),
                        tick: v["candidate"]["tick"].as_i64().unwrap_or(0),
                        comment: format!("{}  {}", v["candidate"]["rule"].as_str().unwrap_or(""), v["candidate"]["detail"].as_str().unwrap_or("")),
                        tidy: None,
                        can_tidy: false,
                    });
                }
            }
        }
        out.sort_by(|a, b| b.id.cmp(&a.id));
        self.hunt.candidates = out;
    }

    /// How many candidates wait to be decided.
    pub(super) fn hunt_waiting(&self) -> usize {
        self.hunt.candidates.len()
    }

    pub(super) fn hunt_do(&mut self, what: &str) {
        if !self.play.args.live && self.play.args.control.is_none() {
            return self.notice(crate::lang::t("자동 버그 찾기는 실행기(dive.play)로 연 창에서 됩니다", "Bug hunting works in a window opened by the launcher (dive play)"));
        }
        if what == "start" {
            self.hunt.running = true;
            self.hunt.said = crate::lang::t("시작하는 중…", "starting…").into();
        }
        self.ask_launcher(json!({"t": "hunt", "do": what}));
    }

    /// (the launcher does it and says {"t": "reports"})
    pub(super) fn candidate_do(&mut self, id: &str, what: &str) {
        if !self.hunt.candidates.iter().any(|c| c.id == id) {
            return self.notice(crate::say!("{id}: 정할 후보가 아닙니다", "{id}: not a candidate to decide on"));
        }
        self.ask_launcher(json!({"t": "candidate", "id": id, "do": what}));
    }

    pub(super) fn hunt_said(&mut self, m: &Value) {
        self.hunt.running = m["state"] == "running";
        self.hunt.said = m["text"].as_str().unwrap_or("").to_string();
        if !self.hunt.running {
            self.load_candidates();
            if !self.hunt.candidates.is_empty() {
                self.detail = Some(Detail::Reports); // where they can be looked at and decided
            }
            self.notice(crate::say!("자동 버그 찾기: {}", "Bug hunt: {}", self.hunt.said));
        }
    }

    pub(super) fn alike_set(&mut self, m: &Value) {
        self.hunt.alike = alike_lines(m);
    }

    /// The line under a report or candidate that has look-alikes.
    pub(super) fn alike_row(&self, ui: &mut egui::Ui, id: &str) {
        if let Some(line) = self.hunt.alike.get(id) {
            ui.label(egui::RichText::new(crate::say!("비슷함: {line}", "Similar: {line}")).color(FAINT).size(11.0))
                .on_hover_text(crate::lang::t("같은 버그일 수도 있다는 참고 표시입니다. 판정식 위반, 신고문, 직전에 일어난 일, 레벨이 겹치는 정도로 고릅니다", "A hint that these may be the same bug. Chosen by how much the broken check, the report\'s words, what happened just before and the level overlap"));
        }
    }

    pub(super) fn ai_set(&mut self, m: Value) {
        self.hunt.ai = Some(m);
    }

    pub(super) fn ai_do(&mut self, what: &str) {
        self.ask_launcher(json!({"t": "ai", "do": what}));
    }

    /// The engine's AI calls are on (and there is a `claude` to call).
    pub(super) fn ai_on(&self) -> bool {
        self.hunt.ai.as_ref().is_some_and(|m| m["enabled"] == Value::Bool(true) && m["claude"] != Value::Bool(false))
    }

    /// Ask for a report to be tidied (dive/tidy.py; the launcher does it and says {"t": "reports"}).
    pub(super) fn tidy_do(&mut self, id: &str) {
        self.ask_launcher(json!({"t": "tidy", "id": id}));
    }

    /// The foot of the report list: the engine's own AI calls, on or off, and today's use.
    pub(super) fn ai_row(&mut self, ui: &mut egui::Ui) {
        let Some(m) = self.hunt.ai.clone() else { return };
        let (line, on) = ai_line(&m);
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(line).size(11.0).color(if on { MUTED } else { FAINT })).on_hover_text(
                crate::lang::t("엔진이 스스로 하는 작은 AI 호출입니다(리포트 정리, 자동 버그 찾기의 판정). 켜기 전에는 하나도 부르지 않습니다. \
                 구독의 사용량을 쓰고, 하루 한도가 있습니다. 프롬프트로 보낸 요청은 한도와 따로 셉니다", "Small AI calls the engine makes by itself (tidying reports, judging what the bug hunt finds). None is made until this is on. \
                 They use your subscription and have a daily limit. Requests sent from the prompt are counted apart"));
            if m["claude"] != Value::Bool(false)
                && ui.add(egui::Button::new(egui::RichText::new(if on { crate::lang::t("끄기", "Turn off") } else { crate::lang::t("켜기", "Turn on") }).size(11.0))).clicked()
            {
                act = Some(if on { "off" } else { "on" });
            }
        });
        if let Some(a) = act {
            self.ai_do(a);
        }
    }

    /// The top of the report list: the hunt's button, how it goes, the candidates.
    pub(super) fn hunt_rows(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let (mut open, mut act) = (None, None);
        ui.horizontal_wrapped(|ui| {
            let label = if self.hunt.running { crate::lang::t("■ 버그 찾기 멈춤", "■ Stop the hunt") } else { crate::lang::t("자동 버그 찾기", "Hunt for bugs") };
            if ui.add(egui::Button::new(egui::RichText::new(label).size(12.0)))
                .on_hover_text(crate::lang::t("엔진이 혼자 무작위로 여러 판을 플레이해 보고, 게임이 죽거나 멈추거나 판정식을 어기는 판을 찾습니다. 찾은 것은 아래에 후보로 쌓입니다", "The engine plays many rounds at random by itself and looks for rounds where the game crashes, hangs or breaks a check. What it finds is listed below as candidates")).clicked()
            {
                act = Some((String::new(), if self.hunt.running { "stop" } else { "start" }));
            }
            ui.label(egui::RichText::new(&self.hunt.said).size(12.0).color(if self.hunt.running { AMBER } else { FAINT }));
        });
        ui.add_space(4.0);
        for c in &self.hunt.candidates {
            ui.horizontal_wrapped(|ui| {
                if ui.add(egui::Button::new(egui::RichText::new("▶").size(11.0)).min_size(Vec2::new(22.0, 18.0)))
                    .on_hover_text(crate::lang::t("이 후보를 타임라인에서 다시 봄", "Replay this candidate on the timeline")).clicked()
                {
                    open = Some(c.path.clone());
                }
                ui.label(egui::RichText::new(&c.id).monospace().color(AMBER));
                ui.label(egui::RichText::new(crate::say!("틱 {}", "tick {}", c.tick)).color(FAINT));
                if ui.add(egui::Button::new(egui::RichText::new(crate::lang::t("리포트로", "To report")).size(11.0))).on_hover_text(crate::lang::t("버그가 맞음: 리포트로 올림", "It is a bug: file it as a report")).clicked() {
                    act = Some((c.id.clone(), "promote"));
                }
                if ui.add(egui::Button::new(egui::RichText::new(crate::lang::t("버림", "Drop")).size(11.0))).on_hover_text(crate::lang::t("버그가 아님: 같은 것을 다시 올리지 않음", "Not a bug: do not bring the same one up again")).clicked() {
                    act = Some((c.id.clone(), "dismiss"));
                }
            });
            ui.label(egui::RichText::new(&c.comment).color(MUTED).size(12.0));
            self.alike_row(ui, &c.id);
            ui.add_space(4.0);
        }
        if !self.hunt.candidates.is_empty() {
            ui.separator();
        }
        match act {
            Some((id, what)) if id.is_empty() => self.hunt_do(what),
            Some((id, what)) => self.candidate_do(&id, what),
            None => {}
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_alikes_become_one_line_per_report() {
        let m = json!({"t": "similar", "of": {
            "r003": [{"id": "r001", "why": ["같은 판정식 위반: no_duplicate_coin_pickup", "같은 레벨"]}, {"id": "h002", "why": []}],
            "r001": [{"id": "r003", "why": ["같은 레벨"]}],
            "r009": []}});
        let l = alike_lines(&m);
        assert_eq!(l["r003"], "r001 (같은 판정식 위반: no_duplicate_coin_pickup, 같은 레벨) · h002");
        assert_eq!(l["r001"], "r003 (같은 레벨)");
        assert!(!l.contains_key("r009") && alike_lines(&json!({"t": "similar"})).is_empty());
    }

    #[test]
    fn the_ai_line_says_what_is_on_and_what_today_came_to() {
        let off = json!({"t": "ai", "enabled": false, "claude": true, "calls": 0, "limit": 60, "tokens": 0, "agent_runs": 0, "agent_tokens": 0});
        assert_eq!(ai_line(&off), ("AI 도움 꺼짐".to_string(), false));
        let on = json!({"t": "ai", "enabled": true, "claude": true, "calls": 3, "limit": 60, "tokens": 41800, "agent_runs": 2, "agent_tokens": 950});
        assert_eq!(ai_line(&on), ("AI 도움 켜짐 · 오늘 3/60회 · 토큰 42k · 프롬프트 자동 실행 2회, 토큰 950".to_string(), true));
        assert!(ai_line(&json!({"enabled": true, "claude": false})).0.contains("claude 명령이 없어"));
    }
}
