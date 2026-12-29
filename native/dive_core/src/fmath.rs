//! Floating point for game rules.
//!
//! Rules may use f64 (positions, speeds, angles). What the engine promises for such a game: the
//! same build on the same machine gives the same result for the same inputs, so reports replay,
//! regression tests hold and a code swap carries on. A report made on another machine or build
//! may replay differently; the state hashes show it, and the report names its platform.
//! Integer-only games keep the stronger promise (the same on every machine).
//!
//! Use these functions rather than the f64 methods for anything a platform's math library
//! computes (sin, cos, exp, powf, ...): one place to pin them later. + - * / and sqrt are the
//! same everywhere already.
//!
//! Snapshots are JSON: a finite f64 comes back bit for bit. NaN and the infinities do not (they
//! become null), so `get_f64` refuses them with a message that says so: keep them out of state.

use serde_json::{Map, Value};

#[inline] pub fn sin(x: f64) -> f64 { x.sin() }
#[inline] pub fn cos(x: f64) -> f64 { x.cos() }
#[inline] pub fn tan(x: f64) -> f64 { x.tan() }
#[inline] pub fn atan2(y: f64, x: f64) -> f64 { y.atan2(x) }
#[inline] pub fn sqrt(x: f64) -> f64 { x.sqrt() }
#[inline] pub fn hypot(x: f64, y: f64) -> f64 { (x * x + y * y).sqrt() }
#[inline] pub fn powf(x: f64, y: f64) -> f64 { x.powf(y) }
#[inline] pub fn exp(x: f64) -> f64 { x.exp() }
#[inline] pub fn ln(x: f64) -> f64 { x.ln() }

/// From `a` to `b` by the share `t` (0 = a, 1 = b).
#[inline]
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// `v` moved toward `target` by at most `step`.
#[inline]
pub fn approach(v: f64, target: f64, step: f64) -> f64 {
    if (target - v).abs() <= step { target } else { v + step * (target - v).signum() }
}

/// (x, y) scaled to length 1; (0, 0) stays (0, 0).
#[inline]
pub fn normalize(x: f64, y: f64) -> (f64, f64) {
    let n = hypot(x, y);
    if n > 0.0 { (x / n, y / n) } else { (0.0, 0.0) }
}

/// A float field of a snapshot object (integers are read as floats too).
pub fn get_f64(m: &Map<String, Value>, k: &str) -> Result<f64, String> {
    match m.get(k) {
        Some(Value::Number(n)) => n.as_f64().ok_or_else(|| format!("field {k:?} is not a number")),
        Some(Value::Null) => Err(format!("field {k:?} is null: the rules put NaN or infinity in the state (a division by zero?)")),
        Some(_) => Err(format!("field {k:?} is not a number")),
        None => Err(format!("field {k:?} is missing")),
    }
}
