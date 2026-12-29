//! Tile physics, same results as dive/modules/physics_tile2d.py: gravity, move x then y with
//! tile collision, one-way tiles, and riders that land on and ride "carrier" entities.

use crate::fdiv;
use crate::scene::TileScene;

/// Position, size and velocity in world units; prev_* is the position at the start of the
/// physics step (doors and similar push-backs undo to it).
#[derive(Clone, Copy, Debug, Default)]
pub struct Body {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub vx: i64,
    pub vy: i64,
    pub prev_x: i64,
    pub prev_y: i64,
    pub grounded: bool,
}

impl Body {
    pub fn at(x: i64, y: i64, w: i64, h: i64) -> Body {
        Body { x, y, w, h, prev_x: x, prev_y: y, ..Default::default() }
    }

    #[inline]
    pub fn rect(&self) -> (i64, i64, i64, i64) {
        (self.x, self.y, self.w, self.h)
    }

    /// Centre with Python's floor division.
    #[inline]
    pub fn centre(&self) -> (i64, i64) {
        (self.x + fdiv(self.w, 2), self.y + fdiv(self.h, 2))
    }
}

/// What a rider needs to know about a carrier (e.g. a moving platform) during physics: its box
/// now, where its top was before it moved this tick, and its movement this tick.
#[derive(Clone, Copy, Debug)]
pub struct Carrier {
    pub id: i64,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub prev_y: i64,
    pub dx: i64,
    pub dy: i64,
}

pub struct TilePhysics {
    pub tile: i64,
    pub gravity: i64,
    pub max_fall: i64,
    solid: [bool; 256],
    oneway: [bool; 256],
    any_oneway: bool,
}

impl TilePhysics {
    pub fn new(tile: i64, gravity: i64, max_fall: i64, solid_chars: &[u8], oneway_chars: &[u8]) -> Self {
        let mut solid = [false; 256];
        let mut oneway = [false; 256];
        for &c in solid_chars {
            solid[c as usize] = true;
        }
        for &c in oneway_chars {
            oneway[c as usize] = true;
        }
        TilePhysics { tile, gravity, max_fall, solid, oneway, any_oneway: !oneway_chars.is_empty() }
    }

    #[inline]
    pub fn is_solid(&self, ch: u8) -> bool {
        self.solid[ch as usize]
    }

    /// (min_tx, max_tx, min_ty, max_ty) of the solid tiles the box overlaps, if any.
    pub fn solid_hits(&self, sc: &TileScene, x: i64, y: i64, w: i64, h: i64) -> Option<(i64, i64, i64, i64)> {
        let t = self.tile;
        let mut r: Option<(i64, i64, i64, i64)> = None;
        for ty in fdiv(y, t)..=fdiv(y + h - 1, t) {
            for tx in fdiv(x, t)..=fdiv(x + w - 1, t) {
                if self.solid[sc.tile(tx, ty) as usize] {
                    r = Some(match r {
                        None => (tx, tx, ty, ty),
                        Some((a, b, c, d)) => (a.min(tx), b.max(tx), c.min(ty), d.max(ty)),
                    });
                }
            }
        }
        r
    }

    /// One physics step of a live body: gravity, move x and resolve, move y and resolve, land
    /// on one-way tiles when falling onto them.
    ///
    /// Premise: the body starts clear of solid tiles and moves at most one tile a tick in x and
    /// in y (`max_fall` and the game's speeds no larger than `tile`). Then it never ends a step
    /// inside a solid tile (tests/properties.rs); faster, it can pass into or through walls.
    pub fn step_body(&self, sc: &TileScene, b: &mut Body) {
        b.prev_x = b.x;
        b.prev_y = b.y;
        b.vy = (b.vy + self.gravity).min(self.max_fall);
        self.move_x(sc, b, b.vx);
        let dy = b.vy;
        self.move_y(sc, b, dy);
    }

    /// One physics step of a live rider: like step_body, but it is carried by the carrier it
    /// rides (`riding` = carrier id, 0 = none) and can land on carriers (all of them, ascending
    /// id, from before physics). Returns Some(on) when it became grounded this step: the
    /// carrier id, or 0 for a tile (Python's "landed" event).
    pub fn step_rider(&self, sc: &TileScene, b: &mut Body, riding: &mut i64, carriers: &[Carrier]) -> Option<i64> {
        b.prev_x = b.x;
        b.prev_y = b.y;
        b.vy = (b.vy + self.gravity).min(self.max_fall);
        let (cdx, cdy) = if *riding != 0 {
            carriers.iter().find(|c| c.id == *riding).map_or((0, 0), |c| (c.dx, c.dy))
        } else {
            (0, 0)
        };
        self.move_x(sc, b, b.vx + cdx);
        let dy = b.vy + cdy;
        let was_grounded = b.grounded;
        let prev_bottom = b.y + b.h;
        let prev_riding = *riding;
        *riding = 0;
        if !self.move_y_solid(sc, b, dy) && b.vy >= 0 {
            let mut land_top = if self.any_oneway { self.oneway_tile_top(sc, b, prev_bottom) } else { None };
            let mut land_plat = 0;
            for c in carriers {
                let eff = prev_bottom + if c.id == prev_riding { cdy } else { 0 };
                let (top, ptop) = (c.y, c.prev_y);
                if b.x < c.x + c.w && c.x < b.x + b.w && eff <= top.max(ptop) && b.y + b.h > top
                    && land_top.map_or(true, |lt| top < lt)
                {
                    land_top = Some(top);
                    land_plat = c.id;
                }
            }
            if let Some(top) = land_top {
                b.y = top - b.h;
                b.vy = 0;
                b.grounded = true;
                if land_plat != 0 {
                    *riding = land_plat;
                }
            }
        }
        if b.grounded && !was_grounded { Some(*riding) } else { None }
    }

    fn move_x(&self, sc: &TileScene, b: &mut Body, dx: i64) {
        if dx == 0 {
            return;
        }
        b.x += dx;
        if let Some((min_tx, max_tx, _, _)) = self.solid_hits(sc, b.x, b.y, b.w, b.h) {
            b.x = if dx > 0 { min_tx * self.tile - b.w } else { (max_tx + 1) * self.tile };
            b.vx = 0;
        }
    }

    /// Move by dy and resolve against solid tiles (floor or ceiling). Returns whether it hit one.
    fn move_y_solid(&self, sc: &TileScene, b: &mut Body, dy: i64) -> bool {
        b.grounded = false;
        b.y += dy;
        let Some((_, _, min_ty, max_ty)) = self.solid_hits(sc, b.x, b.y, b.w, b.h) else { return false };
        if dy > 0 {
            b.y = min_ty * self.tile - b.h;
            b.grounded = true;
        } else {
            b.y = (max_ty + 1) * self.tile;
        }
        b.vy = 0;
        true
    }

    fn move_y(&self, sc: &TileScene, b: &mut Body, dy: i64) {
        let prev_bottom = b.y + b.h;
        if !self.move_y_solid(sc, b, dy) && b.vy >= 0 && self.any_oneway {
            if let Some(top) = self.oneway_tile_top(sc, b, prev_bottom) {
                b.y = top - b.h;
                b.vy = 0;
                b.grounded = true;
            }
        }
    }

    fn oneway_tile_top(&self, sc: &TileScene, b: &Body, prev_bottom: i64) -> Option<i64> {
        let t = self.tile;
        let bottom = b.y + b.h;
        for ty in fdiv(prev_bottom, t)..=fdiv(bottom - 1, t) {
            let top = ty * t;
            if prev_bottom <= top && top < bottom {
                for tx in fdiv(b.x, t)..=fdiv(b.x + b.w - 1, t) {
                    if self.oneway[sc.tile(tx, ty) as usize] {
                        return Some(top);
                    }
                }
            }
        }
        None
    }
}
