//! The maker's own commands (src/dev.rs): what each does and refuses, the map that sends them, and
//! that a play with them in it is as sound and as repeatable as any other.

use delve::{Delve, ITEM, MAX_HP, P_W, S_W, TILE, W};
use dive_core::{step, Canvas, Game, Pcg32, Tool};
use serde_json::{json, Value};

const LEVEL: &str = "{}\n---\n##########\n#P..S.D.E#\n#..o..#g.#\n##########\n";
const REAL: &str = include_str!("../../../../games/delve/levels/delve_1.txt");
/// One of every kind and tile, and the colours they have on the map.
const ALL: &str = "{}\n---\n##########\n#P.kS.D.E#\n#.ho..#g.#\n##########\n";
const TILES: &[u8] = b".#o";
const COLOURS: &[(&str, &str)] = &[("player", "#5aaaff"), ("slime", "#64c85a"), ("door", "#a0703c"), ("key", "#fad23c"), ("gem", "#46d2e6"), ("heart", "#f05a78"), ("exit", "#ffffff")];

fn world(text: &str) -> W {
    Delve::new_world(text, "l", 1).unwrap()
}

/// The living entities of a kind, as the snapshot has them.
fn of(w: &W, kind: &str) -> Vec<Value> {
    w.snapshot()["entities"].as_array().unwrap().iter().filter(|e| e["kind"] == kind && e["alive"] == true).cloned().collect()
}

fn id_of(w: &W, kind: &str) -> i64 {
    of(w, kind)[0]["id"].as_i64().unwrap()
}

fn do_it(w: &mut W, cmds: &[Value]) {
    assert_eq!(step::<Delve>(w, cmds), Ok(vec![]), "{cmds:?}");
}

fn why_not(w: &W, cmd: Value) -> String {
    Delve::validate(w, &cmd).err().unwrap_or_else(|| panic!("taken: {cmd}"))
}

#[test]
fn the_makers_commands_are_declared_as_such() {
    let d = dive_core::world::describe::<Delve>();
    let of = |dev: bool| d["commands"].as_array().unwrap().iter().filter(|c| (c["dev"] == true) == dev).map(|c| c["type"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(of(false), ["move", "attack"]);
    assert_eq!(of(true), Delve::DEV_COMMANDS);
    let place = d["commands"].as_array().unwrap().iter().find(|c| c["type"] == "dev_place").unwrap();
    assert_eq!(place["fields"][0], json!(["kind", {"enum": ["slime", "gem", "key", "heart"]}]));
    // (what an AI is told while it is measured is what it always was)
    assert_eq!(why_not(&world(LEVEL), json!({"type": "dev_fly"})), "unknown command type \"dev_fly\"; expected 'move' or 'attack'");
    assert_eq!(why_not(&world(LEVEL), json!({"type": "fly"})), "unknown command type \"fly\"; expected 'move' or 'attack'");
}

#[test]
fn what_is_placed_is_as_a_level_puts_it_there() {
    for (glyph, kind) in [("S", "slime"), ("g", "gem"), ("k", "key"), ("h", "heart")] {
        let level = |at: &str| format!("{{}}\n---\n#############\n#P#.........#\n###...{at}.....#\n###.........#\n#############\n");
        let (mut drawn, mut placed) = (world(&level(glyph)), world(&level(".")));
        let id = placed.next_id;
        do_it(&mut drawn, &[]);
        do_it(&mut placed, &[json!({"type": "dev_place", "kind": kind, "tx": 6, "ty": 2})]);
        assert_eq!(id_of(&placed, kind), id);
        for _ in 0..200 {   // and it lives on as that one does
            let (mut a, mut b) = (of(&drawn, kind), of(&placed, kind));
            assert_eq!((a.len(), b.len()), (1, 1));
            (a[0]["id"], b[0]["id"]) = (json!(0), json!(0));
            assert_eq!(a, b);
            do_it(&mut drawn, &[]);
            do_it(&mut placed, &[]);
        }
    }
}

#[test]
fn what_is_moved_stands_still_in_its_new_place_and_keeps_its_size() {
    let mut w = world(LEVEL);
    let pid = w.g.pid;
    for _ in 0..5 {
        do_it(&mut w, &[json!({"type": "move", "dx": 1, "dy": 0})]);
    }
    let middle = |t: i64, size: i64| Some(t * TILE + (TILE - size) / 2);
    let p = w.get_mut(pid).unwrap();
    (p.knock, p.b.vx) = (7, 500);  // (knocked back, too)
    do_it(&mut w, &[json!({"type": "move", "dx": 0, "dy": 0}), json!({"type": "dev_move", "id": pid, "tx": 8, "ty": 2})]);
    let p = &of(&w, "player")[0];
    assert_eq!((p["x"].as_i64(), p["y"].as_i64()), (middle(8, P_W), middle(2, P_W)), "{p}");
    assert_eq!((p["vx"].as_i64(), p["vy"].as_i64(), p["knock"].as_i64()), (Some(0), Some(0), Some(0)), "{p}");
    // out of a pit it comes back to where it was put, not to where it was before
    let p = w.get_mut(pid).unwrap();
    assert_eq!((p.safe_x, p.safe_y), (p.b.x, p.b.y));
    (p.b.x, p.b.y) = (3 * TILE + 512, 2 * TILE + 512);
    do_it(&mut w, &[]);
    let p = &of(&w, "player")[0];
    assert_eq!((p["x"].as_i64(), p["hp"].as_i64()), (middle(8, P_W), Some(MAX_HP - 1)), "{p}");
    // (one as large as its tile touches the pit beside it with its first step)
    let mut w = world("{\"props\": [{\"at\": [1, 1], \"w\": 4090, \"h\": 4090}]}\n---\n##########\n#P.......#\n#..o.....#\n##########\n");
    let pid = w.g.pid;
    do_it(&mut w, &[json!({"type": "dev_move", "id": pid, "tx": 4, "ty": 2}), json!({"type": "move", "dx": -1, "dy": 0})]);
    while w.get(pid).unwrap().hp == MAX_HP && w.tick < 60 {
        do_it(&mut w, &[]);
    }
    let p = &of(&w, "player")[0];
    assert_eq!((p["hp"].as_i64(), p["x"].as_i64(), p["y"].as_i64()), (Some(MAX_HP - 1), middle(4, 4090), middle(2, 4090)), "{p}");
    // a level may make one of its own size
    let mut w = world("{\"props\": [{\"at\": [7, 2], \"w\": 1024, \"h\": 2048}]}\n---\n##########\n#P..S.D.E#\n#..o..#g.#\n##########\n");
    let id = id_of(&w, "gem");
    do_it(&mut w, &[json!({"type": "dev_move", "id": id, "tx": 1, "ty": 2})]);
    let e = &of(&w, "gem")[0];
    assert_eq!((e["w"].as_i64(), e["h"].as_i64(), e["x"].as_i64(), e["y"].as_i64()), (Some(1024), Some(2048), middle(1, 1024), middle(2, 2048)), "{e}");
    let id = id_of(&w, "slime");
    do_it(&mut w, &[json!({"type": "dev_move", "id": id, "tx": 7, "ty": 1})]);
    assert!((of(&w, "slime")[0]["x"].as_i64().unwrap() - middle(7, S_W).unwrap()).abs() < 512);
}

#[test]
fn heal_and_remove() {
    let mut w = world(LEVEL);
    let pid = w.g.pid;
    w.get_mut(pid).unwrap().hp = 1;
    do_it(&mut w, &[json!({"type": "dev_heal"})]);
    assert_eq!(w.get(pid).unwrap().hp, MAX_HP);
    w.get_mut(pid).unwrap().hp = MAX_HP + 4;    // (a level gave more)
    do_it(&mut w, &[json!({"type": "dev_heal"})]);
    assert_eq!(w.get(pid).unwrap().hp, MAX_HP + 4);
    for kind in ["slime", "gem", "door"] {
        let id = id_of(&w, kind);
        do_it(&mut w, &[json!({"type": "dev_remove", "id": id})]);
        assert!(of(&w, kind).is_empty() && w.get(id).is_none());
        assert!(why_not(&w, json!({"type": "dev_remove", "id": id})).contains(&format!("no entity {id}")));
    }
    // and where the door was one walks through without a key
    do_it(&mut w, &[json!({"type": "dev_move", "id": pid, "tx": 5, "ty": 1}), json!({"type": "move", "dx": 1, "dy": 0})]);
    for _ in 0..60 {
        do_it(&mut w, &[]);
    }
    assert!(w.g.completed);
}

#[test]
fn what_cannot_be_done_is_refused_with_the_reason() {
    let mut w = world(LEVEL);
    let (pid, slime, door) = (w.g.pid, id_of(&w, "slime"), id_of(&w, "door"));
    let (gem, exit) = (id_of(&w, "gem"), id_of(&w, "exit"));
    let place = |kind: &str, tx: Value, ty: Value| json!({"type": "dev_place", "kind": kind, "tx": tx, "ty": ty});
    let to = |id: i64, tx: i64, ty: i64| json!({"type": "dev_move", "id": id, "tx": tx, "ty": ty});
    for (cmd, why) in [
        (place("door", json!(3), json!(1)), "kind \"door\" is not one of 'slime', 'gem', 'key', 'heart'".to_string()),
        (json!({"type": "dev_place", "tx": 3, "ty": 1}), "is not one of".into()),
        (place("gem", json!(3), Value::Null), "whole numbers".into()),
        (place("gem", json!(3.5), json!(1)), "whole numbers".into()),
        (place("gem", json!(10), json!(1)), "outside the level (0..9, 0..3)".into()),
        (place("gem", json!(-1), json!(1)), "outside the level".into()),
        (place("gem", json!(3), json!(4)), "outside the level".into()),
        (place("gem", json!(i64::MAX), json!(i64::MIN)), "outside the level".into()),
        (place("slime", json!(0), json!(0)), "tile 0, 0 is not empty".into()),
        (place("heart", json!(3), json!(2)), "tile 3, 2 is not empty".into()),
        (place("slime", json!(4), json!(1)), format!("slime {slime} is there already")),
        (place("gem", json!(7), json!(2)), format!("gem {gem} is there already")),
        (place("key", json!(6), json!(1)), format!("door {door} is there already")),
        (to(pid, 6, 1), format!("door {door} is there already")),
        (to(pid, 0, 0), "tile 0, 0 is not empty".into()),
        (to(99, 3, 1), "no entity 99".into()),
        (to(door, 3, 1), format!("entity {door} is a door, not one of: slime, gem, key, heart, player")),
        (json!({"type": "dev_move", "tx": 3, "ty": 1}), "id must be a whole number".into()),
        (json!({"type": "dev_remove", "id": pid}), format!("entity {pid} is a player, not one of: slime, gem, key, heart, door")),
        (json!({"type": "dev_remove", "id": exit}), format!("entity {exit} is a exit")),
        (json!({"type": "dev_remove", "id": "all"}), "id must be a whole number".into()),
    ] {
        let e = why_not(&w, cmd.clone());
        assert!(e.contains(&why), "{cmd}: {e}");
        let before = w.state_hash();
        assert!(step::<Delve>(&mut w, &[cmd]).is_err() && w.state_hash() == before);
    }
    // where another of its kind stands is taken, where it stands itself is not; nor is an open door
    assert_eq!(Delve::validate(&w, &to(slime, 4, 1)), Ok(()));
    assert_eq!(Delve::validate(&w, &place("gem", json!(4), json!(1))), Ok(()));
    let d = w.get_mut(door).unwrap();
    (d.alive, d.locked) = (false, false);
    assert_eq!(Delve::validate(&w, &place("gem", json!(6), json!(1))), Ok(()));
    assert!(why_not(&w, json!({"type": "dev_remove", "id": door})).contains(&format!("door {door} is not alive now")));
    // a player who is down comes back by the rules, not by these
    let p = w.get_mut(pid).unwrap();
    (p.alive, p.respawn_timer) = (false, 30);
    assert!(why_not(&w, json!({"type": "dev_heal"})).contains("the player is down"));
    assert!(why_not(&w, to(pid, 3, 1)).contains(&format!("player {pid} is not alive now")));
    // one wider than a tile is not put into the wall beside it
    let w = world("{\"props\": [{\"at\": [3, 1], \"w\": 8192}]}\n---\n########\n#P.S...#\n#......#\n########\n");
    let id = id_of(&w, "slime");
    assert!(why_not(&w, to(id, 6, 2)).contains("tile 7, 2 is not empty"));
    assert_eq!(Delve::validate(&w, &to(id, 5, 2)), Ok(()));
}

#[test]
fn a_play_with_them_in_it_is_sound_and_goes_the_same_again() {
    for seed in 0..5 {
        let mut r = Pcg32::new(seed);
        let mut w = Delve::new_world(REAL, "level", seed).unwrap();
        let mut given: Vec<Vec<Value>> = Vec::new();
        let mut taken = [0usize; 4];
        for tick in 0..600 {
            let mut cmds: Vec<Value> = Vec::new();
            if tick % 13 == 0 {
                cmds.push(json!({"type": "move", "dx": r.below(3) - 1, "dy": r.below(3) - 1}));
                cmds.push(json!({"type": "attack", "pressed": r.below(2) == 0}));
            }
            for _ in 0..3 {
                let n = r.below(4) as usize;
                let kind = ["slime", "gem", "key", "heart"][r.below(4) as usize];
                let c = json!({"type": Delve::DEV_COMMANDS[n], "kind": kind, "id": r.below(w.next_id + 1), "tx": r.below(20), "ty": r.below(12)});
                if Delve::validate(&w, &c).is_ok() && (n != 3 || r.below(8) == 0) {
                    taken[n] += 1;
                    cmds.push(c);
                }
            }
            step::<Delve>(&mut w, &cmds).unwrap();
            given.push(cmds);
            Delve::check_state(&w).unwrap_or_else(|e| panic!("seed {seed} tick {tick}: {e}"));
        }
        assert!(taken.iter().all(|n| *n > 10), "{taken:?}");
        let mut again = Delve::new_world(REAL, "level", seed).unwrap();
        for cmds in &given {
            step::<Delve>(&mut again, cmds).unwrap();
        }
        assert_eq!(again.state_hash(), w.state_hash(), "seed {seed}");
        assert_eq!(Delve::restore_saved(REAL, "level", &w.snapshot()).unwrap().state_hash(), w.state_hash());
    }
    assert!(ITEM < TILE);
}

// ------------------------------------------------------------------ the map
const SIZE: [f64; 2] = [320.0, 206.0];

fn tool(values: Value, selected: Option<i64>, mouse: Value) -> Tool {
    Tool::from_json(&json!({"name": "map", "size": SIZE, "values": values, "selected": selected, "input": {"mouse": mouse}}))
}

/// The mouse over the middle of a tile of a level of 10 by 4 tiles, with a button just pressed.
fn mouse(tx: i64, ty: i64, button: &str) -> Value {
    let [x, y, w, h] = place([10.0, 4.0], [tx * TILE, ty * TILE, TILE, TILE]);
    json!({"x": x + w / 2.0, "y": y + h / 2.0, button: {"down": true, "pressed": true}})
}

fn words(w: &W, t: &Tool) -> String {
    dive_core::lang::set(true); // (these tests were written against the Korean words)
    let mut c = Canvas::new(t.size);
    Delve::tool_draw(w, t, &mut c);
    let ops = c.into_ops();
    assert!(ops.len() > 5, "{ops:?}");
    ops.iter().filter_map(|o| o["text"].as_str()).collect::<Vec<_>>().join("|")
}

/// What the map draws: (its colour, whether it is only a frame, left, top, width and height), in order.
fn boxes(w: &W, t: &Tool) -> Vec<(String, bool, [f64; 4])> {
    let mut c = Canvas::new(t.size);
    Delve::tool_draw(w, t, &mut c);
    let mut out = Vec::new();
    for o in c.into_ops() {
        let (colour, n) = (o["c"].as_str().unwrap_or("").to_string(), |k: &str| o[k].as_f64().unwrap());
        match o["op"].as_str() {
            Some("rect") => out.push((colour, o["width"].is_number(), [n("x"), n("y"), n("w"), n("h")])),
            Some("rects") => out.extend(o["n"].as_array().unwrap().chunks(4).map(|r| (colour.clone(), false, [0, 1, 2, 3].map(|k| r[k].as_f64().unwrap())))),
            _ => {}
        }
    }
    out
}

/// Where a box of the level is on the map of a level of so many tiles.
fn place([cols, rows]: [f64; 2], b: [i64; 4]) -> [f64; 4] {
    let cell = (SIZE[0] / cols).min((SIZE[1] - 14.0) / rows);
    let (k, x, y) = (cell / TILE as f64, (SIZE[0] - cols * cell) / 2.0, 14.0 + (SIZE[1] - 14.0 - rows * cell) / 2.0);
    [x + b[0] as f64 * k, y + b[1] as f64 * k, b[2] as f64 * k, b[3] as f64 * k]
}

fn same(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

#[test]
fn the_map_shows_the_level_all_that_lives_in_it_and_who_is_chosen() {
    let mut w = world(ALL);
    let size = [10.0, 4.0];
    for gone in [None, Some("slime")] {
        if let Some(kind) = gone {
            let id = id_of(&w, kind);
            w.get_mut(id).unwrap().alive = false;
        }
        let living: Vec<Value> = w.snapshot()["entities"].as_array().unwrap().iter().filter(|e| e["alive"] == true).cloned().collect();
        assert_eq!(living.len(), COLOURS.len() - gone.is_some() as usize);
        for one in &living {
            let id = one["id"].as_i64();
            let all = boxes(&w, &tool(json!({}), id, Value::Null));
            // the tiles: each of its colour, no two kinds alike
            let tile = |tx: i64, ty: i64| {
                let [x, y, w, h] = place(size, [tx * TILE, ty * TILE, TILE, TILE]);
                let on = |r: &[f64; 4]| r[0] < x + w / 2.0 && r[1] < y + h / 2.0 && r[0] + r[2] > x + w / 2.0 && r[1] + r[3] > y + h / 2.0;
                all[1..].iter().find(|b| on(&b.2)).unwrap_or_else(|| panic!("nothing drawn at {tx}, {ty}")).0.clone()
            };
            let text: Vec<&[u8]> = ALL.lines().skip(2).map(str::as_bytes).collect();
            let mut seen = std::collections::BTreeMap::new();
            for (ty, row) in text.iter().enumerate() {
                for (tx, ch) in row.iter().enumerate() {
                    let ch = if TILES.contains(ch) { *ch } else { b'.' };
                    let of = tile(tx as i64, ty as i64);
                    assert_eq!(seen.entry(ch).or_insert_with(|| of.clone()), &of, "{tx}, {ty}");
                }
            }
            let kinds: std::collections::BTreeSet<&String> = seen.values().collect();
            assert_eq!((seen.len(), kinds.len()), (TILES.len(), TILES.len()), "{seen:?}");
            // all that lives, in its place and colour, once; the player last, so nothing covers it
            let mut drawn: Vec<&(String, bool, [f64; 4])> = Vec::new();
            for e in &living {
                let [x, y, w, h] = ["x", "y", "w", "h"].map(|k| e[k].as_i64().unwrap());
                let colour = COLOURS.iter().find(|c| e["kind"] == c.0).unwrap().1;
                let hits: Vec<_> = all.iter().filter(|b| b.0 == colour && !b.1 && same(b.2, place(size, [x, y, w, h]))).collect();
                assert_eq!(hits.len(), 1, "{e}: {all:?}");
                drawn.extend(hits);
            }
            let things: Vec<_> = all.iter().filter(|b| !b.1 && COLOURS.iter().any(|c| c.1 == b.0)).collect();
            assert_eq!((things.len(), things.last().unwrap().0.as_str()), (living.len(), COLOURS.iter().find(|c| c.0 == "player").unwrap().1));
            // the chosen one, and no other, in a frame
            let frames: Vec<_> = all.iter().filter(|b| b.1).collect();
            let [x, y, w, h] = place(size, ["x", "y", "w", "h"].map(|k| one[k].as_i64().unwrap()));
            assert_eq!(frames.len(), 1);
            assert!(frames[0].0 == "#fbbf24" && same(frames[0].2, [x - 2.0, y - 2.0, w + 4.0, h + 4.0]), "{one}: {frames:?}");
        }
    }
    // the tile under the mouse in a frame, and what is said above the map where it can be read
    let t = tool(json!({"kind": "gem"}), None, mouse(5, 1, "left"));
    let all = boxes(&w, &t);
    let mark = all.last().unwrap();
    assert!(mark.1 && same(mark.2, place(size, [5 * TILE, 1 * TILE, TILE, TILE])), "{mark:?}");
    let mut c = Canvas::new(t.size);
    Delve::tool_draw(&w, &t, &mut c);
    let line = c.into_ops().into_iter().find(|o| o["text"].is_string()).unwrap();
    let (x, y, size) = (line["x"].as_f64().unwrap(), line["y"].as_f64().unwrap(), line["size"].as_f64().unwrap());
    assert!((0.0..20.0).contains(&x) && y >= 0.0 && y + size <= 14.0, "{line}");
}

#[test]
fn of_things_in_one_place_the_one_on_top_is_seen_and_chosen() {
    let mut w = world(ALL);
    let (pid, exit) = (w.g.pid, id_of(&w, "exit"));
    let chosen = |w: &W, m: Value| Delve::tool_input(w, &tool(json!({}), None, m));
    assert_eq!(chosen(&w, mouse(8, 1, "right")), [Tool::select(exit)]);
    // items on the exit: the one placed last; the exit beside them
    for kind in ["gem", "heart"] {
        let id = w.next_id;
        do_it(&mut w, &[json!({"type": "dev_place", "kind": kind, "tx": 8, "ty": 1})]);
        assert_eq!((chosen(&w, mouse(8, 1, "right")), of(&w, kind).last().unwrap()["id"].as_i64()), (vec![Tool::select(id)], Some(id)));
    }
    let mut m = mouse(8, 1, "right");
    m["x"] = json!(m["x"].as_f64().unwrap() + 0.4 * place([10.0, 4.0], [0, 0, TILE, TILE])[2]);
    assert_eq!(chosen(&w, m), [Tool::select(exit)]);
    // an item on a slime, a slime on the exit
    let (slime, id) = (id_of(&w, "slime"), w.next_id);
    do_it(&mut w, &[json!({"type": "dev_place", "kind": "gem", "tx": 5, "ty": 1})]);
    w.get_mut(slime).unwrap().b = w.get(id).unwrap().b;
    assert_eq!(chosen(&w, mouse(5, 1, "right")), [Tool::select(id)]);
    w.get_mut(id).unwrap().alive = false;
    w.get_mut(exit).unwrap().b = w.get(slime).unwrap().b;
    assert_eq!(chosen(&w, mouse(5, 1, "right")), [Tool::select(slime)]);
    // the player over a door's tile, once it is open; before that nothing is put there
    let to = json!({"type": "dev_move", "id": pid, "tx": 6, "ty": 1});
    assert!(why_not(&w, to.clone()).contains("door"));
    let door = id_of(&w, "door");
    do_it(&mut w, &[json!({"type": "dev_remove", "id": door})]);
    do_it(&mut w, &[to]);
    assert_eq!(chosen(&w, mouse(6, 1, "right")), [Tool::select(pid)]);
}

#[test]
fn a_click_on_the_map_does_what_the_map_says() {
    let w = world(LEVEL);
    let (pid, slime, door) = (w.g.pid, id_of(&w, "slime"), id_of(&w, "door"));
    for ty in 0..4 {
        for tx in 0..10 {
            for (values, chosen, cmd, what) in [
                (json!({"kind": "heart"}), None, json!({"type": "dev_place", "kind": "heart", "tx": tx, "ty": ty}), "heart 놓기".to_string()),
                (json!({"kind": "nothing", "move": false}), Some(door), json!({"type": "dev_place", "kind": "slime", "tx": tx, "ty": ty}), "slime 놓기".into()),
                (json!({"kind": "gem", "move": true}), None, json!({"type": "dev_move", "id": pid, "tx": tx, "ty": ty}), format!("player {pid} 옮기기")),
                (json!({"kind": "gem", "move": true}), Some(slime), json!({"type": "dev_move", "id": slime, "tx": tx, "ty": ty}), format!("slime {slime} 옮기기")),
            ] {
                let t = tool(values, chosen, mouse(tx, ty, "left"));
                assert_eq!(Delve::tool_input(&w, &t), [cmd.clone()]);
                let (said, ok) = (words(&w, &t), Delve::validate(&w, &cmd).is_ok());
                assert_eq!(said, if ok { format!("칸 {tx}, {ty} · 클릭: {what}") } else { format!("칸 {tx}, {ty} · {what}: 여기에는 안 됩니다") });
                // the tile has a frame, in the colour that says whether it is taken
                let (colour, _, at) = boxes(&w, &t).into_iter().rfind(|b| b.1).unwrap();
                assert!(same(at, place([10.0, 4.0], [tx * TILE, ty * TILE, TILE, TILE])), "{tx}, {ty}: {at:?}");
                assert_eq!(colour, if ok { "#ffffff" } else { "#ff7a7a" });
            }
        }
    }
    // a right click chooses what the mouse is on or nearest to, whatever it is
    for (tx, ty, want) in [(4, 1, slime), (6, 0, door), (0, 0, pid), (9, 1, id_of(&w, "exit"))] {
        assert_eq!(Delve::tool_input(&w, &tool(json!({}), None, mouse(tx, ty, "right"))), [Tool::select(want)], "{tx}, {ty}");
    }
    // one that is moved nowhere: no other tile would do
    for (kind, id) in [("door", door), ("exit", id_of(&w, "exit"))] {
        let t = tool(json!({"move": true}), Some(id), mouse(3, 1, "left"));
        assert_eq!(words(&w, &t), format!("칸 3, 1 · {kind} {id} 옮기기: 옮길 수 없는 것입니다"));
    }
    // one that is gone by now
    let t = tool(json!({"move": true}), Some(99), mouse(3, 1, "left"));
    assert_eq!(words(&w, &t), "칸 3, 1 · 고른 것 옮기기: 지금은 안 됩니다");
    // one that died (or a door that was opened) is as none chosen: the player goes, who waits when it is down itself
    let mut dead = world(LEVEL);
    for id in [slime, door] {
        dead.get_mut(id).unwrap().alive = false;
        let t = tool(json!({"move": true}), Some(id), mouse(3, 1, "left"));
        assert_eq!((Delve::tool_input(&dead, &t), words(&dead, &t)), (vec![json!({"type": "dev_move", "id": pid, "tx": 3, "ty": 1})], format!("칸 3, 1 · 클릭: player {pid} 옮기기")));
    }
    let p = dead.get_mut(pid).unwrap();
    (p.alive, p.respawn_timer) = (false, 30);
    for chosen in [None, Some(pid), Some(slime)] {
        let t = tool(json!({"move": true}), chosen, mouse(3, 1, "left"));
        assert_eq!(words(&dead, &t), format!("칸 3, 1 · player {pid} 옮기기: 지금은 안 됩니다"));
    }
    // just beside the map on each side of it, a mouse that only passes, another screen: nothing
    let [x, y, wide, tall] = place([10.0, 4.0], [0, 0, 10 * TILE, 4 * TILE]);
    for (x, y) in [(x - 0.5, y + 1.0), (x + wide + 0.5, y + 1.0), (x + 1.0, y - 0.5), (x + 1.0, y + tall + 0.5)] {
        for button in ["left", "right"] {
            assert!(Delve::tool_input(&w, &tool(json!({}), None, json!({"x": x, "y": y, button: {"pressed": true}}))).is_empty(), "{x}, {y}");
        }
    }
    let mut over = mouse(3, 1, "left");
    over["left"]["pressed"] = json!(false);
    assert!(Delve::tool_input(&w, &tool(json!({}), None, over)).is_empty());
    let mut other = tool(json!({}), None, mouse(3, 1, "left"));
    other.name = "graph".into();
    let mut c = Canvas::new(SIZE);
    Delve::tool_draw(&w, &other, &mut c);
    assert!(Delve::tool_input(&w, &other).is_empty() && c.into_ops().is_empty());
}
