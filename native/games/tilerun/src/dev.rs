//! The maker's own commands (`Game::DEV_COMMANDS`) and the map that sends them: what the "지도" tab
//! of the developer tools is made of (games/tilerun/look.json, tools.tabs). For trying things out
//! while the game is made, not part of the play: the bug hunt leaves them out and an exported game
//! refuses them. They change only what the state holds already, so a play without them is as it was.

use super::*;
use dive_core::{Canvas, TileMap, Tool};

pub const COMMANDS: &[&str] = &["dev_heal", "dev_place", "dev_move", "dev_remove"];
/// What dev_move takes.
const TO_MOVE: &[Kind] = &[Kind::Player, Kind::Walker, Kind::Coin];
/// How the reason begins when a walker would stand on nothing ...
const NO_FLOOR: &str = "no floor under";
/// ... and how it ends when another one is on its way down to that place.
const COMES: &str = "still falls and may come down there";

/// The commands as `describe` lists them.
pub fn declared() -> Vec<Value> {
    vec![
        json!({"type": "dev_heal", "fields": [], "doc": "developer tools: the player's hp is full again"}),
        json!({"type": "dev_place", "fields": [["kind", {"enum": ["walker", "coin"]}], ["tx", "int"], ["ty", "int"]],
               "doc": "developer tools: a new walker or coin in that empty tile (a walker: one with floor under it)"}),
        json!({"type": "dev_move", "fields": [["id", "int"], ["tx", "int"], ["ty", "int"]],
               "doc": "developer tools: the player, a walker or a coin (by its id) is put into that empty tile, standing still (a walker: into one with floor under it)"}),
        json!({"type": "dev_remove", "fields": [["id", "int"]], "doc": "developer tools: the walker or coin of that id is gone"}),
    ]
}

/// Where a thing of this size stands in a tile, as a level puts it there (`populate`).
fn body_in(kind: Kind, (w, h): (i64, i64), tx: i64, ty: i64) -> Body {
    let y = if kind == Kind::Coin { fdiv(TILE - h, 2) } else { TILE - h };
    Body::at(tx * TILE + fdiv(TILE - w, 2), ty * TILE + y, w, h)
}

fn new_size(kind: Kind) -> (i64, i64) {
    if kind == Kind::Coin { (COIN_SIZE, COIN_SIZE) } else { (W_W, W_H) }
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
    let b = body_in(kind, size, tx, ty).rect();
    if let Some((x, y)) = cells(b).find(|&(x, y)| w.scene.tile(x, y) != b'.') {
        return Err(format!("tile {x}, {y} is not empty"));
    }
    // (two coins in one place look like one, and two walkers hold each other there for good)
    let others = || w.ents.iter().flatten().filter(|e| e.kind == kind && e.alive && Some(e.id) != id);
    if let Some(e) = others().find(|e| overlap(e.b.rect(), b)) {
        return Err(format!("{} {} is there already", kind.name(), e.id));
    }
    // (... or it falls past the lowest row, and is alive and on its way down for ever)
    if kind == Kind::Walker && !on_floor(w, b) {
        return Err(format!("{NO_FLOOR} tile {tx}, {ty}: a walker would fall"));
    }
    if let Some(e) = others().find(|e| kind == Kind::Walker && overlap(way_down(w, e, b.1), b)) {
        return Err(format!("walker {} {COMES}", e.id));
    }
    Ok(())
}

fn floor(w: &W, (tx, ty): (i64, i64)) -> bool {
    matches!(w.scene.tile(tx, ty), b'#' | b'=')
}

/// Is there a tile to stand on right under this box?
fn on_floor(w: &W, (x, y, w_, h): (i64, i64, i64, i64)) -> bool {
    cells((x, y + h, w_, 1)).any(|t| floor(w, t))
}

/// Where a walker may meet one that is put on a floor `low`: where it is, and when it still falls (one of
/// the level's own that hung in the air) all it may pass until its feet are down there. It walks on
/// while it falls, and so does the other one, towards it at worst.
fn way_down(w: &W, e: &Ent, low: i64) -> (i64, i64, i64, i64) {
    let (x, y, w_, h) = e.b.rect();
    let (mut foot, mut vy, mut aside) = (y + h, e.b.vy, 0);
    if on_floor(w, (x, y, w_, h)) {
        return (x, y, w_, h);
    }
    while foot < low {
        let edge = (fdiv(foot - 1, TILE) + 1) * TILE; // (the next tiles' tops: it falls less than a tile a tick)
        vy = (vy + GRAVITY).min(MAX_FALL);
        (foot, aside) = (foot + vy, aside + WALKER_SPEED);
        if edge <= foot && cells((x - aside, edge, w_ + 2 * aside, 1)).all(|t| floor(w, t)) {
            foot = edge; // (a floor above, wherever it has come to: it stays there)
            break;
        }
    }
    let foot = if foot < low { foot } else { foot.max(low + 1) };
    (x - 2 * aside, y, w_ + 4 * aside, foot - y)
}

/// The living thing a command names by "id", if it is of a kind the command takes.
fn named<'a>(w: &'a W, cmd: &Value, kinds: &[Kind]) -> Result<&'a Ent, String> {
    let t = cmd["type"].as_str().unwrap_or("");
    let id = cmd["id"].as_i64().ok_or_else(|| format!("{t}: id must be a whole number (an entity's)"))?;
    let e = w.get(id).ok_or_else(|| format!("{t}: there is no entity {id}"))?;
    if !kinds.contains(&e.kind) {
        let all = kinds.iter().map(|k| k.name()).collect::<Vec<_>>().join(", ");
        return Err(format!("{t}: entity {id} is a {}, not one of: {all}", e.kind.name()));
    }
    if !e.alive {
        return Err(format!("{t}: {} {id} is not alive now", e.kind.name()));
    }
    Ok(e)
}

fn kind_to_place(cmd: &Value) -> Option<Kind> {
    match cmd["kind"].as_str() {
        Some("walker") => Some(Kind::Walker),
        Some("coin") => Some(Kind::Coin),
        _ => None,
    }
}

/// One of COMMANDS (`Tilerun::validate`).
pub fn validate(w: &W, cmd: &Value) -> Result<(), String> {
    match cmd["type"].as_str() {
        Some("dev_heal") if pr(w).alive => Ok(()),
        Some("dev_heal") => Err("dev_heal: the player is down and comes back by itself".into()),
        Some("dev_place") => {
            let kind = kind_to_place(cmd).ok_or_else(|| format!("dev_place.kind {} is not one of 'walker', 'coin'", cmd["kind"]))?;
            room(w, cmd, kind, new_size(kind), None)
        }
        Some("dev_move") => {
            let e = named(w, cmd, TO_MOVE)?;
            room(w, cmd, e.kind, (e.b.w, e.b.h), Some(e.id))
        }
        Some("dev_remove") => named(w, cmd, &[Kind::Walker, Kind::Coin]).map(|_| ()),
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
                w.spawn(|id| Ent::new(id, kind, body_in(kind, new_size(kind), i("tx"), i("ty"))));
            }
        }
        Some("dev_move") => {
            if let Some(e) = w.get_mut(i("id")) {
                e.b = body_in(e.kind, (e.b.w, e.b.h), i("tx"), i("ty"));
                (e.riding, e.coyote, e.jump_buf) = (0, 0, 0);
            }
        }
        Some("dev_remove") => w.despawn(i("id")),
        _ => {}
    }
}

// ------------------------------------------------------------------ the map
/// What a left click on this tile sends. With the tab's switch "move" on, the chosen entity goes
/// there (none chosen, or one that died since: the player); else a new thing of the tab's "kind" is
/// placed. A walker goes to the floor below that tile.
fn click(w: &W, t: &Tool, (tx, ty): (i64, i64)) -> Value {
    let who = t.selected.filter(|id| w.get(*id).is_none_or(|e| e.alive)).unwrap_or(w.g.pid);
    let to = |ty: i64| match t.on("move") {
        true => json!({"type": "dev_move", "id": who, "tx": tx, "ty": ty}),
        false => json!({"type": "dev_place", "kind": if t.text("kind") == "coin" { "coin" } else { "walker" }, "tx": tx, "ty": ty}),
    };
    let falls = |cmd: &Value| validate(w, cmd).is_err_and(|e| e.starts_with(NO_FLOOR));
    (ty..w.scene.height()).map(to).find(|cmd| !falls(cmd)).unwrap_or_else(|| to(ty))
}

/// What the map shows, the one on top last: what stays in its place covers nothing, a coin is seen
/// on a walker, and the player is always seen.
fn things(w: &W) -> Vec<&Ent> {
    let mut all: Vec<&Ent> = w.ents.iter().flatten().filter(|e| e.alive).collect();
    all.sort_by_key(|e| match e.kind {
        Kind::Platform | Kind::Checkpoint | Kind::Goal => 0,
        Kind::Walker => 1,
        Kind::Coin => 2,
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
        b'#' => "#6b5a48",
        b'=' => "#b98a4e",
        b'^' => "#a03434",
        _ => "#18203a",
    });
    for e in things(w) {
        let colour = match e.kind {
            Kind::Player => "#5aaaff",
            Kind::Walker => "#e65a50",
            Kind::Platform => "#aa8250",
            Kind::Coin => "#fad23c",
            Kind::Checkpoint => "#5ac878",
            Kind::Goal => "#ffffff",
        };
        m.thing(c, e.b.rect(), colour, t.selected == Some(e.id));
    }
    let Some(at) = m.hover(t) else { return };
    let cmd = click(w, t, at);
    let at = (at.0, cmd["ty"].as_i64().unwrap_or(at.1)); // (where it goes)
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
        Err(e) => {
            let why = match one {
                Some(one) if !TO_MOVE.contains(&one.kind) => t("옮길 수 없는 것입니다", "this cannot be moved"),
                one if cmd["type"] == "dev_move" && one.is_none_or(|e| !e.alive) => t("지금은 안 됩니다", "not now"),
                _ if e.starts_with(NO_FLOOR) => t("아래에 바닥이 없습니다", "no floor below"),
                _ if e.ends_with(COMES) => t("떨어지고 있는 walker가 내려올 자리입니다", "a falling walker will come down here"),
                _ => t("여기에는 안 됩니다", "not here"),
            };
            (format!("{what}: {why}"), "#ff7a7a")
        }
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
