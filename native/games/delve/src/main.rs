//! delve trace|bench (dive_core::cli) and
//! delve play <level> <seed> <ticks>: random play with the input generator of
//! tests/test_delve.py::_random_play -> {"snapshot": final, "events": [...]}

use delve::Delve;
use dive_core::{cli, step, Game, Pcg32};
use serde_json::json;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if cli::run::<Delve>(&a) {
        return;
    }
    if a.get(1).map(|s| s.as_str()) == Some("play") && a.len() >= 5 {
        let seed: u64 = a[3].parse().unwrap_or_else(|_| cli::fail("seed"));
        let ticks: i64 = a[4].parse().unwrap_or_else(|_| cli::fail("ticks"));
        let mut w = Delve::new_world(&cli::read(&a[2]), "level", seed).unwrap_or_else(|e| cli::fail(&e));
        let mut r = Pcg32::new(seed + 100);
        let mut events = Vec::new();
        for _ in 0..ticks {
            let mut cmds = Vec::new();
            if r.below(10) == 0 {
                let dx = r.below(3) - 1;
                let dy = r.below(3) - 1;
                cmds.push(json!({"type": "move", "dx": dx, "dy": dy}));
            }
            if r.below(8) == 0 {
                cmds.push(json!({"type": "attack", "pressed": r.below(2) == 0}));
            }
            step::<Delve>(&mut w, &cmds).unwrap_or_else(|e| cli::fail(&e));
            events.extend(w.events.drain(..));
        }
        println!("{}", json!({"snapshot": w.snapshot(), "events": events}));
        return;
    }
    cli::fail("usage: delve trace <level> <seed> <ticks> <inputs.json> | bench <level> <ticks> | play <level> <seed> <ticks>");
}
