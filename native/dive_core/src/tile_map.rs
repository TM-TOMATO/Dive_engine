//! A tile level as a map on a tool screen (look.json tools.tabs, {"part": "screen"}): the whole level
//! small, a line for words above it, and which tile the mouse is on. What a tile game's `tool_draw`
//! and `tool_input` are made with (docs/dev/tool_screen.md; Tilerun's and Delve's src/dev.rs).

use crate::{Canvas, TileScene, Tool};

/// A box in entity units: left, top, width, height (`Body::rect`).
type Box4 = (i64, i64, i64, i64);
/// ... and on the screen.
type Place = (f64, f64, f64, f64);

/// The height above the map that is kept for words, in the screen's units.
const WORDS: f64 = 14.0;
/// No thing on the map is drawn smaller than this.
const LEAST: f64 = 3.0;

pub struct TileMap {
    cols: i64,
    rows: i64,
    /// a tile's side in entity units
    tile: f64,
    /// a tile's side on the screen
    cell: f64,
    /// where the level's left top corner is on the screen
    x: f64,
    y: f64,
    /// cells painted while the mouse button is still down (`Tool::stroke`)
    stroke: Vec<((i64, i64), char)>,
}

impl TileMap {
    /// The level fitted into the screen `t`. `tile`: a tile's side in the units entities are placed in.
    pub fn new(scene: &TileScene, tile: i64, t: &Tool) -> TileMap {
        let (cols, rows) = (scene.width().max(1), scene.height().max(1));
        let (w, h) = (t.size[0], (t.size[1] - WORDS).max(1.0));
        let cell = (w / cols as f64).min(h / rows as f64);
        TileMap { cols, rows, tile: tile as f64, cell, x: (w - cols as f64 * cell) / 2.0, y: WORDS + (h - rows as f64 * cell) / 2.0,
                  stroke: t.stroke().collect() }
    }

    /// The tile the mouse is on (None: it is not on the map).
    pub fn hover(&self, t: &Tool) -> Option<(i64, i64)> {
        let m = t.input.mouse?;
        self.at(m.x, m.y)
    }

    /// The tiles the mouse has gone over since the frame before, the one it is on last: what a drag
    /// paints. (A quick hand goes over more than one between two frames.)
    pub fn passed(&self, t: &Tool) -> Vec<(i64, i64)> {
        let Some(m) = t.input.mouse else { return Vec::new() };
        let (x, y) = t.from.unwrap_or((m.x, m.y));
        let steps = ((m.x - x).abs().max((m.y - y).abs()) / self.cell * 4.0).ceil().clamp(1.0, 4096.0);
        let mut all: Vec<(i64, i64)> = (0..=steps as i64).filter_map(|n| self.at(x + (m.x - x) * n as f64 / steps, y + (m.y - y) * n as f64 / steps)).collect();
        all.dedup();
        all
    }

    fn at(&self, x: f64, y: f64) -> Option<(i64, i64)> {
        let (tx, ty) = (((x - self.x) / self.cell).floor(), ((y - self.y) / self.cell).floor());
        (tx >= 0.0 && ty >= 0.0 && tx < self.cols as f64 && ty < self.rows as f64).then_some((tx as i64, ty as i64))
    }

    /// Of these things (id and box, in the order they are drawn), the one the mouse is on: the one
    /// on top, if it is on several. On none: the one nearest to it.
    pub fn nearest(&self, t: &Tool, things: impl Iterator<Item = (i64, Box4)>) -> Option<i64> {
        let m = t.input.mouse?;
        let far = |b: Box4| {
            let (x, y, w, h) = self.drawn(b);
            (x - m.x).max(m.x - x - w).max(0.0).hypot((y - m.y).max(m.y - y - h).max(0.0))
        };
        let nearer = |best: Option<(f64, i64)>, one: (f64, i64)| Some(best.filter(|b| b.0 < one.0).unwrap_or(one));
        things.map(|(id, b)| (far(b), id)).fold(None, nearer).map(|(_, id)| id)
    }

    /// The level's tiles, each in the colour `colour` gives its character, and over them what is
    /// being painted into the level's file: a thing's glyph as a frame in its cell.
    pub fn tiles(&self, scene: &TileScene, c: &mut Canvas, colour: impl Fn(u8) -> &'static str) {
        let mut runs: Vec<(&str, Vec<[f64; 4]>)> = Vec::new();
        for (ty, row) in scene.rows.iter().enumerate() {
            let mut tx = 0;
            while tx < row.len() {
                // (tiles of a colour beside each other are one rectangle)
                let (from, of) = (tx, colour(row[tx]));
                while tx < row.len() && colour(row[tx]) == of {
                    tx += 1;
                }
                let r = [self.x + from as f64 * self.cell, self.y + ty as f64 * self.cell, (tx - from) as f64 * self.cell, self.cell];
                match runs.iter_mut().find(|(k, _)| *k == of) {
                    Some((_, all)) => all.push(r),
                    None => runs.push((of, vec![r])),
                }
            }
        }
        for (of, all) in &runs {
            c.rects(all, of);
        }
        for &(at, to) in &self.stroke {
            let (x, y) = (self.x + at.0 as f64 * self.cell, self.y + at.1 as f64 * self.cell);
            c.rect(x, y, self.cell, self.cell, colour(u8::try_from(to).unwrap_or(0)));
            self.mark(c, at, "#fbbf24");
        }
    }

    /// A thing of the level in its place, never too small to be seen. `chosen`: with a frame.
    pub fn thing(&self, c: &mut Canvas, b: Box4, colour: &str, chosen: bool) {
        let (x, y, w, h) = self.drawn(b);
        c.rect(x, y, w, h, colour);
        if chosen {
            c.rect_line(x - 2.0, y - 2.0, w + 4.0, h + 4.0, 1.5, "#fbbf24");
        }
    }

    /// A frame around a tile.
    pub fn mark(&self, c: &mut Canvas, (tx, ty): (i64, i64), colour: &str) {
        c.rect_line(self.x + tx as f64 * self.cell, self.y + ty as f64 * self.cell, self.cell, self.cell, 1.0, colour);
    }

    /// The line of words above the map.
    pub fn words(&self, c: &mut Canvas, text: &str, colour: &str) {
        c.text_left(2.0, 1.0, text, 9.0, colour);
    }

    fn on_screen(&self, b: Box4) -> Place {
        let k = self.cell / self.tile;
        (self.x + b.0 as f64 * k, self.y + b.1 as f64 * k, b.2 as f64 * k, b.3 as f64 * k)
    }

    /// ... as large as it is drawn.
    fn drawn(&self, b: Box4) -> Place {
        let (x, y, w, h) = self.on_screen(b);
        let (gw, gh) = ((LEAST - w).max(0.0), (LEAST - h).max(0.0));
        (x - gw / 2.0, y - gh / 2.0, w + gw, h + gh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TileSet;
    use serde_json::json;

    fn at(size: [f64; 2], x: f64, y: f64) -> Tool {
        Tool::from_json(&json!({"name": "map", "size": size, "input": {"mouse": {"x": x, "y": y}}}))
    }

    #[test]
    fn a_level_of_any_shape_is_all_on_the_screen_and_every_tile_is_found_again() {
        for (cols, rows, size) in [(71, 16, [320.0, 120.0]), (4, 40, [320.0, 180.0]), (20, 12, [320.0, 206.0]), (1, 1, [16.0, 16.0]), (300, 200, [320.0, 180.0])] {
            let text = vec![".".repeat(cols); rows].join("\n");
            let sc = TileScene::parse(&text, "l", &TileSet { tiles: &[(b'.', "empty")], glyphs: b"", edge_x: None, edge_y: None }).unwrap();
            let m = TileMap::new(&sc, 4096, &at(size, 0.0, 0.0));
            for ty in 0..rows as i64 {
                for tx in 0..cols as i64 {
                    let (x, y, w, h) = m.on_screen((tx * 4096, ty * 4096, 4096, 4096));
                    assert!(x >= -1e-6 && y >= WORDS - 1e-6 && x + w <= size[0] + 1e-6 && y + h <= size[1] + 1e-6, "{cols}x{rows} {tx},{ty}: {x} {y} {w} {h}");
                    assert_eq!(m.hover(&at(size, x + w / 2.0, y + h / 2.0)), Some((tx, ty)));
                }
            }
            for (x, y) in [(-1.0, 50.0), (50.0, -1.0), (50.0, size[1] + 1.0), (size[0] + 1.0, 50.0)] {
                assert_eq!(m.hover(&at(size, x, y)), None, "{cols}x{rows}: beside the map");
            }
            assert!(TileMap::new(&sc, 4096, &at([size[0], 5.0], 0.0, 0.0)).cell > 0.0, "no room for words: small, not upside down");
        }
    }

    #[test]
    fn a_quick_hand_passes_every_tile_on_its_way() {
        let sc = TileScene::parse("........\n........\n........\n........\n", "l", &TileSet { tiles: &[(b'.', "empty")], glyphs: b"", edge_x: None, edge_y: None }).unwrap();
        // (a tile is 10 units, the map begins at 0, 14)
        for (what, from, to, tiles) in [
            ("nobody says where it was", None, (35.0, 20.0), vec![(3, 0)]),
            ("it stands still", Some([35.0, 20.0]), (35.0, 20.0), vec![(3, 0)]),
            ("to the left", Some([35.0, 20.0]), (4.0, 21.0), vec![(3, 0), (2, 0), (1, 0), (0, 0)]),
            ("askew", Some([5.0, 19.0]), (35.0, 39.0), vec![(0, 0), (1, 0), (1, 1), (2, 1), (2, 2), (3, 2)]),
            ("off the map", Some([75.0, 25.0]), (95.0, 25.0), vec![(7, 1)]),
            ("on beside it", Some([95.0, 25.0]), (95.0, 50.0), vec![]),
            ("in again elsewhere", Some([95.0, 50.0]), (65.0, 50.0), vec![(7, 3), (6, 3)]),
        ] {
            let mut t = at([80.0, 54.0], to.0, to.1);
            t.from = from.map(|[x, y]| (x, y));
            assert_eq!(TileMap::new(&sc, 100, &t).passed(&t), tiles, "{what}");
        }
        let t = Tool::from_json(&json!({"size": [80, 54], "input": {"mouse": {"x": 15, "y": 20, "from": [5, 20.5]}}}));
        assert_eq!((t.from, TileMap::new(&sc, 100, &t).passed(&t)), (Some((5.0, 20.5)), vec![(0, 0), (1, 0)]), "as the window tells it");
    }

    #[test]
    fn tiles_of_a_colour_are_drawn_together_and_the_nearest_thing_is_found() {
        let sc = TileScene::parse("..##\n#..#\n", "l", &TileSet { tiles: &[(b'.', "empty"), (b'#', "solid")], glyphs: b"", edge_x: None, edge_y: None }).unwrap();
        let t = at([40.0, 34.0], 31.0, 15.0); // (a tile is 10 units, the map begins at 0, 14)
        let m = TileMap::new(&sc, 100, &t);
        let mut c = Canvas::new(t.size);
        m.tiles(&sc, &mut c, |k| if k == b'#' { "#111111" } else { "#222222" });
        let ops = c.into_ops();
        assert_eq!(ops.len(), 2, "one for each colour: {ops:?}");
        assert_eq!(ops[0]["n"], json!([0.0, 14.0, 20.0, 10.0, 10.0, 24.0, 20.0, 10.0]), "{}", ops[0]);
        assert_eq!(ops[1]["n"], json!([20.0, 14.0, 20.0, 10.0, 0.0, 24.0, 10.0, 10.0, 30.0, 24.0, 10.0, 10.0]), "{}", ops[1]);
        assert_eq!(m.hover(&t), Some((3, 0)));
        let things = [(7, (0, 0, 50, 50)), (9, (300, 100, 50, 50)), (4, (100, 0, 50, 50))];
        assert_eq!(m.nearest(&t, things.into_iter()), Some(9));
        assert_eq!(m.nearest(&t, std::iter::empty()), None);
    }

    #[test]
    fn what_is_being_painted_is_seen_before_it_is_in_the_level() {
        let sc = TileScene::parse("....\n....\n", "l", &TileSet { tiles: &[(b'.', "empty"), (b'#', "solid")], glyphs: b"c", edge_x: None, edge_y: None }).unwrap();
        let t = Tool::from_json(&json!({"name": "map", "size": [40, 34], "pending": [Tool::tile((1, 0), '#'), Tool::shift((0, 0), (1, 1))]}));
        assert_eq!(t.stroke().collect::<Vec<_>>(), [((1, 0), '#')]);
        let mut c = Canvas::new(t.size);
        TileMap::new(&sc, 100, &t).tiles(&sc, &mut c, |k| if k == b'#' { "#111111" } else { "#222222" });
        let ops = c.into_ops();
        assert_eq!(ops.len(), 3, "the map, the cell and its frame: {ops:?}");
        assert_eq!([&ops[1]["x"], &ops[1]["y"]], [&json!(10.0), &json!(14.0)], "{}", ops[1]);
    }

    #[test]
    fn what_is_on_top_is_chosen_wherever_the_mouse_is_on_it() {
        let sc = TileScene::parse("....\n....\n", "l", &TileSet { tiles: &[(b'.', "empty")], glyphs: b"", edge_x: None, edge_y: None }).unwrap();
        // a door as large as its tile, on it a coin, a hat of the same middle, and a grain too small to be seen
        let (door, coin, hat, grain) = ((1, (4096, 0, 4096, 4096)), (2, (5120, 1024, 2048, 2048)), (3, (5120, 1536, 2048, 1024)), (4, (12000, 4000, 1, 1)));
        for wide in [51.3, 97.3, 320.0, 419.7] { // (a middle is seldom a round number of units)
            let size = [wide, 14.0 + wide / 2.0];
            let k = wide / 4.0 / 4096.0;
            let of = |x: f64, y: f64, things: &[(i64, Box4)]| {
                let t = at(size, x * k, 14.0 + y * k);
                TileMap::new(&sc, 4096, &t).nearest(&t, things.iter().copied())
            };
            for n in 0..64 {
                let (x, y) = (4096.0 + 64.0 * (n as f64 + 0.5), 64.0 * ((n * 37 % 64) as f64 + 0.5));
                let on = |b: Box4| x > b.0 as f64 && x < (b.0 + b.2) as f64 && y > b.1 as f64 && y < (b.1 + b.3) as f64;
                let top = [hat, coin, door].into_iter().find(|t| on(t.1)).unwrap().0;
                assert_eq!(of(x, y, &[door, coin, hat, grain]), Some(top), "{wide}: {x} {y}");
                let top = if on(coin.1) { 2 } else { 1 };
                assert_eq!(of(x, y, &[grain, door, hat, coin]), Some(top), "{wide}: {x} {y}, the coin over the hat");
            }
            // beside them all: the nearest; the grain by what is drawn of it
            assert_eq!((of(9000.0, 2000.0, &[door, coin, grain]), of(12000.0 + 1.4 / k, 4000.0, &[door, grain])), (Some(1), Some(4)));
            let near = (5, ((12000.0 + 2.4 / k) as i64, 0, 4096, 8192));
            assert_eq!(of(12000.0 + 1.4 / k, 4000.0, &[near, grain]), Some(4), "{wide}: the mouse is on it as it is seen, though the other one begins nearer to its true place");
            // (as the crow flies: 3 to the right and 3 down is farther than 4 to the right)
            let (askew, beside) = ((6, ((8000.0 + 3.0 / k) as i64, (4000.0 + 3.0 / k) as i64, 4096, 4096)), (7, ((8000.0 - 4.0 / k) as i64 - 4096, 0, 4096, 8192)));
            assert_eq!([of(8000.0, 4000.0, &[askew, beside]), of(8000.0, 4000.0, &[beside, askew])], [Some(7); 2]);
            // too small to be seen: as small as may be, around its middle
            let mut c = Canvas::new(size);
            TileMap::new(&sc, 4096, &at(size, 0.0, 0.0)).thing(&mut c, grain.1, "#ffffff", false);
            let o = &c.into_ops()[0];
            let [x, y, w, h] = ["x", "y", "w", "h"].map(|n| o[n].as_f64().unwrap());
            assert_eq!([w, h], [3.0, 3.0]);
            assert!((x + 1.5 - 12000.5 * k).abs() < 1e-6 && (y + 1.5 - 14.0 - 4000.5 * k).abs() < 1e-6, "{wide}: {x} {y}");
        }
    }
}
