//! Key names (look.json) and the window's own reading of keys.

use super::*;

/// look.json key names -> what is held.
pub fn key_held(i: &egui::InputState, name: &str) -> Option<bool> {
    // (the left Shift, Control and Alt: the system's word first, a key event of theirs can get lost;
    // a system that does not say which of the two it is means the left one. The right ones are asked
    // like any key: a right Alt that types signs (AltGr) is no Alt to the system, which then says
    // nothing of the left one either)
    let left = |on: bool, left: Key, right: Key| on && (!i.key_down(right) || i.key_down(left));
    Some(match name {
        "LeftShift" => left(i.modifiers.shift, Key::ShiftLeft, Key::ShiftRight),
        "LeftControl" => left(i.modifiers.ctrl, Key::ControlLeft, Key::ControlRight),
        "LeftAlt" if i.key_down(Key::AltRight) => i.key_down(Key::AltLeft),
        "LeftAlt" => i.modifiers.alt,
        _ => i.key_down(key_of(name)?),
    })
}

/// The keys down in one window: by the place on the keyboard, the name each had when it went down.
#[derive(Clone, Default)]
struct Down {
    frame: u64,
    keys: std::collections::HashMap<Key, Key>,
}

/// egui names a key by what it types, so "1" is "!" while Shift is held, and "1" again when Shift is
/// let go first: "1" would not be seen, and "!" would stay down for good. On a French keyboard "4"
/// types "'" even without Shift. A game's digits and signs are places on the keyboard: here such a
/// key gets the name of its place, and keeps it until it goes up. (A letter is what the key types.)
/// Once a frame in each window, before anyone reads the keys.
pub(super) fn plain_keys(ctx: &egui::Context) {
    plain_keys_with(ctx, &shift_down);
}

/// Has the system this Shift key down? Windows sends nothing when the first of two Shift keys that
/// are down goes up, so there it is asked.
#[cfg(windows)]
fn shift_down(key: Key) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetKeyState(key: i32) -> i16;
    }
    // SAFETY: a number in, a number out (the state as of the last message this thread took)
    unsafe { GetKeyState(if key == Key::ShiftRight { 0xA1 } else { 0xA0 }) < 0 }
}

#[cfg(not(windows))]
fn shift_down(_key: Key) -> bool {
    true
}

/// `shift_down`: asked only when both Shift keys are down.
pub(super) fn plain_keys_with(ctx: &egui::Context, shift_down: &dyn Fn(Key) -> bool) {
    let id = Id::unique("dive_keys_down").with(ctx.viewport_id());
    let mut down = ctx.data(|d| d.get_temp::<Down>(id)).unwrap_or_default();
    let frame = ctx.cumulative_frame_nr() + 1;
    if down.frame == frame {
        return;
    }
    down.frame = frame;
    const SHIFTS: [Key; 2] = [Key::ShiftLeft, Key::ShiftRight];
    let both = |down: &Down| SHIFTS.iter().all(|k| down.keys.contains_key(k));
    let mut two = both(&down);
    ctx.input_mut(|i| {
        let egui::InputState { events, keys_down, .. } = i;
        for e in events.iter_mut() {
            let typed = if let egui::Event::Key { key, .. } = e { Some(*key) } else { None };
            match e {
                egui::Event::Key { key, physical_key: Some(place), pressed: true, repeat, .. } => {
                    let before = down.keys.get(place).copied();
                    let name = before.unwrap_or(if symbol(*key) && symbol(*place) { *place } else { *key });
                    *repeat = before.is_some();
                    keys_down.remove(key);
                    keys_down.insert(name);
                    *key = name;
                    down.keys.insert(*place, name);
                }
                egui::Event::Key { key, physical_key: Some(place), pressed: false, .. } => {
                    if let Some(name) = down.keys.remove(place) {
                        *key = name;
                    }
                    keys_down.remove(key);
                }
                // (Wayland says nothing of the keys then, and one that repeats came in this same frame)
                egui::Event::WindowFocused(false) => {
                    down.keys.clear();
                    keys_down.clear();
                }
                _ => {}
            }
            // (what this key types can be the name of another place, and the key there still down)
            keys_down.extend(typed.filter(|t| down.keys.values().any(|name| name == t)));
            two |= both(&down);
        }
        // (the one that went up unsaid would be down for good; asked too when the other one has gone
        // up by now)
        for k in SHIFTS.iter().filter(|k| two && !shift_down(**k)) {
            keys_down.remove(k);
            down.keys.remove(k);
        }
    });
    ctx.data_mut(|d| d.insert_temp(id, down));
}

/// Is something being written in this window, or was it when this frame began? The Esc and the Enter
/// that end it are the field's still: egui takes the keyboard from it before anybody else can ask.
pub(super) fn writing(ctx: &egui::Context) -> bool {
    // the frame it was last asked in, what held before that frame, and what holds now
    type Asked = (u64, bool, bool);
    let (id, frame, now) = (Id::unique("dive_writing").with(ctx.viewport_id()), ctx.cumulative_frame_nr() + 1, ctx.memory(|m| m.focused().is_some()));
    ctx.data_mut(|d| {
        let asked = d.get_temp_mut_or_default::<Asked>(id);
        *asked = (frame, if asked.0 == frame { asked.1 } else { asked.2 }, now);
        asked.1 || now
    })
}

/// A tap on a touchpad goes down and up at once, both in one frame. The developer window sees them
/// apart, like a click: first it goes down, then what that ends is ended (a number half written is
/// written), then it goes up, and what is under it does what it does.
#[derive(Default)]
pub(super) struct Taps {
    /// what is still to come in each window, and in how many frames
    later: Vec<(egui::ViewportId, u8, Vec<egui::Event>)>,
}

impl egui::Plugin for Taps {
    fn debug_name(&self) -> &'static str {
        "dive_taps"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let id = input.viewport_id;
        if let Some(n) = self.later.iter().position(|l| l.0 == id) {
            let (_, wait, mut events) = self.later.remove(n);
            events.append(&mut input.events);
            if wait > 0 {
                self.later.push((id, wait - 1, events));
                return ctx.request_repaint_of(id);
            }
            input.events = events;
        }
        let mut down = Vec::new();
        let up = input.events.iter().position(|e| match e {
            egui::Event::PointerButton { button, pressed, .. } => {
                down.extend(pressed.then_some(*button));
                !pressed && down.contains(button)
            }
            _ => false,
        });
        if let Some(n) = up {
            self.later.push((id, 1, input.events.split_off(n)));
            ctx.request_repaint_of(id);
        }
    }
}

/// A run that is to make pictures: nothing of a hand reaches its windows, so that the pictures are
/// the same wherever the PC's mouse lies and whoever works there meanwhile.
pub(super) struct NoHands;

impl egui::Plugin for NoHands {
    fn debug_name(&self) -> &'static str {
        "dive_no_hands"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        input.events.retain(|e| matches!(e, egui::Event::WindowFocused(_)));
        input.hovered_files.clear();
        input.dropped_files.clear();
    }
}

/// A digit or a sign: what a key types depends on Shift and on the country's keyboard.
fn symbol(k: Key) -> bool {
    use Key::*;
    matches!(k, Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9 | Colon | Comma | Backslash | Slash | Pipe | Questionmark
        | Exclamationmark | OpenBracket | CloseBracket | OpenCurlyBracket | CloseCurlyBracket | Backtick | Minus | Period | Plus | Equals | Semicolon | Quote)
}

/// How far the wheel was turned this frame: 1 for a notch (up is positive), parts of it from a
/// touchpad. Not egui's own scrolling, which spreads a notch over many frames and keeps it from a
/// game while Control (zoom) or Shift (sideways) is held.
pub(super) fn wheel(i: &egui::InputState) -> f32 {
    i.events.iter().filter_map(|e| match e {
        egui::Event::MouseWheel { unit, delta, modifiers, .. } => {
            let d = if modifiers.shift && delta.y == 0.0 { delta.x } else { delta.y };
            Some(d * match unit {
                egui::MouseWheelUnit::Line => 1.0,
                egui::MouseWheelUnit::Point => 1.0 / 40.0,
                egui::MouseWheelUnit::Page => 10.0,
            })
        }
        _ => None,
    }).sum()
}

/// The key went down now. Not the system's key repeat (egui's `key_pressed` counts those: a held
/// Esc would open and close a menu over and over).
pub(super) fn key_hit(i: &egui::InputState, key: Key) -> bool {
    i.events.iter().any(|e| matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key))
}

/// A press of `key` taken out of this frame's input: whoever asks later (a menu, a text box)
/// does not see it.
pub(super) fn take_key(ctx: &egui::Context, key: Key) -> bool {
    ctx.input_mut(|i| {
        let hit = key_hit(i, key);
        i.events.retain(|e| !matches!(e, egui::Event::Key { key: k, pressed: true, .. } if *k == key));
        hit
    })
}

/// The keys whose names are words. (The others: the letters, the digits, F1 to F12.)
const NAMED: [(&str, Key); 32] = [
    ("Left", Key::ArrowLeft), ("Right", Key::ArrowRight), ("Up", Key::ArrowUp), ("Down", Key::ArrowDown),
    ("Space", Key::Space), ("Enter", Key::Enter), ("Tab", Key::Tab), ("Escape", Key::Escape), ("Backspace", Key::Backspace),
    ("Insert", Key::Insert), ("Delete", Key::Delete), ("Home", Key::Home), ("End", Key::End), ("PageUp", Key::PageUp), ("PageDown", Key::PageDown),
    ("Minus", Key::Minus), ("Equals", Key::Equals), ("LeftBracket", Key::OpenBracket), ("RightBracket", Key::CloseBracket),
    ("Backslash", Key::Backslash), ("Semicolon", Key::Semicolon), ("Quote", Key::Quote), ("Comma", Key::Comma), ("Period", Key::Period),
    ("Slash", Key::Slash), ("Backtick", Key::Backtick), ("LeftShift", Key::ShiftLeft), ("RightShift", Key::ShiftRight),
    ("LeftControl", Key::ControlLeft), ("RightControl", Key::ControlRight), ("LeftAlt", Key::AltLeft), ("RightAlt", Key::AltRight),
];

/// The keyboard key of a key name.
pub(super) fn key_of(name: &str) -> Option<Key> {
    if let Some((_, k)) = NAMED.iter().find(|(n, _)| *n == name) {
        return Some(*k);
    }
    let one = name.len() == 1 && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    let f = name.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n) && name == format!("F{n}"));
    (one || f).then(|| Key::from_name(name)).flatten()
}

/// Every key name there is (the input hook gets the held ones).
pub(super) fn all_keys() -> Vec<String> {
    NAMED.iter().map(|(n, _)| n.to_string()).chain(('0'..='9').chain('A'..='Z').map(|c| c.to_string())).chain((1..=12).map(|n| format!("F{n}"))).collect()
}

/// Every key name look.json may use (checked when the look is loaded).
pub fn key_known(name: &str) -> bool {
    key_of(name).is_some() || crate::pad::known(name)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Stage, Thing, Vals, Win};
    use super::*;
    use crate::pad::PadNow;
    use dive_core::{Game, JsonScene, World};

    /// A key event as the system gives it: what the key types now, its place, and Shift, Control
    /// and Alt as the system has them.
    fn key(key: Key, place: Key, pressed: bool, modifiers: egui::Modifiers) -> [egui::Event; 2] {
        [egui::Event::ModifiersChanged(modifiers), egui::Event::Key { key, physical_key: Some(place), pressed, repeat: false, modifiers }]
    }

    /// One frame with these events, its keys read by `read`.
    fn frame_of(ctx: &egui::Context, events: Vec<egui::Event>, read: &dyn Fn(&egui::Context), look: &mut dyn FnMut(&egui::Context)) {
        super::super::testing::frame(ctx, egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
            read(ui.ctx());
            read(ui.ctx()); // (a second reader of the same frame changes nothing)
            look(ui.ctx());
        });
    }

    /// One frame in which these keys go down or up: (name now, place, down, with Shift).
    fn frame(ctx: &egui::Context, keys: &[(Key, Key, bool, bool)], look: &mut dyn FnMut(&egui::Context)) {
        let events = keys.iter().flat_map(|&(k, place, pressed, shift)| key(k, place, pressed, egui::Modifiers { shift, ..Default::default() })).collect();
        frame_of(ctx, events, &plain_keys, look);
    }

    /// The names of all keys held now.
    fn all_held(ctx: &egui::Context) -> Vec<String> {
        ctx.input(|i| all_keys().into_iter().filter(|k| key_held(i, k) == Some(true)).collect())
    }

    #[test]
    fn a_run_that_makes_pictures_sees_no_mouse_and_no_keys() {
        let at = egui::pos2(20.0, 20.0);
        let hands = || {
            let mut all = vec![egui::Event::PointerMoved(at), egui::Event::Text("a".into()),
                               egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }];
            all.extend(key(Key::A, Key::A, true, Default::default()));
            all
        };
        for alone in [false, true] {
            let ctx = egui::Context::default();
            if alone {
                ctx.add_plugin(NoHands);
            }
            for _ in 0..3 {
                frame_of(&ctx, hands(), &plain_keys, &mut |_| ());
            }
            ctx.input(|i| assert_eq!((i.pointer.latest_pos().is_none(), i.pointer.any_down(), i.keys_down.is_empty(), i.events.is_empty(), i.focused),
                                     (alone, !alone, alone, alone, true)));
        }
    }

    #[test]
    fn a_digit_is_the_same_key_with_shift_and_goes_up_whatever_it_is_called_then() {
        let ctx = egui::Context::default();
        let held = |ctx: &egui::Context, n: &str| ctx.input(|i| key_held(i, n)) == Some(true);
        frame(&ctx, &[(Key::ShiftLeft, Key::ShiftLeft, true, true)], &mut |c| assert!(held(c, "LeftShift") && !held(c, "RightShift")));
        // Shift+1 types "!"
        frame(&ctx, &[(Key::Exclamationmark, Key::Num1, true, true)], &mut |c| {
            assert!(held(c, "1") && c.input(|i| key_hit(i, Key::Num1)));
        });
        // the system repeats it: held, not pressed again
        frame(&ctx, &[(Key::Exclamationmark, Key::Num1, true, true)], &mut |c| assert!(held(c, "1") && !c.input(|i| key_hit(i, Key::Num1))));
        // Shift up first, then "1" goes up under its other name: nothing stays down
        frame(&ctx, &[(Key::ShiftLeft, Key::ShiftLeft, false, false)], &mut |c| assert!(held(c, "1") && !held(c, "LeftShift")));
        frame(&ctx, &[(Key::Num1, Key::Num1, false, false)], &mut |c| assert!(!held(c, "1") && c.input(|i| i.keys_down.is_empty())));
        // ... and the other way: down without Shift, up with it, on a keyboard where "/" is on 7
        frame(&ctx, &[(Key::Num7, Key::Num7, true, false)], &mut |c| assert!(held(c, "7")));
        frame(&ctx, &[(Key::ShiftRight, Key::ShiftRight, true, true), (Key::Slash, Key::Num7, false, true)],
              &mut |c| assert!(!held(c, "7") && !held(c, "Slash") && held(c, "RightShift") && !held(c, "LeftShift")));
        // down and up within one frame
        frame(&ctx, &[(Key::ShiftRight, Key::ShiftRight, false, false), (Key::A, Key::A, true, false), (Key::A, Key::A, false, false)],
              &mut |c| assert!(!held(c, "A") && c.input(|i| key_hit(i, Key::A) && i.keys_down.is_empty())));
    }

    #[test]
    fn a_digit_or_a_sign_is_a_place_on_every_keyboard_and_a_letter_is_what_is_typed() {
        for (what, typed, place, name) in [
            ("4 on a French keyboard", Key::Quote, Key::Num4, "4"), ("6 on it", Key::Minus, Key::Num6, "6"),
            ("! on it", Key::Exclamationmark, Key::Slash, "Slash"), ("A on it", Key::A, Key::Q, "A"),
            ("+ on a German one", Key::Plus, Key::CloseBracket, "RightBracket"), ("- on it", Key::Minus, Key::Slash, "Slash"),
            ("the number pad's 4 as an arrow", Key::ArrowLeft, Key::Num4, "Left"),
        ] {
            let ctx = egui::Context::default();
            frame(&ctx, &[(typed, place, true, false)], &mut |c| {
                assert_eq!(all_held(c), [name], "{what}");
                assert!(c.input(|i| key_hit(i, key_of(name).unwrap())), "{what}");
            });
            frame(&ctx, &[(typed, place, false, false)], &mut |c| assert!(c.input(|i| i.keys_down.is_empty()), "{what}: up again"));
        }
        // a Japanese one, where the place of "]" types "[": the key at the place of "[" stays down meanwhile
        let ctx = egui::Context::default();
        for (place, down, held) in [(Key::OpenBracket, true, &["LeftBracket"][..]), (Key::CloseBracket, true, &["LeftBracket", "RightBracket"]),
                                    (Key::CloseBracket, false, &["LeftBracket"]), (Key::OpenBracket, false, &[])] {
            frame(&ctx, &[(Key::OpenBracket, place, down, false)], &mut |c| assert_eq!(all_held(c), held, "{place:?} {down}"));
        }
    }

    #[test]
    fn the_right_hand_keys_are_held_whatever_the_system_says_of_shift_control_and_alt() {
        let alt = egui::Modifiers { alt: true, ..Default::default() };
        let ctx = egui::Context::default();
        let now = |keys: &[(Key, bool, egui::Modifiers)]| {
            let mut held = Vec::new();
            frame_of(&ctx, keys.iter().flat_map(|&(k, down, m)| key(k, k, down, m)).collect(), &plain_keys, &mut |c| held = all_held(c));
            held
        };
        // a right Alt that types signs (AltGr) is no Alt to the system, nor is any other beside it
        let none = egui::Modifiers::default();
        assert_eq!(now(&[(Key::AltRight, true, none)]), ["RightAlt"]);
        assert_eq!(now(&[(Key::AltLeft, true, none)]), ["LeftAlt", "RightAlt"]);
        assert_eq!(now(&[(Key::AltRight, false, alt)]), ["LeftAlt"]);
        assert!(now(&[(Key::AltLeft, false, none)]).is_empty());
        // the same with Control and Shift
        assert_eq!(now(&[(Key::ControlRight, true, none), (Key::ShiftRight, true, none)]), ["RightShift", "RightControl"]);
        assert!(now(&[(Key::ControlRight, false, none), (Key::ShiftRight, false, none)]).is_empty());
        // a system that says "Alt" and not which one means the left one
        let mut held = Vec::new();
        frame_of(&ctx, vec![egui::Event::ModifiersChanged(alt)], &plain_keys, &mut |c| held = all_held(c));
        assert_eq!(held, ["LeftAlt"]);
    }

    #[test]
    fn a_shift_let_go_while_the_other_is_held_goes_up_though_nothing_says_so() {
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        // (`really`: the Shift keys that are down, as the system answers when it is asked)
        let run = |ctx: &egui::Context, events: Vec<egui::Event>, really: &[Key]| {
            let (mut held, asked) = (Vec::new(), std::cell::Cell::new(false));
            let ask = |k: Key| {
                asked.set(true);
                really.contains(&k)
            };
            frame_of(ctx, events, &|c| plain_keys_with(c, &ask), &mut |c| held = all_held(c));
            (held, asked.get())
        };
        let (left, right) = (Key::ShiftLeft, Key::ShiftRight);
        for (first, name, other, other_name) in [(left, "LeftShift", right, "RightShift"), (right, "RightShift", left, "LeftShift")] {
            let ctx = egui::Context::default();
            let down = |k: Key| key(k, k, true, shift).to_vec();
            assert_eq!(run(&ctx, down(first), &[first]), (vec![name.to_string()], false), "one Shift: its events are enough");
            assert_eq!(run(&ctx, down(other), &[left, right]).0, ["LeftShift", "RightShift"]);
            assert_eq!(run(&ctx, Vec::new(), &[left, right]).0, ["LeftShift", "RightShift"]);
            // the first goes up and nothing says so
            assert_eq!(run(&ctx, Vec::new(), &[other]).0, [other_name]);
            let up = key(other, other, false, egui::Modifiers::default()).to_vec();
            assert_eq!(run(&ctx, up.clone(), &[]), (Vec::new(), false));
            // both within one frame: only the other one's going up is said
            run(&ctx, [down(first), down(other)].concat(), &[left, right]);
            assert!(run(&ctx, up, &[]).0.is_empty());
            assert!(ctx.input(|i| i.keys_down.is_empty()), "nothing stays down");
        }
    }

    type W = World<Thing, Vals, JsonScene>;

    /// The stage with an input hook that sends on what it is told: the keys held, those that went down,
    /// and the first pad's buttons that did.
    struct Told;

    impl Game for Told {
        type E = Thing;
        type G = Vals;
        type Scene = JsonScene;
        const NAME: &'static str = "stage";
        const CUSTOM_INPUT: bool = true;
        fn scene(text: &str, name: &str) -> Result<JsonScene, String> { Stage::scene(text, name) }
        fn new_globals() -> Vals { Stage::new_globals() }
        fn populate(w: &mut W) -> Result<(), String> { Stage::populate(w) }
        fn input(_: &W, i: &dive_core::Input) -> Vec<Value> {
            vec![set("told", json!([i.keys_held, i.keys_pressed, i.pads.first().map_or(&[][..], |p| &p.pressed)]))]
        }
        fn command(w: &mut W, c: &Value) { Stage::command(w, c) }
        fn validate(w: &W, c: &Value) -> Result<(), String> { Stage::validate(w, c) }
        fn systems(w: &mut W) { Stage::systems(w) }
        fn describe() -> Value { Stage::describe() }
    }

    /// The stage's one command.
    fn set(what: &str, to: Value) -> Value {
        json!({"type": "set", "what": what, "to": to})
    }

    /// The window of this game with this look.json.
    fn win<GM: Game + 'static>(mut look: Value) -> Win {
        let mut w = Win::over::<GM>(json!([{"name": "t", "parts": []}]));
        look["view"] = json!({"unit_px": 1});
        w.app.play.set_look(Look::parse(&look.to_string()).unwrap()).unwrap();
        w
    }

    /// A frame of the game's window in which these keys go down or up, one after the other, and then so
    /// many ticks: the game's commands in them.
    fn turn(w: &mut Win, keys: &[(Key, bool)], ticks: i64) -> Vec<Value> {
        let t = w.app.play.s.live_tick();
        let events = keys.iter().flat_map(|&(k, down)| key(k, k, down, egui::Modifiers::default())).collect();
        let Win { app, ctx, .. } = &mut *w;
        frame_of(ctx, events, &plain_keys, &mut |c| {
            let held = app.keys(c);
            app.advance(ticks, &|k| held.iter().any(|h| h == k));
        });
        (t..t + ticks).flat_map(|t| w.app.play.s.commands_at(t)).filter(|c| c["type"] != "pause").cloned().collect()
    }

    /// The next frame finds this pad: the buttons it holds, and those pressed since the frame before.
    fn pad(w: &mut Win, held: &[&str], hit: &[&str]) {
        let names = |l: &[&str]| l.iter().map(|b| b.to_string()).collect();
        w.app.pads.given.push_back(vec![PadNow { held: names(held), hit: names(hit), ..Default::default() }]);
    }

    const TAP: [(Key, bool); 2] = [(Key::E, true), (Key::E, false)];

    /// A look.json with a button that ends the turn at each press.
    fn turns(keys: Value) -> Value {
        json!({"input": {"buttons": [{"command": "set", "with": {"what": "turn", "to": "over"}, "keys": keys}]}, "pause_menu": "stop",
               "menus": {"stop": {"items": [{"text": "go on", "do": "resume"}]}}})
    }

    #[test]
    fn a_tap_between_two_ticks_is_told_once_and_the_next_press_again() {
        let mut look = turns(json!(["E"]));
        look["input"]["axes"] = json!([{"command": "set", "field": "to", "with": {"what": "dx"}, "neg": ["Left"], "pos": ["Right"]}]);
        look["input"]["buttons"].as_array_mut().unwrap().insert(0, json!({"command": "set", "field": "to", "with": {"what": "fire"}, "keys": ["Space"]}));
        let (mut w, over) = (win::<Stage>(look), set("turn", json!("over")));
        // down in one frame, up in the next, and no tick in either
        turn(&mut w, &[(Key::E, true)], 0);
        turn(&mut w, &[(Key::E, false)], 0);
        assert_eq!(turn(&mut w, &[], 1), [over.clone()]);
        assert!(turn(&mut w, &[], 1).is_empty(), "once");
        // within one frame; what has a field is held for a tick and let go at the next
        turn(&mut w, &[(Key::Space, true), (Key::Space, false), (Key::ArrowRight, true), (Key::ArrowRight, false)], 0);
        assert_eq!(turn(&mut w, &[], 1), [set("dx", json!(1)), set("fire", json!(true))]);
        assert_eq!(turn(&mut w, &[], 1), [set("dx", json!(0)), set("fire", json!(false))]);
        // held for long is one press; let go and pressed again between two ticks is another
        assert_eq!([turn(&mut w, &[(Key::E, true)], 1), turn(&mut w, &[], 1)].concat(), [over.clone()]);
        turn(&mut w, &[(Key::E, false)], 0);
        assert_eq!(turn(&mut w, &[(Key::E, true)], 1), [over]);
    }

    #[test]
    fn what_is_pressed_while_something_else_has_the_keys_is_not_played_later() {
        let (mut w, over) = (win::<Stage>(turns(json!(["E", "PadA"]))), set("turn", json!("over")));
        // a tap of the key and one of the pad's button
        let tap = |w: &mut Win, more: &[(Key, bool)], ticks: i64| {
            pad(w, &[], &["PadA"]);
            turn(w, &[&TAP, more].concat(), ticks)
        };
        let nothing_later = |w: &mut Win, what: &str| {
            for _ in 0..3 {
                pad(w, &[], &[]);
                assert!(turn(w, &[], 1).is_empty(), "{what}");
            }
        };
        // (each time just before, with no tick in between, and then while it has them)
        // the developer tools' stop
        tap(&mut w, &[], 0);
        w.app.paused = true;
        tap(&mut w, &[], 0);
        w.app.run_ticks(Vec::new());
        w.app.paused = false;
        nothing_later(&mut w, "stopped");
        // the prompt: the game goes on meanwhile
        tap(&mut w, &[], 0);
        w.ctx.memory_mut(|m| m.request_focus(prompt_id()));
        assert!(tap(&mut w, &[], 1).is_empty(), "written");
        w.ctx.memory_mut(|m| m.surrender_focus(prompt_id()));
        nothing_later(&mut w, "written");
        // looking back
        tap(&mut w, &[], 0);
        w.app.look(1);
        assert!(w.app.play.s.looking());
        tap(&mut w, &[], 1);
        w.app.look_end();
        nothing_later(&mut w, "looking back");
        // a menu (these rules take commands in its paused ticks too)
        tap(&mut w, &[(Key::Escape, true), (Key::Escape, false)], 0);
        assert!(w.app.menu.is_some());
        assert!(tap(&mut w, &[], 1).is_empty(), "a menu");
        w.app.menu = None;
        nothing_later(&mut w, "a menu");
        // and the keys and the pad are the game's again
        turn(&mut w, &TAP, 0);
        assert_eq!(turn(&mut w, &[], 1), [over.clone()]);
        pad(&mut w, &[], &["PadA"]);
        assert_eq!(turn(&mut w, &[], 1), [over]);
    }

    /// What was recorded of the menus so far: [tick, key, the item it stood on or chose].
    fn of_menus(w: &mut Win) -> Value {
        let rep = w.app.play.s.make_report("x", "r001", "b").unwrap();
        rep["menu_inputs"].as_array().into_iter().flatten().map(|i| json!([i["tick"], i["input"]["key"], i["input"].get("chose").unwrap_or(&i["input"]["on"])])).collect()
    }

    #[test]
    fn what_a_menu_gets_is_recorded_and_the_rules_do_not_get_it() {
        let mut look = turns(json!(["E"]));
        look["menus"]["stop"]["items"] = json!([{"text": "go on", "do": "resume"}, {"text": "keys", "do": "keys"}]);
        let mut w = win::<Stage>(look);
        turn(&mut w, &[], 3);
        assert_eq!(of_menus(&mut w), json!([]));
        w.app.open_menu("stop");
        turn(&mut w, &[], 2);
        let tap = |k: Key| [(k, true), (k, false)];
        // (these rules take commands in a paused tick too: they get none of it)
        assert!(turn(&mut w, &TAP, 1).is_empty());
        assert!(turn(&mut w, &tap(Key::ArrowDown), 1).is_empty());
        assert!(turn(&mut w, &tap(Key::ArrowUp), 1).is_empty());
        assert!(turn(&mut w, &tap(Key::Enter), 1).is_empty());
        assert!(w.app.menu.is_none());
        turn(&mut w, &[], 2);
        let all = json!([[5, "E", "go on"], [6, "Down", "keys"], [7, "Up", "go on"], [8, "Enter", "go on"]]);
        assert_eq!(of_menus(&mut w), all);
        // the timeline has a mark for each, and says what it was
        let s = &w.app.play.s;
        assert!((5..=8).all(|t| s.command_ticks().contains(&t)), "{:?}", s.command_ticks());
        assert_eq!(s.told_at(6).into_iter().map(super::super::time::command_text).collect::<Vec<_>>(), ["메뉴 stop: Down"]);
        assert!(s.told_at(8).into_iter().any(|c| super::super::time::command_text(c) == "메뉴 stop: Enter → go on"));
        // the report, opened again, has them too, and its states agree
        let rep = w.app.play.s.make_report("x", "r001", "b").unwrap();
        let mut again = Session::from_report(Box::new(crate::backend::InProc::<Stage>::new()), &rep).unwrap();
        assert_eq!((again.mismatch, &again.make_report("x", "r001", "b").unwrap()["menu_inputs"]), (None, &rep["menu_inputs"]));
        // played on from an earlier moment, what came after it is gone
        w.app.look(6);
        w.app.play_from_look();
        assert_eq!(of_menus(&mut w), json!([all[0]]));
    }

    #[test]
    fn the_report_key_works_over_a_menu() {
        let tap = |k: Key| [(k, true), (k, false)];
        let open = |tools: bool| {
            let mut w = win::<Stage>(turns(json!(["E"])));
            w.app.tools = tools;
            w.app.open_menu("stop");
            turn(&mut w, &[], 1);
            w
        };
        // with the tools the game waits for the words in the prompt, and the menu with it
        let mut w = open(true);
        turn(&mut w, &tap(Key::F12), 0);
        assert!(w.app.reporting && w.app.focus_prompt && w.app.stands());
        turn(&mut w, &tap(Key::Enter), 0);
        assert!(w.app.menu.is_some(), "the menu stands too");
        // Esc gives the report up and leaves the menu; then the menu has the keys again
        turn(&mut w, &tap(Key::Escape), 0);
        assert!(!w.app.reporting && w.app.menu.is_some());
        turn(&mut w, &tap(Key::Enter), 0);
        assert!(w.app.menu.is_none());
        // without them it is filed at once
        let mut w = open(false);
        turn(&mut w, &tap(Key::F12), 0);
        assert_eq!((w.app.reports.len(), w.app.reporting, w.app.menu.is_some()), (1, false, true));
        // where the key screen waits for a key, it is that key
        let mut w = open(true);
        w.app.remap = Some((0, true));
        turn(&mut w, &tap(Key::F12), 0);
        assert!(!w.app.reporting && w.app.play.keys.contains(&"F12".to_string()));
    }

    #[test]
    fn the_input_hook_is_told_of_a_tap_too() {
        let mut w = win::<Told>(json!({}));
        let told = |held: &[&str], pressed: &[&str], pad: &[&str]| [set("told", json!([held, pressed, pad]))];
        pad(&mut w, &[], &["PadB"]);
        turn(&mut w, &TAP, 0);
        pad(&mut w, &[], &[]);
        assert_eq!(turn(&mut w, &[], 1), told(&[], &["E"], &["PadB"]));
        assert_eq!(turn(&mut w, &[(Key::E, true)], 1), told(&["E"], &["E"], &[]));
        assert_eq!(turn(&mut w, &[], 1), told(&["E"], &[], &[]));
    }

    #[test]
    fn start_opens_the_pause_menu_where_the_game_does_not_use_it() {
        for (keys, opens) in [(json!(["J"]), true), (json!(["J", "PadStart"]), false)] {
            for (held, hit) in [(&["PadStart"][..], &[][..]), (&[], &["PadStart"])] {
                let mut w = win::<Stage>(turns(keys.clone()));
                pad(&mut w, held, hit);
                let ran = turn(&mut w, &[], 1);
                assert_eq!((w.app.menu.is_some(), ran.len()), (opens, !opens as usize), "{keys} {held:?} {hit:?}");
            }
        }
    }

    #[test]
    fn the_key_that_looks_back_can_be_another_or_none() {
        for (own, key, name, back) in [(json!({}), Key::OpenBracket, "LeftBracket", true), (json!({"look_back": null}), Key::OpenBracket, "LeftBracket", false),
                                       (json!({"look_back": "F9"}), Key::F9, "F9", true), (json!({"look_back": "F9"}), Key::OpenBracket, "LeftBracket", false)] {
            // (rules that read the keys themselves: the window cannot know which ones)
            let mut w = win::<Told>(json!({"window_keys": own}));
            turn(&mut w, &[], 5);
            let ran = turn(&mut w, &[(key, true)], 1);
            assert_eq!(w.app.play.s.looking(), back, "{own} {name}");
            assert_eq!(ran, if back { vec![] } else { vec![set("told", json!([[name], [name], []]))] }, "{own} {name}");
        }
    }

    #[test]
    fn every_name_is_a_key_and_no_two_are_the_same_one() {
        let all = all_keys();
        let keys: std::collections::HashSet<Key> = all.iter().map(|n| key_of(n).unwrap_or_else(|| panic!("{n}"))).collect();
        assert_eq!(keys.len(), all.len());
        for bad in ["", "f1", "F0", "F13", "F01", "a", "Shift", "[", "é"] {
            assert!(!key_known(bad), "{bad}");
        }
        assert!(key_known("PadA") && key_known("RightShift") && key_known("Backspace") && key_known("Comma"));
    }
}
