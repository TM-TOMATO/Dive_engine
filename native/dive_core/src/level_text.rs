//! A tile level's file with cells changed by hand (`Tool::tile`, `Tool::shift`): only what was
//! asked for changes. The header, the line ends and the blank lines around the map stay as whoever
//! wrote them left them. (The header is written anew only when one of its "props" goes along or goes.)

use crate::scene::{header_lines, unmarked};
use serde_json::{json, Value};

/// `text` with `edits` made in it, in their order. `scene`: the same level as `SceneData::describe`
/// tells it (its "rows" say how wide the map is and what an empty tile is written as).
/// An edit is {"tool": "tile", "at": [x, y], "to": "#"} or {"tool": "shift", "from": [x, y], "to": [x, y]}.
pub fn edit(text: &str, scene: &Value, edits: &[Value]) -> Result<String, String> {
    if scene["format"] != "tiles" {
        return Err("this level has no tiles: give the whole text with Tool::level".into());
    }
    let shown: Vec<Vec<char>> = scene["rows"].as_array().into_iter().flatten().map(|r| r.as_str().unwrap_or("").chars().collect()).collect();
    // (the mark that some editors put before a text is no part of it, and every line keeps the end it has)
    let body = unmarked(text);
    let (mut lines, mut ends): (Vec<String>, Vec<&str>) =
        body.split('\n').map(|l| l.split_at(l.trim_end_matches('\r').len())).map(|(l, end)| (l.to_string(), end)).unzip();
    let head = header_lines(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    let first = head.map_or(0, |n| n + 1);
    // (the map's first line is the first that is not blank, as TileScene::parse has it. In a game that
    // has the space for a tile a line of spaces is a row, not a blank line: `shown` has some then)
    let wide = shown.first().map_or(0, Vec::len);
    let space = shown.iter().flatten().any(|c| *c == ' ');
    let blank = |l: &str| l.is_empty() || (!space && l.trim().is_empty());
    let top = (first..lines.len()).find(|&n| !blank(&lines[n])).ok_or("empty level")?;
    let mut map: Vec<Vec<char>> = Vec::new();
    for (y, row) in shown.iter().enumerate() {
        // what is written, and where the line is shorter than the map the empty tiles that it stands for
        let line = lines.get(top + y).ok_or("the level's file is not the one that is played")?;
        let line: Vec<char> = if blank(line) { Vec::new() } else { line.chars().collect() };
        map.push((0..wide).map(|x| line.get(x).or(row.get(x)).copied().unwrap_or('.')).collect());
    }
    let empty = empty_of(scene)?;
    let cell = |v: &Value, what: &str| -> Result<(usize, usize), String> {
        let (x, y) = (v[0].as_i64(), v[1].as_i64());
        match (x, y) {
            (Some(x), Some(y)) if x >= 0 && y >= 0 && (x as usize) < wide && (y as usize) < shown.len() => Ok((x as usize, y as usize)),
            _ => Err(format!("{what} {v} is not a tile of the level (0..{}, 0..{})", wide.saturating_sub(1), shown.len().saturating_sub(1))),
        }
    };
    let mut touched = std::collections::BTreeSet::new();
    // what single things have of their own (the header's "props") goes with them
    let mut props: Vec<((usize, usize), Option<(usize, usize)>)> = Vec::new();
    for e in edits {
        match e["tool"].as_str() {
            Some("tile") => {
                let (x, y) = cell(&e["at"], "at")?;
                let mut to = e["to"].as_str().unwrap_or("").chars();
                let (Some(c), None) = (to.next(), to.next()) else { return Err(format!("to: one character of the map, not {}", e["to"])) };
                if map[y][x] != c {
                    map[y][x] = c;
                    touched.insert(y);
                    props.push(((x, y), None));
                }
            }
            Some("shift") => {
                let (from, to) = (cell(&e["from"], "from")?, cell(&e["to"], "to")?);
                if from == to {
                    continue;
                }
                let c = std::mem::replace(&mut map[from.1][from.0], empty);
                map[to.1][to.0] = c;
                touched.extend([from.1, to.1]);
                props.push((to, None));
                props.push((from, Some(to)));
            }
            _ => return Err(format!("not a change of a level: {e}")),
        }
    }
    for y in touched {
        lines[top + y] = map[y].iter().collect();
    }
    if let Some(n) = head {
        let was = lines[..n].join("\n");
        if let Some(now) = props_moved(&was, &props)? {
            let now: Vec<String> = now.split('\n').map(str::to_string).collect();
            let end = ends[0];
            ends.splice(..n, vec![end; now.len()]);
            lines.splice(..n, now);
        }
    }
    let lines: Vec<String> = lines.into_iter().zip(ends).map(|(l, end)| l + end).collect();
    Ok(text[..text.len() - body.len()].to_string() + &lines.join("\n"))
}

/// The character of the empty tile, as the level's scene has it.
fn empty_of(scene: &Value) -> Result<char, String> {
    scene["empty"].as_str().and_then(|s| s.chars().next()).ok_or_else(|| "the level does not say what an empty tile is".into())
}

/// The header with its "props" moved or taken out; None: nothing in it changes.
fn props_moved(head: &str, changes: &[((usize, usize), Option<(usize, usize)>)]) -> Result<Option<String>, String> {
    if head.trim().is_empty() {
        return Ok(None);
    }
    let mut meta: Value = serde_json::from_str(head).map_err(|e| format!("level header is not a JSON object: {e}"))?;
    let Some(list) = meta.get_mut("props").and_then(Value::as_array_mut) else { return Ok(None) };
    let mut changed = false;
    for (at, to) in changes {
        let here = json!([at.0, at.1]);
        let Some(n) = list.iter().position(|p| p["at"] == here) else { continue };
        changed = true;
        match to {
            Some(to) => list[n]["at"] = json!([to.0, to.1]),
            None => drop(list.remove(n)),
        }
    }
    Ok(changed.then(|| if head.trim().contains('\n') { serde_json::to_string_pretty(&meta) } else { serde_json::to_string(&meta) }.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{SceneData, TileScene, TileSet};

    fn scene(text: &str) -> Value {
        let set = TileSet { tiles: &[(b'.', "empty"), (b'#', "solid")], glyphs: b"Pc", edge_x: None, edge_y: None };
        TileScene::parse(text, "l", &set).unwrap().describe()
    }
    fn tile(x: i64, y: i64, to: char) -> Value {
        crate::Tool::tile((x, y), to)
    }
    fn done(text: &str, edits: &[Value]) -> String {
        let now = edit(text, &scene(text), edits).unwrap();
        scene(&now); // (it is still a level)
        now
    }

    #[test]
    fn only_the_cell_changes() {
        for (mark, ends) in [("", "\n"), ("", "\r\n"), ("\u{feff}", "\n"), ("\u{feff}", "\r\n")] {
            let text = mark.to_string() + &"{\"name\":  \"a\",\n \"x\": 1}\n---\n\n#####\n#P.c#\n#####\n\n".replace('\n', ends);
            assert_eq!(done(&text, &[tile(2, 1, 'c'), tile(0, 0, '.')]), text.replace("#####\r\n#P.c#", ".####\r\n#Pcc#").replace("#####\n#P.c#", ".####\n#Pcc#"));
            assert_eq!(done(&text, &[]), text);
            assert_eq!(done(&text, &[tile(1, 1, 'P')]), text);
        }
        assert_eq!(done("#P#", &[tile(0, 0, 'c')]), "cP#"); // (no header, no line end)
        assert_eq!(done("\u{feff}#P#", &[tile(0, 0, 'c')]), "\u{feff}cP#");
        // (a file joined of two: every line keeps the end it has)
        assert_eq!(done("{}\n---\n####\r\n#Pc#\n####\r\n", &[tile(1, 0, '.'), tile(2, 1, '.')]), "{}\n---\n#.##\r\n#P.#\n####\r\n");
    }

    #[test]
    fn a_line_shorter_than_the_map_is_filled_up_to_it() {
        for blank in ["", " ", "\t", " \t", "\u{a0}", "\u{3000}"] { // (a row that is blank is one of empty tiles)
            let text = format!("#####\nP\n{blank}\n#####");
            assert_eq!(done(&text, &[tile(3, 1, 'c'), tile(1, 2, '#')]), "#####\nP..c.\n.#...\n#####", "{blank:?}");
        }
    }

    #[test]
    fn a_line_of_spaces_is_a_row_where_the_space_is_a_tile() {
        let sets: [(&str, &[(u8, &str)]); 2] = [("the empty one", &[(b' ', "empty"), (b'#', "solid")]), ("another one", &[(b'.', "empty"), (b' ', "solid"), (b'#', "solid")])];
        for (what, tiles) in sets {
            let text = "\n  \n####\n\nP\n";
            let set = TileSet { tiles, glyphs: b"P", edge_x: None, edge_y: None };
            let now = edit(text, &TileScene::parse(text, "l", &set).unwrap().describe(), &[tile(1, 1, ' ')]);
            assert_eq!(now.as_deref(), Ok("\n  \n# ##\n\nP\n"), "{what}");
        }
    }

    #[test]
    fn a_thing_takes_what_is_its_own_along() {
        let text = "{\"props\": [{\"at\": [1, 0], \"hp\": 9}, {\"at\": [3, 0], \"hp\": 2}], \"b\": 1, \"a\": 2}\n---\nPc.c.\n";
        let head = |t: &str| serde_json::from_str::<Value>(t.split("\n---").next().unwrap()).unwrap();
        let now = done(text, &[crate::Tool::shift((1, 0), (2, 0))]);
        assert!(now.ends_with("\n---\nP.cc.\n"), "{now}");
        assert_eq!(head(&now)["props"], json!([{"at": [2, 0], "hp": 9}, {"at": [3, 0], "hp": 2}]));
        // onto another: that one is gone with what it had
        assert_eq!(head(&done(text, &[crate::Tool::shift((1, 0), (3, 0))]))["props"], json!([{"at": [3, 0], "hp": 9}]));
        // taken away
        assert_eq!(head(&done(text, &[tile(1, 0, '.')]))["props"], json!([{"at": [3, 0], "hp": 2}]));
        // the header that is written anew has the mark and the line ends of the one before
        let text = "\u{feff}{\r\n\"props\": [{\"at\": [1, 0], \"hp\": 9}]}\r\n---\nPc..\n";
        let head = serde_json::to_string_pretty(&json!({"props": [{"at": [2, 0], "hp": 9}]})).unwrap().replace('\n', "\r\n");
        assert_eq!(done(text, &[crate::Tool::shift((1, 0), (2, 0))]), format!("\u{feff}{head}\r\n---\nP.c.\n"));
    }

    #[test]
    fn what_is_no_change_of_a_level_is_said() {
        let text = "#P.\n";
        let no = |e: Value| edit(text, &scene(text), &[e]).unwrap_err();
        assert!(no(tile(3, 0, '#')).contains("not a tile of the level (0..2, 0..0)"));
        assert!(no(tile(0, -1, '#')).contains("not a tile"));
        assert!(no(json!({"tool": "tile", "at": [0, 0], "to": "ab"})).contains("one character"));
        assert!(no(json!({"tool": "paint"})).contains("not a change"));
        assert!(edit("{}", &json!({"format": "json"}), &[]).unwrap_err().contains("Tool::level"));
    }
}
