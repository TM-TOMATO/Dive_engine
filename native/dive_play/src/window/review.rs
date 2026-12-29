//! The review queue in the developer window (M4-3): what each request to the AI changed, to keep or to
//! undo. The launcher keeps the queue (dive/review.py) and does the deciding; this lists what it
//! sends ({"t": "changes"}) and asks ({"t": "change", "id", "do": "accept" | "revert"}).

use super::*;

pub(super) struct ChangedFile {
    path: String,
    kind: String,
    added: i64,
    removed: i64,
    text: bool,
}

pub(super) struct Change {
    pub id: String,
    at: String,
    by: String,
    request: String,
    report: String,
    files: Vec<ChangedFile>,
    diff: Vec<String>,
    /// what a second reader said (dive/caution.py), once it looked: flagged or not, why, and whether
    /// the change was too long for it to read whole
    caution: Option<(bool, Vec<String>, bool)>,
}

#[derive(Default)]
pub(super) struct Review {
    pub items: Vec<Change>,
    /// the change whose lines are shown
    open: Option<String>,
    /// "되돌리기" was pressed once on this change: the next press does it
    armed: Option<String>,
}

fn text_of(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

impl App {
    /// The launcher's list of pending changes.
    pub(super) fn review_set(&mut self, m: &Value) {
        let items: Vec<Change> = m["items"].as_array().map(|a| a.iter().map(|c| Change {
            id: text_of(&c["id"]),
            at: text_of(&c["at"]),
            by: text_of(&c["by"]),
            request: text_of(&c["request"]),
            report: text_of(&c["report"]),
            files: c["files"].as_array().map(|f| f.iter().map(|f| ChangedFile {
                path: text_of(&f["path"]),
                kind: text_of(&f["kind"]),
                added: f["added"].as_i64().unwrap_or(0),
                removed: f["removed"].as_i64().unwrap_or(0),
                text: f["text"].as_bool().unwrap_or(true),
            }).collect()).unwrap_or_default(),
            diff: c["diff"].as_array().map(|d| d.iter().map(text_of).collect()).unwrap_or_default(),
            caution: c["caution"].as_object().map(|o| (o.get("flag").and_then(Value::as_bool).unwrap_or(false),
                o.get("reasons").and_then(Value::as_array).map(|a| a.iter().map(text_of).collect()).unwrap_or_default(),
                o.get("part").and_then(Value::as_bool).unwrap_or(false))),
        }).collect()).unwrap_or_default();
        // a second reader's "look here" is said once, when it arrives
        let flagged: Vec<String> = items.iter().filter(|c| matches!(c.caution, Some((true, _, _)))
            && self.review.items.iter().any(|o| o.id == c.id && o.caution.is_none())).map(|c| c.id.clone()).collect();
        for id in flagged {
            self.ai_step(AMBER, crate::say!("{id}: 다시 읽은 AI가 주의할 점을 적었습니다 (\"AI가 바꾼 것\")", "{id}: the AI that read it again noted things to watch (\"Changed by the AI\")"));
        }
        let r = &mut self.review;
        r.open = r.open.take().filter(|id| items.iter().any(|c| &c.id == id));
        r.armed = None;
        r.items = items;
        if let Some(id) = m["new"].as_str() {
            // a request just changed files: show it where it can be kept or undone
            let n = self.review.items.iter().find(|c| c.id == id).map_or(0, |c| c.files.len());
            self.ai_step(BLUE, crate::say!("바뀐 파일 {n}개 ({id}): 위의 \"AI가 바꾼 것\"에서 받거나 되돌릴 수 있습니다", "{n} file(s) changed ({id}): keep or undo under \"Changed by the AI\" above"));
            self.detail = Some(Detail::Review);
            self.review.open = Some(id.to_string());
        }
    }

    /// Accept or revert one change (the launcher does it and sends the list again; it refuses while an AI is
    /// at work, and only it knows that: a prompt may still wait for a chat).
    pub(super) fn review_do(&mut self, id: &str, what: &str) {
        self.review.armed = None;
        self.ask_launcher(serde_json::json!({"t": "change", "id": id, "do": what}));
    }

    pub(super) fn review_list(&mut self, ui: &mut egui::Ui) {
        let (mut act, mut replay, mut toggle, mut arm) = (None, None, None, None);
        egui::ScrollArea::vertical().id_salt("review").auto_shrink([false, false]).show(ui, |ui| {
            if self.review.items.is_empty() {
                ui.label(egui::RichText::new(crate::lang::t("정할 것이 없습니다. AI에게 보낸 요청이 파일을 바꾸면 여기에 쌓이고, \
                    받거나 요청 전으로 되돌릴 수 있습니다", "Nothing to decide. When a request sent to the AI changes files they are listed here, \
                    to keep or to put back as before the request")).color(FAINT));
                return;
            }
            // newest first
            for c in self.review.items.iter().rev() {
                let open = self.review.open.as_deref() == Some(&c.id);
                let armed = self.review.armed.as_deref() == Some(&c.id);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&c.id).monospace().color(TEXT));
                    ui.label(egui::RichText::new(&c.at).color(FAINT).size(11.0));
                    ui.label(egui::RichText::new(&c.by).color(FAINT).size(11.0));
                });
                ui.label(egui::RichText::new(&c.request).color(MUTED).size(12.0));
                match &c.caution {
                    Some((true, why, part)) => {
                        ui.label(egui::RichText::new(crate::lang::t("주의: 바꾼 AI와 다른 AI가 다시 읽고 적은 것입니다. 틀릴 수 있습니다", "Caution: written by another AI than the one that made the change, after reading it again. It can be wrong")).color(AMBER).size(12.0));
                        for w in why {
                            ui.label(egui::RichText::new(format!("· {w}")).color(TEXT).size(12.0));
                        }
                        if *part {
                            ui.label(egui::RichText::new(crate::lang::t("변경이 길어 앞부분만 읽었습니다", "The change is long: only its beginning was read")).color(FAINT).size(11.0));
                        }
                    }
                    Some((false, _, part)) => {
                        let said = if *part { crate::lang::t("다른 AI가 다시 읽음 (변경이 길어 앞부분만): 읽은 데서는 눈에 띄는 것 없음", "Read again by another AI (the change is long: its beginning only): nothing stood out in what was read") } else { crate::lang::t("다른 AI가 다시 읽음: 눈에 띄는 것 없음", "Read again by another AI: nothing stood out") };
                        ui.label(egui::RichText::new(said).color(FAINT).size(11.0));
                    }
                    None => {}
                }
                for f in &c.files {
                    let name = f.path.rsplit('/').next().unwrap_or(&f.path);
                    let what = match (f.kind.as_str(), f.text) {
                        ("added", _) => crate::lang::t("새 파일", "new file").to_string(),
                        ("removed", _) => crate::lang::t("지움", "removed").to_string(),
                        (_, false) => crate::lang::t("바뀜", "changed").to_string(),
                        _ => format!("+{} −{}", f.added, f.removed),
                    };
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(name).monospace().size(12.0).color(TEXT)).on_hover_text(&f.path);
                        ui.label(egui::RichText::new(what).size(12.0).color(match f.kind.as_str() {
                            "added" => GREEN,
                            "removed" => RED,
                            _ => AMBER,
                        }));
                    });
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let b = |t: &str, c: Color32| egui::Button::new(egui::RichText::new(t).size(12.0).color(c)).min_size(Vec2::new(0.0, 20.0));
                    if ui.add(b(crate::lang::t("받기", "Keep"), GREEN)).on_hover_text(crate::lang::t("이대로 둡니다", "Leaves it as it is")).clicked() {
                        act = Some((c.id.clone(), "accept"));
                    }
                    let r = ui.add(b(if armed { crate::lang::t("한 번 더: 되돌림", "Once more: undo") } else { crate::lang::t("되돌리기", "Undo") }, RED))
                        .on_hover_text(crate::lang::t("이 요청이 바꾼 파일을 요청 전으로 돌려놓습니다. 게임 창에 바로 반영됩니다", "Puts the files this request changed back as they were before it. The game window follows right away"));
                    if r.clicked() {
                        if armed {
                            act = Some((c.id.clone(), "revert"));
                        } else {
                            arm = Some(c.id.clone());
                        }
                    }
                    if ui.add(b(if open { crate::lang::t("변경 접기", "Hide changes") } else { crate::lang::t("변경 보기", "Show changes") }, MUTED)).clicked() {
                        toggle = Some(c.id.clone());
                    }
                    if !c.report.is_empty() && self.reports.iter().any(|r| r.id == c.report)
                        && ui.add(b("▶", MUTED)).on_hover_text(crate::say!("요청한 순간의 리포트 {}를 지금 규칙으로 다시 봄 \
                            (기록과 달라지는 틱에 빨간 표시)", "Replay report {} of the moment of the request under the rules as they are now \
                            (a red mark where it departs from the recording)", c.report)).clicked()
                    {
                        replay = Some(c.report.clone());
                    }
                });
                if open {
                    ui.add_space(2.0);
                    for line in &c.diff {
                        let col = match line.as_bytes().first() {
                            Some(b'+') => GREEN,
                            Some(b'-') if !line.starts_with("---") => RED,
                            Some(b'@') => BLUE,
                            Some(b'-') => TEXT,
                            _ => FAINT,
                        };
                        ui.add(egui::Label::new(egui::RichText::new(line).monospace().size(11.0).color(col)).wrap_mode(egui::TextWrapMode::Extend));
                    }
                }
                ui.add_space(4.0);
                ui.separator();
            }
        });
        if let Some(id) = toggle {
            self.review.open = if self.review.open.as_deref() == Some(&id) { None } else { Some(id) };
        }
        if let Some(id) = arm {
            self.review.armed = Some(id);
        }
        if let Some((id, what)) = act {
            self.review_do(&id, what);
        }
        if let Some(rid) = replay {
            if let Some(p) = self.reports.iter().find(|r| r.id == rid).map(|r| r.path.clone()) {
                let args = Args { replay: Some(p), look_at: None, ..self.play.args.clone() };
                self.restart_with(args);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Win;
    use serde_json::json;

    #[test]
    fn a_change_is_decided_on_while_a_prompt_still_waits_for_a_chat() {
        let mut w = Win::new(json!([{"name": "t", "parts": []}]));
        (w.app.ai_busy, w.app.review.armed) = (true, Some("c001".into()));
        w.app.review_do("c001", "revert");
        assert_eq!((&w.app.review.armed, w.app.notices.len()), (&None, 0), "asked of the launcher, which knows whether an AI is at work");
    }

    #[test]
    fn the_talk_calls_the_list_of_changes_what_stands_over_that_list() {
        for korean in [false, true] {
            crate::lang::set(korean);
            let mut w = Win::new(json!([{"name": "t", "parts": []}]));
            let mut change = json!({"id": "c001", "files": [{"path": "games/shop/look.json", "kind": "changed"}]});
            w.app.review_set(&json!({"items": [change], "new": "c001"}));
            change["caution"] = json!({"flag": true, "reasons": ["the price is gone"]});
            w.app.review_set(&json!({"items": [change]}));
            w.whole = true;
            w.frame(Vec::new());
            assert_eq!(w.app.ai_steps.len(), 2, "the change, and that it was read again");
            for (_, said) in &w.app.ai_steps {
                let list = format!("{} 1", said.split('"').nth(1).unwrap());
                assert!(w.words().iter().any(|t| t.0 == list), "{said}: there is no {list:?} in {:?}", w.words().iter().map(|t| &t.0).collect::<Vec<_>>());
            }
        }
    }
}
