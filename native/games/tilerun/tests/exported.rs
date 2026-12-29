//! A game exported for players does not take the maker's own commands (src/dev.rs). In a test
//! program of its own: the refusal is the whole process' and is not undone.

use dive_core::{refuse_dev_commands, step, world::validate, Game};
use serde_json::json;
use tilerun::Tilerun;

#[test]
fn an_exported_game_refuses_the_makers_commands() {
    let mut w = Tilerun::new_world("{}\n---\n......\n.P..W.\n######\n", "l", 1).unwrap();
    let (player, walker) = (w.g.pid, w.next_id - 1);
    let theirs = [
        json!({"type": "dev_heal"}),
        json!({"type": "dev_place", "kind": "coin", "tx": 3, "ty": 0}),
        json!({"type": "dev_move", "id": player, "tx": 3, "ty": 0}),
        json!({"type": "dev_remove", "id": walker}),
    ];
    assert_eq!(theirs.iter().map(|c| c["type"].as_str().unwrap()).collect::<Vec<_>>(), Tilerun::DEV_COMMANDS);
    for c in &theirs {
        assert_eq!(validate::<Tilerun>(&w, c), Ok(()), "{c}");
    }
    refuse_dev_commands();
    let before = w.state_hash();
    for c in &theirs {
        let e = validate::<Tilerun>(&w, c).unwrap_err();
        assert!(e.contains("developer tools") && e.contains("exported"), "{c}: {e}");
        assert!(step::<Tilerun>(&mut w, std::slice::from_ref(c)).is_err() && w.state_hash() == before, "{c}");
    }
    assert_eq!(step::<Tilerun>(&mut w, &[json!({"type": "move", "dir": 1}), json!({"type": "jump", "pressed": true})]), Ok(vec![]));
}
