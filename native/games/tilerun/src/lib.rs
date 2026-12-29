//! Tilerun (2D platformer) on dive_core. Same
//! results as the Python version (games/tilerun/game.py).
//!
//! Tick order: movers (platforms) -> intent (player) -> ai (walkers) -> physics -> interactions
//! -> hazards -> timers.

mod dev;

use dive_core::{fdiv, overlap, sign, Body, Carrier, Entity, Game, Globals, TilePhysics, TileScene, TileSet, World};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

// ------------------------------------------------------------------ numbers (consts.py)
pub const SUB: i64 = 256; // 1 px = 256 sub
pub const TILE: i64 = 16 * SUB;
// player
pub const P_W: i64 = 12 * SUB;
pub const P_H: i64 = 14 * SUB;
pub const GRAVITY: i64 = 64;
pub const MAX_FALL: i64 = 1536;
pub const RUN_ACC: i64 = 48;
pub const RUN_MAX: i64 = 384;
pub const FRICTION: i64 = 64;
pub const JUMP_V: i64 = -1280;
pub const JUMP_CUT: i64 = -512;
pub const COYOTE: i64 = 6;
pub const JUMP_BUFFER: i64 = 6;
pub const MAX_HP: i64 = 3;
pub const INVULN: i64 = 90;
pub const STOMP_BOUNCE: i64 = -768;
pub const KNOCK_VX: i64 = 256;
pub const KNOCK_VY: i64 = -512;
pub const RESPAWN_DELAY: i64 = 60;
// walker
pub const W_W: i64 = 16 * SUB;
pub const W_H: i64 = 16 * SUB;
pub const WALKER_SPEED: i64 = 128;
pub const WALKER_MAX_PAUSE: i64 = 30;
// moving platform
pub const PLAT_W: i64 = 32 * SUB;
pub const PLAT_H: i64 = 8 * SUB;
pub const PLAT_DEFAULT_SPEED: i64 = 64;
// pickups / triggers
pub const COIN_SIZE: i64 = 8 * SUB;
// spike hitbox inside its tile
pub const SPIKE_X0: i64 = 2 * SUB;
pub const SPIKE_X1: i64 = 14 * SUB;
pub const SPIKE_Y0: i64 = 8 * SUB;

const TILES: &[(u8, &str)] = &[(b'.', "empty"), (b'#', "solid"), (b'=', "oneway"), (b'^', "spikes")];
const GLYPHS: &[u8] = b"PWMCKG";

fn phys() -> &'static TilePhysics {
    static P: OnceLock<TilePhysics> = OnceLock::new();
    P.get_or_init(|| TilePhysics::new(TILE, GRAVITY, MAX_FALL, b"#", b"="))
}

#[inline]
fn clamp(v: i64, lo: i64, hi: i64) -> i64 {
    if v < lo { lo } else if v > hi { hi } else { v }
}

// ------------------------------------------------------------------ entities
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Player,
    Walker,
    Platform,
    Coin,
    Checkpoint,
    Goal,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Player => "player",
            Kind::Walker => "walker",
            Kind::Platform => "platform",
            Kind::Coin => "coin",
            Kind::Checkpoint => "checkpoint",
            Kind::Goal => "goal",
        }
    }
    /// Moved by physics (tag "dynamic").
    pub fn dynamic(self) -> bool {
        matches!(self, Kind::Player | Kind::Walker)
    }
}

/// One struct for every kind; each kind outputs only its own fields (see write_fields).
#[derive(Clone, Debug)]
pub struct Ent {
    pub id: i64,
    pub kind: Kind,
    pub alive: bool,
    pub b: Body,
    // rider
    pub riding: i64,
    // player
    pub hp: i64,
    pub invuln: i64,
    pub coyote: i64,
    pub jump_buf: i64,
    pub facing: i64,
    pub score: i64,
    pub deaths: i64,
    pub respawn_timer: i64,
    pub spawn_x: i64,
    pub spawn_y: i64,
    pub checkpoint: i64,
    // walker
    pub dir: i64,
    pub pause: i64,
    // platform (mover)
    pub ax: i64,
    pub ay: i64,
    pub bx: i64,
    pub by: i64,
    pub speed: i64,
    pub toward_b: bool,
    pub dx: i64,
    pub dy: i64,
}

impl Ent {
    fn new(id: i64, kind: Kind, b: Body) -> Ent {
        Ent {
            id, kind, alive: true, b, riding: 0,
            hp: MAX_HP, invuln: 0, coyote: 0, jump_buf: 0, facing: 1, score: 0, deaths: 0,
            respawn_timer: 0, spawn_x: 0, spawn_y: 0, checkpoint: 0,
            dir: -1, pause: 0,
            ax: 0, ay: 0, bx: 0, by: 0, speed: 64, toward_b: true, dx: 0, dy: 0,
        }
    }
}

impl Entity for Ent {
    fn id(&self) -> i64 {
        self.id
    }
    fn kind(&self) -> &'static str {
        self.kind.name()
    }
    fn alive(&self) -> bool {
        self.alive
    }
    fn write_fields(&self, m: &mut Map<String, Value>) {
        let b = &self.b;
        let mut put = |k: &str, v: Value| {
            m.insert(k.into(), v);
        };
        for (k, v) in [("x", b.x), ("y", b.y), ("w", b.w), ("h", b.h), ("vx", b.vx), ("vy", b.vy),
                       ("prev_x", b.prev_x), ("prev_y", b.prev_y)] {
            put(k, json!(v));
        }
        match self.kind {
            Kind::Player => {
                put("grounded", json!(b.grounded));
                for (k, v) in [("riding", self.riding), ("hp", self.hp), ("invuln", self.invuln),
                               ("coyote", self.coyote), ("jump_buf", self.jump_buf), ("facing", self.facing),
                               ("score", self.score), ("deaths", self.deaths), ("respawn_timer", self.respawn_timer),
                               ("spawn_x", self.spawn_x), ("spawn_y", self.spawn_y), ("checkpoint", self.checkpoint)] {
                    put(k, json!(v));
                }
            }
            Kind::Walker => {
                put("grounded", json!(b.grounded));
                put("dir", json!(self.dir));
                put("pause", json!(self.pause));
            }
            Kind::Platform => {
                for (k, v) in [("ax", self.ax), ("ay", self.ay), ("bx", self.bx), ("by", self.by),
                               ("speed", self.speed), ("dx", self.dx), ("dy", self.dy)] {
                    put(k, json!(v));
                }
                put("toward_b", json!(self.toward_b));
            }
            _ => {}
        }
    }

    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let i = |k: &str| m.get(k).and_then(|v| v.as_i64()).ok_or_else(|| format!("entity field {k:?} missing"));
        let f = |k: &str| m.get(k).and_then(|v| v.as_bool()).ok_or_else(|| format!("entity field {k:?} missing"));
        let kind = match m.get("kind").and_then(|v| v.as_str()) {
            Some("player") => Kind::Player,
            Some("walker") => Kind::Walker,
            Some("platform") => Kind::Platform,
            Some("coin") => Kind::Coin,
            Some("checkpoint") => Kind::Checkpoint,
            Some("goal") => Kind::Goal,
            k => return Err(format!("unknown entity kind {k:?}")),
        };
        let mut b = Body::at(i("x")?, i("y")?, i("w")?, i("h")?);
        (b.vx, b.vy, b.prev_x, b.prev_y) = (i("vx")?, i("vy")?, i("prev_x")?, i("prev_y")?);
        let mut e = Ent::new(i("id")?, kind, b);
        e.alive = f("alive")?;
        match kind {
            Kind::Player => {
                e.b.grounded = f("grounded")?;
                (e.riding, e.hp, e.invuln, e.coyote, e.jump_buf, e.facing) =
                    (i("riding")?, i("hp")?, i("invuln")?, i("coyote")?, i("jump_buf")?, i("facing")?);
                (e.score, e.deaths, e.respawn_timer) = (i("score")?, i("deaths")?, i("respawn_timer")?);
                (e.spawn_x, e.spawn_y, e.checkpoint) = (i("spawn_x")?, i("spawn_y")?, i("checkpoint")?);
            }
            Kind::Walker => {
                e.b.grounded = f("grounded")?;
                (e.dir, e.pause) = (i("dir")?, i("pause")?);
            }
            Kind::Platform => {
                (e.ax, e.ay, e.bx, e.by, e.speed, e.dx, e.dy) =
                    (i("ax")?, i("ay")?, i("bx")?, i("by")?, i("speed")?, i("dx")?, i("dy")?);
                e.toward_b = f("toward_b")?;
            }
            _ => {}
        }
        Ok(e)
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub mv: i64,
    pub jump: bool,
    pub completed: bool,
    /// Id of the player entity (not part of the snapshot).
    pub pid: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("input".into(), json!({"move": self.mv, "jump": self.jump}));
        m.insert("completed".into(), json!(self.completed));
    }

    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        if let Some(inp) = m.get("input") {
            self.mv = inp["move"].as_i64().ok_or("input.move")?;
            self.jump = inp["jump"].as_bool().ok_or("input.jump")?;
        }
        if let Some(c) = m.get("completed") {
            self.completed = c.as_bool().ok_or("completed")?;
        }
        Ok(())
    }
}

pub type W = World<Ent, G>;

#[inline]
fn pm(w: &mut W) -> &mut Ent {
    let pid = w.g.pid;
    w.get_mut(pid).expect("player")
}

#[inline]
fn pr(w: &W) -> &Ent {
    w.get(w.g.pid).expect("player")
}

// ------------------------------------------------------------------ game
pub struct Tilerun;

fn meta_list<'a>(sc: &'a TileScene, key: &str) -> Vec<&'a Map<String, Value>> {
    sc.meta.get(key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_object()).collect()).unwrap_or_default()
}

impl Game for Tilerun {
    type E = Ent;
    type G = G;
    type Scene = TileScene;
    const NAME: &'static str = "tilerun";

    fn scene(level_text: &str, name: &str) -> Result<TileScene, String> {
        let sc = TileScene::parse(level_text, name, &TileSet { tiles: TILES, glyphs: GLYPHS, edge_x: None, edge_y: None })?;
        if sc.spawns.iter().filter(|s| s.0 == b'P').count() != 1 {
            return Err("level needs exactly one P".into());
        }
        Ok(sc)
    }

    fn new_globals() -> G {
        G::default()
    }

    fn populate(w: &mut W) -> Result<(), String> {
        let spawns = w.scene.spawns.clone();
        let walkers: Vec<Map<String, Value>> = meta_list(&w.scene, "walkers").into_iter().cloned().collect();
        let platforms: Vec<Map<String, Value>> = meta_list(&w.scene, "platforms").into_iter().cloned().collect();
        let (mut wi, mut pi) = (0usize, 0usize);
        let empty = Map::new();
        // prefab order: player (0) first, then everything else; reading order within. Walkers and
        // platforms take the scene header's "walkers" / "platforms" entries in reading order.
        for first in [true, false] {
            for &(g, tx, ty) in &spawns {
                if (g == b'P') != first {
                    continue;
                }
                let (x, y) = (tx * TILE, ty * TILE);
                let mut e = match g {
                    b'P' => {
                        let (px, py) = (x + fdiv(TILE - P_W, 2), y + TILE - P_H);
                        let mut e = Ent::new(0, Kind::Player, Body::at(px, py, P_W, P_H));
                        (e.spawn_x, e.spawn_y) = (px, py);
                        e
                    }
                    b'W' => {
                        let m = walkers.get(wi).unwrap_or(&empty);
                        wi += 1;
                        let mut e = Ent::new(0, Kind::Walker, Body::at(x, y, W_W, W_H));
                        e.dir = m.get("dir").and_then(|v| v.as_i64()).unwrap_or(-1);
                        e
                    }
                    b'M' => {
                        let m = platforms.get(pi).unwrap_or(&empty);
                        pi += 1;
                        let to = m.get("to").and_then(|v| v.as_array());
                        let (bx, by) = match to {
                            Some(a) if a.len() == 2 => (a[0].as_i64().unwrap_or(tx), a[1].as_i64().unwrap_or(ty)),
                            _ => (tx, ty),
                        };
                        let mut e = Ent::new(0, Kind::Platform, Body::at(x, y, PLAT_W, PLAT_H));
                        (e.ax, e.ay, e.bx, e.by) = (x, y, bx * TILE, by * TILE);
                        e.speed = m.get("speed").and_then(|v| v.as_i64()).unwrap_or(PLAT_DEFAULT_SPEED);
                        e
                    }
                    b'C' => {
                        let off = fdiv(TILE - COIN_SIZE, 2);
                        Ent::new(0, Kind::Coin, Body::at(x + off, y + off, COIN_SIZE, COIN_SIZE))
                    }
                    b'K' => Ent::new(0, Kind::Checkpoint, Body::at(x, y, TILE, TILE)),
                    _ => Ent::new(0, Kind::Goal, Body::at(x, y, TILE, TILE)),
                };
                w.spawn_at(tx, ty, |id| {
                    e.id = id;
                    e
                });
            }
        }
        Ok(())
    }

    fn after_load(w: &mut W) {
        w.g.pid = w.ids_where(|e| e.kind == Kind::Player).first().copied().unwrap_or(0);
    }

    fn describe() -> Value {
        let f = |k: Kind| Self::fields_of(&Ent::new(0, k, Body::at(0, 0, 0, 0)));
        let vel = json!({"scale": SUB, "fields": ["vx", "vy"]});
        let mut d = json!({
            "config": {
                "tile": TILE, "gravity": GRAVITY, "max_fall": MAX_FALL,
                "tiles": TILES.iter().map(|&(c, k)| json!([(c as char).to_string(), k])).collect::<Vec<_>>(),
                "about": "Headless deterministic 2D platformer core. Positions are integer sub-pixels \
                          (256 per px, 4096 per tile); 60 ticks = 1 s.",
                "units": "sub-pixels: 256/px, 4096/tile",
                "inspect_units": "positions/velocities in sub-pixels (256 per px, 4096 per tile)",
                "legend": "#=solid ==one-way ^=spike @=self W=walker C=coin M=platform K=checkpoint G=goal",
                "trace_fields": ["x", "y", "vx", "vy", "grounded"],
            },
            "commands": [
                {"type": "move", "fields": [["dir", {"enum": [-1, 0, 1]}]], "doc": "held until changed"},
                {"type": "jump", "fields": [["pressed", "bool"]], "doc": "press, then release to cut the jump"},
            ],
            "prefabs": [
                {"kind": "player", "glyph": "P", "map_char": "@", "tags": ["controllable", "dynamic"],
                 "fields": f(Kind::Player),
                 "brief": [["vel", vel], ["grounded", "grounded"], ["hp", "hp"], ["score", "score"],
                           ["riding?", "riding"], ["invuln?", "invuln"]]},
                {"kind": "walker", "glyph": "W", "map_char": "W", "tags": ["dynamic", "enemy"],
                 "fields": f(Kind::Walker), "brief": [["dir", "dir"], ["paused?", "pause"]]},
                {"kind": "platform", "glyph": "M", "map_char": "M", "tags": ["carrier"], "fields": f(Kind::Platform),
                 "brief": [["vel", {"scale": SUB, "fields": ["dx", "dy"]}]]},
                {"kind": "coin", "glyph": "C", "map_char": "C", "tags": [], "fields": f(Kind::Coin), "brief": []},
                {"kind": "checkpoint", "glyph": "K", "map_char": "K", "tags": [], "fields": f(Kind::Checkpoint), "brief": []},
                {"kind": "goal", "glyph": "G", "map_char": "G", "tags": [], "fields": f(Kind::Goal), "brief": []},
            ],
            "globals": Self::globals_json(),
        });
        d["commands"].as_array_mut().expect("commands").extend(dev::declared());
        d
    }

    // the maker's own commands and their map in the developer tools (src/dev.rs)
    const DEV_COMMANDS: &'static [&'static str] = dev::COMMANDS;

    fn tool_draw(w: &W, t: &dive_core::Tool, c: &mut dive_core::Canvas) {
        dev::draw(w, t, c);
    }

    fn tool_input(w: &W, t: &dive_core::Tool) -> Vec<Value> {
        dev::input(w, t)
    }

    /// What a level or a save must hold for these rules to go on. Not the game's balance: a level
    /// may give a thing of its own more hp or a longer pause (header "props").
    fn check_state(w: &W) -> Result<(), String> {
        use dive_core::{either_way, within, FAR, MANY_TIMES};
        let players = w.ents.iter().flatten().filter(|e| e.kind == Kind::Player).count();
        if players != 1 {
            return Err(format!("there must be one player, not {players}"));
        }
        within("input.move", w.g.mv, -1, 1)?;
        for e in w.ents.iter().flatten() {
            let check = || -> Result<(), String> {
                for (what, v) in [("x", e.b.x), ("y", e.b.y), ("prev_x", e.b.prev_x), ("prev_y", e.b.prev_y)] {
                    within(what, v, -FAR, FAR)?;
                }
                within("w", e.b.w, 1, 16 * TILE)?;
                within("h", e.b.h, 1, 16 * TILE)?;
                // (at most one tile a tick: what the physics needs)
                within("vx", e.b.vx, -TILE, TILE)?;
                within("vy", e.b.vy, -TILE, TILE)?;
                match e.kind {
                    Kind::Player => {
                        either_way("facing", e.facing)?;
                        for (what, v) in [("hp", e.hp), ("invuln", e.invuln), ("coyote", e.coyote), ("jump_buf", e.jump_buf),
                                          ("respawn_timer", e.respawn_timer), ("score", e.score), ("deaths", e.deaths)] {
                            within(what, v, 0, MANY_TIMES)?;
                        }
                        within("spawn_x", e.spawn_x, -FAR, FAR)?;
                        within("spawn_y", e.spawn_y, -FAR, FAR)?;
                    }
                    Kind::Walker => {
                        either_way("dir", e.dir)?;
                        within("pause", e.pause, 0, MANY_TIMES)?;
                    }
                    Kind::Platform => {
                        within("speed", e.speed, 0, TILE)?;
                        for (what, v) in [("ax", e.ax), ("ay", e.ay), ("bx", e.bx), ("by", e.by)] {
                            within(what, v, -FAR, FAR)?;
                        }
                    }
                    _ => {}
                }
                Ok(())
            };
            check().map_err(|m| format!("{} {}: {m}", e.kind.name(), e.id))?;
        }
        Ok(())
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        let pid = w.g.pid;
        match cmd.get("entity") {
            None => {}
            Some(e) if e.as_i64() == Some(pid) && w.get(pid).is_some() => {}
            Some(e) => return Err(format!("entity {e} is not controllable; controllable entity ids: {pid}")),
        }
        match cmd["type"].as_str() {
            Some(t) if dev::COMMANDS.contains(&t) => dev::validate(w, cmd),
            Some("move") => match cmd.get("dir") {
                Some(v) if v.is_i64() && (-1..=1).contains(&v.as_i64().unwrap()) => Ok(()),
                _ => Err("move.dir must be -1, 0 or 1".into()),
            },
            Some("jump") => match cmd.get("pressed") {
                Some(Value::Bool(_)) => Ok(()),
                _ => Err("jump.pressed must be true or false".into()),
            },
            _ => Err(format!("unknown command type {}; expected 'move' or 'jump'", cmd["type"])),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some(t) if dev::COMMANDS.contains(&t) => dev::command(w, cmd),
            Some("move") => w.g.mv = cmd["dir"].as_i64().unwrap_or(0),
            Some("jump") => {
                let pressed = cmd["pressed"].as_bool().unwrap_or(false);
                if pressed && !w.g.jump {
                    pm(w).jump_buf = JUMP_BUFFER;
                }
                w.g.jump = pressed;
            }
            _ => {}
        }
    }

    fn systems(w: &mut W) {
        movers(w);
        player_intent(w);
        walker_ai(w);
        physics(w);
        interactions(w);
        hazards(w);
        timers(w);
    }
}

// ------------------------------------------------------------------ systems
/// Platforms shuttle between a and b (dive/modules/movers.py).
fn movers(w: &mut W) {
    for p in w.ents.iter_mut().flatten() {
        if p.kind != Kind::Platform {
            continue;
        }
        let (tx, ty) = if p.toward_b { (p.bx, p.by) } else { (p.ax, p.ay) };
        let dx = clamp(tx - p.b.x, -p.speed, p.speed);
        let dy = clamp(ty - p.b.y, -p.speed, p.speed);
        p.b.prev_x = p.b.x;
        p.b.prev_y = p.b.y;
        p.b.x += dx;
        p.b.y += dy;
        p.dx = dx;
        p.dy = dy;
        p.b.vx = sign(tx - p.b.prev_x) * p.speed;
        p.b.vy = sign(ty - p.b.prev_y) * p.speed;
        if p.b.x == tx && p.b.y == ty {
            p.toward_b = !p.toward_b;
        }
    }
}

fn player_intent(w: &mut W) {
    let (mv, jump) = (w.g.mv, w.g.jump);
    let p = pm(w);
    if !p.alive {
        return;
    }
    if mv != 0 {
        p.b.vx = clamp(p.b.vx + mv * RUN_ACC, -RUN_MAX, RUN_MAX);
        p.facing = mv;
    } else if p.b.vx > 0 {
        p.b.vx = (p.b.vx - FRICTION).max(0);
    } else if p.b.vx < 0 {
        p.b.vx = (p.b.vx + FRICTION).min(0);
    }
    let mut jumped = None;
    if p.jump_buf > 0 && (p.b.grounded || p.coyote > 0) {
        p.b.vy = JUMP_V;
        p.jump_buf = 0;
        p.coyote = 0;
        p.b.grounded = false;
        p.riding = 0;
        jumped = Some(p.id);
    }
    if !jump && p.b.vy < JUMP_CUT {
        p.b.vy = JUMP_CUT;
    }
    if let Some(id) = jumped {
        w.emit("jumped", id, || json!({}));
    }
}

/// Would a walker stepping on from here hit a wall or walk off a ledge?
fn walker_blocked(ph: &TilePhysics, sc: &TileScene, a: &Ent) -> bool {
    let nx = a.b.x + a.dir * WALKER_SPEED;
    if ph.solid_hits(sc, nx, a.b.y, a.b.w, a.b.h).is_some() {
        return true;
    }
    if !a.b.grounded {
        return false;
    }
    let foot_x = if a.dir > 0 { nx + a.b.w - 1 } else { nx };
    let below = sc.tile(fdiv(foot_x, TILE), fdiv(a.b.y + a.b.h, TILE));
    below != b'#' && below != b'='
}

/// Tile cells a box (x, y, w, h) covers.
fn cells(r: (i64, i64, i64, i64)) -> impl Iterator<Item = (i64, i64)> {
    let (x0, x1, y0, y1) = (fdiv(r.0, TILE), fdiv(r.0 + r.2 - 1, TILE), fdiv(r.1, TILE), fdiv(r.1 + r.3 - 1, TILE));
    (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (x, y)))
}

/// Horizontal step other walkers should assume for `a` this tick (no RNG draw).
fn walker_step(ph: &TilePhysics, sc: &TileScene, a: &Ent, bumped: bool) -> i64 {
    if a.pause > 0 || bumped {
        return 0;
    }
    if walker_blocked(ph, sc, a) {
        // it will pause (no step) or turn and step back: assume the step back
        return -a.dir * WALKER_SPEED;
    }
    a.dir * WALKER_SPEED
}

fn walker_ai(w: &mut W) {
    let ph = phys();
    let ids = w.ids_where(|e| e.kind == Kind::Walker && e.alive);
    // walker-vs-walker: predict every walker's step from start-of-step state and turn each one
    // whose step would overlap another's predicted spot (so two walkers meeting head-on both
    // turn). A turned walker stays put this tick, which can block the one behind it, so repeat
    // until nothing changes.
    let mut bump = vec![false; ids.len()];
    loop {
        let spot: Vec<(i64, i64, i64, i64)> = ids
            .iter()
            .zip(&bump)
            .map(|(&i, &bp)| {
                let a = w.get(i).unwrap();
                (a.b.x + walker_step(ph, &w.scene, a, bp), a.b.y, a.b.w, a.b.h)
            })
            .collect();
        // "overlaps any other spot" through a grid of tile cells: same answer as comparing every
        // pair, without the n^2 cost when there are thousands of walkers
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (k, r) in spot.iter().enumerate() {
            for c in cells(*r) {
                grid.entry(c).or_default().push(k);
            }
        }
        let mut new = Vec::new();
        for (k, &i) in ids.iter().enumerate() {
            if spot[k].0 != w.get(i).unwrap().b.x
                && cells(spot[k]).any(|c| grid[&c].iter().any(|&j| j != k && overlap(spot[k], spot[j])))
            {
                new.push(k);
            }
        }
        if new.is_empty() {
            break;
        }
        for k in new {
            bump[k] = true;
        }
    }
    let at: Vec<usize> = ids.iter().map(|&i| w.slot(i).unwrap()).collect();
    let World { scene, rng, ents, .. } = w;
    for (k, &i) in at.iter().enumerate() {
        let a = ents[i].as_mut().unwrap();
        if bump[k] {
            a.dir = -a.dir;
            a.b.vx = 0;
            continue;
        }
        if a.pause > 0 {
            a.b.vx = 0;
            a.pause -= 1;
            if a.pause == 0 {
                a.dir = -a.dir;
            }
            continue;
        }
        if walker_blocked(ph, scene, a) {
            let pause = rng.below(WALKER_MAX_PAUSE + 1);
            if pause == 0 {
                a.dir = -a.dir;
            } else {
                a.pause = pause;
                a.b.vx = 0;
                continue;
            }
        }
        a.b.vx = a.dir * WALKER_SPEED;
    }
}

/// physics_tile2d.physics: every dynamic body in id order; the player rides platforms.
fn physics(w: &mut W) {
    let ph = phys();
    // carriers (platforms) do not move during physics: their state is read from here
    let carriers: Vec<Carrier> = w
        .ents
        .iter()
        .flatten()
        .filter(|e| e.kind == Kind::Platform)
        .map(|e| Carrier { id: e.id, x: e.b.x, y: e.b.y, w: e.b.w, prev_y: e.b.prev_y, dx: e.dx, dy: e.dy })
        .collect();
    let mut landed = Vec::new();
    {
        let World { scene, ents, .. } = &mut *w;
        for e in ents.iter_mut().flatten() {
            if !e.kind.dynamic() || !e.alive {
                continue;
            }
            if e.kind == Kind::Player {
                if let Some(on) = ph.step_rider(scene, &mut e.b, &mut e.riding, &carriers) {
                    landed.push((e.id, on));
                }
            } else {
                ph.step_body(scene, &mut e.b);
            }
        }
    }
    // only the player rides, so its event is the only one
    for (id, on) in landed {
        w.emit("landed", id, || json!({"on": if on == 0 { json!("tile") } else { json!(on) }}));
    }
}

fn interactions(w: &mut W) {
    let pid = w.g.pid;
    if !pr(w).alive {
        return;
    }
    let mut remove = Vec::new();
    for i in w.ids_where(|_| true) {
        if i == pid {
            continue;
        }
        let (k, eid, ok) = {
            let e = w.get(i).unwrap();
            (e.kind, e.id, e.alive && overlap(pr(w).b.rect(), e.b.rect()))
        };
        if !ok {
            continue;
        }
        match k {
            Kind::Walker => {
                player_vs_walker(w, i);
                if !pr(w).alive {
                    break;
                }
            }
            Kind::Coin => {
                pm(w).score += 1;
                w.get_mut(i).unwrap().alive = false;
                remove.push(i);
                w.emit("coin_collected", pid, || json!({"coin_id": eid}));
            }
            Kind::Checkpoint if pr(w).checkpoint != eid => {
                let (ex, ey) = {
                    let e = w.get(i).unwrap();
                    (e.b.x, e.b.y)
                };
                let p = pm(w);
                p.checkpoint = eid;
                p.spawn_x = ex + fdiv(TILE - P_W, 2);
                p.spawn_y = ey + TILE - P_H;
                w.emit("checkpoint_reached", pid, || json!({"checkpoint_id": eid}));
            }
            Kind::Goal if !w.g.completed => {
                w.g.completed = true;
                w.emit("level_complete", pid, || json!({}));
            }
            _ => {}
        }
    }
    for i in remove {
        w.despawn(i);
    }
}

fn player_vs_walker(w: &mut W, wi: i64) {
    let (eb, eid) = {
        let e = w.get(wi).unwrap();
        (e.b, e.id)
    };
    let pid = w.g.pid;
    let p = pr(w);
    if p.b.vy > 0 && p.b.prev_y + p.b.h <= eb.prev_y {
        let e = w.get_mut(wi).unwrap();
        e.alive = false;
        e.b.vx = 0;
        let p = pm(w);
        p.b.vy = STOMP_BOUNCE;
        p.b.grounded = false;
        p.riding = 0;
        w.emit("enemy_stomped", pid, || json!({"enemy_id": eid}));
        return;
    }
    if p.invuln > 0 {
        return;
    }
    let p = pm(w);
    p.hp -= 1;
    p.invuln = INVULN;
    let mut away = sign((p.b.x + fdiv(p.b.w, 2)) - (eb.x + fdiv(eb.w, 2)));
    if away == 0 {
        away = -p.facing;
    }
    p.b.vx = away * KNOCK_VX;
    p.b.vy = KNOCK_VY;
    p.b.grounded = false;
    p.riding = 0;
    let hp = p.hp;
    w.emit("player_damaged", pid, || json!({"by": eid, "hp": hp}));
    if hp <= 0 {
        kill(w, "enemy");
    }
}

fn touching_spike(sc: &TileScene, b: &Body) -> bool {
    for ty in fdiv(b.y, TILE)..=fdiv(b.y + b.h - 1, TILE) {
        for tx in fdiv(b.x, TILE)..=fdiv(b.x + b.w - 1, TILE) {
            if sc.tile(tx, ty) != b'^' {
                continue;
            }
            let bx = (tx * TILE + SPIKE_X0, ty * TILE + SPIKE_Y0, SPIKE_X1 - SPIKE_X0, TILE - SPIKE_Y0);
            if overlap(b.rect(), bx) {
                return true;
            }
        }
    }
    false
}

fn hazards(w: &mut W) {
    let p = pr(w);
    if p.alive {
        if touching_spike(&w.scene, &p.b) {
            kill(w, "spike");
        } else if p.b.y >= w.scene.height() * TILE {
            kill(w, "fell_out");
        }
    } else if p.respawn_timer == 0 {
        let p = pm(w);
        p.alive = true;
        p.b.x = p.spawn_x;
        p.b.y = p.spawn_y;
        p.b.prev_x = p.b.x;
        p.b.prev_y = p.b.y;
        p.b.vx = 0;
        p.b.vy = 0;
        p.hp = MAX_HP;
        p.invuln = 0;
        p.coyote = 0;
        p.jump_buf = 0;
        let (id, cp) = (p.id, p.checkpoint);
        w.emit("respawned", id, || json!({"checkpoint_id": cp}));
    }
}

fn kill(w: &mut W, cause: &'static str) {
    let p = pm(w);
    p.alive = false;
    p.b.vx = 0;
    p.b.vy = 0;
    p.b.grounded = false;
    p.riding = 0;
    p.deaths += 1;
    p.respawn_timer = RESPAWN_DELAY;
    let id = p.id;
    w.emit("player_died", id, || json!({"cause": cause}));
}

fn timers(w: &mut W) {
    let p = pm(w);
    if p.alive {
        if p.invuln > 0 {
            p.invuln -= 1;
        }
        p.coyote = if p.b.grounded { COYOTE } else { (p.coyote - 1).max(0) };
        if p.jump_buf > 0 {
            p.jump_buf -= 1;
        }
    } else if p.respawn_timer > 0 {
        p.respawn_timer -= 1;
    }
}
