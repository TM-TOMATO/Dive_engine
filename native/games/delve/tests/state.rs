//! What `check_state` takes and refuses: every state any play reaches is taken; a state altered
//! by hand is not.

use dive_core::{step, Game, Pcg32};
use serde_json::{json, Value};
use delve::Delve;

const LEVEL: &str = include_str!("../../../../games/delve/levels/delve_1.txt");

#[test]
fn whatever_is_played_the_state_is_one_a_save_may_hold() {
    for seed in 0..30 {
        let mut r = Pcg32::new(seed);
        let mut w = Delve::new_world(LEVEL, "level", seed).unwrap();
        for tick in 0..3000 {
            let mut commands: Vec<Value> = Vec::new();
            if tick % 13 == 0 {
                commands.push(json!({"type": "move", "dx": r.below(3) - 1, "dy": r.below(3) - 1}));
                commands.push(json!({"type": "attack", "pressed": r.below(2) == 0}));
            }
            step::<Delve>(&mut w, &commands).unwrap();
            if let Err(e) = Delve::check_state(&w) {
                panic!("seed {seed} tick {tick}: {e}");
            }
        }
        let snap = w.snapshot();
        let back = Delve::restore_saved(LEVEL, "level", &snap).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        assert_eq!(back.state_hash(), w.state_hash(), "seed {seed}");
    }
}

#[test]
fn an_altered_save_is_refused_and_a_report_is_still_replayed() {
    let w = Delve::new_world(LEVEL, "level", 1).unwrap();
    let good = w.snapshot();
    let player = good["entities"].as_array().unwrap().iter().position(|e| e["kind"] == "player").unwrap();
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut bad = good.clone();
        change(&mut bad);
        // (as a report's keyframe: taken, whatever a bug made of it)
        assert!(Delve::restore(LEVEL, "level", &bad).is_ok());
        Delve::restore_saved(LEVEL, "level", &bad).err().unwrap_or_else(|| panic!("taken: {bad}"))
    };
    assert!(refused(&|s| { s["entities"].as_array_mut().unwrap().remove(player); }).contains("one player, not 0"));
    assert!(refused(&|s| s["entities"][player]["x"] = json!(i64::MAX)).contains("x is"));
    assert!(refused(&|s| s["entities"][player]["vx"] = json!(1_000_000)).contains("vx is"));
    assert!(refused(&|s| s["entities"][player]["hp"] = json!(-1)).contains("hp is"));
}
