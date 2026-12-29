//! The maker's own commands (`Game::DEV_COMMANDS`) and the map that sends them: what the "지도" tab
//! of the developer tools is made of (games/delve/look.json, tools.tabs). For trying things out
//! while the game is made, not part of the play: the bug hunt leaves them out and an exported game
//! refuses them. They change only what the state holds already, so a play without them is as it was.

use super::*;
use dive_core::{Canvas, TileMap, Tool};

pub const COMMANDS: &[&str] = &["dev_heal", "dev_place", "dev_move", "dev_remove"];
/// What the maker places, by the names of the kinds.
const TO_PLACE: &[Kind] = &[Kind::Slime, Kind::Gem, Kind::Key, Kind::Heart];

/// The commands as `describe` lists them.
pub fn declared() -> Vec<Value> {
    let kinds: Vec<&str> = TO_PLACE.iter().map(|k| k.name()).collect();
    vec![
        json!({"type": "dev_heal", "fields": [], "doc": "developer tools: the player's hp is full again"}),
        json!({"type": "dev_place", "fields": [["kind", {"enum": kinds}], ["tx", "int"], ["ty", "int"]],
               "doc": "developer tools: a new slime or item in that empty tile"}),
        json!({"type": "dev_move", "fields": [["id", "int"], ["tx", "int"], ["ty", "int"]],
               "doc": "developer tools: the player, a slime or an item (by its id) is put into that empty tile, standing still"}),
        json!({"type": "dev_remove", "fields": [["id", "int"]], "doc": "developer tools: the slime, item or door of that id is gone"}),
    ]
}

/// Where a thing of this size stands in a tile, as a level puts it there (`populate`).
fn body_in((w, h): (i64, i64), tx: i64, ty: i64) -> Body {
    Body::at(tx * TILE + fdiv(TILE - w, 2), ty * TILE + fdiv(TILE - h, 2), w, h)
}

fn new_size(kind: Kind) -> (i64, i64) {
    if kind == Kind::Slime { (S_W, S_H) } else { (ITEM, ITEM) }
}

/// Is there room for it in the tile `cmd` names? `id`: the thing itself, when it is moved.
fn room(w: &W, cmd: &Value, kind: Kind, size: (i64, i64), id: Option<i64>) -> Result<(), String> {
    let (Some(tx), Some(ty)) = (cmd["tx"].as_i64(), cmd["ty"].as_i64()) else {
        return Err(format!("{}: tx and ty must be whole numbers (a tile of the level)", cmd["type"].as_str().unwrap_or("")));
    };
    let (cols, rows) = (w.scene.width(), w.scene.height());
    if !(0..cols).contains(&tx) || !(0..rows).contains(&ty) {
        return Err(format!("tile {tx}, {ty} is outside the level (0..{}, 0..{})", cols - 1, rows - 1));
    }
    let b = body_in(size, tx, ty);
    let (x0, x1, y0, y1) = (fdiv(b.x, TILE), fdiv(b.x + b.w - 1, TILE), fdiv(b.y, TILE), fdiv(b.y + b.h - 1, TILE));
    if let Some((x, y)) = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).find(|&(x, y)| w.scene.tile(x, y) != b'.') {
        return Err(format!("tile {x}, {y} is not empty"));
    }
    // (two of a kind in one place look like one; nothing gets out of a closed door)
    let taken = |e: &&Ent| (e.kind == kind || e.kind == Kind::Door) && e.alive && Some(e.id) != id && overlap(e.b.rect(), b.rect());
    match w.ents.iter().flatten().find(taken) {
        Some(e) => Err(format!("{} {} is there already", e.kind.name(), e.id)),
        None => Ok(()),
    }
}

/// The living thing a command names by "id", if it is of a kind the command takes.
fn named<'a>(w: &'a W, cmd: &Value, more: Kind) -> Result<&'a Ent, String> {
    let t = cmd["type"].as_str().unwrap_or("");
    let id = cmd["id"].as_i64().ok_or_else(|| format!("{t}: id must be a whole number (an entity's)"))?;
    let e = w.get(id).ok_or_else(|| format!("{t}: there is no entity {id}"))?;
    if !TO_PLACE.contains(&e.kind) && e.kind != more {
        let all = TO_PLACE.iter().chain([&more]).map(|k| k.name()).collect::<Vec<_>>().join(", ");
        return Err(format!("{t}: entity {id} is a {}, not one of: {all}", e.kind.name()));
    }
    if !e.alive {
        return Err(format!("{t}: {} {id} is not alive now", e.kind.name()));
    }
    Ok(e)
}

fn kind_to_place(cmd: &Value) -> Option<Kind> {
    TO_PLACE.iter().copied().find(|k| cmd["kind"] == k.name())
}

/// One of COMMANDS (`Delve::validate`).
pub fn validate(w: &W, cmd: &Value) -> Result<(), String> {
    match cmd["type"].as_str() {
        Some("dev_heal") if pr(w).alive => Ok(()),
        Some("dev_heal") => Err("dev_heal: the player is down and comes back by itself".into()),
        Some("dev_place") => {
            let kind = kind_to_place(cmd).ok_or_else(|| {
                let all = TO_PLACE.iter().map(|k| format!("'{}'", k.name())).collect::<Vec<_>>().join(", ");
                format!("dev_place.kind {} is not one of {all}", cmd["kind"])
            })?;
            room(w, cmd, kind, new_size(kind), None)
        }
        Some("dev_move") => {
            let e = named(w, cmd, Kind::Player)?;
            room(w, cmd, e.kind, (e.b.w, e.b.h), Some(e.id))
        }
        Some("dev_remove") => named(w, cmd, Kind::Door).map(|_| ()),
        _ => Err(format!("{} is no command of the developer tools", cmd["type"])),
    }
}

pub fn command(w: &mut W, cmd: &Value) {
    let i = |k: &str| cmd[k].as_i64().unwrap_or(0);
    match cmd["type"].as_str() {
        Some("dev_heal") => {
            let p = pm(w);
            p.hp = p.hp.max(MAX_HP); // (a level may give more)
        }
        Some("dev_place") => {
            if let Some(kind) = kind_to_place(cmd) {
                w.spawn(|id| Ent::new(id, kind, body_in(new_size(kind), i("tx"), i("ty"))));
            }
        }
        Some("dev_move") => {
            if let Some(e) = w.get_mut(i("id")) {
                e.b = body_in((e.b.w, e.b.h), i("tx"), i("ty"));
                e.knock = 0;
                (e.safe_x, e.safe_y) = (e.b.x, e.b.y); // (out of a pit the player comes back here)
            }
        }
        Some("dev_remove") => w.despawn(i("id")),
        _ => {}
    }
}

// ------------------------------------------------------------------ the map
/// What a left click on this tile sends. With the tab's switch "move" on, the chosen entity goes
/// there (none chosen, or one that died since: the player); else a new thing of the tab's "kind" is
/// placed.
fn click(w: &W, t: &Tool, (tx, ty): (i64, i64)) -> Value {
    if t.on("move") {
        let who = t.selected.filter(|id| w.get(*id).is_none_or(|e| e.alive)).unwrap_or(w.g.pid);
        return json!({"type": "dev_move", "id": who, "tx": tx, "ty": ty});
    }
    let kind = TO_PLACE.iter().find(|k| k.name() == t.text("kind")).unwrap_or(&TO_PLACE[0]);
    json!({"type": "dev_place", "kind": kind.name(), "tx": tx, "ty": ty})
}

/// What the map shows, the one on top last: what stays in its place covers nothing, an item is seen
/// on a slime, and the player is always seen.
fn things(w: &W) -> Vec<&Ent> {
    let mut all: Vec<&Ent> = w.ents.iter().flatten().filter(|e| e.alive).collect();
    all.sort_by_key(|e| match e.kind {
        Kind::Exit | Kind::Door => 0,
        Kind::Slime => 1,
        Kind::Key | Kind::Gem | Kind::Heart => 2,
        Kind::Player => 3,
    });
    all
}

/// The whole level small, whatever the game's camera shows; the chosen entity has a frame, and over
/// the map is said what a click would do where the mouse is.
pub fn draw(w: &W, t: &Tool, c: &mut Canvas) {
    if t.name != "map" {
        return;
    }
    let m = TileMap::new(&w.scene, TILE, t);
    c.rect(0.0, 0.0, t.size[0], t.size[1], "#0b0f1c");
    m.tiles(&w.scene, c, |tile| match tile {
        b'#' => "#4a5070",
        b'o' => "#000000",
        _ => "#1c2236",
    });
    for e in things(w) {
        let colour = match e.kind {
            Kind::Player => "#5aaaff",
            Kind::Slime => "#64c85a",
            Kind::Door => "#a0703c",
            Kind::Key => "#fad23c",
            Kind::Gem => "#46d2e6",
            Kind::Heart => "#f05a78",
            Kind::Exit => "#ffffff",
        };
        m.thing(c, e.b.rect(), colour, t.selected == Some(e.id));
    }
    let Some(at) = m.hover(t) else { return };
    let cmd = click(w, t, at);
    let one = cmd["id"].as_i64().and_then(|id| w.get(id));
    // (the hint is for the person at the tool: in the language the window speaks)
    let (ko, t) = (dive_core::lang::korean(), dive_core::lang::t);
    let what = match (one, cmd["kind"].as_str()) {
        (Some(e), _) if ko => format!("{} {} 옮기기", e.kind.name(), e.id),
        (Some(e), _) => format!("move {} {}", e.kind.name(), e.id),
        (_, Some(kind)) if ko => format!("{kind} 놓기"),
        (_, Some(kind)) => format!("place {kind}"),
        _ => t("고른 것 옮기기", "move the selected one").to_string(),
    };
    let (told, colour) = match validate(w, &cmd) {
        Ok(()) => (format!("{}: {what}", t("클릭", "Click")), "#ffffff"),
        Err(_) if one.is_some_and(|e| !TO_PLACE.contains(&e.kind) && e.kind != Kind::Player) => (format!("{what}: {}", t("옮길 수 없는 것입니다", "this cannot be moved")), "#ff7a7a"),
        Err(_) if cmd["type"] == "dev_move" && one.is_none_or(|e| !e.alive) => (format!("{what}: {}", t("지금은 안 됩니다", "not now")), "#ff7a7a"),
        Err(_) => (format!("{what}: {}", t("여기에는 안 됩니다", "not here")), "#ff7a7a"),
    };
    m.mark(c, at, colour);
    m.words(c, &format!("{} {}, {} · {told}", t("칸", "Cell"), at.0, at.1), "#c8d0e8");
}

/// A click on the map does what `draw` says there; a right click chooses the thing the mouse is on,
/// or the nearest.
pub fn input(w: &W, t: &Tool) -> Vec<Value> {
    let Some(p) = t.input.mouse.filter(|_| t.name == "map") else { return Vec::new() };
    let m = TileMap::new(&w.scene, TILE, t);
    let Some(at) = m.hover(t) else { return Vec::new() };
    if p.left.pressed {
        return vec![click(w, t, at)];
    }
    if p.right.pressed {
        return m.nearest(t, things(w).iter().map(|e| (e.id, e.b.rect()))).map(Tool::select).into_iter().collect();
    }
    Vec::new()
}
