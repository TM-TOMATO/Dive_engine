//! The small language look.json uses to bind what is drawn to the game's state (display only).
//!
//!   path        a value: `hp` (the entity's field; if it has none, a global), `g.score` (a global),
//!               `count.enemy` (living entities of a kind), `tick` (the game's, `g.tick`, unless the
//!               entity or the event has its own); `a.b` walks into objects, `a.3` into lists (the
//!               first is 0), and `a.len` is how many a list holds
//!   number      `12`, `-3`, `0.5`, or a path: what size/position fields accept ("w": "w" or "w": 16;
//!               a number in quotes is that number)
//!   condition   `hp > 0`, `!dead`, `completed`, `g.wave >= 3 && count.enemy == 0`, `kind == 'boss'`
//!               ops == != > >= < <=; && binds tighter than ||; no parentheses. On the right: a
//!               number, true or false, 'text', or another value (`coins >= g.goal`, `hp < max_hp`)
//!   template    text with `{path}` holes: "HP {hp}/{max_hp}" (a number that is not whole: up to two
//!               decimals), "{x/256}" (divided, up to one decimal), "{speed:.3}" (three decimals),
//!               "{score:06}" (at least six characters, zeros in front)
//!   colour      "#rrggbb" or "#rrggbbaa"
//!
//! All of these are checked when look.json loads, so a typo is reported at once (the window keeps
//! the previous look). A path that names nothing shows "-" and counts as false.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;

/// Where paths are looked up: the scopes in order (an event's fields, an entity), then the globals.
pub struct Ctx<'a> {
    pub scopes: Vec<&'a Map<String, Value>>,
    pub snap: &'a Value,
    pub counts: &'a BTreeMap<String, i64>,
}

impl<'a> Ctx<'a> {
    pub fn new(snap: &'a Value, counts: &'a BTreeMap<String, i64>) -> Self {
        Ctx { scopes: Vec::new(), snap, counts }
    }

    pub fn with(&self, scope: &'a Map<String, Value>) -> Ctx<'a> {
        let mut scopes = vec![scope];
        scopes.extend(self.scopes.iter().copied());
        Ctx { scopes, snap: self.snap, counts: self.counts }
    }
}

/// Living entities per kind, for `count.<kind>`.
pub fn count_kinds<'v>(ents: impl Iterator<Item = &'v Value>) -> BTreeMap<String, i64> {
    let mut m = BTreeMap::new();
    for e in ents {
        if e["alive"] != Value::Bool(false) {
            *m.entry(e["kind"].as_str().unwrap_or("").to_string()).or_insert(0) += 1;
        }
    }
    m
}

#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    root: Root,
    rest: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Root {
    Name(String),   // scopes, then globals
    Global(String), // g.<name>
    Count(String),  // count.<kind>
}

impl Path {
    pub fn parse(s: &str) -> Result<Path, String> {
        let s = s.trim();
        let parts: Vec<&str> = s.split('.').collect();
        // (nothing in a state is called `true` or `8`: what is written so would be missing for good)
        let none = ["true", "false", "null"].contains(&parts[0]) || parts[0].starts_with(|c: char| c.is_ascii_digit());
        if none || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_alphanumeric() || c == '_')) {
            return Err(format!("{s:?} is not a path (like hp, g.score, count.enemy)"));
        }
        let rest = |n: usize| parts[n..].iter().map(|p| p.to_string()).collect::<Vec<_>>();
        Ok(match parts[0] {
            "g" if parts.len() >= 2 => Path { root: Root::Global(parts[1].into()), rest: rest(2) },
            "count" if parts.len() == 2 => Path { root: Root::Count(parts[1].into()), rest: vec![] },
            // (a bare `count` is a field or a global of the game's own that is called so)
            "count" if parts.len() > 2 => return Err(format!("{s:?}: write count.<kind> (a global called count: g.count...)")),
            n => Path { root: Root::Name(n.into()), rest: rest(1) },
        })
    }

    pub fn get(&self, c: &Ctx) -> Option<Value> {
        let base = match &self.root {
            Root::Count(k) => return Some(Value::from(c.counts.get(k).copied().unwrap_or(0))),
            Root::Global(n) => global(c.snap, n)?,
            Root::Name(n) => c.scopes.iter().find_map(|m| m.get(n)).or_else(|| global(c.snap, n))?,
        };
        let mut v = base;
        let mut rest = self.rest.iter();
        while let Some(k) = rest.next() {
            v = match v {
                Value::Array(a) if k == "len" => return rest.next().is_none().then(|| Value::from(a.len())),
                Value::Array(a) => a.get(k.parse::<usize>().ok()?)?,
                _ => v.get(k)?,
            };
        }
        Some(v.clone())
    }
}

/// What the game's state has under a name. (Whether the game is paused stands in it only while it is.)
fn global<'a>(snap: &'a Value, name: &str) -> Option<&'a Value> {
    snap.get(name).or((name == "paused").then_some(&Value::Bool(false)))
}

/// (as it is written)
impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.root {
            Root::Name(n) => write!(f, "{n}")?,
            Root::Global(n) => write!(f, "g.{n}")?,
            Root::Count(k) => write!(f, "count.{k}")?,
        }
        self.rest.iter().try_for_each(|k| write!(f, ".{k}"))
    }
}

/// A number given as a literal or read from a path.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "Value")]
pub enum Num {
    Lit(f64),
    Path(Path),
}

impl TryFrom<Value> for Num {
    type Error = String;
    fn try_from(v: Value) -> Result<Num, String> {
        match v {
            Value::Number(n) => Ok(Num::Lit(n.as_f64().unwrap_or(0.0))),
            // (no field's name begins with a digit)
            Value::String(s) => match s.trim().parse() {
                Ok(x) if s.trim().starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c)) => Ok(Num::Lit(x)),
                _ => Ok(Num::Path(Path::parse(&s)?)),
            },
            v => Err(format!("{v} must be a number or a field name")),
        }
    }
}

impl Num {
    pub fn field(name: &str) -> Num {
        Num::Path(Path::parse(name).expect("field name"))
    }
    pub fn get(&self, c: &Ctx) -> Option<f64> {
        match self {
            Num::Lit(x) => Some(*x),
            Num::Path(p) => p.get(c).and_then(|v| as_f64(&v)),
        }
    }
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(*b as i64 as f64),
        _ => None,
    }
}

fn truthy(v: &Option<Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

#[derive(Clone, Debug)]
enum Atom {
    Truthy(Path, bool), // bool: negated
    Cmp(Path, Op, Right),
}

/// The right side of a comparison.
#[derive(Clone, Debug)]
enum Right {
    Lit(Value),
    /// a bare word: against a text that text (`kind == boss`), against anything else the value of
    /// that name (`hp < max_hp`; no number is ever equal to a word)
    Word(String, Path),
    /// `g.goal`, `count.enemy`
    Of(Path),
}

/// A condition: OR of ANDs of atoms.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "String")]
pub struct Cond {
    any: Vec<Vec<Atom>>,
}

impl TryFrom<String> for Cond {
    type Error = String;
    fn try_from(s: String) -> Result<Cond, String> {
        Cond::parse(&s)
    }
}

impl Cond {
    pub fn parse(s: &str) -> Result<Cond, String> {
        let mut any = Vec::new();
        for alt in s.split("||") {
            let mut all = Vec::new();
            for a in alt.split("&&") {
                all.push(atom(a.trim()).map_err(|e| format!("condition {s:?}: {e}"))?);
            }
            any.push(all);
        }
        Ok(Cond { any })
    }

    pub fn test(&self, c: &Ctx) -> bool {
        self.any.iter().any(|all| all.iter().all(|a| match a {
            Atom::Truthy(p, neg) => truthy(&p.get(c)) != *neg,
            Atom::Cmp(p, op, right) => compare(&p.get(c), *op, right, c),
        }))
    }
}

fn atom(s: &str) -> Result<Atom, String> {
    for (tok, op) in [("==", Op::Eq), ("!=", Op::Ne), (">=", Op::Ge), ("<=", Op::Le), (">", Op::Gt), ("<", Op::Lt)] {
        if let Some(i) = s.find(tok) {
            let path = Path::parse(&s[..i])?;
            let right = right(s[i + tok.len()..].trim())?;
            return Ok(Atom::Cmp(path, op, right));
        }
    }
    if s.is_empty() {
        return Err("empty part".into());
    }
    match s.strip_prefix('!') {
        Some(rest) => Ok(Atom::Truthy(Path::parse(rest)?, true)),
        None => Ok(Atom::Truthy(Path::parse(s)?, false)),
    }
}

fn right(s: &str) -> Result<Right, String> {
    if s.is_empty() {
        return Err("missing value after the operator".into());
    }
    if let Some(q) = s.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return Ok(Right::Lit(Value::String(q.into())));
    }
    if let Ok(v) = serde_json::from_str::<Value>(s) {
        if !v.is_object() && !v.is_array() {
            return Ok(Right::Lit(v));
        }
    }
    if s.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        if let Ok(p) = Path::parse(s) {
            return Ok(if s.contains('.') { Right::Of(p) } else { Right::Word(s.into(), p) });
        }
    }
    Err(format!("{s:?} is not a number, true/false, 'text' or another value (max_hp, g.goal)"))
}

fn compare(v: &Option<Value>, op: Op, right: &Right, c: &Ctx) -> bool {
    let Some(v) = v else { return op == Op::Ne };
    let got;
    let lit = match right {
        Right::Lit(lit) => lit,
        Right::Word(w, _) if v.is_string() => {
            got = Value::String(w.clone());
            &got
        }
        Right::Word(_, p) | Right::Of(p) => match p.get(c) {
            Some(x) => {
                got = x;
                &got
            }
            None => return op == Op::Ne,
        },
    };
    if v.is_number() && lit.is_boolean() {
        return op == Op::Ne; // (a count that stands at 1 is not "true")
    }
    if let (Some(a), Some(b)) = (as_f64(v), as_f64(lit)) {
        return match op {
            Op::Eq => a == b,
            Op::Ne => a != b,
            Op::Gt => a > b,
            Op::Ge => a >= b,
            Op::Lt => a < b,
            Op::Le => a <= b,
        };
    }
    match op {
        Op::Eq => v == lit,
        Op::Ne => v != lit,
        _ => false,
    }
}

/// How a hole shows its value: `{path/number:0width.digits}`.
#[derive(Clone, Copy, Debug, Default)]
struct How {
    div: Option<f64>,
    width: usize,
    digits: Option<usize>,
}

impl How {
    /// What is after the ":": `06`, `.2` or `05.1`.
    fn spec(&mut self, s: &str) -> Option<()> {
        let (w, d) = match s.split_once('.') {
            Some((w, d)) => (w, Some(d)),
            None => (s, None),
        };
        if let Some(d) = d {
            self.digits = Some(d.parse().ok().filter(|d| *d <= 9)?);
        }
        if !w.is_empty() {
            self.width = w.strip_prefix('0')?.parse().ok().filter(|w| (1..=20).contains(w))?;
        }
        (d.is_some() || !w.is_empty()).then_some(())
    }
}

#[derive(Clone, Debug)]
enum Piece {
    Text(String),
    Hole(Path, How),
}

/// Text with {path} holes.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "String")]
pub struct Template {
    pieces: Vec<Piece>,
}

impl TryFrom<String> for Template {
    type Error = String;
    fn try_from(s: String) -> Result<Template, String> {
        Template::parse(&s)
    }
}

impl Template {
    pub fn parse(s: &str) -> Result<Template, String> {
        let mut pieces = Vec::new();
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            if i > 0 {
                pieces.push(Piece::Text(rest[..i].into()));
            }
            let j = rest[i..].find('}').ok_or_else(|| format!("text {s:?}: '{{' without '}}'"))? + i;
            let hole = &rest[i + 1..j];
            let mut how = How::default();
            let what = match hole.split_once(':') {
                Some((what, spec)) => {
                    how.spec(spec.trim()).ok_or_else(|| format!("text {s:?}: {{{hole}}}: after \":\" goes 06 (at least six characters, zeros in front), \
                                                                 .2 (two decimals) or both (05.1)"))?;
                    what
                }
                None => hole,
            };
            let p = match what.split_once('/') {
                Some((p, d)) => {
                    let d: f64 = d.trim().parse().map_err(|_| format!("text {s:?}: {{{hole}}} divides by a number"))?;
                    if d == 0.0 {
                        return Err(format!("text {s:?}: division by 0"));
                    }
                    how.div = Some(d);
                    p
                }
                None => what,
            };
            pieces.push(Piece::Hole(Path::parse(p).map_err(|e| format!("text {s:?}: {e}"))?, how));
            rest = &rest[j + 1..];
        }
        if rest.contains('}') {
            return Err(format!("text {s:?}: '}}' without '{{'"));
        }
        if !rest.is_empty() {
            pieces.push(Piece::Text(rest.into()));
        }
        Ok(Template { pieces })
    }

    pub fn render(&self, c: &Ctx) -> String {
        let mut out = String::new();
        for p in &self.pieces {
            match p {
                Piece::Text(t) => out.push_str(t),
                Piece::Hole(path, how) => out.push_str(&show(path.get(c), how)),
            }
        }
        out
    }
}

fn show(v: Option<Value>, how: &How) -> String {
    let shown = match (v, how.div, how.digits) {
        (None | Some(Value::Null), _, _) => return "-".into(),
        (Some(v), Some(d), digits) => match as_f64(&v) {
            Some(x) => digits.map_or_else(|| num((x / d * 10.0).round() / 10.0), |n| fixed(x / d, n)),
            None => return "-".into(),
        },
        (Some(Value::Number(n)), None, Some(digits)) => fixed(n.as_f64().unwrap_or(0.0), digits),
        // (a whole number as it is: past 2^53 an f64 has not every one)
        (Some(Value::Number(n)), None, None) if !n.is_f64() => n.to_string(),
        (Some(Value::Number(n)), None, None) => num(n.as_f64().unwrap_or(0.0)),
        (Some(Value::String(s)), None, _) => return s,
        (Some(v), None, _) => return v.to_string(),
    };
    let (sign, digits) = shown.strip_prefix('-').map_or(("", shown.as_str()), |d| ("-", d));
    format!("{sign}{}{digits}", "0".repeat(how.width.saturating_sub(shown.chars().count())))
}

/// With so many decimals; never "-0.00".
fn fixed(x: f64, digits: usize) -> String {
    let s = format!("{x:.digits$}");
    match s.strip_prefix('-') {
        Some(d) if d.chars().all(|c| c == '0' || c == '.') => d.to_string(),
        _ => s,
    }
}

/// A number with as many decimals as it has, up to two.
pub(crate) fn num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else if x.abs() >= 1e15 {
        format!("{x:e}")
    } else {
        let s = fixed(x, 2);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// "#rrggbb" or "#rrggbbaa".
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Color(pub [u8; 4]);

impl TryFrom<String> for Color {
    type Error = String;
    fn try_from(s: String) -> Result<Color, String> {
        Color::parse(&s)
    }
}

impl Color {
    pub fn parse(s: &str) -> Result<Color, String> {
        let bad = || format!("colour {s:?} must be #rrggbb or #rrggbbaa");
        let h = s.strip_prefix('#').filter(|h| (h.len() == 6 || h.len() == 8) && h.is_ascii()).ok_or_else(bad)?;
        let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).map_err(|_| bad());
        Ok(Color([p(0)?, p(2)?, p(4)?, if h.len() == 8 { p(6)? } else { 255 }]))
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color([r, g, b, 255])
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn whether_the_game_is_paused_is_always_known() {
        let (none, counts) = (json!({"tick": 3}), BTreeMap::new());
        let (runs, held) = (Ctx::new(&none, &counts), json!({"tick": 3, "paused": true}));
        let stands = Ctx::new(&held, &counts);
        for (cond, on, off) in [("paused", true, false), ("!paused", false, true), ("g.paused == false", false, true), ("paused == true", true, false), ("paused != true", false, true)] {
            let c = Cond::parse(cond).unwrap();
            assert_eq!((c.test(&stands), c.test(&runs)), (on, off), "{cond}");
        }
        // (an entity may have a field called so)
        let e = json!({"paused": 7});
        assert_eq!(Path::parse("paused").unwrap().get(&runs.with(e.as_object().unwrap())), Some(json!(7)));
        assert_eq!(Path::parse("held").unwrap().get(&runs), None);
    }

    use super::*;
    use serde_json::json;

    fn ctx_test(f: impl FnOnce(&Ctx)) {
        let snap = json!({"tick": 7, "score": 30, "completed": false, "input": {"dx": -1}, "count": 4, "lines": 1,
                          "cells": [0, 2, [5, 6]], "big": 9_007_199_254_740_993i64, "drag": 0.0625, "low": -0.04, "price": 1.25, "rate": 0.5,
                          "entities": [{"id": 1, "kind": "enemy", "alive": true}, {"id": 2, "kind": "enemy", "alive": false}]});
        let counts = count_kinds(snap["entities"].as_array().unwrap().iter());
        let ent = json!({"id": 1, "kind": "player", "hp": 3, "max_hp": 5, "x": 640, "name": "a"});
        let base = Ctx::new(&snap, &counts);
        let c = base.with(ent.as_object().unwrap());
        f(&c);
    }

    #[test]
    fn paths_conditions_templates() {
        ctx_test(|c| {
            let t = |s: &str| Template::parse(s).unwrap().render(c);
            assert_eq!(t("HP {hp}/{max_hp}"), "HP 3/5");
            assert_eq!(t("{score} {g.score} {count.enemy} {count.boss} {tick}"), "30 30 1 0 7");
            assert_eq!(t("{x/256} {x/64} {nope} {g.input.dx}"), "2.5 10 - -1");
            assert_eq!(t("{name}"), "a");
            let k = |s: &str| Cond::parse(s).unwrap().test(c);
            assert!(k("hp > 2") && !k("hp > 3") && k("hp >= 3") && k("hp != 4"));
            assert!(k("!completed") && !k("completed") && !k("nope") && k("!nope"));
            // (what is not there is no value: not that one, not more, not less)
            assert!(["nope != 3", "nope != hp", "hp != g.nope"].iter().all(|s| k(s)) && !["nope == 3", "nope == g.nope", "nope < 3", "nope >= 0", "hp > g.nope"].iter().any(|s| k(s)));
            assert!(k("kind == player") && k("kind == 'player'") && !k("kind == enemy"));
            assert!(k("hp < 1 || count.enemy == 1") && !k("hp < 1 || count.enemy == 2"));
            assert!(k("hp == 3 && g.score >= 30") && !k("hp == 3 && g.score > 30"));
            assert_eq!(Num::field("hp").get(c), Some(3.0));
            let n = |v: Value| Num::try_from(v).unwrap().get(c);
            assert_eq!([n(json!(8)), n(json!("8")), n(json!(" -0.5 ")), n(json!(".5")), n(json!("hp")), n(json!("inf"))], [Some(8.0), Some(8.0), Some(-0.5), Some(0.5), Some(3.0), None]);
            assert!(["-hp", "1e", "true"].iter().all(|s| Num::try_from(json!(s)).is_err()));
            for path in ["hp", "g.score", "count.enemy", "g.input.dx", "cells.2.0", "cells.len", "g.g.g"] {
                assert_eq!(Path::parse(path).unwrap().to_string(), path);
            }
        });
    }

    #[test]
    fn a_state_of_any_shape_can_be_shown() {
        ctx_test(|c| {
            let t = |s: &str| Template::parse(s).unwrap().render(c);
            let k = |s: &str| Cond::parse(s).unwrap().test(c);
            // lists: one of them, one inside, how many; past the end there is nothing
            assert_eq!(t("{cells.1} {cells.2.0} {cells.len} {cells.9} {cells.x} {cells.len.x}"), "2 5 3 - - -");
            assert!(k("cells.1 == 2") && !k("cells.9"));
            assert_eq!(Num::field("cells.1").get(c), Some(2.0));
            assert_eq!(t("{count} {g.count}"), "4 4", "a global called count");
            // numbers as they are, or as asked for
            assert_eq!(t("{big} {drag} {drag:.4} {low} {low:.1} {low:.2}"), "9007199254740993 0.06 0.0625 -0.04 0.0 -0.04");
            assert_eq!(t("{price} {rate} {low/8} {tick}"), "1.25 0.5 0 7");
            assert_eq!(t("{score:06} {score/7:.2} {score/7:06.2} {g.input.dx:03} {hp:.1} {name:04}"), "000030 4.29 004.29 -01 3.0 a");
            // another value on the right; a bare word is a text only to a text
            assert!(k("hp < max_hp") && !k("hp == max_hp") && k("score > g.count") && k("count.enemy < hp") && !k("hp > nope") && k("hp != nope"));
            assert!(k("kind != enemy") && k("name == a"));
            // a number is not true, a true is still 1
            assert!(k("lines") && !k("lines == true") && k("lines != true") && k("completed == false") && k("!completed"));
        });
        // an event or an entity with a tick of its own; the game's is a global like any other
        ctx_test(|c| {
            let own = json!({"type": "ripe", "tick": 3});
            let c = c.with(own.as_object().unwrap());
            assert_eq!(Template::parse("{tick} {g.tick}").unwrap().render(&c), "3 7");
        });
        for bad in ["{hp:}", "{hp:x}", "{hp:6}", "{hp:.x}", "{hp:099}"] {
            assert!(Template::parse(bad).unwrap_err().contains("zeros in front"), "{bad}");
        }
        assert!(Cond::parse("hp > 1.x").is_err() && Cond::parse("hp > a b").is_err());
    }

    #[test]
    fn errors_are_reported() {
        assert!(Cond::parse("hp >").is_err());
        assert!(Cond::parse("hp > {").is_err());
        assert!(Cond::parse("").is_err());
        assert!(Template::parse("HP {hp").is_err());
        assert!(Template::parse("HP {h p}").is_err());
        assert!(Template::parse("{x/0}").is_err());
        assert!(Path::parse("count.a.b").is_err());
        // what is no name of a value would be missing for good: a part that never shows, or always
        for no in ["true", "false", "8", "!true", "!0", "hp > 2 && true", "3 < hp", "true == dead", "2x"] {
            assert!(Cond::parse(no).unwrap_err().contains("is not a path"), "{no}");
        }
        assert!(Path::parse("8").is_err() && Path::parse("null").is_err() && Template::parse("{8}").is_err());
        assert!(["truely", "g.true", "cells.8", "x2", "hp > 2", "dead == true"].iter().all(|yes| Cond::parse(yes).is_ok()));
        assert!(Color::parse("#12345").is_err());
        assert_eq!(Color::parse("#ff000080").unwrap().0, [255, 0, 0, 128]);
    }
}
