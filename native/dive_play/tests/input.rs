use dive_play::look::{InputState, Look};
use serde_json::json;

fn look() -> Look {
    Look::parse(r##"{"input": {
        "axes": [{"command": "move", "field": "dx", "neg": ["Left"], "pos": ["Right"]},
                 {"command": "move", "field": "dy", "neg": ["Up"], "pos": ["Down"]}],
        "buttons": [{"command": "attack", "field": "pressed", "keys": ["Space", "J"]}]}}"##).unwrap()
}

#[test]
fn only_changes_are_sent_and_axes_of_one_command_go_together() {
    let mut s = InputState::new(look().input);
    let none = |_: &str| false;
    assert!(s.commands(&none, &none).is_empty(), "nothing held at the start sends nothing");
    let right = |k: &str| k == "Right";
    assert_eq!(s.commands(&right, &none), vec![json!({"type": "move", "dx": 1, "dy": 0})]);
    assert!(s.commands(&right, &none).is_empty(), "held keys are not resent");
    let right_down_j = |k: &str| matches!(k, "Right" | "Down" | "J");
    assert_eq!(s.commands(&right_down_j, &none), vec![json!({"type": "move", "dx": 1, "dy": 1}),
                                             json!({"type": "attack", "pressed": true})]);
    let both = |k: &str| matches!(k, "Left" | "Right");
    assert_eq!(s.commands(&both, &none), vec![json!({"type": "move", "dx": 0, "dy": 0}),
                                       json!({"type": "attack", "pressed": false})]);
}

#[test]
fn a_command_carries_what_its_entry_says_and_one_without_a_field_is_sent_at_each_press() {
    let look = Look::parse(r##"{"input": {
        "axes": [{"command": "steer", "field": "dir", "with": {"entity": 1}, "neg": ["W"], "pos": ["S"]},
                 {"command": "steer", "field": "dir", "with": {"entity": 2}, "neg": ["Up"], "pos": ["Down"]}],
        "buttons": [{"command": "play", "with": {"slot": 1}, "keys": ["1"]}, {"command": "play", "with": {"slot": 2}, "keys": ["2"]},
                    {"command": "end_turn", "keys": ["Enter"]}]}}"##).unwrap();
    let ids: Vec<String> = look.input.slots().into_iter().map(|s| s.id).collect();
    assert_eq!(ids, ["steer[entity=1].dir-", "steer[entity=1].dir+", "steer[entity=2].dir-", "steer[entity=2].dir+", "play[slot=1]", "play[slot=2]", "end_turn"]);
    // the second player's own keys are the second player's
    let user = [("steer[entity=2].dir-".to_string(), vec!["I".to_string()])].into();
    assert_eq!(look.input.remapped(&user).axes[1].neg, ["I"]);
    assert_eq!(look.input.remapped(&user).axes[0].neg, ["W"]);
    let mut s = InputState::new(look.input);
    let none = |_: &str| false;
    assert!(s.commands(&none, &none).is_empty());
    let keys = |k: &str| matches!(k, "Down" | "2" | "Enter");
    assert_eq!(s.commands(&keys, &none), vec![json!({"type": "steer", "entity": 2, "dir": 1}), json!({"type": "play", "slot": 2}), json!({"type": "end_turn"})]);
    assert!(s.commands(&keys, &none).is_empty(), "a held key plays one card");
    assert_eq!(s.commands(&none, &none), vec![json!({"type": "steer", "entity": 2, "dir": 0})]);
    assert_eq!(s.commands(&|k| k == "2", &none), vec![json!({"type": "play", "slot": 2})]);
    // after a load everything is said again, but a key that was down all along is no press
    s.forget();
    assert_eq!(s.commands(&|k| k == "2", &none), vec![json!({"type": "steer", "entity": 1, "dir": 0}), json!({"type": "steer", "entity": 2, "dir": 0})]);
}

#[test]
fn what_a_key_holds_is_said_again_until_the_rules_take_it() {
    let mut s = InputState::new(look().input);
    let (right, none) = (|k: &str| k == "Right", |_: &str| false);
    let go = json!({"type": "move", "dx": 1, "dy": 0});
    // no player just now: refused, told once, tried at every look
    assert_eq!(s.commands(&right, &none), vec![go.clone()]);
    assert!(s.refused(&go), "worth telling");
    assert_eq!(s.commands(&right, &none), vec![go.clone()]);
    assert!(!s.refused(&go), "not every tick");
    assert_eq!(s.commands(&right, &none), vec![go]);
    assert!(s.commands(&right, &none).is_empty(), "taken: said");
    // let go while nobody is there: that is said again too, or the next player would run by itself
    let stop = json!({"type": "move", "dx": 0, "dy": 0});
    assert_eq!(s.commands(&none, &none), vec![stop.clone()]);
    assert!(!s.refused(&stop), "no key is down: nothing to tell");
    assert_eq!(s.commands(&none, &none), vec![stop]);
    assert!(s.commands(&none, &none).is_empty());
}

#[test]
fn a_key_that_went_down_since_the_last_look_counts_though_it_is_up_again() {
    let mut s = InputState::new(Look::parse(r#"{"input": {
        "axes": [{"command": "move", "field": "dx", "neg": ["Left"], "pos": ["Right"]}],
        "buttons": [{"command": "attack", "field": "pressed", "keys": ["Space"]}, {"command": "end_turn", "keys": ["Enter", "E"]}]}}"#).unwrap().input);
    let (none, enter) = (|_: &str| false, |k: &str| k == "Enter");
    let end = json!({"type": "end_turn"});
    // tapped: the press is told, and what has a field is let go at the next look
    assert_eq!(s.commands(&none, &|k| matches!(k, "Right" | "Space" | "Enter")),
               vec![json!({"type": "move", "dx": 1}), json!({"type": "attack", "pressed": true}), end.clone()]);
    assert_eq!(s.commands(&none, &none), vec![json!({"type": "move", "dx": 0}), json!({"type": "attack", "pressed": false})]);
    // held for long: one press. Let go and pressed again between two looks: another
    assert_eq!(s.commands(&enter, &enter), vec![end.clone()]);
    assert!(s.commands(&enter, &none).is_empty());
    assert_eq!(s.commands(&enter, &enter), vec![end.clone()]);
    // its other key while this one stays down: no other press
    assert!(s.commands(&|k| matches!(k, "Enter" | "E"), &|k| k == "E").is_empty());
    assert!(s.commands(&none, &none).is_empty());
    // it went down while nobody looked (the game waited) and is held now
    assert_eq!(s.commands(&enter, &none), vec![end.clone()]);
    // at the first look after a load: a key held all the while is no press, one that went down is
    s.forget();
    assert!(!s.commands(&enter, &none).contains(&end));
    s.forget();
    assert!(s.commands(&enter, &enter).contains(&end));
}

#[test]
fn each_refused_command_is_told_once_however_many_are_held() {
    let mut s = InputState::new(Look::parse(r#"{"input": {
        "axes": [{"command": "steer", "field": "dir", "with": {"player": 1}, "neg": ["W"], "pos": ["S"]},
                 {"command": "steer", "field": "dir", "with": {"player": 2}, "neg": ["Up"], "pos": ["Down"]}],
        "buttons": [{"command": "fire", "field": "on", "keys": ["Space"]}, {"command": "play", "keys": ["1"]}]}}"#).unwrap().input);
    let none = |_: &str| false;
    // nobody is there: all are refused at every look
    let mut told = |keys: &[&str]| -> Vec<bool> {
        let cmds = s.commands(&|k| keys.contains(&k), &none);
        assert_eq!(cmds.len(), 3, "{cmds:?}");
        cmds.iter().map(|c| s.refused(c)).collect()
    };
    assert_eq!(told(&["S", "Down", "Space"]), [true; 3]);
    assert_eq!(told(&["S", "Down", "Space"]), [false; 3]);
    assert_eq!(told(&["S", "Down", "Space"]), [false; 3]);
    // another wish of the second player's alone
    assert_eq!(told(&["S", "Up", "Space"]), [false, true, false]);
    assert_eq!(told(&["S", "Up", "Space"]), [false; 3]);
    // a press is told each time: it is not tried again
    let play = json!({"type": "play"});
    assert!(s.refused(&play) && s.refused(&play));
}

#[test]
fn entries_that_cannot_both_work_are_refused() {
    let input = |s: &str| Look::parse(&format!(r#"{{"input": {s}}}"#)).unwrap_err();
    let twice = input(r#"{"axes": [{"command": "move", "field": "dx", "neg": ["Left"], "pos": ["Right"]}, {"command": "move", "field": "dx", "neg": ["A"], "pos": ["D"]}]}"#);
    assert!(twice.contains("move.dx is there twice"), "{twice}");
    assert!(input(r#"{"buttons": [{"command": "a", "with": {"on": 1}, "field": "on", "keys": ["A"]}]}"#).contains("the field the keys set"));
    assert!(input(r#"{"buttons": [{"command": "a", "with": {"type": "b"}, "keys": ["A"]}]}"#).contains("not \"type\""));
}

#[test]
fn names_of_levels_and_saves_are_of_any_language_and_stay_in_their_folder() {
    use dive_play::look::plain_name;
    for good in ["cave_1", "첫 번째 방", "レベル１", "1-2", "v1.2", "été", "บทที่ 1", "कहानी", "Boss (hard)", "it's over", "a..b", "1장...시작"] {
        assert!(plain_name(good), "{good}");
    }
    for bad in ["", "..", "a/b", "a\\b", "../x", ".x", "..x", "x.", "x..", " x", "C:x", "a\nb", "a*", "a?", "a\"", "a|b", "<a>"] {
        assert!(!plain_name(bad), "{bad:?}");
    }
}

#[test]
fn bad_looks_are_refused() {
    assert!(Look::parse(r###"{"tiles": {"##": {"color": "#ffffff"}}}"###).is_err());
    assert!(Look::parse(r##"{"kinds": {"player": {"color": "blue"}}}"##).is_err());
    assert!(Look::parse(r##"{"background": "#12345"}"##).is_err());
    assert!(Look::parse("{}").is_ok());
}
