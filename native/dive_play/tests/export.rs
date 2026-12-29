//! What an exported game checks of itself before it is handed out (`--check`): the window's demands
//! on look.json, and the pictures that only the drawing code names. One test: a process has one pack.

use dive_core::canvas::{Canvas, Sprite};
use dive_core::{Entity, Game, Globals, JsonScene, World};
use dive_play::{check, pack, parse_args};
use serde_json::{json, Map, Value};
use std::io::Write;

/// A card table: no entities, no map, no size of a unit; its pictures are named in code alone.
struct Cards;

#[derive(Clone, Debug)]
enum Nobody {}

impl Entity for Nobody {
    fn id(&self) -> i64 { match *self {} }
    fn kind(&self) -> &'static str { match *self {} }
    fn alive(&self) -> bool { match *self {} }
    fn write_fields(&self, _: &mut Map<String, Value>) { match *self {} }
    fn from_json(_: &Map<String, Value>) -> Result<Nobody, String> { Err("no entities".into()) }
}

/// the picture shown first, and the one of tick 10 on
#[derive(Clone, Default)]
struct Shown {
    first: String,
    later: String,
}

impl Globals for Shown {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("first".into(), json!(self.first));
        m.insert("later".into(), json!(self.later));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let t = |k: &str| m[k].as_str().map(str::to_string).ok_or(k.to_string());
        (self.first, self.later) = (t("first")?, t("later")?);
        Ok(())
    }
}

type W = World<Nobody, Shown, JsonScene>;

impl Game for Cards {
    type E = Nobody;
    type G = Shown;
    type Scene = JsonScene;
    const NAME: &'static str = "cards";
    const CUSTOM_DRAW: bool = true;
    fn scene(text: &str, name: &str) -> Result<JsonScene, String> { JsonScene::parse(text, name) }
    fn new_globals() -> Shown { Shown::default() }
    fn populate(w: &mut W) -> Result<(), String> {
        let name = |k: &str| w.scene.meta[k].as_str().unwrap_or("").to_string();
        w.g = Shown { first: name("first"), later: name("later") };
        Ok(())
    }
    fn describe() -> Value { json!({"commands": []}) }
    fn validate(_: &W, _: &Value) -> Result<(), String> { Err("no commands".into()) }
    fn command(_: &mut W, _: &Value) {}
    fn systems(_: &mut W) {}
    fn draw(w: &W, c: &mut Canvas) {
        c.on_screen().sprite(10.0, 10.0, &Sprite::new(if w.tick < 10 { &w.g.first } else { &w.g.later }));
    }
}

fn pack_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut raw = Vec::new();
    for (p, d) in files {
        raw.extend((p.len() as u32).to_le_bytes());
        raw.extend(p.as_bytes());
        raw.extend((d.len() as u64).to_le_bytes());
        raw.extend(*d);
    }
    let mut z = flate2::write::ZlibEncoder::new(b"DIVEPACK1\n".to_vec(), flate2::Compression::default());
    z.write_all(&raw).unwrap();
    z.finish().unwrap()
}

#[test]
fn an_export_that_a_player_could_not_open_or_see_is_refused() {
    let level = |first: &str, later: &str| json!({"first": first, "later": later, "entities": []}).to_string();
    let (good, small, gone) = (level("cards/ace.png", "cards\\king.png"), level("cards/ace.png", "cards/King.png"), level("cards/queen.png", "cards/ace.png"));
    pack::set(&pack_of(&[
        ("look.json", br#"{"view": {"unit_px": 1}}"#), ("no_unit.json", b"{}"), ("bad_key.json", br#"{"view": {"unit_px": 1}, "window_keys": {"restart": "Rr"}}"#),
        ("menu.json", br#"{"view": {"unit_px": 1}, "menus": {"title": {"items": [{"text": "one", "do": "level:good"}]}}, "start_menu": "title"}"#),
        ("menu_gone.json", br#"{"view": {"unit_px": 1}, "menus": {"title": {"items": [{"text": "one", "do": "level:good"}, {"text": "two", "do": "level:two"}]}}}"#),
        ("menu_bad.json", br#"{"view": {"unit_px": 1}, "menus": {"title": {"items": [{"text": "three", "do": "level:broken"}]}}}"#), ("levels/broken.json", b"{\"entities\": ["),
        ("cards/ace.png", b"."), ("cards/king.png", b"."),
        ("levels/good.json", good.as_bytes()), ("levels/small.json", small.as_bytes()), ("levels/gone.json", gone.as_bytes()),
    ])).unwrap();
    let run = |level: &str, look: Option<&str>| {
        let mut a = parse_args(&["cards".to_string(), "x".to_string()]).unwrap();
        a.level = pack::path(&format!("levels/{level}.json"));
        a.look = look.map(pack::path);
        check::<Cards>(&a, &json!({"level": level}), 20)
    };
    let ok = run("good", None).unwrap();
    assert_eq!((&ok["ok"], &ok["tick"], &ok["game"]), (&json!(true), &json!(20), &json!("cards")));
    // the window would not open: nothing says how large a unit is, or a key is none
    assert!(run("good", Some("no_unit.json")).unwrap_err().contains("view.unit_px is needed"));
    assert!(run("good", Some("bad_key.json")).unwrap_err().contains("unknown key"));
    // a picture that Windows would have found, seen only at the end; and one that is nowhere
    let e = run("small", None).unwrap_err();
    assert!(e.contains(r#""cards/King.png""#) && e.contains(r#""cards/king.png""#), "{e}");
    assert!(run("gone", None).unwrap_err().contains("not among the game's files"));
    // a level that a menu goes to is opened as well: a player would choose it, and nothing would happen
    assert!(run("good", Some("menu.json")).is_ok());
    let e = run("good", Some("menu_gone.json")).unwrap_err();
    assert!(e.starts_with("level two, which a menu goes to: "), "{e}");
    let e = run("good", Some("menu_bad.json")).unwrap_err();
    assert!(e.starts_with("level broken, which a menu goes to: ") && e.contains("line 1"), "{e}");
}
