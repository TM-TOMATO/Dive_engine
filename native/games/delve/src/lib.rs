//! Delve (top-down dungeon action) on dive_core. Rules as specified in
//! games/delve/docs/game_spec.md; same results as the Python version (games/delve/game.py).
//!
//! Tick order: intent (player) -> ai (slimes) -> physics (move, then doors) -> interactions
//! (sword, contact damage, items, exit) -> hazards (pits, death, respawn) -> timers.

mod dev;

use dive_core::{fdiv, overlap, sign, Body, Entity, Game, Globals, TilePhysics, TileScene, TileSet, World,
                within, FAR, MANY_TIMES};
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

// ------------------------------------------------------------------ numbers (spec section 4-8)
pub const SUB: i64 = 256; // 1 px = 256 sub
pub const TILE: i64 = 16 * SUB;
pub const P_W: i64 = 12 * SUB;
pub const P_H: i64 = 12 * SUB;
pub const SPEED: i64 = 320;
pub const DIAG: i64 = SPEED * 181 / 256;
pub const MAX_HP: i64 = 5;
pub const INVULN: i64 = 60;
pub const KNOCK: i64 = 512;
pub const KNOCK_TICKS: i64 = 8;
pub const RESPAWN_DELAY: i64 = 60;
pub const SWING_TICKS: i64 = 10;
pub const SWING_COOLDOWN: i64 = 20;
pub const REACH: i64 = 14 * SUB;
pub const SWORD_W: i64 = 16 * SUB;
pub const S_W: i64 = 14 * SUB;
pub const S_H: i64 = 14 * SUB;
pub const SLIME_HP: i64 = 2;
pub const SLIME_SPEED: i64 = 128;
pub const CHASE_RADIUS: i64 = 5 * TILE;
pub const WANDER_MIN: i64 = 30;
pub const WANDER_MAX: i64 = 90;
pub const STUN: i64 = 20;
pub const ITEM: i64 = 10 * SUB;
const DIRS: [(i64, i64); 5] = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)];

const TILES: &[(u8, &str)] = &[(b'.', "empty"), (b'#', "solid"), (b'o', "pit")];
const GLYPHS: &[u8] = b"PSDkghE";

fn phys() -> &'static TilePhysics {
    static P: OnceLock<TilePhysics> = OnceLock::new();
    P.get_or_init(|| TilePhysics::new(TILE, 0, 1 << 30, b"#", b""))
}

// ------------------------------------------------------------------ entities
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Player,
    Slime,
    Door,
    Key,
    Gem,
    Heart,
    Exit,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Player => "player",
            Kind::Slime => "slime",
            Kind::Door => "door",
            Kind::Key => "key",
            Kind::Gem => "gem",
            Kind::Heart => "heart",
            Kind::Exit => "exit",
        }
    }
    /// Moved by physics (tag "dynamic").
    pub fn dynamic(self) -> bool {
        matches!(self, Kind::Player | Kind::Slime)
    }
}

/// One struct for every kind; each kind outputs only its own fields (see write_fields).
#[derive(Clone, Debug)]
pub struct Ent {
    pub id: i64,
    pub kind: Kind,
    pub alive: bool,
    pub b: Body,
    // player
    pub hp: i64,
    pub invuln: i64,
    pub knock: i64,
    pub face_x: i64,
    pub face_y: i64,
    pub swing: i64,
    pub cooldown: i64,
    pub swing_id: i64,
    pub atk_buf: i64,
    pub gems: i64,
    pub keys: i64,
    pub deaths: i64,
    pub respawn_timer: i64,
    pub spawn_x: i64,
    pub spawn_y: i64,
    pub safe_x: i64,
    pub safe_y: i64,
    // slime
    pub stun: i64,
    pub hit_by: i64,
    pub chasing: bool,
    pub wx: i64,
    pub wy: i64,
    pub wander: i64,
    // door
    pub locked: bool,
}

impl Ent {
    fn new(id: i64, kind: Kind, b: Body) -> Ent {
        Ent {
            id, kind, alive: true, b,
            hp: if kind == Kind::Slime { SLIME_HP } else { MAX_HP }, invuln: 0, knock: 0,
            face_x: 0, face_y: 1, swing: 0, cooldown: 0, swing_id: 0, atk_buf: 0,
            gems: 0, keys: 0, deaths: 0,
            respawn_timer: 0, spawn_x: b.x, spawn_y: b.y, safe_x: b.x, safe_y: b.y,
            stun: 0, hit_by: 0, chasing: false, wx: 0, wy: 0, wander: 0,
            locked: true,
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
                for (k, v) in [("hp", self.hp), ("invuln", self.invuln), ("knock", self.knock),
                               ("face_x", self.face_x), ("face_y", self.face_y), ("swing", self.swing),
                               ("cooldown", self.cooldown), ("swing_id", self.swing_id), ("atk_buf", self.atk_buf),
                               ("gems", self.gems), ("keys", self.keys), ("deaths", self.deaths),
                               ("respawn_timer", self.respawn_timer), ("spawn_x", self.spawn_x),
                               ("spawn_y", self.spawn_y), ("safe_x", self.safe_x), ("safe_y", self.safe_y)] {
                    put(k, json!(v));
                }
            }
            Kind::Slime => {
                put("grounded", json!(b.grounded));
                put("chasing", json!(self.chasing));
                for (k, v) in [("hp", self.hp), ("stun", self.stun), ("hit_by", self.hit_by), ("wx", self.wx),
                               ("wy", self.wy), ("wander", self.wander)] {
                    put(k, json!(v));
                }
            }
            Kind::Door => put("locked", json!(self.locked)),
            _ => {}
        }
    }

    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let i = |k: &str| m.get(k).and_then(|v| v.as_i64()).ok_or_else(|| format!("entity field {k:?} missing"));
        let f = |k: &str| m.get(k).and_then(|v| v.as_bool()).ok_or_else(|| format!("entity field {k:?} missing"));
        let kind = match m.get("kind").and_then(|v| v.as_str()) {
            Some("player") => Kind::Player,
            Some("slime") => Kind::Slime,
            Some("door") => Kind::Door,
            Some("key") => Kind::Key,
            Some("gem") => Kind::Gem,
            Some("heart") => Kind::Heart,
            Some("exit") => Kind::Exit,
            k => return Err(format!("unknown entity kind {k:?}")),
        };
        let mut b = Body::at(i("x")?, i("y")?, i("w")?, i("h")?);
        (b.vx, b.vy, b.prev_x, b.prev_y) = (i("vx")?, i("vy")?, i("prev_x")?, i("prev_y")?);
        let mut e = Ent::new(i("id")?, kind, b);
        e.alive = f("alive")?;
        match kind {
            Kind::Player => {
                e.b.grounded = f("grounded")?;
                (e.hp, e.invuln, e.knock) = (i("hp")?, i("invuln")?, i("knock")?);
                (e.face_x, e.face_y, e.swing, e.cooldown) = (i("face_x")?, i("face_y")?, i("swing")?, i("cooldown")?);
                (e.swing_id, e.atk_buf, e.gems, e.keys, e.deaths) =
                    (i("swing_id")?, i("atk_buf")?, i("gems")?, i("keys")?, i("deaths")?);
                (e.respawn_timer, e.spawn_x, e.spawn_y, e.safe_x, e.safe_y) =
                    (i("respawn_timer")?, i("spawn_x")?, i("spawn_y")?, i("safe_x")?, i("safe_y")?);
            }
            Kind::Slime => {
                e.b.grounded = f("grounded")?;
                e.chasing = f("chasing")?;
                (e.hp, e.stun, e.hit_by, e.wx, e.wy, e.wander) =
                    (i("hp")?, i("stun")?, i("hit_by")?, i("wx")?, i("wy")?, i("wander")?);
            }
            Kind::Door => e.locked = f("locked")?,
            _ => {}
        }
        Ok(e)
    }
}

#[derive(Clone, Debug, Default)]
pub struct G {
    pub dx: i64,
    pub dy: i64,
    pub attack: bool,
    pub completed: bool,
    /// Id of the player entity (not part of the snapshot).
    pub pid: i64,
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("input".into(), json!({"dx": self.dx, "dy": self.dy, "attack": self.attack}));
        m.insert("completed".into(), json!(self.completed));
    }

    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        if let Some(inp) = m.get("input") {
            self.dx = inp["dx"].as_i64().ok_or("input.dx")?;
            self.dy = inp["dy"].as_i64().ok_or("input.dy")?;
            self.attack = inp["attack"].as_bool().ok_or("input.attack")?;
        }
        if let Some(c) = m.get("completed") {
            self.completed = c.as_bool().ok_or("completed")?;
        }
        Ok(())
    }
}

pub type W = World<Ent, G>;

// ------------------------------------------------------------------ helpers
#[inline]
fn pm(w: &mut W) -> &mut Ent {
    let pid = w.g.pid;
    w.get_mut(pid).expect("player")
}

#[inline]
fn pr(w: &W) -> &Ent {
    w.get(w.g.pid).expect("player")
}

fn over_pit(sc: &TileScene, x: i64, y: i64) -> bool {
    sc.tile(fdiv(x, TILE), fdiv(y, TILE)) == b'o'
}

fn touches_pit(w: &W, b: &Body) -> bool {
    for ty in fdiv(b.y, TILE)..=fdiv(b.y + b.h - 1, TILE) {
        for tx in fdiv(b.x, TILE)..=fdiv(b.x + b.w - 1, TILE) {
            if w.scene.tile(tx, ty) == b'o' {
                return true;
            }
        }
    }
    false
}

/// The sword hitbox in front of the player (facing is one of the 4 directions).
fn sword_box(p: &Ent) -> (i64, i64, i64, i64) {
    let b = &p.b;
    let (cx, cy) = b.centre();
    if p.face_x > 0 {
        (b.x + b.w, cy - SWORD_W / 2, REACH, SWORD_W)
    } else if p.face_x < 0 {
        (b.x - REACH, cy - SWORD_W / 2, REACH, SWORD_W)
    } else if p.face_y < 0 {
        (cx - SWORD_W / 2, b.y - REACH, SWORD_W, REACH)
    } else {
        (cx - SWORD_W / 2, b.y + b.h, SWORD_W, REACH)
    }
}

// ------------------------------------------------------------------ game
pub struct Delve;

impl Game for Delve {
    type E = Ent;
    type G = G;
    type Scene = TileScene;
    const NAME: &'static str = "delve";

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
        // prefab order: player (0) first, then everything else; reading order within
        for first in [true, false] {
            for &(g, tx, ty) in &spawns {
                if (g == b'P') != first {
                    continue;
                }
                let centred = |sw: i64, sh: i64| Body::at(tx * TILE + fdiv(TILE - sw, 2), ty * TILE + fdiv(TILE - sh, 2), sw, sh);
                let (kind, body) = match g {
                    b'P' => (Kind::Player, centred(P_W, P_H)),
                    b'S' => (Kind::Slime, centred(S_W, S_H)),
                    b'D' => (Kind::Door, Body::at(tx * TILE, ty * TILE, TILE, TILE)),
                    b'k' => (Kind::Key, centred(ITEM, ITEM)),
                    b'g' => (Kind::Gem, centred(ITEM, ITEM)),
                    b'h' => (Kind::Heart, centred(ITEM, ITEM)),
                    _ => (Kind::Exit, Body::at(tx * TILE, ty * TILE, TILE, TILE)),
                };
                w.spawn_at(tx, ty, |id| Ent::new(id, kind, body));
            }
        }
        Ok(())
    }

    /// The player is the one controllable entity.
    fn after_load(w: &mut W) {
        w.g.pid = w.ids_where(|e| e.kind == Kind::Player).first().copied().unwrap_or(0);
    }

    /// What a level or a save must hold for these rules to go on. Not the game's balance: a level
    /// may give a thing of its own more hp or a longer wait (header "props").
    fn check_state(w: &W) -> Result<(), String> {
        let players = w.ents.iter().flatten().filter(|e| e.kind == Kind::Player).count();
        if players != 1 {
            return Err(format!("there must be one player, not {players}"));
        }
        within("input.dx", w.g.dx, -1, 1)?;
        within("input.dy", w.g.dy, -1, 1)?;
        for e in w.ents.iter().flatten() {
            let check = || -> Result<(), String> {
                for (what, v) in [("x", e.b.x), ("y", e.b.y), ("prev_x", e.b.prev_x), ("prev_y", e.b.prev_y)] {
                    within(what, v, -FAR, FAR)?;
                }
                within("w", e.b.w, 1, 16 * TILE)?;
                within("h", e.b.h, 1, 16 * TILE)?;
                within("vx", e.b.vx, -TILE, TILE)?;
                within("vy", e.b.vy, -TILE, TILE)?;
                match e.kind {
                    Kind::Player => {
                        within("face_x", e.face_x, -1, 1)?;
                        within("face_y", e.face_y, -1, 1)?;
                        for (what, v) in [("hp", e.hp), ("invuln", e.invuln), ("knock", e.knock), ("swing", e.swing),
                                          ("cooldown", e.cooldown), ("swing_id", e.swing_id), ("atk_buf", e.atk_buf),
                                          ("gems", e.gems), ("keys", e.keys), ("deaths", e.deaths), ("respawn_timer", e.respawn_timer)] {
                            within(what, v, 0, MANY_TIMES)?;
                        }
                        for (what, v) in [("spawn_x", e.spawn_x), ("spawn_y", e.spawn_y), ("safe_x", e.safe_x), ("safe_y", e.safe_y)] {
                            within(what, v, -FAR, FAR)?;
                        }
                    }
                    Kind::Slime => {
                        within("hp", e.hp, 0, MANY_TIMES)?;
                        within("stun", e.stun, 0, MANY_TIMES)?;
                        within("wander", e.wander, -MANY_TIMES, MANY_TIMES)?;
                        within("wx", e.wx, -1, 1)?;
                        within("wy", e.wy, -1, 1)?;
                    }
                    _ => {}
                }
                Ok(())
            };
            check().map_err(|m| format!("{} {}: {m}", e.kind.name(), e.id))?;
        }
        Ok(())
    }

    fn describe() -> Value {
        let f = |k: Kind| Self::fields_of(&Ent::new(0, k, Body::at(0, 0, 0, 0)));
        let item = |kind: &str, glyph: &str, k: Kind| {
            json!({"kind": kind, "glyph": glyph, "map_char": glyph, "tags": [], "fields": f(k), "brief": []})
        };
        let mut d = json!({
            "config": {
                "tile": TILE, "gravity": 0, "max_fall": 1i64 << 30,
                "tiles": TILES.iter().map(|&(c, k)| json!([(c as char).to_string(), k])).collect::<Vec<_>>(),
                "about": "Headless deterministic top-down dungeon action game core. Positions are integer \
                          sub-pixels (256 per px, 4096 per tile); y grows downward; 60 ticks = 1 s.",
                "units": "sub-pixels: 256/px, 4096/tile",
                "inspect_units": "positions/velocities in sub-pixels (256 per px, 4096 per tile)",
                "legend": "#=wall o=pit @=self S=slime D=door k=key g=gem h=heart E=exit",
                "trace_fields": ["x", "y", "vx", "vy", "hp"],
            },
            "commands": [
                {"type": "move", "fields": [["dx", {"enum": [-1, 0, 1]}], ["dy", {"enum": [-1, 0, 1]}]],
                 "doc": "held until changed; y grows downward"},
                {"type": "attack", "fields": [["pressed", "bool"]], "doc": "press to swing the sword, then release"},
            ],
            "prefabs": [
                {"kind": "player", "glyph": "P", "map_char": "@", "tags": ["controllable", "dynamic"],
                 "fields": f(Kind::Player),
                 "brief": [["vel", {"scale": SUB, "fields": ["vx", "vy"]}], ["hp", "hp"],
                           ["facing", ["face_x", "face_y"]], ["gems", "gems"], ["keys?", "keys"],
                           ["swing?", "swing"], ["invuln?", "invuln"]]},
                {"kind": "slime", "glyph": "S", "map_char": "S", "tags": ["dynamic", "enemy"], "fields": f(Kind::Slime),
                 "brief": [["hp", "hp"], ["chasing?", "chasing"], ["stun?", "stun"]]},
                item("door", "D", Kind::Door), item("key", "k", Kind::Key), item("gem", "g", Kind::Gem),
                item("heart", "h", Kind::Heart), item("exit", "E", Kind::Exit),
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

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        let pid = w.g.pid;
        match cmd.get("entity") {
            None => {}
            Some(e) if e.as_i64() == Some(pid) && w.get(pid).is_some() => {}
            Some(e) => return Err(format!("entity {e} is not controllable; controllable entity ids: {pid}")),
        }
        match cmd["type"].as_str() {
            Some(t) if dev::COMMANDS.contains(&t) => dev::validate(w, cmd),
            Some("move") => {
                for k in ["dx", "dy"] {
                    match cmd.get(k) {
                        Some(v) if v.is_i64() && (-1..=1).contains(&v.as_i64().unwrap()) => {}
                        _ => return Err(format!("move.{k} must be -1, 0 or 1")),
                    }
                }
                Ok(())
            }
            Some("attack") => match cmd.get("pressed") {
                Some(Value::Bool(_)) => Ok(()),
                _ => Err("attack.pressed must be true or false".into()),
            },
            _ => Err(format!("unknown command type {}; expected 'move' or 'attack'", cmd["type"])),
        }
    }

    fn command(w: &mut W, cmd: &Value) {
        match cmd["type"].as_str() {
            Some(t) if dev::COMMANDS.contains(&t) => dev::command(w, cmd),
            Some("move") => {
                w.g.dx = cmd["dx"].as_i64().unwrap_or(0);
                w.g.dy = cmd["dy"].as_i64().unwrap_or(0);
            }
            Some("attack") => {
                let pressed = cmd["pressed"].as_bool().unwrap_or(false);
                if pressed && !w.g.attack {
                    pm(w).atk_buf = 1;
                }
                w.g.attack = pressed;
            }
            _ => {}
        }
    }

    fn systems(w: &mut W) {
        player_intent(w);
        slime_ai(w);
        physics(w);
        doors(w);
        interactions(w);
        hazards(w);
        timers(w);
    }
}

// ------------------------------------------------------------------ systems
fn player_intent(w: &mut W) {
    let (dx, dy) = (w.g.dx, w.g.dy);
    let p = pm(w);
    let buf = p.atk_buf;
    p.atk_buf = 0;
    if !p.alive {
        return;
    }
    if p.knock > 0 {
        // knocked back: keep the knockback velocity, ignore input
        p.knock -= 1;
        if p.knock == 0 {
            p.b.vx = 0;
            p.b.vy = 0;
        }
        return;
    }
    let v = if dx != 0 && dy != 0 { DIAG } else { SPEED };
    p.b.vx = dx * v;
    p.b.vy = dy * v;
    if dx != 0 || dy != 0 {
        let keep = (p.face_x != 0 && p.face_x == dx) || (p.face_y != 0 && p.face_y == dy);
        if !keep {
            if dx != 0 {
                p.face_x = dx;
                p.face_y = 0;
            } else {
                p.face_x = 0;
                p.face_y = dy;
            }
        }
    }
    if buf != 0 && p.cooldown == 0 {
        p.swing = SWING_TICKS;
        p.cooldown = SWING_COOLDOWN;
        p.swing_id += 1;
        let (id, fx, fy) = (p.id, p.face_x, p.face_y);
        w.emit("swing", id, || json!({"facing": [fx, fy]}));
    }
}

fn slime_ai(w: &mut W) {
    let (p_alive, (pcx, pcy)) = {
        let p = pr(w);
        (p.alive, p.b.centre())
    };
    // borrow the parts separately: each slime is updated in place (no copy)
    let World { scene, rng, ents, .. } = w;
    let mut noticed = Vec::new(); // slime_noticed is the only event here: emitted after, same order
    for s in ents.iter_mut().flatten() {
        if s.kind != Kind::Slime || !s.alive {
            continue;
        }
        if s.stun > 0 {
            s.stun -= 1;
            if s.stun <= STUN - KNOCK_TICKS {
                s.b.vx = 0;
                s.b.vy = 0;
            }
            continue;
        }
        let (scx, scy) = s.b.centre();
        let (sx, sy);
        if p_alive && (pcx - scx).abs() <= CHASE_RADIUS && (pcy - scy).abs() <= CHASE_RADIUS {
            if !s.chasing {
                noticed.push(s.id);
            }
            s.chasing = true;
            sx = sign(pcx - scx);
            sy = sign(pcy - scy);
        } else {
            s.chasing = false;
            s.wander -= 1;
            if s.wander <= 0 {
                let d = DIRS[rng.below(DIRS.len() as i64) as usize];
                s.wx = d.0;
                s.wy = d.1;
                s.wander = WANDER_MIN + rng.below(WANDER_MAX - WANDER_MIN + 1);
            }
            sx = s.wx;
            sy = s.wy;
        }
        let v = if sx != 0 && sy != 0 { fdiv(SLIME_SPEED * 181, 256) } else { SLIME_SPEED };
        s.b.vx = sx * v;
        s.b.vy = sy * v;
        // never walk into a pit: drop the axis whose step would put the centre over one
        if s.b.vx != 0 && over_pit(scene, scx + s.b.vx, scy) {
            s.b.vx = 0;
        }
        if s.b.vy != 0 && over_pit(scene, scx + s.b.vx, scy + s.b.vy) {
            s.b.vy = 0;
        }
        if !s.chasing && (sx != 0 || sy != 0) && s.b.vx == 0 && s.b.vy == 0 {
            s.wander = 0; // blocked by a pit: pick a new direction next tick
        }
    }
    for id in noticed {
        w.emit("slime_noticed", id, || json!({}));
    }
}

/// Moves every live dynamic body (bodies do not read each other: no carriers in Delve).
fn physics(w: &mut W) {
    let ph = phys();
    let World { scene, ents, .. } = w;
    for e in ents.iter_mut().flatten() {
        if e.kind.dynamic() && e.alive {
            ph.step_body(scene, &mut e.b);
        }
    }
}

/// Closed doors block every moving body. The player opens one by walking into it with a key.
fn doors(w: &mut W) {
    let closed = w.ids_where(|e| e.kind == Kind::Door && e.alive);
    if closed.is_empty() {
        return;
    }
    let pid = w.g.pid;
    for i in w.ids_where(|e| e.kind.dynamic() && e.alive) {
        for &d in &closed {
            let db = {
                let dd = w.get(d).unwrap();
                if !dd.alive {
                    continue;
                }
                dd.b.rect()
            };
            if !overlap(w.get(i).unwrap().b.rect(), db) {
                continue;
            }
            if i == pid && pr(w).keys > 0 {
                pm(w).keys -= 1;
                let dd = w.get_mut(d).unwrap();
                dd.alive = false;
                dd.locked = false;
                w.emit("door_opened", pid, || json!({"door_id": d}));
                continue;
            }
            // push back: undo the x step if the x step alone overlaps, then the y step
            let e = &mut w.get_mut(i).unwrap().b;
            if overlap((e.x, e.prev_y, e.w, e.h), db) {
                e.x = e.prev_x;
                e.vx = 0;
            }
            if overlap(e.rect(), db) {
                e.y = e.prev_y;
                e.vy = 0;
            }
        }
    }
}

fn interactions(w: &mut W) {
    let pid = w.g.pid;
    if !pr(w).alive {
        return;
    }
    let p0 = pr(w).clone();
    if p0.swing > 0 {
        let bx = sword_box(&p0);
        let (pcx, pcy) = p0.b.centre();
        for i in w.ids_where(|e| e.kind == Kind::Slime && e.alive) {
            let s = w.get_mut(i).unwrap();
            if s.hit_by == p0.swing_id || !overlap(bx, s.b.rect()) {
                continue;
            }
            s.hit_by = p0.swing_id; // one hit per swing
            s.hp -= 1;
            let (sid, shp) = (s.id, s.hp);
            if shp <= 0 {
                s.alive = false;
                s.b.vx = 0;
                s.b.vy = 0;
                w.emit("enemy_hit", pid, || json!({"enemy_id": sid, "hp": shp}));
                w.emit("enemy_killed", pid, || json!({"enemy_id": sid}));
                continue;
            }
            let (scx, scy) = s.b.centre();
            let (mut kx, mut ky) = (sign(scx - pcx), sign(scy - pcy));
            if kx == 0 && ky == 0 {
                kx = p0.face_x;
                ky = p0.face_y;
            }
            s.stun = STUN;
            s.chasing = false;
            s.b.vx = kx * KNOCK;
            s.b.vy = ky * KNOCK;
            w.emit("enemy_hit", pid, || json!({"enemy_id": sid, "hp": shp}));
        }
    }
    // everything alive that overlaps the player now, ascending ids
    let pb = pr(w).b.rect();
    let touching = w.ids_where(|e| e.id != pid && e.alive && overlap(pb, e.b.rect()));
    let mut remove = Vec::new();
    for i in touching {
        let (k, eid) = {
            let e = w.get(i).unwrap();
            (e.kind, e.id)
        };
        match k {
            Kind::Slime => {
                if pr(w).invuln == 0 {
                    damage(w, i);
                    if !pr(w).alive {
                        return;
                    }
                }
            }
            Kind::Gem => {
                pm(w).gems += 1;
                remove.push(i);
                w.emit("gem_collected", pid, || json!({"gem_id": eid}));
            }
            Kind::Key => {
                pm(w).keys += 1;
                remove.push(i);
                w.emit("key_collected", pid, || json!({"key_id": eid}));
            }
            Kind::Heart if pr(w).hp < MAX_HP => {
                let p = pm(w);
                p.hp += 1;
                let hp = p.hp;
                remove.push(i);
                w.emit("heart_collected", pid, || json!({"hp": hp}));
            }
            Kind::Exit if !w.g.completed => {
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

fn damage(w: &mut W, by: i64) {
    let ((bcx, bcy), bid) = {
        let b = w.get(by).unwrap();
        (b.b.centre(), b.id)
    };
    let p = pm(w);
    p.hp -= 1;
    p.invuln = INVULN;
    let (pcx, pcy) = p.b.centre();
    let (mut kx, mut ky) = (sign(pcx - bcx), sign(pcy - bcy));
    if kx == 0 && ky == 0 {
        kx = -p.face_x;
        ky = -p.face_y;
    }
    p.b.vx = kx * KNOCK;
    p.b.vy = ky * KNOCK;
    p.knock = KNOCK_TICKS;
    let (id, hp) = (p.id, p.hp);
    w.emit("player_damaged", id, || json!({"by": bid, "hp": hp}));
    if hp <= 0 {
        kill(w, "enemy");
    }
}

fn kill(w: &mut W, cause: &'static str) {
    let p = pm(w);
    p.alive = false;
    p.b.vx = 0;
    p.b.vy = 0;
    p.knock = 0;
    p.swing = 0;
    p.deaths += 1;
    p.respawn_timer = RESPAWN_DELAY;
    let id = p.id;
    w.emit("player_died", id, || json!({"cause": cause}));
}

fn hazards(w: &mut W) {
    if pr(w).alive {
        let (pb, (cx, cy)) = {
            let p = pr(w);
            (p.b, p.b.centre())
        };
        if over_pit(&w.scene, cx, cy) {
            let p = pm(w);
            p.hp -= 1;
            let (id, hp) = (p.id, p.hp);
            w.emit("fell_in_pit", id, || json!({"hp": hp}));
            if hp <= 0 {
                kill(w, "pit");
            } else {
                let p = pm(w);
                p.b.x = p.safe_x;
                p.b.y = p.safe_y;
                p.b.prev_x = p.b.x;
                p.b.prev_y = p.b.y;
                p.b.vx = 0;
                p.b.vy = 0;
                p.knock = 0;
                p.invuln = INVULN;
            }
        } else if !touches_pit(w, &pb) {
            let p = pm(w);
            p.safe_x = p.b.x;
            p.safe_y = p.b.y;
        }
    } else if pr(w).respawn_timer == 0 {
        let p = pm(w);
        p.alive = true;
        p.b.x = p.spawn_x;
        p.b.y = p.spawn_y;
        p.b.prev_x = p.b.x;
        p.b.prev_y = p.b.y;
        p.safe_x = p.b.x;
        p.safe_y = p.b.y;
        p.b.vx = 0;
        p.b.vy = 0;
        p.hp = MAX_HP;
        p.invuln = 0;
        p.cooldown = 0;
        let id = p.id;
        w.emit("respawned", id, || json!({}));
    }
    for i in w.ids_where(|e| e.kind == Kind::Slime && e.alive) {
        let (cx, cy) = w.get(i).unwrap().b.centre();
        if over_pit(&w.scene, cx, cy) {
            // knocked into a pit
            let s = w.get_mut(i).unwrap();
            s.alive = false;
            s.b.vx = 0;
            s.b.vy = 0;
            w.emit("enemy_fell", i, || json!({}));
        }
    }
}

fn timers(w: &mut W) {
    let p = pm(w);
    if p.alive {
        if p.invuln > 0 {
            p.invuln -= 1;
        }
        if p.swing > 0 {
            p.swing -= 1;
        }
        if p.cooldown > 0 {
            p.cooldown -= 1;
        }
    } else if p.respawn_timer > 0 {
        p.respawn_timer -= 1;
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn level(head: &str) -> String {
        format!("{head}\n---\n#####\n#P.S#\n#S.E#\n#####\n")
    }

    /// A level's "props": what one placed entity has of its own.
    #[test]
    fn a_level_gives_single_entities_their_own_values() {
        let hp = |w: &W| -> Vec<(&'static str, i64)> { w.ents.iter().flatten().map(|e| (e.kind(), e.hp)).collect() };
        let plain = Delve::new_world(&level("{}"), "l", 1).unwrap();
        assert_eq!(hp(&plain)[1..3], [("slime", SLIME_HP), ("slime", SLIME_HP)]);
        let w = Delve::new_world(&level(r#"{"props": [{"at": [1, 2], "hp": 9}]}"#), "l", 1).unwrap();
        assert_eq!(hp(&w)[1..3], [("slime", SLIME_HP), ("slime", 9)], "only the slime in that cell");
        assert!(w.placed.is_empty());
        // what the level may not say
        for (head, why) in [
            (r#"{"props": [{"at": [2, 1], "hp": 9}]}"#, "nothing is placed there"),
            (r#"{"props": [{"at": [1, 2], "hpp": 9}]}"#, "has no field \"hpp\""),
            (r#"{"props": [{"at": [1, 2], "hp": "many"}]}"#, "cannot be \"many\""),
            (r#"{"props": [{"at": [1, 2], "hp": 1.5}]}"#, "cannot be 1.5"),
            (r#"{"props": [{"at": [1, 2], "id": 7}]}"#, "has no field \"id\""),
            (r#"{"props": [{"at": [1, 2], "hp": 1}, {"at": [1, 2], "hp": 2}]}"#, "two entries"),
            (r#"{"props": [{"hp": 1}]}"#, "needs \"at\""),
            (r#"{"props": {"hp": 1}}"#, "a list"),
        ] {
            let e = Delve::new_world(&level(head), "l", 1).err().unwrap_or_default();
            assert!(e.contains(why), "{head}: {e}");
        }
    }
}
