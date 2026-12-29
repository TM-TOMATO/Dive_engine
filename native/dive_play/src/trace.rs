//! What the window did, one JSON line each, for whoever plays it from outside (a test that sends
//! real key presses to an exported game and has no other way to see what came of them).
//! `DIVE_TRACE=<file>` turns it on; without it nothing is written.
//!
//!   {"t":"start","game","level","exported"}      the window opened
//!   {"t":"menu","name","tick"}                   a menu opened (also one a rule of look.json opened)
//!   {"t":"do","what","tick"}                     an item of a menu was chosen
//!   {"t":"save"|"load","slot","ok","tick"}
//!   {"t":"level","level","tick"}                 a level (re)started
//!   {"t":"keys","held","tick"}                   the game's keys changed
//!   {"t":"tick","tick"}                          every fifth tick of the game (one line when a frame passes several)

use serde_json::Value;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

fn file() -> &'static Option<Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("DIVE_TRACE").filter(|p| !p.is_empty())?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    })
}

pub fn on() -> bool {
    file().is_some()
}

/// One line. (A line that cannot be written is dropped: the game goes on.)
pub fn note(v: Value) {
    if let Some(f) = file() {
        if let Ok(mut f) = f.lock() {
            // (in one piece: written bit by bit, whoever reads along sees half a line)
            let _ = f.write_all(format!("{v}\n").as_bytes());
            let _ = f.flush();
        }
    }
}
