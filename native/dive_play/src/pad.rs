//! Gamepads (gilrs). A pad's buttons have key names, so look.json's key lists take them next to
//! keyboard keys ("keys": ["Space", "PadA"]); the left stick and the d-pad also count as four
//! direction "keys". The input hook gets each pad's sticks and triggers as numbers too.
//!
//! Names: PadA PadB PadX PadY (the lower, right, left and upper face buttons), PadL1 PadR1
//! (shoulders), PadL2 PadR2 (triggers), PadL3 PadR3 (stick clicks), PadStart PadSelect,
//! PadUp PadDown PadLeft PadRight (d-pad or left stick past half way).

pub const NAMES: [&str; 16] = ["PadA", "PadB", "PadX", "PadY", "PadL1", "PadR1", "PadL2", "PadR2", "PadL3", "PadR3",
                               "PadStart", "PadSelect", "PadUp", "PadDown", "PadLeft", "PadRight"];

/// A stick counts as a direction key past this.
pub const STICK_ON: f32 = 0.5;
/// Stick values under this are 0 (worn sticks do not rest at the centre).
pub const DEAD: f32 = 0.15;
/// A press that waited longer than this to be asked for is no press any more.
const LONG_AGO: std::time::Duration = std::time::Duration::from_millis(250);

pub fn known(name: &str) -> bool {
    NAMES.contains(&name)
}

/// One pad at this moment. Sticks: x right is positive, y down is positive (as on screen).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadNow {
    pub held: Vec<String>,
    /// the buttons pressed since the last poll, let go by now or not
    pub hit: Vec<String>,
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub lt: f32,
    pub rt: f32,
}

impl PadNow {
    /// `buttons`: the names of the buttons held (d-pad included); sticks as the device gives
    /// them (y up positive), triggers 0..1.
    pub fn new(buttons: &[&str], lx: f32, ly: f32, rx: f32, ry: f32, lt: f32, rt: f32) -> PadNow {
        let dead = |v: f32| if v.abs() < DEAD { 0.0 } else { v.clamp(-1.0, 1.0) };
        let (left, right) = ([dead(lx), dead(-ly)], [dead(rx), dead(-ry)]);
        let mut held: Vec<String> = buttons.iter().map(|b| b.to_string()).collect();
        for (on, name) in [(left[0] <= -STICK_ON, "PadLeft"), (left[0] >= STICK_ON, "PadRight"),
                           (left[1] <= -STICK_ON, "PadUp"), (left[1] >= STICK_ON, "PadDown"),
                           (lt >= STICK_ON, "PadL2"), (rt >= STICK_ON, "PadR2")] {
            if on && !held.iter().any(|h| h == name) {
                held.push(name.to_string());
            }
        }
        PadNow { held, hit: Vec::new(), left, right, lt: lt.clamp(0.0, 1.0), rt: rt.clamp(0.0, 1.0) }
    }

    /// The buttons that went down since the poll before this one (`before`).
    pub fn went_down(&self, before: Option<&PadNow>) -> Vec<String> {
        let was = |b: &String| before.is_some_and(|p| p.held.contains(b));
        // (a trigger is held from half way on, and gilrs tells its press only further down: when it was
        // held already, that is still the same pull)
        let hit = self.hit.iter().filter(|b| !(matches!(b.as_str(), "PadL2" | "PadR2") && was(b)));
        hit.chain(self.held.iter().filter(|b| !self.hit.contains(b) && !was(b))).cloned().collect()
    }
}

/// The connected pads; none (and no error) where the system has no gamepad support.
pub struct Pads {
    g: Option<gilrs::Gilrs>,
    /// whose each place is: the second player stays the second when the first one's pad runs dry
    places: Vec<gilrs::GamepadId>,
    /// (tests) what the next polls find, without a pad
    #[cfg(test)]
    pub given: std::collections::VecDeque<Vec<PadNow>>,
}

/// The places of the pads connected now: each keeps the one it had; a new one takes a place whose
/// pad is gone, or the next. Places at the end whose pads are gone are given up.
fn seat<K: PartialEq + Copy>(places: &mut Vec<K>, connected: &[K]) {
    for id in connected {
        if !places.contains(id) {
            match places.iter().position(|p| !connected.contains(p)) {
                Some(free) => places[free] = *id,
                None => places.push(*id),
            }
        }
    }
    while places.last().is_some_and(|p| !connected.contains(p)) {
        places.pop();
    }
}

impl Pads {
    pub fn open() -> (Pads, Option<String>) {
        match gilrs::Gilrs::new() {
            Ok(g) => (Pads { g: Some(g), ..Pads::none() }, None),
            Err(e) => (Pads::none(), Some(format!("{e}"))),
        }
    }

    pub fn none() -> Pads {
        Pads { g: None, places: Vec::new(), #[cfg(test)] given: Default::default() }
    }

    /// Every pad now, by its place (one that is gone holds nothing until another takes its place).
    pub fn poll(&mut self) -> Vec<PadNow> {
        use gilrs::{Axis, Button, EventType};
        #[cfg(test)]
        if let Some(p) = self.given.pop_front() {
            return p;
        }
        let Some(g) = &mut self.g else { return Vec::new() };
        const MAP: [(Button, &str); 16] = [
            (Button::South, "PadA"), (Button::East, "PadB"), (Button::West, "PadX"), (Button::North, "PadY"),
            (Button::LeftTrigger, "PadL1"), (Button::RightTrigger, "PadR1"), (Button::LeftTrigger2, "PadL2"), (Button::RightTrigger2, "PadR2"),
            (Button::LeftThumb, "PadL3"), (Button::RightThumb, "PadR3"), (Button::Start, "PadStart"), (Button::Select, "PadSelect"),
            (Button::DPadUp, "PadUp"), (Button::DPadDown, "PadDown"), (Button::DPadLeft, "PadLeft"), (Button::DPadRight, "PadRight"),
        ];
        // gilrs updates its state from the events. A button pressed and let go since the last poll is
        // in them alone (not one of long ago: nobody polls while the window is minimized)
        let mut hit: Vec<(gilrs::GamepadId, &str)> = Vec::new();
        while let Some(e) = g.next_event() {
            if let EventType::ButtonPressed(b, _) = e.event {
                if !e.time.elapsed().is_ok_and(|t| t > LONG_AGO) {
                    hit.extend(MAP.iter().filter(|m| m.0 == b).map(|m| (e.id, m.1)));
                }
            }
        }
        let connected: Vec<gilrs::GamepadId> = g.gamepads().map(|(id, _)| id).collect();
        seat(&mut self.places, &connected);
        self.places.iter().map(|id| {
            let Some(p) = g.connected_gamepad(*id) else { return PadNow::default() };
            let buttons: Vec<&str> = MAP.iter().filter(|(b, _)| p.is_pressed(*b)).map(|(_, n)| *n).collect();
            let trig = |b: Button| p.button_data(b).map(|d| d.value()).unwrap_or(0.0);
            let now = PadNow::new(&buttons, p.value(Axis::LeftStickX), p.value(Axis::LeftStickY), p.value(Axis::RightStickX), p.value(Axis::RightStickY),
                                  trig(Button::LeftTrigger2), trig(Button::RightTrigger2));
            PadNow { hit: hit.iter().filter(|h| h.0 == *id).map(|h| h.1.to_string()).collect(), ..now }
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pad_keeps_its_place_when_another_goes() {
        let mut p: Vec<u32> = Vec::new();
        let mut now = |connected: &[u32]| {
            seat(&mut p, connected);
            p.clone()
        };
        assert_eq!(now(&[10, 20]), [10, 20]);
        assert_eq!(now(&[20]), [10, 20], "the first player's went away: the second stays the second");
        assert_eq!(now(&[20, 30]), [30, 20], "another pad is the first player's now");
        assert_eq!(now(&[30]), [30], "a place at the end is given up");
        assert_eq!(now(&[]), [0u32; 0]);
    }

    #[test]
    fn sticks_and_triggers_count_as_keys_past_half_way() {
        let p = PadNow::new(&["PadA"], 0.8, 0.1, -0.3, -0.9, 0.2, 0.7);
        assert_eq!(p.held, ["PadA", "PadRight", "PadR2"]);
        assert_eq!(p.left, [0.8, 0.0], "under the dead zone is 0");
        assert_eq!(p.right, [-0.3, 0.9], "down is positive, as on screen");
        // the d-pad and the stick say the same thing once
        assert_eq!(PadNow::new(&["PadUp"], 0.0, 1.0, 0.0, 0.0, 0.0, 0.0).held, ["PadUp"]);
        assert!(known("PadStart") && !known("PadZ"));
        assert!(Pads::none().poll().is_empty());
    }

    #[test]
    fn a_button_went_down_once_whether_it_is_still_held_or_up_again() {
        let names = |l: &[&str]| l.iter().map(|b| b.to_string()).collect::<Vec<_>>();
        let now = |held: &[&str], hit: &[&str]| PadNow { held: names(held), hit: names(hit), ..Default::default() };
        let before = now(&["PadA", "PadX"], &["PadX"]);
        let went = |held: &[&str], hit: &[&str]| now(held, hit).went_down(Some(&before));
        assert_eq!(went(&["PadA", "PadB"], &["PadB"]), ["PadB"]);
        assert_eq!(went(&["PadA"], &["PadB"]), ["PadB"], "up again since the poll before");
        assert_eq!(went(&["PadA"], &["PadA"]), ["PadA"], "let go and pressed again");
        assert!(went(&["PadA", "PadX"], &[]).is_empty(), "held all the while");
        assert_eq!(went(&["PadLeft"], &[]), ["PadLeft"], "a stick past half way is no button's press");
        assert_eq!(now(&["PadA"], &[]).went_down(None), ["PadA"], "a pad not there before");
        // a trigger is held from half way on, and its press is told further down: one slow pull
        let (up, half, down) = (now(&[], &[]), now(&["PadR2"], &[]), now(&["PadR2"], &["PadR2"]));
        assert_eq!(half.went_down(Some(&up)), ["PadR2"]);
        assert!(down.went_down(Some(&half)).is_empty(), "still the same pull");
        assert_eq!(down.went_down(Some(&up)), ["PadR2"], "a fast one");
        assert_eq!(now(&[], &["PadR2"]).went_down(Some(&up)), ["PadR2"], "pulled and let go since the poll before");
    }
}
