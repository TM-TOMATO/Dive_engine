//! The style a game's look is held to (look.json "style"), and what strays from it. The check
//! reads the data as it is: look.json's text and the draw code's operations, so it needs to know
//! neither format beyond where a colour, a line's width and a text's size are written.
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Style {
    /// the only colours ("#rrggbb"; how see-through one is drawn is free). Empty: any colour
    #[serde(default)]
    pub palette: Vec<String>,
    /// the only widths of lines and outlines the draw code may use. Empty: any
    #[serde(default)]
    pub line_widths: Vec<f64>,
    /// the only sizes of text the draw code may use. Empty: any
    #[serde(default)]
    pub text_sizes: Vec<f64>,
}

/// One thing off the style: what ("color", "line_width", "text_size"), its value, where.
pub type Stray = (String, String, String);
/// No more than this many are kept: the list is for reading.
pub const MOST: usize = 40;

/// "#rgb", "#rgba", "#rrggbb", "#rrggbbaa" -> "rrggbb" and whether it is drawn at all.
fn colour(s: &str) -> Option<(String, bool)> {
    let h = s.strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let h = h.to_ascii_lowercase();
    let wide: String = match h.len() {
        3 | 4 => h.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => h,
        _ => return None,
    };
    Some((wide[..6].to_string(), wide.len() == 6 || &wide[6..] != "00"))
}

impl Style {
    pub fn any(&self) -> bool {
        !(self.palette.is_empty() && self.line_widths.is_empty() && self.text_sizes.is_empty())
    }

    fn has(&self, c: &str) -> bool {
        self.palette.iter().any(|p| colour(p).is_some_and(|(p, _)| p == c))
    }

    /// The palette's own entries that are not colours.
    pub fn wrong(&self) -> Option<String> {
        self.palette.iter().find(|p| colour(p).is_none()).map(|p| format!("look.json: style.palette: {p:?} is not a colour (\"#rrggbb\")"))
    }

    /// Every colour written in `v` (look.json without its "style", or draw operations).
    fn colours(&self, v: &Value, place: &str, out: &mut BTreeSet<Stray>) {
        match v {
            Value::String(s) => {
                if let Some((c, seen)) = colour(s) {
                    if seen && !self.has(&c) && out.len() < MOST {
                        out.insert(("color".into(), format!("#{c}"), place.into()));
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| self.colours(x, place, out)),
            Value::Object(m) => m.iter().filter(|(k, _)| !matches!(k.as_str(), "text" | "code" | "px" | "n" | "pts"))
                .for_each(|(_, x)| self.colours(x, place, out)),
            _ => {}
        }
    }

    /// look.json's own colours (`look`: the file as JSON).
    pub fn check_look(&self, look: &Value, out: &mut BTreeSet<Stray>) {
        if self.palette.is_empty() {
            return;
        }
        for (k, v) in look.as_object().into_iter().flatten().filter(|(k, _)| *k != "style") {
            self.colours(v, &format!("look.json {k}"), out);
        }
    }

    /// The draw code's operations of one tick.
    pub fn check_ops(&self, ops: &Value, out: &mut BTreeSet<Stray>) {
        let near = |list: &[f64], x: f64| list.is_empty() || list.iter().any(|w| (w - x).abs() < 1e-6);
        for op in ops.as_array().into_iter().flatten() {
            if !self.palette.is_empty() {
                self.colours(op, crate::lang::t("그리기 코드", "draw code"), out);
            }
            if out.len() >= MOST {
                return;
            }
            if let Some(w) = op["width"].as_f64().filter(|w| !near(&self.line_widths, *w)) {
                out.insert(("line_width".into(), format!("{w}"), crate::lang::t("그리기 코드", "draw code").into()));
            }
            if let Some(s) = op["size"].as_f64().filter(|s| op["op"] == "text" && !near(&self.text_sizes, *s)) {
                out.insert(("text_size".into(), format!("{s}"), crate::lang::t("그리기 코드", "draw code").into()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_off_the_style_is_named_and_what_is_on_it_is_not() {
        let s = Style { palette: vec!["#102030".into(), "#FFF".into()], line_widths: vec![2.0], text_sizes: vec![] };
        let mut out = BTreeSet::new();
        s.check_look(&json!({"background": "#102030", "style": {"palette": ["#abcdef"]},
                             "hud": {"left": [{"color": "#ffffff80"}, {"color": "#ff0000"}, {"color": "#12345600"}]},
                             "title": "#notacolour"}), &mut out);
        assert_eq!(out.iter().cloned().collect::<Vec<_>>(), [("color".to_string(), "#ff0000".to_string(), "look.json hud".to_string())],
                   "see-through is free, fully see-through is not drawn, the style's own list is not checked");
        let mut out = BTreeSet::new();
        s.check_ops(&json!([{"op": "line", "pts": [[0, 0], [1, 1]], "c": "#fff", "width": 2.0},
                            {"op": "line", "pts": [[0, 0], [1, 1]], "c": "#00ff00", "width": 3.5},
                            {"op": "text", "x": 0, "y": 0, "text": "#ff00ff", "size": 31.0, "c": "#102030"},
                            {"op": "rect", "x": 0, "y": 0, "w": 9, "h": 9, "c": "#102030"}]), &mut out);
        assert_eq!(out.iter().map(|(a, b, _)| format!("{a} {b}")).collect::<Vec<_>>(), ["color #00ff00", "line_width 3.5"],
                   "a text's words are not colours; sizes are free when none are listed; a rect's w is not a line's width");
        assert!(Style { palette: vec!["red".into()], ..Default::default() }.wrong().is_some());
        assert!(!Style::default().any());
    }
}
