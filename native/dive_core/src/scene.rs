//! Tile scenes, parsed exactly like dive/modules/tilemap2d.py: an optional JSON header, a line
//! `---`, then the grid (1 character = 1 tile). Entity glyphs become spawns over the empty tile.
//! Blank lines above and below the grid are not part of it; one between its rows is a row of empty tiles.
//! A level is called what its file is: a "name" in the header may be that of the level it was copied from.

use serde_json::{Map, Value};

/// What a game's tiles are: `tiles` lists (char, kind) with kinds such as "empty", "solid",
/// "oneway", "hazard" (first "empty" and first "solid" give the defaults); `glyphs` are the
/// prefabs' spawn characters.
pub struct TileSet<'a> {
    pub tiles: &'a [(u8, &'a str)],
    pub glyphs: &'a [u8],
    pub edge_x: Option<u8>,
    pub edge_y: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct TileScene {
    pub name: String,
    pub meta: Map<String, Value>,
    pub rows: Vec<Vec<u8>>,
    pub spawns: Vec<(u8, i64, i64)>,
    pub edge_x: u8,
    pub edge_y: u8,
    /// what an empty tile is written as
    pub empty: u8,
}

/// How many lines the header has: up to the first line that is exactly `---`. None: no header, all of
/// it is the map (there is no such line, or what is above it is neither JSON nor blank: then it is a
/// row of the map like the others).
pub(crate) fn header_lines(lines: &[&str]) -> Option<usize> {
    let n = lines.iter().position(|l| l.trim_end() == "---")?;
    let first = lines[..n].iter().map(|l| l.trim_start()).find(|l| !l.is_empty());
    first.is_none_or(|l| l.starts_with('{')).then_some(n)
}

/// The text without the mark of its encoding (U+FEFF) that some editors on Windows put before it, where
/// nobody sees it.
pub(crate) fn unmarked(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

impl TileScene {
    pub fn parse(text: &str, name: &str, set: &TileSet) -> Result<TileScene, String> {
        Ok(TileScene { name: name.to_string(), ..TileScene::read(text, name, set)? })
    }

    fn read(text: &str, name: &str, set: &TileSet) -> Result<TileScene, String> {
        let empty = set.tiles.iter().find(|t| t.1 == "empty").map(|t| t.0).ok_or("no empty tile")?;
        let solid = set.tiles.iter().find(|t| t.1 == "solid").map(|t| t.0).unwrap_or(b'#');
        let all: Vec<&str> = unmarked(text).split('\n').map(|l| l.trim_end_matches('\r')).collect();
        let mut meta = Map::new();
        let head = header_lines(&all);
        if let Some(n) = head {
            let head = all[..n].join("\n");
            if !head.trim().is_empty() {
                match serde_json::from_str::<Value>(&head) {
                    Ok(Value::Object(m)) => meta = m,
                    Ok(_) => return Err("level header is not a JSON object".into()),
                    Err(e) => return Err(format!("level header is not a JSON object: {e}")),
                }
            }
        }
        // (spaces are a row of the map only where the space is one of its characters)
        let space = set.glyphs.contains(&b' ') || set.tiles.iter().any(|t| t.0 == b' ');
        let blank = |l: &&str| l.is_empty() || (!space && l.trim().is_empty());
        let grid = &all[head.map_or(0, |n| n + 1)..];
        let (Some(top), Some(bottom)) = (grid.iter().position(|l| !blank(l)), grid.iter().rposition(|l| !blank(l))) else {
            return Err("empty level".into());
        };
        let lines: Vec<&str> = grid[top..=bottom].iter().map(|l| if blank(l) { "" } else { l }).collect();
        let width = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        let mut rows = Vec::with_capacity(lines.len());
        let mut spawns = Vec::new();
        for (ty, ln) in lines.iter().enumerate() {
            let mut out = Vec::with_capacity(width);
            for (tx, ch) in ln.chars().enumerate() {
                let b = if ch.is_ascii() { ch as u8 } else { 0 };
                if b != 0 && set.glyphs.contains(&b) {
                    spawns.push((b, tx as i64, ty as i64));
                    out.push(empty);
                } else if b != 0 && set.tiles.iter().any(|t| t.0 == b) {
                    out.push(b);
                } else {
                    return Err(format!("unknown tile {:?} at {},{}", ch, tx, ty));
                }
            }
            out.resize(width, empty);
            rows.push(out);
        }
        let name = meta.get("name").and_then(|v| v.as_str()).unwrap_or(name).to_string();
        Ok(TileScene {
            name,
            meta,
            rows,
            spawns,
            edge_x: set.edge_x.unwrap_or(solid),
            edge_y: set.edge_y.unwrap_or(empty),
            empty,
        })
    }

    pub fn width(&self) -> i64 {
        self.rows.first().map_or(0, |r| r.len() as i64)
    }

    pub fn height(&self) -> i64 {
        self.rows.len() as i64
    }

    /// Tile at (tx, ty); left/right of the grid is edge_x, above/below edge_y (edge_x wins in
    /// the corners).
    #[inline]
    pub fn tile(&self, tx: i64, ty: i64) -> u8 {
        if ty >= 0 && (ty as usize) < self.rows.len() {
            let row = &self.rows[ty as usize];
            if tx >= 0 && (tx as usize) < row.len() {
                row[tx as usize]
            } else {
                self.edge_x
            }
        } else if tx < 0 || self.rows.is_empty() || tx >= self.width() {
            self.edge_x
        } else {
            self.edge_y
        }
    }
}

/// What every level format offers: its parsed form as JSON for the gateway (serve op "scene").
pub trait SceneData: Clone {
    fn describe(&self) -> Value;
    /// What single placed entities have of their own in this level: the cell and the fields
    /// (a tile level's header "props"). The world applies them once the level is populated.
    fn props(&self) -> Result<Vec<((i64, i64), Map<String, Value>)>, String> {
        Ok(Vec::new())
    }
}

impl SceneData for TileScene {
    fn describe(&self) -> Value {
        let ch = |c: u8| (c as char).to_string();
        serde_json::json!({
            "format": "tiles", "name": self.name, "meta": self.meta,
            "rows": self.rows.iter().map(|r| String::from_utf8_lossy(r).into_owned()).collect::<Vec<_>>(),
            "spawns": self.spawns.iter().map(|&(g, x, y)| serde_json::json!([ch(g), x, y])).collect::<Vec<_>>(),
            "edge_x": ch(self.edge_x), "edge_y": ch(self.edge_y), "empty": ch(self.empty),
        })
    }

    /// The header's "props": [{"at": [tx, ty], field: value, ...}].
    fn props(&self) -> Result<Vec<((i64, i64), Map<String, Value>)>, String> {
        let Some(list) = self.meta.get("props") else { return Ok(Vec::new()) };
        let list = list.as_array().ok_or("props: a list of {\"at\": [x, y], field: value}")?;
        let mut out: Vec<((i64, i64), Map<String, Value>)> = Vec::new();
        for p in list {
            let mut m = p.as_object().cloned().ok_or("props: each entry is an object")?;
            let at = match m.remove("at").as_ref().and_then(|a| a.as_array()).map(|a| a.iter().map(|v| v.as_i64()).collect::<Vec<_>>()).as_deref() {
                Some([Some(x), Some(y)]) => (*x, *y),
                _ => return Err("props: each entry needs \"at\": [x, y]".into()),
            };
            if out.iter().any(|o| o.0 == at) {
                return Err(format!("props: two entries at {},{}", at.0, at.1));
            }
            out.push((at, m));
        }
        Ok(out)
    }
}

/// A level written as one JSON object (games without a tile grid, e.g. 3D):
/// {"entities": [{"kind": ..., field: value, ...}, ...], other keys -> meta}. (A "name" in it is left
/// out: a level is called what its file is.)
/// The game checks kinds and fields when it spawns them (dive/modules/scene3d.py rules).
#[derive(Clone, Debug)]
pub struct JsonScene {
    pub name: String,
    pub entities: Vec<Map<String, Value>>,
    pub meta: Map<String, Value>,
}

impl JsonScene {
    pub fn parse(text: &str, name: &str) -> Result<JsonScene, String> {
        let d: Value = serde_json::from_str(unmarked(text)).map_err(|e| format!("scene is not valid JSON: {e}"))?;
        let d = d.as_object().ok_or("scene is not a JSON object")?;
        let mut entities = Vec::new();
        for (i, e) in d.get("entities").and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]).iter().enumerate() {
            entities.push(e.as_object().cloned().ok_or_else(|| format!("entity {i}: not an object"))?);
        }
        let meta = d.iter().filter(|(k, _)| *k != "name" && *k != "entities").map(|(k, v)| (k.clone(), v.clone())).collect();
        Ok(JsonScene { name: name.to_string(), entities, meta })
    }
}

impl SceneData for JsonScene {
    fn describe(&self) -> Value {
        serde_json::json!({"format": "json", "name": self.name, "entities": self.entities, "meta": self.meta})
    }
}
