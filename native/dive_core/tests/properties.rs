//! Properties of the core that must hold for any input, tried on many random ones. The inputs come
//! from the engine's own generator (no other crate), from fixed seeds: a failure names the seed
//! and the step, and runs the same way again.

use std::collections::BTreeMap;

use dive_core::canon::{py_float, to_python_json};
use dive_core::{fdiv, hash_snapshot, Body, Clock, Entity, Globals, Pcg32, TilePhysics, TileScene, World};
use serde_json::{json, Map, Value};

/// A number in lo..=hi.
fn pick(r: &mut Pcg32, lo: i64, hi: i64) -> i64 {
    lo + r.below(hi - lo + 1)
}

/// Any 64 bits.
fn bits(r: &mut Pcg32) -> u64 {
    (r.next_u32() as u64) << 32 | r.next_u32() as u64
}

// ------------------------------------------------------------------ world
#[derive(Clone, Debug, PartialEq)]
struct Thing {
    id: i64,
    v: i64,
}

impl Entity for Thing {
    fn id(&self) -> i64 {
        self.id
    }
    fn kind(&self) -> &'static str {
        "thing"
    }
    fn alive(&self) -> bool {
        true
    }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        m.insert("v".into(), json!(self.v));
    }
    fn from_json(m: &Map<String, Value>) -> Result<Thing, String> {
        let i = |k: &str| m.get(k).and_then(Value::as_i64).ok_or_else(|| k.to_string());
        Ok(Thing { id: i("id")?, v: i("v")? })
    }
}

#[derive(Clone, Default)]
struct NoGlobals;

impl Globals for NoGlobals {
    fn write(&self, _m: &mut Map<String, Value>) {}
    fn read(&mut self, _m: &Map<String, Value>) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn the_world_keeps_its_entities_whatever_is_made_and_removed() {
    for seed in 0..200 {
        let mut r = Pcg32::new(seed);
        let mut w: World<Thing, NoGlobals, ()> = World::new((), seed, NoGlobals);
        let mut model: BTreeMap<i64, i64> = BTreeMap::new();
        let mut last_id = 0;
        for step in 0..600 {
            let at = format!("seed {seed} step {step}");
            // (now and then many go at once, so that `tidy` has something to do)
            match pick(&mut r, 0, 99) {
                0..=54 => {
                    let v = pick(&mut r, -1000, 1000);
                    let id = w.spawn(|id| Thing { id, v });
                    assert!(id > last_id, "{at}: ids only grow");
                    last_id = id;
                    model.insert(id, v);
                }
                55..=89 => {
                    let id = pick(&mut r, 0, last_id + 2); // (also ids that are gone or never were)
                    w.despawn(id);
                    model.remove(&id);
                }
                90..=91 => {
                    for id in w.ids_where(|_| true) {
                        if pick(&mut r, 0, 9) < 8 {
                            w.despawn(id);
                            model.remove(&id);
                        }
                    }
                }
                92..=96 => w.tidy(),
                _ => {
                    let snap = w.snapshot();
                    let back = World::<Thing, NoGlobals, ()>::from_snapshot((), &snap, NoGlobals).expect(&at);
                    assert_eq!(back.state_hash(), w.state_hash(), "{at}: the same state after a snapshot and back");
                    assert_eq!(hash_snapshot(&snap), w.state_hash(), "{at}");
                    w = back;
                }
            }
            let ids = w.ids_where(|_| true);
            assert_eq!(ids, model.keys().copied().collect::<Vec<_>>(), "{at}: the living, in id order");
            let probe = pick(&mut r, 0, last_id + 2);
            assert_eq!(w.get(probe).map(|t| t.v), model.get(&probe).copied(), "{at}: get({probe})");
            assert_eq!(w.slot(probe).is_some(), model.contains_key(&probe), "{at}: slot({probe})");
        }
    }
}

// ------------------------------------------------------------------ physics
/// A body that starts clear of the walls and moves at most one tile a tick (the premise of
/// `TilePhysics::step_body`) is never inside a wall afterwards, whatever the walls.
#[test]
fn a_body_never_ends_a_step_inside_a_wall() {
    const T: i64 = 4096;
    let mut steps = 0;
    for seed in 0..3000 {
        let mut r = Pcg32::new(seed);
        let (cols, rows) = (pick(&mut r, 3, 14), pick(&mut r, 3, 10));
        let solid_in_100 = pick(&mut r, 0, 45);
        let grid: Vec<Vec<u8>> = (0..rows)
            .map(|_| (0..cols).map(|_| if pick(&mut r, 0, 99) < solid_in_100 { b'#' } else if pick(&mut r, 0, 9) == 0 { b'=' } else { b'.' }).collect())
            .collect();
        let sc = TileScene { name: "random".into(), meta: Map::new(), rows: grid, spawns: Vec::new(), edge_x: b'#', edge_y: b'.', empty: b'.' };
        let ph = TilePhysics::new(T, pick(&mut r, 0, 200), T, b"#", b"=");
        let (w, h) = (pick(&mut r, 1, 2 * T), pick(&mut r, 1, 2 * T));
        // a free place to start at
        let free = (0..50)
            .map(|_| (pick(&mut r, -T, cols * T), pick(&mut r, -2 * T, rows * T + T)))
            .find(|&(x, y)| ph.solid_hits(&sc, x, y, w, h).is_none());
        let Some((x, y)) = free else { continue };
        let mut b = Body::at(x, y, w, h);
        for step in 0..100 {
            if step % 7 == 0 {
                (b.vx, b.vy) = (pick(&mut r, -T, T), pick(&mut r, -T, T));
            }
            let before = b;
            ph.step_body(&sc, &mut b);
            steps += 1;
            assert!(ph.solid_hits(&sc, b.x, b.y, b.w, b.h).is_none(), "seed {seed} step {step}: in a wall: {before:?} -> {b:?}");
        }
    }
    assert!(steps > 100_000, "only {steps} steps were tried");
}

// ------------------------------------------------------------------ numbers and text
#[test]
fn floor_division_and_the_generator_stay_in_their_ranges() {
    let mut r = Pcg32::new(7);
    for _ in 0..200_000 {
        let (a, b) = (bits(&mut r) as i64, (bits(&mut r) >> pick(&mut r, 1, 63)).max(1) as i64);
        let q = fdiv(a, b) as i128;
        assert!(q * b as i128 <= a as i128 && (a as i128) < (q + 1) * b as i128, "fdiv({a}, {b}) = {q}");
        let n = 1 + (bits(&mut r) % u32::MAX as u64) as i64;
        let k = r.below(n);
        assert!((0..n).contains(&k), "below({n}) = {k}");
        let mut again = Pcg32::from_state(r.state);
        assert_eq!(again.next_u32(), r.clone().next_u32());
    }
}

/// A random JSON value: what a snapshot may hold.
fn value(r: &mut Pcg32, depth: i64) -> Value {
    match pick(r, 0, if depth > 2 { 5 } else { 7 }) {
        0 => Value::Null,
        1 => json!(pick(r, 0, 1) == 1),
        2 => json!(bits(r) as i64),
        3 => json!(bits(r)),
        4 => {
            let f = f64::from_bits(bits(r));
            json!(if f.is_finite() { f } else { 0.5 })
        }
        5 => Value::String(text(r)),
        6 => Value::Array((0..pick(r, 0, 4)).map(|_| value(r, depth + 1)).collect()),
        _ => Value::Object((0..pick(r, 0, 4)).map(|_| (text(r), value(r, depth + 1))).collect()),
    }
}

fn text(r: &mut Pcg32) -> String {
    (0..pick(r, 0, 6))
        .filter_map(|_| {
            let top = [0x7f, 0x300, 0x10000, 0x110000][pick(r, 0, 3) as usize];
            char::from_u32(r.below(top) as u32)
        })
        .collect()
}

#[test]
fn the_canonical_text_reads_back_as_the_same_value() {
    let mut r = Pcg32::new(11);
    for i in 0..30_000 {
        let v = value(&mut r, 0);
        let s = to_python_json(&v);
        assert!(s.is_ascii(), "case {i}: {s}");
        let back: Value = serde_json::from_str(&s).unwrap_or_else(|e| panic!("case {i}: {e}: {s}"));
        assert_eq!(back, v, "case {i}: {s}");
        assert_eq!(to_python_json(&back), s, "case {i}");
    }
}

#[test]
fn a_float_is_written_so_that_it_reads_back_bit_for_bit() {
    let mut r = Pcg32::new(13);
    for _ in 0..300_000 {
        let f = f64::from_bits(bits(&mut r));
        if f.is_finite() {
            let s = py_float(f);
            assert_eq!(s.parse::<f64>().unwrap().to_bits(), f.to_bits(), "{s}");
            assert!(s.contains('.') || s.contains('e'), "a float stays a float: {s}");
        }
    }
}

#[test]
fn every_second_has_one_date_and_the_date_gives_it_back() {
    let mut r = Pcg32::new(17);
    const LAST: i64 = 253_402_300_799; // the end of the year 9999
    for _ in 0..200_000 {
        let unix = (bits(&mut r) % (LAST as u64 + 1)) as i64;
        let d = Clock { unix, offset: 0 }.utc();
        assert!((1..=12).contains(&d.month) && (1..=31).contains(&d.day) && (0..24).contains(&d.hour), "{unix}: {d:?}");
        assert_eq!(dive_core::outside::seconds_of(d.year, d.month, d.day, d.hour, d.minute, d.second), unix, "{d:?}");
        if unix + 86_400 <= LAST {
            let next = Clock { unix: unix + 86_400, offset: 0 }.utc();
            assert_eq!(next.weekday, (d.weekday + 1) % 7, "{unix}");
            assert!(next.day == d.day + 1 || next.day == 1, "{unix}: {d:?} then {next:?}");
        }
    }
}
