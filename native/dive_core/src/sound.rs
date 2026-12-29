//! The sound hook's mix (M3): what `Game::sound` asks the speakers for. look.json plays a fixed
//! sound when an event happens; a game that wants more (a pitch that rises with a combo, an
//! engine hum that follows the speed, music that fades when hurt) says so here. Display only,
//! like `draw`: the world is read-only, so rules, recordings and hashes never depend on it.
//!
//! The window calls the hook after each advance with that advance's events, and plays the list.
//! Sound names are look.json "sounds" (synthesized or files).
//!   play     one shot of a sound, now
//!   hold     a sound that loops for as long as every call keeps asking for it under the same
//!            id; its volume and pitch follow what the latest call says; it stops when a call
//!            leaves it out
//!   music    the background music's volume from now on (1.0 = as look.json says)
//! volume: 0..2 (1.0 = as look.json says). pitch: 0.25..4 times the sound's own speed.

use serde_json::{json, Value};

/// More operations than this in one call are dropped.
pub const MAX_OPS: usize = 64;

#[derive(Default)]
pub struct Mix {
    ops: Vec<Value>,
}

impl Mix {
    pub fn new() -> Mix {
        Mix::default()
    }

    fn push(&mut self, v: Value) {
        if self.ops.len() < MAX_OPS {
            self.ops.push(v);
        }
    }

    pub fn play(&mut self, name: &str, volume: f64, pitch: f64) {
        self.push(json!({"op": "play", "name": name, "volume": volume, "pitch": pitch}));
    }

    pub fn hold(&mut self, id: &str, name: &str, volume: f64, pitch: f64) {
        self.push(json!({"op": "hold", "id": id, "name": name, "volume": volume, "pitch": pitch}));
    }

    pub fn music(&mut self, volume: f64) {
        self.push(json!({"op": "music", "volume": volume}));
    }

    pub fn into_json(self) -> Value {
        Value::Array(self.ops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mix_is_a_list_and_a_runaway_loop_is_cut() {
        let mut m = Mix::new();
        m.play("hit", 1.0, 1.5);
        m.hold("engine", "hum", 0.5, 2.0);
        m.music(0.3);
        for _ in 0..1000 {
            m.play("hit", 1.0, 1.0);
        }
        let v = m.into_json();
        let a = v.as_array().unwrap();
        assert_eq!(a.len(), MAX_OPS);
        assert_eq!(a[1], json!({"op": "hold", "id": "engine", "name": "hum", "volume": 0.5, "pitch": 2.0}));
    }
}
