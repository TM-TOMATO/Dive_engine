//! look.json: the frame/content split (M3 step 3). Every game's look parses; the old HUD form still
//! works; mistakes are refused with a message that names them.

use dive_play::look::{Detail, FxAt, Look, Of, Shape, Slot};
use serde_json::json;

#[test]
fn every_games_look_parses() {
    let games = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games");
    let mut n = 0;
    for d in std::fs::read_dir(&games).unwrap().flatten() {
        let p = d.path().join("look.json");
        if p.is_file() {
            let look = Look::parse(&std::fs::read_to_string(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            for (name, s) in look.sounds.iter().filter(|(_, s)| s.file.is_none() && s.volume > 0.0) {
                let peak = dive_play::synth::render(s, 22050.0).into_iter().fold(0.0f32, |a, x| a.max(x.abs()));
                assert!(peak > 0.02, "{}: nobody hears the sound {name:?} ({peak})", p.display());
            }
            n += 1;
        }
    }
    assert!(n >= 3, "tilerun, delve and swarm have a look");
}

#[test]
fn old_hud_is_one_line_top_left_and_clear_banner_is_the_default() {
    let l = Look::parse(r#"{"hud": ["hp", "gems"]}"#).unwrap();
    assert_eq!(l.hud.0.len(), 1);
    assert_eq!(l.hud.0[0].slot, Slot::TopLeft);
    assert_eq!(l.overlays.len(), 1, "클리어! when completed");
}

#[test]
fn new_parts_parse() {
    let l = Look::parse(r##"{
        "screen": {"size": [640, 360], "pixel_perfect": true},
        "view": {"unit_px": 0.01, "follow": "none", "bounds": "arena", "border": "#24304a"},
        "tiles": {"#": {"sprite": {"image": "tiles.png", "frame": [16, 16], "frames": [0]}}},
        "kinds": {"hero": {"sprite": {"image": "hero.png", "frame": [16, 16], "flip_x": "fx < 0",
                                      "anims": [{"if": "vx != 0", "frames": [1, 2], "fps": 8}]},
                           "states": [{"if": "inv > 0", "tint": "#ffffff80"}]},
                  "boss": {"sprite": {"image": "boss.png", "smooth": true, "size": [48, 48]}},
                  "photo": {"sprite": {"image": "p.png", "smooth": true, "fit": "box"}},
                  "drone": {"shape": "circle", "r": "r", "states": [{"if": "hurt > 0", "color": "#ffffff"}],
                            "bar": {"value": "hp", "max": "max_hp"}, "label": "{hp}", "dir": ["fx", 0]}},
        "hud": ["hp", {"slot": "top_right", "text": "점수 {g.score}"}, {"slot": "top_center", "bar": {"value": "hp", "max": 5}}],
        "overlays": [{"if": "over", "text": "게임 오버", "sub": "{g.score}", "dim": true}],
        "events": {"enemy_killed": {"text": "+{points}"}, "wave_started": {"text": "웨이브 {wave}", "at": "center"},
                   "player_hit": {"flash": "#ff000050", "shake": 6}},
        "tools": {"watch": [{"label": "적", "text": "{count.drone}"}], "fields": {"drone": ["hp"]}, "hide_events": ["shot"],
                  "open": "watch", "suggest": ["적을 더 빠르게"]}
    }"##).unwrap();
    assert_eq!(l.tools.open, Some(Detail::Watch));
    assert_eq!(l.kinds["drone"].shape, Shape::Circle);
    assert_eq!(l.hud.0.len(), 3);
    assert_eq!(l.hud.0[2].slot, Slot::Top, "top_center is another name for top");
    assert_eq!(l.events["enemy_killed"].at, FxAt::Entity);
    assert_eq!(l.events["wave_started"].at, FxAt::Slot(Slot::Center));
}

#[test]
fn a_line_may_say_whose_fields_it_shows_and_a_kind_that_it_is_never_drawn() {
    let l = Look::parse(r##"{
        "kinds": {"deck": {"hide": true}, "card": {}},
        "hud": [{"text": "{points}", "of": "paddle"}, {"text": "{points}", "of": {"kind": "paddle", "if": "side == 2"}}, {"text": "{points}", "of": 7}],
        "tools": {"watch": [{"label": "고른 것", "text": "{hp}", "of": "$selected"}],
                  "tune": [{"label": "시작 자금", "key": "gold", "value": 500, "max": 1000}, {"label": "소리", "key": "horn", "value": true},
                           {"label": "비행기", "key": "ship", "value": "slow", "choices": ["slow", "fast"]}, {"label": "몇", "key": "n", "value": 7, "choices": ["7", "9"]}]}
    }"##).unwrap();
    assert!(l.kinds["deck"].hide && !l.kinds["card"].hide);
    assert!(matches!(&l.hud.0[0].of, Some(Of::Kind(k, None)) if k == "paddle"));
    assert!(matches!(&l.hud.0[1].of, Some(Of::Kind(k, Some(_))) if k == "paddle"));
    assert!(matches!(&l.hud.0[2].of, Some(Of::Id(7))));
    assert!(matches!(&l.tools.watch[0].of, Some(Of::Selected)));
}

#[test]
fn mistakes_are_refused_with_their_place() {
    let bad = [
        (r#"{"hud": [{"slot": "middle", "text": "x"}]}"#, "middle"),
        (r#"{"hud": [{"text": "HP {hp"}]}"#, "HP {hp"),
        (r#"{"hud": [{"slot": "top"}]}"#, "needs"),
        (r##"{"kinds": {"a": {"colour": "#ffffff"}}}"##, "colour"),
        (r##"{"kinds": {"a": {"states": [{"if": "hp >", "color": "#ffffff"}]}}}"##, "hp >"),
        (r#"{"kinds": {"a": {"shape": "star"}}}"#, "star"),
        (r#"{"overlays": [{"text": "x"}]}"#, "if"),
        (r#"{"events": {"e": {"at": "somewhere"}}}"#, "somewhere"),
        (r#"{"view": {"bounds": [1, 2, 3]}}"#, "bounds"),
        (r#"{"view": {"unit_px": 0}}"#, "positive"),
        (r#"{"tools": {"watch": [{"label": "a"}]}}"#, "text"),
        (r#"{"hud_items": []}"#, "hud_items"),
        (r#"{"tools": {"open": "ai"}}"#, "ai"),
        (r#"{"tools": {"suggest": [""]}}"#, "suggest"),
        (r#"{"kinds": {"a": {"sprite": {"image": "../secret.png"}}}}"#, "inside the game folder"),
        (r#"{"kinds": {"a": {"sprite": {"image": "a.png", "fps": 0}}}}"#, "fps"),
        (r#"{"kinds": {"a": {"sprite": {"image": "a.png", "anims": [{"if": "vx != 0", "frames": []}]}}}}"#, "frames"),
        (r##"{"tiles": {"#": {"sprite": {"image": "a.png", "frame": [0, 16]}}}}"##, "frame"),
        (r#"{"kinds": {"a": {"sprite": {"image": "a.png", "fit": "box", "size": [8, 8]}}}}"#, "size"),
        (r#"{"kinds": {"a": {"sprite": {"image": "a.png", "fit": "stretch"}}}}"#, "stretch"),
        (r#"{"screen": {"size": [100, 540]}}"#, "screen.size"),
        (r#"{"screen": {"width": 960}}"#, "width"),
        (r#"{"events": {"hit": {"sound": "boom"}}}"#, "boom"),
        (r#"{"sounds": {"boom": {"freq": 5}}}"#, "sounds.boom"),
        (r#"{"sounds": {"boom": {"wave": "organ"}}}"#, "organ"),
        (r#"{"music": {"tracks": [{"notes": "C4 Z9"}]}}"#, "tracks[0]"),
        (r#"{"hud": [{"icons": {"count": "hp"}, "bar": {"value": "hp", "max": 3}}]}"#, "not both"),
        (r#"{"hud": [{"icons": {"count": "hp", "shape": "skull"}}]}"#, "skull"),
        (r#"{"hud": [{"icons": {"count": "hp", "size": 1}}]}"#, "size"),
        (r#"{"menus": {"m": {"items": []}}}"#, "1 to 12"),
        (r#"{"menus": {"m": {"items": [{"text": "a", "do": "explode"}]}}}"#, "explode"),
        (r#"{"menus": {"m": {"items": [{"text": "a", "do": "menu:other"}]}}}"#, "other"),
        (r#"{"menus": {"m": {"items": [{"text": "a", "do": "load:../../x"}]}}}"#, "name"),
        (r#"{"menus": {"m": {"items": [{"text": "a", "do": {"command": {"x": 1}}}]}}}"#, "type"),
        (r#"{"start_menu": "title"}"#, "title"),
        (r#"{"auto_menus": [{"if": "over", "menu": "gone"}]}"#, "gone"),
        (r#"{"hud": [{"text": "x", "of": "$selected"}]}"#, "developer tools"),
        (r#"{"hud": [{"text": "x", "of": {"kind": "paddle", "if": "side =="}}]}"#, "side =="),
        (r#"{"hud": [{"text": "x", "of": {"side": 2}}]}"#, "side"),
        (r#"{"tools": {"tune": [{"label": "시작 자금", "key": "gold", "value": 500}]}}"#, "from 0 to 1"),
        (r#"{"tools": {"tune": [{"label": "빛", "key": "glow", "value": 5, "min": 10, "max": 200}]}}"#, "from 10 to 200"),
    ];
    for (text, word) in bad {
        let e = Look::parse(text).err().unwrap_or_else(|| panic!("accepted: {text}"));
        assert!(e.contains(word), "{text}: {e}");
    }
}

/// What both pages on look.json show can be copied: every example reads where it belongs (a sprite in a kind, tabs in
/// "tools", the question before a save is written over among the menus).
#[test]
fn the_examples_of_the_documents_read() {
    for page in [include_str!("../../../docs/dev/look_json.md"), include_str!("../../../docs/dev/ko/look_json.md")] {
        let page = page.replace("\r\n", "\n");
        let shown: Vec<&str> = page.split("```json\n").skip(1).filter_map(|s| s.split("```").next()).map(str::trim).collect();
        assert!(shown.len() > 5, "{shown:?}");
        for s in shown {
            let whole = match s.split(':').next().unwrap() {
                "\"sprite\"" => format!("{{\"kinds\": {{\"hero\": {{{s}}}}}}}"),
                "\"tabs\"" => format!("{{\"tools\": {{{s}}}}}"),
                "\"title\"" => format!("{{\"menus\": {{{s}}}}}"),
                _ if s.starts_with('{') => s.to_string(),
                _ => format!("{{{s}}}"),
            };
            Look::parse(&whole).unwrap_or_else(|e| panic!("{e}: {s}"));
        }
    }
}

#[test]
fn menus_and_what_their_items_do() {
    use dive_play::look::Action;
    let look = Look::parse(r#"{
        "menus": {
            "title": {"title": "GAME", "items": [
                {"text": "start", "do": "resume"},
                {"text": "continue", "do": "load", "if_saved": true},
                {"text": "slot 2", "do": "load:slot2"},
                {"text": "save", "do": "save:slot2"},
                {"text": "options", "do": "menu:options"},
                {"text": "level 2", "do": "level:cave_2"},
                {"text": "hard", "do": {"command": {"type": "difficulty", "level": 3}}, "if": "tick == 0"},
                {"text": "again", "do": "restart"},
                {"text": "quit", "do": "quit"}]},
            "options": {"items": [{"text": "back", "do": "menu:title"}]}
        },
        "start_menu": "title", "pause_menu": "options",
        "auto_menus": [{"if": "completed", "menu": "title"}]
    }"#).unwrap();
    let acts: Vec<Action> = look.menus["title"].items.iter().map(|i| i.action().unwrap()).collect();
    assert_eq!(acts, vec![
        Action::Resume, Action::Load("save".into()), Action::Load("slot2".into()), Action::Save("slot2".into()),
        Action::Menu("options".into()), Action::Level("cave_2".into()),
        Action::Command(serde_json::json!({"type": "difficulty", "level": 3})), Action::Restart, Action::Quit]);
    assert!(look.menus["title"].items[1].if_saved == Some(true) && look.menus["title"].items[6].cond.is_some());
    assert_eq!((look.start_menu.as_deref(), look.pause_menu.as_deref()), (Some("title"), Some("options")));
}

#[test]
fn a_players_own_keys_replace_look_jsons() {
    use dive_play::look::Action;
    let look = Look::parse(r#"{
        "input": {"axes": [{"command": "move", "field": "dir", "neg": ["Left"], "pos": ["Right"], "labels": ["왼쪽", "오른쪽"]}],
                  "buttons": [{"command": "jump", "field": "pressed", "keys": ["Space", "PadA"]}]},
        "menus": {"m": {"items": [{"text": "keys", "do": "keys"}]}},
        "kinds": {"hero": {"sprite": {"image": "hero.aseprite", "tag": "idle", "anims": [{"if": "vx != 0", "tag": "walk"}]}}}
    }"#).unwrap();
    assert_eq!(look.menus["m"].items[0].action().unwrap(), Action::Keys);
    let slots = look.input.slots();
    assert_eq!(slots.iter().map(|s| (s.id.as_str(), s.label.as_str())).collect::<Vec<_>>(),
               [("move.dir-", "왼쪽"), ("move.dir+", "오른쪽"), ("jump.pressed", "jump")]);
    let user = [("jump.pressed".to_string(), vec!["K".to_string()]), ("move.dir-".to_string(), vec![]),
                ("gone.x".to_string(), vec!["A".to_string()])].into_iter().collect();
    let mine = look.input.remapped(&user).slots();
    assert_eq!(mine[2].keys, ["K"]);
    assert_eq!(mine[0].keys, ["Left"], "an empty list changes nothing");
    // a tag needs an Aseprite file
    let e = Look::parse(r#"{"kinds": {"a": {"sprite": {"image": "a.png", "tag": "idle"}}}}"#).unwrap_err();
    assert!(e.contains("Aseprite"), "{e}");
}

#[test]
fn files_stay_inside_the_game_folder() {
    use dive_play::look::inside_folder;
    for ok in ["a.png", "sprites/a.png", "./a.png", "sounds/x y.wav"] {
        assert!(inside_folder(ok), "{ok}");
    }
    // rooted and drive-relative paths are not "absolute" on Windows, yet leave the folder when joined
    for bad in ["", "../a.png", "a/../../b.png", "/Users/x/a.png", "\\Users\\x\\a.png", "C:a.png", "C:/a.png", "C:\\a.png", "//server/share/a.png"] {
        assert!(!inside_folder(bad), "{bad}");
    }
    assert!(Look::parse(r#"{"kinds": {"a": {"sprite": {"image": "/Windows/x.png"}}}}"#).unwrap_err().contains("inside the game folder"));
    assert!(Look::parse(r#"{"sounds": {"a": {"file": "C:x.wav"}}}"#).unwrap_err().contains("inside the game folder"));
}

#[test]
fn the_clear_banner_is_for_the_games_own_completed_and_no_players() {
    use dive_play::expr::Ctx;
    let (banner, counts) = (Look::parse("{}").unwrap().overlays.remove(0).cond, Default::default());
    // (a player of a race may have a field that is called so too)
    for (done, player) in [(true, json!({})), (true, json!({"completed": false})), (true, json!({"completed": 3})), (false, json!({"completed": true})), (false, json!({}))] {
        let snap = json!({"completed": done, "entities": []});
        assert_eq!(banner.test(&Ctx::new(&snap, &counts).with(player.as_object().unwrap())), done, "{snap} {player}");
    }
}

#[test]
fn the_windows_own_keys_can_be_changed_and_yield_to_the_game() {
    use dive_play::look::WindowKeys;
    let d = Look::parse("{}").unwrap().window_keys;
    assert_eq!(d, WindowKeys::default());
    assert_eq!((d.report.as_deref(), d.pause_menu.as_deref(), d.restart.as_deref(), d.pause.as_deref()), (Some("F12"), Some("Escape"), Some("R"), Some("P")));
    assert_eq!(d.look_back.as_deref(), Some("LeftBracket"));
    // another key, or none at all
    let w = Look::parse(r#"{"window_keys": {"report": "F9", "restart": null, "look_back": null}}"#).unwrap().window_keys;
    assert_eq!((w.report.as_deref(), &w.restart, w.pause.as_deref(), &w.look_back), (Some("F9"), &None, Some("P"), &None));
    assert_eq!(w.all().iter().filter(|k| k.is_some()).count(), 4, "all six are read");
    assert!(Look::parse(r#"{"window_keys": {"reprot": "F9"}}"#).is_err());
    // a key the game uses is the game's; keys that type are the game's while it takes typed text
    let game = vec!["F12".to_string(), "Escape".to_string(), "A".to_string()];
    assert_eq!(WindowKeys::active(&d.report, &game, false), None);
    assert_eq!(WindowKeys::active(&d.pause_menu, &game, false), None);
    assert_eq!(WindowKeys::active(&d.restart, &game, false), Some("R"));
    assert_eq!(WindowKeys::active(&d.restart, &[], true), None);
    assert_eq!(WindowKeys::active(&d.report, &[], true), Some("F12"), "F12 types nothing");
    assert_eq!(WindowKeys::active(&None, &[], false), None);
    // the game may bind the function keys and Escape
    let l = Look::parse(r#"{"input": {"buttons": [{"keys": ["F5", "Escape"], "command": "c", "field": "f"}]}}"#).unwrap();
    assert!(dive_play::look::InputState::new(l.input).keys().iter().all(|k| dive_play::key_known(k)));
    assert!(!dive_play::key_known("F13"));
}

#[test]
fn what_an_exported_game_and_its_player_have() {
    use dive_play::look::{Action, WindowKeys, TEXTS};
    let l = Look::parse(r#"{"export": {"name": "Night Run", "id": "night-run", "level": "cave", "icon": "icon.png", "fullscreen": true, "reports": true},
        "texts": {"report_ask": "What happened?"},
        "menus": {"pause": {"items": [{"text": "Sound", "do": "volume"}, {"text": "Full screen", "do": "fullscreen"}]}}}"#).unwrap();
    assert_eq!((l.export.name.as_deref(), l.export.id.as_deref(), l.export.level.as_deref(), l.export.fullscreen, l.export.reports),
               (Some("Night Run"), Some("night-run"), Some("cave"), true, true));
    // the window's own words: the game's where it gives them, the engine's otherwise
    assert_eq!(l.text("report_ask"), "What happened?");
    // (in the language the engine speaks here: this test is not built with the library's own tests, which speak Korean)
    let own = TEXTS.iter().find(|t| t.0 == "keys_title").unwrap();
    assert_eq!(l.text("keys_title"), if dive_play::lang::en() { own.2 } else { own.1 });
    let acts: Vec<Action> = l.menus["pause"].items.iter().map(|i| i.action().unwrap()).collect();
    assert_eq!(acts, [Action::Volume, Action::Fullscreen]);
    // off unless asked for
    let d = Look::parse("{}").unwrap();
    assert!(!d.export.reports && !d.export.fullscreen && d.export.level.is_none());
    assert_eq!(WindowKeys::default().fullscreen.as_deref(), Some("F11"));
    for bad in [r#"{"texts": {"report_question": "?"}}"#, r#"{"export": {"id": "my game"}}"#, r#"{"export": {"id": ""}}"#,
                r#"{"export": {"icon": "../icon.png"}}"#, r#"{"export": {"report": true}}"#] {
        assert!(Look::parse(bad).is_err(), "{bad}");
    }
    assert!(Look::parse(r#"{"texts": {"report_question": "?"}}"#).unwrap_err().contains("report_ask"), "the error lists the texts there are");
}
