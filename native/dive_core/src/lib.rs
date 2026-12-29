//! Dive Engine core in Rust (M2 option C). Same semantics as the Python kernel (`dive/`):
//! entities in ascending id order, PCG32 world RNG, fixed system order chosen by the game,
//! events per tick, and snapshots whose canonical JSON and state hash equal Python's byte for byte.

pub mod canvas;
pub mod cli;
pub mod fmath;
pub mod input;
pub mod lang;
pub mod level_text;
pub mod outside;
pub mod physics;
pub mod physics3d;
pub mod rng;
pub mod scene;
pub mod canon;
pub mod serve;
pub mod sound;
pub mod tile_map;
pub mod world;

/// Hash of the Rust sources this binary was built from, as dive/remote.py computes it (set by
/// the build through DIVE_SRC_HASH; cargo rebuilds when it changes). The gateway refuses a
/// binary built from other sources.
pub const BUILT_FOR: Option<&str> = option_env!("DIVE_SRC_HASH");

pub use canvas::{Blend, Canvas, Sprite};
pub use input::{Button, Input, Mouse, Pad, Tool};
pub use outside::{Clock, DateTime, Outside};
pub use physics::{Body, Carrier, TilePhysics};
pub use physics3d::{overlap3, Body3, Physics3};
pub use rng::Pcg32;
pub use sound::Mix;
pub use scene::{JsonScene, SceneData, TileScene, TileSet};
pub use tile_map::TileMap;
pub use world::{either_way, hash_snapshot, refuse_dev_commands, step, within, Entity, Game, Globals, World, FAR, MANY_TIMES};

/// Where this build runs, as reports name it ("windows-x86_64"): a float game's report may
/// replay differently on another platform.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Python floor division (`//`) for a positive divisor.
#[inline]
pub fn fdiv(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

#[inline]
pub fn sign(v: i64) -> i64 {
    (v > 0) as i64 - (v < 0) as i64
}

/// Axis-aligned box overlap with exclusive edges (touching boxes do not overlap).
#[inline]
pub fn overlap(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}
