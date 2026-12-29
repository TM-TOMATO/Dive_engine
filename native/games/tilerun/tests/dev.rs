//! The maker's own commands (src/dev.rs): what each does and refuses, the map that sends them, and
//! that a play with them in it is as sound and as repeatable as any other.

use dive_core::{step, Canvas, Game, Pcg32, Tool};
use serde_json::{json, Value};
use tilerun::{Tilerun, GRAVITY, MAX_FALL, MAX_HP, P_H, P_W, TILE, W, WALKER_SPEED};

const LEVEL: &str = "{\"platforms\": [{\"to\": [7, 2]}]}\n---\n..........\n.P..W..C..\n..==..M..^\n##########\n";
const REAL: &str = include_str!("../../../../levels/tilerun_1.txt");
/// One of every kind and tile, and the colours they have on the map.
const ALL: &str = "{\"platforms\": [{\"to\": [7, 0]}]}\n---\n.P.K..M..G\n..=.WC..^.\n....#.....\n##########\n";
const TILES: &[u8] = b".#=^";
const COLOURS: &[(&str, &str)] = &[("player", "#5aaaff"), ("walker", "#e65a50"), ("coin", "#fad23c"), ("platform", "#aa8250"), ("checkpoint", "#5ac878"), ("goal", "#ffffff")];

fn world(text: &str) -> W {
    Tilerun::new_world(text, "l", 1).unwrap()
}

/// The living entities of a kind, as the snapshot has them.
fn of(w: &W, kind: &str) -> Vec<Value> {
    w.snapshot()["entities"].as_array().unwrap().iter().filter(|e| e["kind"] == kind && e["alive"] == true).cloned().collect()
}

fn id_of(w: &W, kind: &str) -> i64 {
    of(w, kind)[0]["id"].as_i64().unwrap()
}

fn do_it(w: &mut W, cmds: &[Value]) {
    assert_eq!(step::<Tilerun>(w, cmds), Ok(vec![]), "{cmds:?}");
}

fn why_not(w: &W, cmd: Value) -> String {
    Tilerun::validate(w, &cmd).err().unwrap_or_else(|| panic!("taken: {cmd}"))
}

#[test]
fn the_makers_commands_are_declared_as_such() {
    let d = dive_core::world::describe::<Tilerun>();
    let of = |dev: bool| d["commands"].as_array().unwrap().iter().filter(|c| (c["dev"] == true) == dev).map(|c| c["type"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(of(false), ["move", "jump"]);
    assert_eq!(of(true), Tilerun::DEV_COMMANDS);
    // (what an AI is told while it is measured is what it always was)
    for t in ["fly", "dev_fly"] {
        assert_eq!(why_not(&world(LEVEL), json!({"type": t})), format!("unknown command type \"{t}\"; expected 'move' or 'jump'"));
    }
}

#[test]
fn what_is_placed_is_as_a_level_puts_it_there() {
    for (glyph, kind) in [("W", "walker"), ("C", "coin")] {
        let level = |at: &str| format!("{{}}\n---\n......\n.P....\n....{at}.\n######\n");
        let (mut drawn, mut placed) = (world(&level(glyph)), world(&level(".")));
        let id = placed.next_id;
        do_it(&mut drawn, &[]);
        do_it(&mut placed, &[json!({"type": "dev_place", "kind": kind, "tx": 4, "ty": 2})]);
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
    for tick in 0..30 { // (down to the floor, then off to the right and up)
        do_it(&mut w, &[json!({"type": "move", "dir": (tick > 20) as i64}), json!({"type": "jump", "pressed": tick > 20})]);
    }
    assert!(of(&w, "player")[0]["vx"].as_i64().unwrap() > 0 && of(&w, "player")[0]["vy"].as_i64().unwrap() < 0);
    do_it(&mut w, &[json!({"type": "move", "dir": 0}), json!({"type": "dev_move", "id": pid, "tx": 5, "ty": 0})]);
    let p = &of(&w, "player")[0];
    // (the tick it came in with has run: one tick of falling)
    assert_eq!((p["x"].as_i64(), p["y"].as_i64()), (Some(5 * TILE + (TILE - P_W) / 2), Some(TILE - P_H + GRAVITY)), "{p}");
    assert_eq!((p["vx"].as_i64(), p["vy"].as_i64(), p["grounded"].as_bool()), (Some(0), Some(GRAVITY), Some(false)), "{p}");
    // one off a moving platform does not go on with it
    do_it(&mut w, &[json!({"type": "dev_move", "id": pid, "tx": 6, "ty": 1})]);
    for _ in 0..40 {
        do_it(&mut w, &[]);
    }
    assert_eq!(of(&w, "player")[0]["riding"], id_of(&w, "platform"));
    do_it(&mut w, &[json!({"type": "dev_move", "id": pid, "tx": 1, "ty": 0})]);
    let p = &of(&w, "player")[0];
    assert_eq!((p["riding"].as_i64(), p["x"].as_i64()), (Some(0), Some(TILE + (TILE - P_W) / 2)), "{p}");
    // a level may make one of its own size: it is put on the tile's floor as it is
    let mut w = world("{\"props\": [{\"at\": [4, 1], \"w\": 2048, \"h\": 1024}]}\n---\n......\n.P..W.\n......\n######\n");
    let id = id_of(&w, "walker");
    do_it(&mut w, &[json!({"type": "dev_move", "id": id, "tx": 3, "ty": 2})]);
    let e = &of(&w, "walker")[0];
    assert_eq!((e["w"].as_i64(), e["h"].as_i64(), e["y"].as_i64()), (Some(2048), Some(1024), Some(3 * TILE - 1024)), "{e}");
}

#[test]
fn a_move_leaves_nothing_of_a_jump_behind() {
    let jump = |on: bool| json!({"type": "jump", "pressed": on});
    let to = |w: &W, tx: i64, ty: i64| json!({"type": "dev_move", "id": w.g.pid, "tx": tx, "ty": ty});
    let vy = |w: &W| of(w, "player")[0]["vy"].as_i64().unwrap();
    // it stands, and is put into the air: it cannot jump off the air, as it could from its floor
    for moved in [false, true] {
        let mut w = world(LEVEL);
        for _ in 0..30 {
            do_it(&mut w, &[]);
        }
        if moved {
            let up = to(&w, 5, 0);
            do_it(&mut w, &[up]);
            assert_eq!((w.get(w.g.pid).unwrap().coyote, vy(&w)), (0, GRAVITY));
        }
        do_it(&mut w, &[jump(true)]);
        assert_eq!(vy(&w) < 0, !moved);
    }
    // it falls, "jump" is pressed a little early, and it is put on a floor: it stands there
    let mut w = world(LEVEL);
    let up = to(&w, 5, 0);
    do_it(&mut w, &[up]);
    do_it(&mut w, &[jump(true)]);
    assert!(w.get(w.g.pid).unwrap().jump_buf > 0);
    let down = to(&w, 1, 2);
    do_it(&mut w, &[down]);
    for _ in 0..10 {
        assert_eq!((vy(&w), of(&w, "player")[0]["grounded"].as_bool()), (0, Some(true)));
        do_it(&mut w, &[]);
    }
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
    for kind in ["walker", "coin"] {
        let id = id_of(&w, kind);
        do_it(&mut w, &[json!({"type": "dev_remove", "id": id})]);
        assert!(of(&w, kind).is_empty() && w.get(id).is_none());
        assert!(why_not(&w, json!({"type": "dev_remove", "id": id})).contains(&format!("no entity {id}")));
    }
}

#[test]
fn what_cannot_be_done_is_refused_with_the_reason() {
    let mut w = world(LEVEL);
    let (pid, walker) = (w.g.pid, id_of(&w, "walker"));
    let (platform, coin) = (id_of(&w, "platform"), id_of(&w, "coin"));
    do_it(&mut w, &[json!({"type": "dev_move", "id": walker, "tx": 3, "ty": 1})]);
    let place = |kind: &str, tx: Value, ty: Value| json!({"type": "dev_place", "kind": kind, "tx": tx, "ty": ty});
    let to = |id: i64, tx: i64, ty: i64| json!({"type": "dev_move", "id": id, "tx": tx, "ty": ty});
    for (cmd, why) in [
        (place("goal", json!(3), json!(0)), "kind \"goal\" is not one of 'walker', 'coin'".to_string()),
        (json!({"type": "dev_place", "tx": 3, "ty": 0}), "is not one of".into()),
        (place("coin", json!(3), Value::Null), "whole numbers".into()),
        (place("coin", json!(3.5), json!(0)), "whole numbers".into()),
        (place("coin", json!(10), json!(0)), "outside the level (0..9, 0..3)".into()),
        (place("coin", json!(-1), json!(0)), "outside the level".into()),
        (place("coin", json!(3), json!(4)), "outside the level".into()),
        (place("coin", json!(i64::MAX), json!(i64::MIN)), "outside the level".into()),
        (place("walker", json!(0), json!(3)), "tile 0, 3 is not empty".into()),
        (place("walker", json!(2), json!(2)), "tile 2, 2 is not empty".into()),
        (place("coin", json!(9), json!(2)), "tile 9, 2 is not empty".into()),
        (place("walker", json!(3), json!(1)), format!("walker {walker} is there already")),
        // (in the air, at the foot of a spike's tile, in the lowest row of a level without a floor)
        (place("walker", json!(3), json!(0)), "no floor under tile 3, 0: a walker would fall".into()),
        (to(walker, 4, 1), "no floor under tile 4, 1".into()),
        (place("walker", json!(9), json!(1)), "no floor under tile 9, 1".into()),
        (place("coin", json!(7), json!(1)), format!("coin {coin} is there already")),
        (to(pid, 0, 3), "tile 0, 3 is not empty".into()),
        (to(99, 3, 0), "no entity 99".into()),
        (to(platform, 3, 0), format!("entity {platform} is a platform, not one of: player, walker, coin")),
        (json!({"type": "dev_move", "tx": 3, "ty": 0}), "id must be a whole number".into()),
        (json!({"type": "dev_remove", "id": pid}), format!("entity {pid} is a player, not one of: walker, coin")),
        (json!({"type": "dev_remove", "id": "all"}), "id must be a whole number".into()),
    ] {
        let e = why_not(&w, cmd.clone());
        assert!(e.contains(&why), "{cmd}: {e}");
        let before = w.state_hash();
        assert!(step::<Tilerun>(&mut w, &[cmd]).is_err() && w.state_hash() == before);
    }
    // where another of its kind stands is taken, where it stands itself is not
    assert_eq!(Tilerun::validate(&w, &to(walker, 3, 1)), Ok(()));
    assert_eq!(Tilerun::validate(&w, &place("coin", json!(3), json!(1))), Ok(()));
    // (a coin hangs in the air, and the player comes down from it as from a jump)
    assert_eq!((Tilerun::validate(&w, &place("coin", json!(4), json!(0))), Tilerun::validate(&w, &to(pid, 4, 0))), (Ok(()), Ok(())));
    let open = world("{}\n---\n.P....\n##....\n");
    assert!(why_not(&open, place("walker", json!(4), json!(1))).contains("no floor under tile 4, 1"));
    // (one that still falls comes down there)
    let falls = world(LEVEL);
    assert_eq!(why_not(&falls, place("walker", json!(4), json!(2))), format!("walker {walker} still falls and may come down there"));
    assert_eq!(Tilerun::validate(&falls, &place("walker", json!(5), json!(2))), Ok(()));
    // where one died there is room again, and one that is wider than its floor stands on it all the same
    w.get_mut(walker).unwrap().alive = false;
    assert_eq!(Tilerun::validate(&w, &place("walker", json!(3), json!(1))), Ok(()));
    let mut wide = world("{}\n---\n.P........\n#####.....\n");
    do_it(&mut wide, &[place("walker", json!(2), json!(0))]);
    let id = id_of(&wide, "walker");
    wide.get_mut(id).unwrap().b.w = 2 * TILE;
    assert_eq!(Tilerun::validate(&wide, &to(id, 5, 0)), Ok(()), "half of it has floor under it");
    assert!(why_not(&wide, to(id, 7, 0)).contains("no floor under"));
    // a player who is down comes back by the rules, not by these
    let p = w.get_mut(pid).unwrap();
    (p.alive, p.respawn_timer) = (false, 30);
    assert!(why_not(&w, json!({"type": "dev_heal"})).contains("the player is down"));
    assert!(why_not(&w, to(pid, 3, 0)).contains(&format!("player {pid} is not alive now")));
    // one wider than a tile is not put into the wall beside it
    let w = world("{\"props\": [{\"at\": [2, 2], \"w\": 8192}]}\n---\n......#\n.P....#\n..W...#\n#######\n");
    let id = id_of(&w, "walker");
    assert!(why_not(&w, to(id, 5, 2)).contains("tile 6, 2 is not empty"));
    assert_eq!(Tilerun::validate(&w, &to(id, 4, 2)), Ok(()));
}

/// Two walkers that come to stand in each other stay so: neither has a way to go. One of the level's
/// own that hangs in the air walks on while it falls.
#[test]
fn no_walker_is_put_where_another_one_comes_down() {
    let place = |tx: i64, ty: i64| json!({"type": "dev_place", "kind": "walker", "tx": tx, "ty": ty});
    for (rows, near) in [(0, 0), (1, 1), (2, 1), (4, 2), (8, 3)] {
        for dir in [-1, 1] {
            // (so many rows between its feet and the lowest of the empty ones; the player is out of the way)
            let text = format!("{{\"walkers\": [{{\"dir\": {dir}}}]}}\n---\n#P#......W......\n{}################\n", "###.............\n".repeat(rows + 1));
            let new = || Tilerun::new_world(&text, "l", 1).unwrap();
            let low = 1 + rows as i64;
            let free: Vec<i64> = (3..16).filter(|tx| Tilerun::validate(&new(), &place(*tx, low)).is_ok()).collect();
            assert_eq!(free, (3..16).filter(|tx: &i64| (tx - 9).abs() > near).collect::<Vec<_>>(), "{rows} rows");
            for tx in free {
                let mut w = new();
                do_it(&mut w, &[place(tx, low)]);
                for t in 0..200 {
                    do_it(&mut w, &[]);
                    if t % 10 == 9 {
                        let at: Vec<[i64; 2]> = of(&w, "walker").iter().map(|e| ["x", "y"].map(|k| e[k].as_i64().unwrap())).collect();
                        assert!(at.len() == 2 && [0, 1].into_iter().any(|k| (at[0][k] - at[1][k]).abs() >= TILE), "{rows} rows, {dir}, {tx}, tick {t}: {at:?}");
                    }
                }
            }
        }
    }
    // one that is falling fast already is down there sooner, and does not come as far aside: eight
    // rows over the floor two tiles beside it may be too near, and are not once it fell for a while
    let text = format!("{{}}\n---\n#P#......W......\n{}################\n", "###.............\n".repeat(9));
    let mut w = world(&text);
    let free = |w: &W| (3..16).filter(|tx| Tilerun::validate(w, &place(*tx, 9)).is_ok()).collect::<Vec<i64>>();
    assert_eq!(free(&w), [3, 4, 5, 13, 14, 15]);
    for _ in 0..20 {
        do_it(&mut w, &[]);
    }
    let (x, foot) = { let e = &of(&w, "walker")[0]; (e["x"].as_i64().unwrap(), e["y"].as_i64().unwrap() + TILE) };
    assert!(foot < 10 * TILE, "it still falls");
    // (what is left of the way takes it so many ticks, each a step aside, and the other one may come as far to meet it)
    let (mut left, mut v, mut far) = (10 * TILE - foot, 20 * GRAVITY, 0);
    while left > 0 {
        v = (v + GRAVITY).min(MAX_FALL);
        (left, far) = (left - v, far + 2 * WALKER_SPEED);
    }
    assert_eq!(free(&w), (3..16).filter(|tx| (tx * TILE - x).abs() >= TILE + far).collect::<Vec<_>>(), "{x} {foot} {far}");
    // under a floor on which it will stand there is room; where it may miss that floor there is none
    for (upper, room) in [("..#####...", true), ("....#.....", false)] {
        let w = world(&format!("{{}}\n---\n.P..W.....\n..........\n..........\n{upper}\n..........\n##########\n"));
        let what = Tilerun::validate(&w, &place(4, 4));
        assert_eq!(what.is_ok(), room, "{upper}: {what:?}");
        // (on it, it has to wait)
        assert!(why_not(&w, place(4, 2)).contains("still falls"));
    }
    // one that stands on a floor falls nowhere
    let mut w = world("{}\n---\n.P..W.....\n....#.....\n..........\n##########\n");
    do_it(&mut w, &[]);
    assert_eq!(Tilerun::validate(&w, &place(4, 2)), Ok(()));
}

#[test]
fn a_play_with_them_in_it_is_sound_and_goes_the_same_again() {
    for seed in 0..5 {
        let mut r = Pcg32::new(seed);
        let mut w = Tilerun::new_world(REAL, "level", seed).unwrap();
        let mut given: Vec<Vec<Value>> = Vec::new();
        let mut taken = [0usize; 4];
        for tick in 0..600 {
            let mut cmds: Vec<Value> = Vec::new();
            if tick % 13 == 0 {
                cmds.push(json!({"type": "move", "dir": r.below(3) - 1}));
                cmds.push(json!({"type": "jump", "pressed": r.below(2) == 0}));
            }
            for _ in 0..3 {
                let n = r.below(4) as usize;
                let kind = if r.below(2) == 0 { "walker" } else { "coin" };
                let c = json!({"type": Tilerun::DEV_COMMANDS[n], "kind": kind, "id": r.below(w.next_id + 1), "tx": r.below(71), "ty": r.below(16)});
                if Tilerun::validate(&w, &c).is_ok() && (n != 3 || r.below(8) == 0) {
                    taken[n] += 1;
                    cmds.push(c);
                }
            }
            step::<Tilerun>(&mut w, &cmds).unwrap();
            given.push(cmds);
            Tilerun::check_state(&w).unwrap_or_else(|e| panic!("seed {seed} tick {tick}: {e}"));
            // what the rules keep by themselves is kept: walkers walk on their floors, none in another
            let at: Vec<[i64; 4]> = of(&w, "walker").iter().map(|e| ["x", "y", "w", "h"].map(|k| e[k].as_i64().unwrap())).collect();
            for (n, a) in at.iter().enumerate() {
                assert!(a[1] < 16 * TILE, "seed {seed} tick {tick}: a walker below the level, {a:?}");
                let hit = at[..n].iter().find(|b| a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]);
                assert!(hit.is_none(), "seed {seed} tick {tick}: two walkers in each other, {a:?} and {hit:?}");
            }
        }
        assert!(taken.iter().all(|n| *n > 10), "{taken:?}");
        let mut again = Tilerun::new_world(REAL, "level", seed).unwrap();
        for cmds in &given {
            step::<Tilerun>(&mut again, cmds).unwrap();
        }
        assert_eq!(again.state_hash(), w.state_hash(), "seed {seed}");
        assert_eq!(Tilerun::restore_saved(REAL, "level", &w.snapshot()).unwrap().state_hash(), w.state_hash());
    }
}

// ------------------------------------------------------------------ the map
const SIZE: [f64; 2] = [320.0, 120.0];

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
    Tilerun::tool_draw(w, t, &mut c);
    let ops = c.into_ops();
    assert!(ops.len() > 5, "{ops:?}");
    ops.iter().filter_map(|o| o["text"].as_str()).collect::<Vec<_>>().join("|")
}

/// What the map draws: (its colour, whether it is only a frame, left, top, width and height), in order.
fn boxes(w: &W, t: &Tool) -> Vec<(String, bool, [f64; 4])> {
    let mut c = Canvas::new(t.size);
    Tilerun::tool_draw(w, t, &mut c);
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
    for gone in [None, Some("coin")] {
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
    let t = tool(json!({"kind": "coin"}), None, mouse(7, 1, "left"));
    let all = boxes(&w, &t);
    let mark = all.last().unwrap();
    assert!(mark.1 && same(mark.2, place(size, [7 * TILE, 1 * TILE, TILE, TILE])), "{mark:?}");
    let mut c = Canvas::new(t.size);
    Tilerun::tool_draw(&w, &t, &mut c);
    let line = c.into_ops().into_iter().find(|o| o["text"].is_string()).unwrap();
    let (x, y, size) = (line["x"].as_f64().unwrap(), line["y"].as_f64().unwrap(), line["size"].as_f64().unwrap());
    assert!((0.0..20.0).contains(&x) && y >= 0.0 && y + size <= 14.0, "{line}");
}

#[test]
fn of_things_in_one_place_the_one_on_top_is_seen_and_chosen() {
    let mut w = world(ALL);
    // the player in a checkpoint's tile (it comes back there), on the goal, on a platform; a coin in them
    let pid = w.g.pid;
    for (tx, ty) in [(3, 0), (9, 0), (6, 0)] {
        do_it(&mut w, &[json!({"type": "dev_move", "id": pid, "tx": tx, "ty": ty})]);
        let what = Tilerun::tool_input(&w, &tool(json!({}), None, mouse(tx, ty, "right")));
        assert_eq!(what, [Tool::select(pid)], "{tx}, {ty}");
    }
    let id = w.next_id;
    do_it(&mut w, &[json!({"type": "dev_move", "id": pid, "tx": 0, "ty": 0}), json!({"type": "dev_place", "kind": "coin", "tx": 3, "ty": 0})]);
    assert_eq!(Tilerun::tool_input(&w, &tool(json!({}), None, mouse(3, 0, "right"))), [Tool::select(id)]);
    // (beside the coin the checkpoint is seen, and chosen)
    let mut m = mouse(3, 0, "right");
    m["x"] = json!(m["x"].as_f64().unwrap() + 0.4 * place([10.0, 4.0], [0, 0, TILE, TILE])[2]);
    assert_eq!(Tilerun::tool_input(&w, &tool(json!({}), None, m)), [Tool::select(id_of(&w, "checkpoint"))]);
    // a walker over a coin
    let walker = id_of(&w, "walker");
    do_it(&mut w, &[json!({"type": "dev_move", "id": walker, "tx": 5, "ty": 2})]);
    let at = w.next_id;
    do_it(&mut w, &[json!({"type": "dev_place", "kind": "coin", "tx": 5, "ty": 2})]);
    assert_eq!(Tilerun::tool_input(&w, &tool(json!({}), None, mouse(5, 2, "right"))), [Tool::select(at)]);
    // each of the two over a platform
    let platform = id_of(&w, "platform");
    for (one, cmds) in [(walker, vec![json!({"type": "dev_remove", "id": at})]),
                        (at + 1, vec![json!({"type": "dev_remove", "id": walker}), json!({"type": "dev_place", "kind": "coin", "tx": 5, "ty": 2})])] {
        do_it(&mut w, &cmds);
        w.get_mut(platform).unwrap().b = w.get(one).unwrap().b;
        assert_eq!(Tilerun::tool_input(&w, &tool(json!({}), None, mouse(5, 2, "right"))), [Tool::select(one)]);
    }
}

#[test]
fn a_click_on_the_map_does_what_the_map_says() {
    let w = world(LEVEL);
    let (pid, walker, coin) = (w.g.pid, id_of(&w, "walker"), id_of(&w, "coin"));
    let mut taken = [0; 4];
    for ty in 0..4 {
        for tx in 0..10 {
            // a walker goes to the floor below the mouse (LEVEL's, by its columns), a new one not where the first one falls
            let floor = ty.max(if (2..4).contains(&tx) { 1 } else { 2 });
            let new = if tx == 4 { ty.max(1) } else { floor };
            for (n, (values, chosen, cmd, what)) in [
                (json!({"kind": "coin"}), None, json!({"type": "dev_place", "kind": "coin", "tx": tx, "ty": ty}), "coin 놓기".to_string()),
                (json!({"kind": "walker", "move": false}), Some(coin), json!({"type": "dev_place", "kind": "walker", "tx": tx, "ty": new}), "walker 놓기".into()),
                (json!({"kind": "coin", "move": true}), None, json!({"type": "dev_move", "id": pid, "tx": tx, "ty": ty}), format!("player {pid} 옮기기")),
                (json!({"kind": "coin", "move": true}), Some(walker), json!({"type": "dev_move", "id": walker, "tx": tx, "ty": floor}), format!("walker {walker} 옮기기")),
            ].into_iter().enumerate() {
                let t = tool(values, chosen, mouse(tx, ty, "left"));
                assert_eq!(Tilerun::tool_input(&w, &t), [cmd.clone()]);
                let (why, to) = (Tilerun::validate(&w, &cmd).err(), cmd["ty"].as_i64().unwrap());
                taken[n] += why.is_none() as i32;
                assert_eq!(words(&w, &t), match &why {
                    None => format!("칸 {tx}, {to} · 클릭: {what}"),
                    Some(e) if e.contains("still falls") => format!("칸 {tx}, {to} · {what}: 떨어지고 있는 walker가 내려올 자리입니다"),
                    Some(_) => format!("칸 {tx}, {to} · {what}: 여기에는 안 됩니다"),
                });
                // the tile it goes to has the frame, in the colour that says whether it is taken
                let (colour, _, at) = boxes(&w, &t).into_iter().rfind(|b| b.1).unwrap();
                assert!(same(at, place([10.0, 4.0], [tx * TILE, to * TILE, TILE, TILE])), "{tx}, {ty}: {at:?}");
                assert_eq!(colour, if why.is_none() { "#ffffff" } else { "#ff7a7a" });
            }
        }
    }
    assert_eq!(taken, [26, 22, 27, 25]);
    // where there is no floor at all, that is said
    let open = world("{}\n---\n..........\n.PW.......\n###.......\n..........\n");
    let t = tool(json!({"kind": "walker"}), None, mouse(5, 1, "left"));
    assert_eq!(words(&open, &t), "칸 5, 1 · walker 놓기: 아래에 바닥이 없습니다");
    assert!(why_not(&open, Tilerun::tool_input(&open, &t)[0].clone()).contains("no floor under tile 5, 1"));
    // a right click chooses what the mouse is on or nearest to, whatever it is
    for (tx, ty, want) in [(4, 1, walker), (8, 0, coin), (0, 0, pid), (6, 2, id_of(&w, "platform"))] {
        assert_eq!(Tilerun::tool_input(&w, &tool(json!({}), None, mouse(tx, ty, "right"))), [Tool::select(want)], "{tx}, {ty}");
    }
    // one that is moved nowhere: no other tile would do
    let platform = id_of(&w, "platform");
    let t = tool(json!({"move": true}), Some(platform), mouse(3, 0, "left"));
    assert_eq!(words(&w, &t), format!("칸 3, 0 · platform {platform} 옮기기: 옮길 수 없는 것입니다"));
    // one that is gone by now
    let t = tool(json!({"move": true}), Some(99), mouse(3, 0, "left"));
    assert_eq!(words(&w, &t), "칸 3, 0 · 고른 것 옮기기: 지금은 안 됩니다");
    // one that died is as none chosen: the player goes, who waits when it is down itself
    let mut dead = world(LEVEL);
    dead.get_mut(walker).unwrap().alive = false;
    let t = tool(json!({"move": true}), Some(walker), mouse(3, 0, "left"));
    assert_eq!((Tilerun::tool_input(&dead, &t), words(&dead, &t)), (vec![json!({"type": "dev_move", "id": pid, "tx": 3, "ty": 0})], format!("칸 3, 0 · 클릭: player {pid} 옮기기")));
    let p = dead.get_mut(pid).unwrap();
    (p.alive, p.respawn_timer) = (false, 30);
    for chosen in [None, Some(pid), Some(walker)] {
        let t = tool(json!({"move": true}), chosen, mouse(3, 0, "left"));
        assert_eq!(words(&dead, &t), format!("칸 3, 0 · player {pid} 옮기기: 지금은 안 됩니다"));
    }
    // just beside the map on each side of it, a mouse that only passes, another screen: nothing
    let [x, y, wide, tall] = place([10.0, 4.0], [0, 0, 10 * TILE, 4 * TILE]);
    for (x, y) in [(x - 0.5, y + 1.0), (x + wide + 0.5, y + 1.0), (x + 1.0, y - 0.5), (x + 1.0, y + tall + 0.5)] {
        for button in ["left", "right"] {
            assert!(Tilerun::tool_input(&w, &tool(json!({}), None, json!({"x": x, "y": y, button: {"pressed": true}}))).is_empty(), "{x}, {y}");
        }
    }
    let mut over = mouse(3, 0, "left");
    over["left"]["pressed"] = json!(false);
    assert!(Tilerun::tool_input(&w, &tool(json!({}), None, over)).is_empty());
    let mut other = tool(json!({}), None, mouse(3, 0, "left"));
    other.name = "graph".into();
    let mut c = Canvas::new(SIZE);
    Tilerun::tool_draw(&w, &other, &mut c);
    assert!(Tilerun::tool_input(&w, &other).is_empty() && c.into_ops().is_empty());
}
