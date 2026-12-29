//! dive_core against reference values from the Python kernel (dive/).

use dive_core::{Body, Pcg32, TilePhysics, TileScene, TileSet};

#[test]
fn pcg32_matches_python() {
    // from dive.rng.Pcg32(seed): three next_u32(), then below(1000), then the state
    for (seed, vals, below, state) in [
        (0u64, [3894649422u32, 2055130073, 2315086854], 488, 10346034117385188870u64),
        (42, [3270867926, 1795671209, 1924641435], 755, 15815899759559337352),
        ((1u64 << 40) + 7, [2803316991, 2821822475, 4145042819], 631, 14729199805310754289),
    ] {
        let mut r = Pcg32::new(seed);
        assert_eq!([r.next_u32(), r.next_u32(), r.next_u32()], vals);
        assert_eq!(r.below(1000), below);
        assert_eq!(r.state, state);
    }
}

const TILES: &[(u8, &str)] = &[(b'.', "empty"), (b'#', "solid"), (b'=', "oneway")];

fn scene(text: &str) -> TileScene {
    TileScene::parse(text, "t", &TileSet { tiles: TILES, glyphs: b"P", edge_x: None, edge_y: None }).unwrap()
}

#[test]
fn scene_parse_header_padding_spawns_and_edges() {
    let sc = scene("{\"name\": \"room\"}\n---\n\n#P.\n#\r\n\n");
    assert_eq!(sc.name, "t"); // the file's name, whatever the header says
    assert_eq!(sc.rows, vec![b"#..".to_vec(), b"#..".to_vec()]);
    assert_eq!(sc.spawns, vec![(b'P', 1, 0)]);
    assert_eq!(sc.tile(-1, 0), b'#'); // left/right: edge_x (first solid)
    assert_eq!(sc.tile(1, -1), b'.'); // above/below: edge_y (empty)
    assert_eq!(sc.tile(-1, -1), b'#'); // corners: edge_x wins
    assert!(TileScene::parse("#X#", "t", &TileSet { tiles: TILES, glyphs: b"P", edge_x: None, edge_y: None }).is_err());
}

#[test]
fn body_lands_on_floor_and_stops_at_walls() {
    let sc = scene("#....#\n#....#\n######");
    let ph = TilePhysics::new(16, 2, 8, b"#", b"=");
    let mut b = Body::at(20, 0, 8, 8);
    b.vx = 3;
    for _ in 0..30 {
        ph.step_body(&sc, &mut b);
    }
    assert_eq!((b.x, b.y, b.grounded), (80 - 8, 32 - 8, true)); // against the right wall, on the floor
    b.vx = -3;
    for _ in 0..30 {
        ph.step_body(&sc, &mut b);
    }
    assert_eq!(b.x, 16); // against the left wall
}

#[test]
fn oneway_tile_catches_only_from_above() {
    let sc = scene("#....#\n#.==.#\n#....#\n######");
    let ph = TilePhysics::new(16, 1, 6, b"#", b"=");
    let mut b = Body::at(36, 0, 8, 8);
    for _ in 0..30 {
        ph.step_body(&sc, &mut b);
    }
    assert_eq!((b.y, b.grounded), (16 - 8, true));
    let mut up = Body::at(36, 40, 8, 8);
    up.vy = -6;
    ph.step_body(&sc, &mut up);
    ph.step_body(&sc, &mut up);
    assert!(up.y < 40 - 6); // passes through from below
}

#[test]
fn canonical_json_matches_python() {
    use dive_core::canon::{py_float, to_python_json};
    // python: [repr(x) for x in ...]
    let cases: [(f64, &str); 16] = [
        (2.0, "2.0"), (0.1, "0.1"), (-0.0, "-0.0"), (0.0001, "0.0001"), (0.00001, "1e-05"),
        (1.5e-7, "1.5e-07"), (1e16, "1e+16"), (1e15, "1000000000000000.0"), (123456789.125, "123456789.125"),
        (5.551115123125783e-17, "5.551115123125783e-17"), (-0.012, "-0.012"), (0.30000000000000004, "0.30000000000000004"),
        (1.7976931348623157e308, "1.7976931348623157e+308"), (12345678901234567.0, "1.2345678901234568e+16"),
        (0.07071, "0.07071"), (-6.0, "-6.0"),
    ];
    for (x, want) in cases {
        assert_eq!(py_float(x), want, "{x:e}");
    }
    let v: serde_json::Value = serde_json::from_str(r#"{"b":[1,2.5,-3],"a":"é\n\"x\"","c":{"z":null,"y":true}}"#).unwrap();
    // python: json.dumps(v, sort_keys=True, separators=(",", ":"))
    let want = format!("{{\"a\":\"{}u00e9\\n\\\"x\\\"\",\"b\":[1,2.5,-3],\"c\":{{\"y\":true,\"z\":null}}}}", '\\');
    assert_eq!(to_python_json(&v), want);
}
