//! A game exported for players does not take the maker's own commands (src/dev.rs). In a test
//! program of its own: the refusal is the whole process' and is not undone.

use delve::Delve;
use dive_core::{refuse_dev_commands, step, world::validate, Game};
use serde_json::json;

#[test]
fn an_exported_game_refuses_the_makers_commands() {
    let mut w = Delve::new_world("{}\n---\n######\n#P..S#\n######\n", "l", 1).unwrap();
    let (player, slime) = (w.g.pid, w.next_id - 1);
    let theirs = [
        json!({"type": "dev_heal"}),
        json!({"type": "dev_place", "kind": "gem", "tx": 3, "ty": 1}),
        json!({"type": "dev_move", "id": player, "tx": 3, "ty": 1}),
        json!({"type": "dev_remove", "id": slime}),
    ];
    assert_eq!(theirs.iter().map(|c| c["type"].as_str().unwrap()).collect::<Vec<_>>(), Delve::DEV_COMMANDS);
    for c in &theirs {
        assert_eq!(validate::<Delve>(&w, c), Ok(()), "{c}");
    }
    refuse_dev_commands();
    let before = w.state_hash();
    for c in &theirs {
        let e = validate::<Delve>(&w, c).unwrap_err();
        assert!(e.contains("developer tools") && e.contains("exported"), "{c}: {e}");
        assert!(step::<Delve>(&mut w, std::slice::from_ref(c)).is_err() && w.state_hash() == before, "{c}");
    }
    assert_eq!(step::<Delve>(&mut w, &[json!({"type": "move", "dx": 1, "dy": 0}), json!({"type": "attack", "pressed": true})]), Ok(vec![]));
}
