//! Shared command line for game binaries:
//! ```text
//!   <game> trace <level> <seed> <ticks> <inputs.json>   inputs = [{"tick": t, "cmd": {...}}, ...]
//!       -> {"frames": [snapshot after each tick], "events": [...], "final_hash": state hash}
//!   <game> bench <level> <ticks>
//!       -> ms per tick, raw and with a state hash every 60 ticks (what the recorder adds)
//!   <game> serve   (JSON lines on stdin/stdout, see serve.rs)
//! ```

use serde_json::{json, Value};
use std::fs;
use std::time::Instant;

use crate::world::{step, Game};

pub fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")))
}

pub fn fail(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(2)
}

fn stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Handles `trace` and `bench`; returns false for other subcommands.
pub fn run<GM: Game>(a: &[String]) -> bool {
    match a.get(1).map(|s| s.as_str()) {
        Some("serve") => {
            crate::serve::serve::<GM>();
            true
        }
        Some("trace") if a.len() >= 6 => {
            let seed: u64 = a[3].parse().unwrap_or_else(|_| fail("seed"));
            let ticks: i64 = a[4].parse().unwrap_or_else(|_| fail("ticks"));
            let inputs: Value = serde_json::from_str(&read(&a[5])).unwrap_or_else(|e| fail(&format!("inputs: {e}")));
            let inputs = inputs.as_array().cloned().unwrap_or_default();
            let mut w = GM::new_world(&read(&a[2]), &stem(&a[2]), seed).unwrap_or_else(|e| fail(&e));
            let mut frames = Vec::with_capacity(ticks.max(0) as usize);
            let mut events = Vec::new();
            for t in 0..ticks {
                let cmds: Vec<Value> = inputs.iter().filter(|r| r["tick"].as_i64() == Some(t)).map(|r| r["cmd"].clone()).collect();
                step::<GM>(&mut w, &cmds).unwrap_or_else(|e| fail(&format!("tick {t}: {e}")));
                events.extend(w.events.drain(..));
                frames.push(w.snapshot());
            }
            println!("{}", json!({"frames": frames, "events": events, "final_hash": w.state_hash()}));
            true
        }
        Some("bench") if a.len() >= 4 => {
            let ticks: i64 = a[3].parse().unwrap_or_else(|_| fail("ticks"));
            let text = read(&a[2]);
            let (mut best_raw, mut best_rec) = (f64::MAX, f64::MAX);
            let mut sink = 0usize;
            for _ in 0..5 {
                for rec in [false, true] {
                    let mut w = GM::new_world(&text, "bench", 0).unwrap_or_else(|e| fail(&e));
                    w.keep_events = rec;
                    for _ in 0..30 {
                        step::<GM>(&mut w, &[]).unwrap();
                    }
                    let t0 = Instant::now();
                    for _ in 0..ticks {
                        step::<GM>(&mut w, &[]).unwrap();
                        if rec {
                            w.events.clear();
                            if w.tick % 60 == 0 {
                                sink += w.state_hash().len();
                            }
                        }
                    }
                    let ms = t0.elapsed().as_secs_f64() * 1000.0 / ticks as f64;
                    if rec { best_rec = best_rec.min(ms) } else { best_raw = best_raw.min(ms) }
                }
            }
            println!("{}", json!({"raw_ms": best_raw, "rec_ms": best_rec, "sink": sink}));
            true
        }
        _ => false,
    }
}
