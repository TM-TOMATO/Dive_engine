//! Toy 3D physics with real-number positions, same results as dive/modules/physics3d.py:
//! axis-aligned boxes, gravity on y, static solid boxes; resolution order X, Z, then Y.
//!
//! Determinism: the same IEEE 754 operations in the same order as the Python version (only
//! + - * / and comparisons), so f64 results are bit-identical. Overlap tests allow EPS so two
//! boxes resolved to touch do not count as overlapping after rounding.

pub const EPS: f64 = 1e-9;

#[derive(Clone, Copy, Debug, Default)]
pub struct Body3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
    pub h: f64,
    pub d: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub prev_x: f64,
    pub prev_y: f64,
    pub prev_z: f64,
    pub grounded: bool,
}

impl Body3 {
    /// A box at (x, y, z) (min corner) of size (w, h, d); velocities and prev_* zero.
    pub fn sized(w: f64, h: f64, d: f64) -> Body3 {
        Body3 { w, h, d, ..Body3::default() }
    }
}

#[inline]
pub fn overlap3(a: &Body3, b: &Body3) -> bool {
    a.x < b.x + b.w - EPS && b.x < a.x + a.w - EPS
        && a.y < b.y + b.h - EPS && b.y < a.y + a.h - EPS
        && a.z < b.z + b.d - EPS && b.z < a.z + a.d - EPS
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
    Z,
}

fn pos(b: &mut Body3, a: Axis) -> (&mut f64, f64) {
    match a {
        Axis::X => (&mut b.x, b.w),
        Axis::Y => (&mut b.y, b.h),
        Axis::Z => (&mut b.z, b.d),
    }
}

fn lo_size(b: &Body3, a: Axis) -> (f64, f64) {
    match a {
        Axis::X => (b.x, b.w),
        Axis::Y => (b.y, b.h),
        Axis::Z => (b.z, b.d),
    }
}

pub struct Physics3 {
    pub gravity: f64,
    pub max_fall: f64,
}

impl Physics3 {
    /// Move along one axis by v and push out of the solids hit. Returns whether anything was hit.
    fn move_axis(e: &mut Body3, a: Axis, v: f64, me: i64, solids: &[(i64, Body3)]) -> bool {
        if v == 0.0 {
            return false;
        }
        *pos(e, a).0 += v;
        let probe = *e;
        let mut hit = false;
        let mut bound = 0.0;
        for (id, s) in solids {
            if *id == me || !overlap3(&probe, s) {
                continue;
            }
            let (lo, size) = lo_size(s, a);
            let cand = if v > 0.0 { lo } else { lo + size };
            if !hit || (v > 0.0 && cand < bound) || (v <= 0.0 && cand > bound) {
                bound = cand;
            }
            hit = true;
        }
        if hit {
            let (p, size) = pos(e, a);
            *p = if v > 0.0 { bound - size } else { bound };
        }
        hit
    }

    /// One physics step of a dynamic body (`falls`: it has gravity and `grounded`). `solids` are
    /// the alive solid boxes (id, box) from before physics, ascending id. Returns true when it
    /// landed this step (Python's "landed" event).
    pub fn step_body(&self, e: &mut Body3, falls: bool, me: i64, solids: &[(i64, Body3)]) -> bool {
        e.prev_x = e.x;
        e.prev_y = e.y;
        e.prev_z = e.z;
        if falls {
            let v = e.vy + self.gravity;
            e.vy = if v >= -self.max_fall { v } else { -self.max_fall };
        }
        if Self::move_axis(e, Axis::X, e.vx, me, solids) {
            e.vx = 0.0;
        }
        if Self::move_axis(e, Axis::Z, e.vz, me, solids) {
            e.vz = 0.0;
        }
        let was = e.grounded;
        if falls {
            e.grounded = false;
        }
        let vy = e.vy;
        if Self::move_axis(e, Axis::Y, vy, me, solids) {
            e.vy = 0.0;
            if falls && vy < 0.0 {
                e.grounded = true;
            }
        }
        falls && e.grounded && !was
    }
}
