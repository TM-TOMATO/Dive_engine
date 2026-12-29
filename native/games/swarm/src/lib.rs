//! swarm: a top-down arena shooter with no tile grid (M3 step 3). It checks that the window draws
//! a different kind of game from look.json alone: circles at their centres, health bars, waves and
//! score in the HUD, effects on events, game-over and clear overlays, no client code.
//!
//! Units: integer, 100 per game pixel; x right, y down; the arena is the level's "arena" [w, h].
//! 60 ticks = 1 s. Positions are entity centres; every body is a circle of radius r.
//! Tick order (`systems`): intent (move, aim, fire) -> movement (player, bullets, enemies) ->
//! hits (bullet-enemy, enemy-player) -> waves (spawning, next wave, clear).
//! Commands: move {dx, dy}, aim {ax, ay} (each -1/0/1, held until changed; firing while aiming).
//!
//! Determinism: integers only (isqrt below), entities in ascending id, randomness only from w.rng.

use dive_core::{within, Entity, Game, Globals, JsonScene, World, FAR, MANY_TIMES};
use serde_json::{json, Map, Value};

// ------------------------------------------------------------------ numbers
pub const PX: i64 = 100;
pub const P_R: i64 = 11 * PX;
pub const P_SPEED: i64 = 300; // units/tick
pub const P_HP: i64 = 5;
pub const INVULN: i64 = 60; // ticks after a hit
pub const B_R: i64 = 3 * PX + 50;
pub const B_SPEED: i64 = 900;
pub const B_LIFE: i64 = 70;
pub const FIRE_EVERY: i64 = 8;
pub const DRONE: (i64, i64, i64, i64) = (12 * PX, 1, 170, 10); // radius, hp, speed, points
pub const BRUTE: (i64, i64, i64, i64) = (20 * PX, 4, 95, 30);
pub const SPAWN_EVERY: i64 = 28;
pub const WAVE_PAUSE: i64 = 90;
pub const HURT: i64 = 8; // ticks an enemy shows a hit

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Player,
    Bullet,
    Drone,
    Brute,
}

const KINDS: [(Kind, &str); 4] = [(Kind::Player, "player"), (Kind::Bullet, "bullet"), (Kind::Drone, "drone"), (Kind::Brute, "brute")];

impl Kind {
    pub fn name(self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self).unwrap().1
    }
    fn parse(s: &str) -> Option<Kind> {
        KINDS.iter().find(|k| k.1 == s).map(|k| k.0)
    }
    fn enemy(self) -> bool {
        matches!(self, Kind::Drone | Kind::Brute)
    }
}

#[derive(Clone, Debug)]
pub struct Ent {
    pub id: i64,
    pub kind: Kind,
    pub alive: bool,
    pub x: i64,
    pub y: i64,
    pub r: i64,
    pub vx: i64,
    pub vy: i64,
    pub hp: i64,
    pub max_hp: i64,
    /// player: invulnerable ticks; enemies: hit flash ticks; bullets: ticks left
    pub t: i64,
    /// player: facing (last aim)
    pub fx: i64,
    pub fy: i64,
    pub cool: i64,
}

impl Ent {
    fn new(id: i64, kind: Kind) -> Ent {
        let (r, hp) = match kind {
            Kind::Player => (P_R, P_HP),
            Kind::Bullet => (B_R, 0),
            Kind::Drone => (DRONE.0, DRONE.1),
            Kind::Brute => (BRUTE.0, BRUTE.1),
        };
        Ent { id, kind, alive: true, x: 0, y: 0, r, vx: 0, vy: 0, hp, max_hp: hp, t: 0, fx: 1, fy: 0, cool: 0 }
    }
}

/// The name each kind gives its timer field `t`.
fn timer_name(k: Kind) -> &'static str {
    match k {
        Kind::Player => "inv",
        Kind::Bullet => "life",
        _ => "hurt",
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
        for (k, v) in [("x", self.x), ("y", self.y), ("r", self.r), ("vx", self.vx), ("vy", self.vy)] {
            m.insert(k.into(), json!(v));
        }
        m.insert(timer_name(self.kind).into(), json!(self.t));
        if self.kind != Kind::Bullet {
            m.insert("hp".into(), json!(self.hp));
            m.insert("max_hp".into(), json!(self.max_hp));
        }
        if self.kind == Kind::Player {
            for (k, v) in [("fx", self.fx), ("fy", self.fy), ("cool", self.cool)] {
                m.insert(k.into(), json!(v));
            }
        }
    }

    fn from_json(m: &Map<String, Value>) -> Result<Ent, String> {
        let i = |k: &str| m.get(k).and_then(|v| v.as_i64()).ok_or_else(|| format!("entity field {k:?} missing or not an integer"));
        let kind = m.get("kind").and_then(|v| v.as_str()).and_then(Kind::parse)
            .ok_or_else(|| format!("unknown entity kind {:?}", m.get("kind")))?;
        let mut e = Ent::new(i("id")?, kind);
        e.alive = m.get("alive").and_then(|v| v.as_bool()).ok_or("entity field \"alive\" missing")?;
        (e.x, e.y, e.r, e.vx, e.vy) = (i("x")?, i("y")?, i("r")?, i("vx")?, i("vy")?);
        e.t = i(timer_name(kind))?;
        if kind != Kind::Bullet {
            (e.hp, e.max_hp) = (i("hp")?, i("max_hp")?);
        }
        if kind == Kind::Player {
            (e.fx, e.fy, e.cool) = (i("fx")?, i("fy")?, i("cool")?);
        }
        Ok(e)
    }
}

/// Global state: the held input, score, waves, the end of the game; `pid` is derived, not saved.
#[derive(Clone, Debug)]
pub struct G {
    pub dx: i64,
    pub dy: i64,
    pub ax: i64,
    pub ay: i64,
    pub score: i64,
    pub wave: i64,
    pub waves: i64,
    pub drones_left: i64,
    pub brutes_left: i64,
    pub spawn_timer: i64,
    pub over: bool,
    pub completed: bool,
    pub pid: i64,
    /// set by taste in the developer tools (look.json tools.tune -> the "tune" command): how dark
    /// the arena is (0 to 100) and how far the player's light reaches (tenths of the picture's size)
    pub dark: i64,
    pub glow: i64,
}

impl Default for G {
    fn default() -> Self {
        G { dx: 0, dy: 0, ax: 0, ay: 0, score: 0, wave: 0, waves: 0, drones_left: 0, brutes_left: 0, spawn_timer: 0, over: false,
            completed: false, pid: 0, dark: 44, glow: 70 }
    }
}

impl Globals for G {
    fn write(&self, m: &mut Map<String, Value>) {
        m.insert("input".into(), json!({"dx": self.dx, "dy": self.dy, "ax": self.ax, "ay": self.ay}));
        for (k, v) in [("score", self.score), ("wave", self.wave), ("waves", self.waves), ("drones_left", self.drones_left),
                       ("brutes_left", self.brutes_left), ("spawn_timer", self.spawn_timer)] {
            m.insert(k.into(), json!(v));
        }
        m.insert("over".into(), json!(self.over));
        m.insert("completed".into(), json!(self.completed));
        m.insert("tune".into(), json!({"dark": self.dark, "glow": self.glow}));
    }
    fn read(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        if let Some(inp) = m.get("input") {
            let i = |k: &str| inp[k].as_i64().ok_or_else(|| format!("input.{k}"));
            (self.dx, self.dy, self.ax, self.ay) = (i("dx")?, i("dy")?, i("ax")?, i("ay")?);
        }
        let i = |k: &str| m.get(k).map(|v| v.as_i64().ok_or_else(|| k.to_string())).transpose();
        for (k, f) in [("score", &mut self.score), ("wave", &mut self.wave), ("waves", &mut self.waves),
                       ("drones_left", &mut self.drones_left), ("brutes_left", &mut self.brutes_left),
                       ("spawn_timer", &mut self.spawn_timer)] {
            if let Some(v) = i(k)? {
                *f = v;
            }
        }
        if let Some(t) = m.get("tune") {
            (self.dark, self.glow) = (t["dark"].as_i64().unwrap_or(44), t["glow"].as_i64().unwrap_or(70));
        }
        for (k, f) in [("over", &mut self.over), ("completed", &mut self.completed)] {
            if let Some(v) = m.get(k) {
                *f = v.as_bool().ok_or_else(|| k.to_string())?;
            }
        }
        Ok(())
    }
}

pub type W = World<Ent, G, JsonScene>;

fn arena(w: &W) -> (i64, i64) {
    let a = &w.scene.meta["arena"];
    (a[0].as_i64().unwrap_or(64000), a[1].as_i64().unwrap_or(36000))
}

/// Integer square root (floor).
pub fn isqrt(n: i64) -> i64 {
    if n <= 0 {
        return 0;
    }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

/// A velocity of `speed` along (dx, dy).
fn toward(dx: i64, dy: i64, speed: i64) -> (i64, i64) {
    let d = isqrt(dx * dx + dy * dy);
    if d == 0 {
        (0, 0)
    } else {
        (dx * speed / d, dy * speed / d)
    }
}

fn touching(a: &Ent, b: &Ent) -> bool {
    let (dx, dy, rr) = (a.x - b.x, a.y - b.y, a.r + b.r);
    dx * dx + dy * dy < rr * rr
}

/// Where along the way from (ax, ay) to (bx, by) a circle of radius r comes nearest to `e`, if it
/// touches it there: 0 at the start, larger further on (to tell which of several is met first).
fn along_path(ax: i64, ay: i64, bx: i64, by: i64, r: i64, e: &Ent) -> Option<i64> {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let at = ((e.x - ax) * dx + (e.y - ay) * dy).clamp(0, len2);
    let (nx, ny) = if len2 == 0 { (ax, ay) } else { (ax + dx * at / len2, ay + dy * at / len2) };
    let (ex, ey, rr) = (e.x - nx, e.y - ny, e.r + r);
    (ex * ex + ey * ey < rr * rr).then_some(at)
}

fn defaults(kind: Kind) -> Map<String, Value> {
    let mut m = Map::new();
    Ent::new(0, kind).write_fields(&mut m);
    m
}

// ------------------------------------------------------------------ game
pub struct Swarm;

impl Game for Swarm {
    type E = Ent;
    type G = G;
    type Scene = JsonScene;
    const NAME: &'static str = "swarm";

    fn scene(level_text: &str, name: &str) -> Result<JsonScene, String> {
        let sc = JsonScene::parse(level_text, name)?;
        for (i, e) in sc.entities.iter().enumerate() {
            let k = e.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            if k != "player" {
                return Err(format!("entity {i}: a level places only the player (kind {k:?}); enemies come in waves"));
            }
            let bad: Vec<&str> = e.keys().filter(|f| !matches!(f.as_str(), "kind" | "x" | "y")).map(|f| f.as_str()).collect();
            if !bad.is_empty() {
                return Err(format!("entity {i} (player): unknown field(s) {} (a level gives x and y)", bad.join(", ")));
            }
        }
        if sc.entities.len() != 1 {
            return Err("scene needs exactly 1 player".into());
        }
        match sc.meta.get("arena").and_then(|a| a.as_array()) {
            // (room for the player to stand in; no side more than 64 times the other: the light's picture)
            Some(a) if a.len() == 2 && a.iter().all(|v| v.as_i64().is_some_and(|n| (30 * PX..=1_000_000 * PX).contains(&n)))
                && a[0].as_i64().unwrap() <= 6 * a[1].as_i64().unwrap() && a[1].as_i64().unwrap() <= 6 * a[0].as_i64().unwrap() => {}
            _ => return Err("scene needs \"arena\": [width, height] in units (100 per pixel), each at least 3000 and neither more than 6 times the other".into()),
        }
        Ok(sc)
    }

    fn new_globals() -> G {
        G::default()
    }

    fn populate(w: &mut W) -> Result<(), String> {
        let e = &w.scene.entities[0];
        let (aw, ah) = arena(w);
        let x = e.get("x").and_then(|v| v.as_i64()).unwrap_or(aw / 2);
        let y = e.get("y").and_then(|v| v.as_i64()).unwrap_or(ah / 2);
        w.spawn(|id| Ent { x, y, ..Ent::new(id, Kind::Player) });
        w.g.waves = w.scene.meta.get("waves").and_then(|v| v.as_i64()).unwrap_or(5).max(1);
        w.g.spawn_timer = 60; // the first wave starts after a second
        Self::after_load(w);
        Ok(())
    }

    fn after_load(w: &mut W) {
        w.g.pid = w.ids_where(|e| e.kind == Kind::Player).first().copied().unwrap_or(0);
    }

    /// What a level or a save must hold for these rules to go on (not the game's balance).
    fn check_state(w: &W) -> Result<(), String> {
        let players = w.ents.iter().flatten().filter(|e| e.kind == Kind::Player).count();
        if players != 1 {
            return Err(format!("there must be one player, not {players}"));
        }
        for (what, v) in [("input.dx", w.g.dx), ("input.dy", w.g.dy), ("input.ax", w.g.ax), ("input.ay", w.g.ay)] {
            within(what, v, -1, 1)?;
        }
        for (what, v) in [("score", w.g.score), ("wave", w.g.wave), ("waves", w.g.waves), ("drones_left", w.g.drones_left),
                          ("brutes_left", w.g.brutes_left), ("spawn_timer", w.g.spawn_timer)] {
            within(what, v, 0, MANY_TIMES)?;
        }
        within("tune.dark", w.g.dark, 0, 100)?;
        within("tune.glow", w.g.glow, 0, 200)?;
        for e in w.ents.iter().flatten() {
            let check = || -> Result<(), String> {
                within("x", e.x, -FAR, FAR)?;
                within("y", e.y, -FAR, FAR)?;
                within("r", e.r, 1, 1000 * PX)?;
                within("vx", e.vx, -1000 * PX, 1000 * PX)?;
                within("vy", e.vy, -1000 * PX, 1000 * PX)?;
                within(timer_name(e.kind), e.t, 0, MANY_TIMES)?;
                within("hp", e.hp, 0, MANY_TIMES)?;
                if e.kind == Kind::Player {
                    within("fx", e.fx, -1, 1)?;
                    within("fy", e.fy, -1, 1)?;
                    within("cool", e.cool, 0, MANY_TIMES)?;
                }
                Ok(())
            };
            check().map_err(|m| format!("{} {}: {m}", e.kind.name(), e.id))?;
        }
        Ok(())
    }

    const CUSTOM_INPUT: bool = true;

    /// Mouse aiming, next to look.json's arrow keys: hold the left button and the player fires
    /// toward the pointer (the nearest of the eight directions); letting go stops.
    fn input(w: &W, i: &dive_core::Input) -> Vec<Value> {
        let (Some(m), Some(p)) = (i.mouse, w.get(w.g.pid)) else { return Vec::new() };
        let want = if m.left.down {
            let (dx, dy) = (m.x - p.x as f64, m.y - p.y as f64);
            if dx.abs() < p.r as f64 && dy.abs() < p.r as f64 {
                (w.g.ax, w.g.ay) // on the player itself: no direction to take, keep the aim
            } else {
                // eight directions: each covers 45 degrees
                let a = dy.atan2(dx);
                let side = |v: f64| if v > 0.3827 { 1 } else if v < -0.3827 { -1 } else { 0 };
                (side(a.cos()), side(a.sin()))
            }
        } else if m.left.released {
            (0, 0)
        } else {
            return Vec::new();
        };
        if want == (w.g.ax, w.g.ay) {
            return Vec::new(); // already so: nothing to record
        }
        vec![json!({"type": "aim", "ax": want.0, "ay": want.1})]
    }

    const CUSTOM_SOUND: bool = true;

    /// What look.json's fixed event sounds cannot say: kills ring higher as the wave thins out,
    /// a low hum grows as the player's health drops, and the music steps back when the game ends.
    fn sound(w: &W, events: &[Value], m: &mut dive_core::Mix) {
        let left = w.ids_where(|e| e.alive && e.kind.enemy()).len() as f64;
        for e in events {
            match e["type"].as_str() {
                Some("shot") => m.play("shot", 0.6, 1.0 + (w.tick % 3) as f64 * 0.04),
                // an octave up by the last enemy of the wave
                Some("enemy_killed") => m.play("kill", 1.0, 1.0 + 1.0 / (1.0 + left / 3.0)),
                Some("player_hit") => m.play("hurt", 1.0, 1.0),
                Some("wave_started") => m.play("wave", 1.0, 1.0),
                _ => {}
            }
        }
        if let Some(p) = w.get(w.g.pid).filter(|p| p.alive && p.hp < p.max_hp && !w.g.over) {
            let lost = (p.max_hp - p.hp) as f64 / p.max_hp.max(1) as f64;
            m.hold("danger", "hum", 0.2 + 0.8 * lost, 1.0 + 0.5 * lost);
        }
        m.music(if w.g.over || w.g.completed { 0.3 } else { 1.0 });
    }

    const CUSTOM_DRAW: bool = true;

    /// What look.json cannot say: a floor grid, drones as spinning triangles that point where
    /// they fly, and the aim guide. Everything else (player, bullets, brutes, HUD) is look.json.
    fn draw(w: &W, c: &mut dive_core::Canvas) {
        let (aw, ah) = arena(w);
        let (aw, ah) = (aw as f64, ah as f64);
        c.under();
        let step = 4000.0;
        let mut x = step;
        while x < aw {
            c.line(x, 0.0, x, ah, 1.0, "#141c30");
            x += step;
        }
        let mut y = step;
        while y < ah {
            c.line(0.0, y, aw, y, 1.0, "#141c30");
            y += step;
        }
        // a soft round light, made by code (small: sent every time), added over the floor under
        // the player and every bullet
        {
            let n = 32u32;
            let mut px = Vec::with_capacity((n * n * 4) as usize);
            for y in 0..n {
                for x in 0..n {
                    let (dx, dy) = (x as f64 + 0.5 - n as f64 / 2.0, y as f64 + 0.5 - n as f64 / 2.0);
                    let k = (1.0 - (dx * dx + dy * dy).sqrt() / (n as f64 / 2.0)).max(0.0);
                    px.extend([255, 255, 255, (k * k * 255.0) as u8]);
                }
            }
            c.picture("glow", n, n, &px, true);
        }
        c.add_blend(true);
        // every bullet's light in one operation (there can be many)
        let glow = dive_core::canvas::Sprite::picture("glow");
        let at = |k: Kind| -> Vec<[f64; 4]> {
            w.ids_where(|e| e.alive && e.kind == k).iter().filter_map(|&id| w.get(id)).map(|e| [e.x as f64, e.y as f64, 0.0, 1.0]).collect()
        };
        c.sprites(&at(Kind::Player), &glow.clone().scale(3.0).tint("#5aaaff50"));
        c.sprites(&at(Kind::Bullet), &glow.scale(1.2).tint("#ffd27a90"));
        c.add_blend(false);
        // when the game is lost the camera closes in on where the player fell
        if w.g.over {
            if let Some(p) = w.get(w.g.pid) {
                c.camera(p.x as f64, p.y as f64);
                c.zoom(1.5);
            }
        }
        c.over();
        for id in w.ids_where(|e| e.alive && e.kind == Kind::Drone) {
            let e = w.get(id).unwrap();
            let (x, y, r) = (e.x as f64, e.y as f64, e.r as f64 * 1.35);
            // nose toward the velocity, with a small wobble by game time
            let a = (e.vy as f64).atan2(e.vx as f64) + ((w.tick + id * 7) as f64 * 0.15).sin() * 0.25;
            let pt = |da: f64, k: f64| [x + (a + da).cos() * r * k, y + (a + da).sin() * r * k];
            let tri = [pt(0.0, 1.0), pt(2.5, 0.85), pt(-2.5, 0.85)];
            c.poly(&tri, if e.t > 0 { "#ffffff" } else { "#f87171" });
            c.polyline(&tri, true, 1.5, "#7f1d1d");
        }
        if let Some(p) = w.get(w.g.pid).filter(|p| p.alive && (p.fx != 0 || p.fy != 0)) {
            let n = ((p.fx * p.fx + p.fy * p.fy) as f64).sqrt();
            let (ux, uy) = (p.fx as f64 / n, p.fy as f64 / n);
            let (x, y) = (p.x as f64, p.y as f64);
            // a dotted guide, sliding outward with game time
            let phase = (w.tick % 20) as f64 / 20.0;
            let dots: Vec<[f64; 3]> = (0..8).map(|i| {
                let d = p.r as f64 * 2.0 + (i as f64 + phase) * 1400.0;
                [x + ux * d, y + uy * d, 160.0]
            }).collect();
            c.circles(&dots, "#5aaaff70");
        }
        // the arena is dim, and lit around the player and each bullet: the light is a picture of
        // the arena, drawn into (dim, with lights added) and multiplied over everything in it
        let (lw, lh) = (320.0, 320.0 * ah / aw);
        // (how dark: the picture's own colour, white when not dark at all; 44 is "#9096b0")
        let dim = |c0: i64| (255 - (255 - c0) * w.g.dark / 44).clamp(0, 255);
        let dark = format!("#{:02x}{:02x}{:02x}", dim(144), dim(150), dim(176));
        c.begin_picture("light", lw as u32, lh as u32, Some(&dark), true);
        c.add_blend(true);
        let lit = |k: Kind| -> Vec<[f64; 4]> {
            w.ids_where(|e| e.alive && e.kind == k).iter().filter_map(|&id| w.get(id)).map(|e| [e.x as f64 * lw / aw, e.y as f64 * lh / ah, 0.0, 1.0]).collect()
        };
        let glow = dive_core::canvas::Sprite::picture("glow");
        c.sprites(&lit(Kind::Player), &glow.clone().scale(w.g.glow as f64 / 10.0));
        c.sprites(&lit(Kind::Bullet), &glow.scale(1.5).tint("#ffd27a"));
        c.add_blend(false);
        c.end_picture();
        c.blend(dive_core::canvas::Blend::Multiply);
        c.sprite(aw / 2.0, ah / 2.0, &dive_core::canvas::Sprite::picture("light").size(aw, ah));
        c.blend(dive_core::canvas::Blend::Normal);
        // lost: the whole screen loses its colour and wavers
        if w.g.over {
            c.shader("lost", "fn effect(p: Px) -> vec4<f32> {
                let uv = p.uv + vec2<f32>(sin(p.uv.y * 9.0 + u.time * 2.0) * 0.003, 0.0);
                let c = pixel(uv);
                let grey = dot(c.rgb, vec3<f32>(0.299, 0.587, 0.114));
                return vec4<f32>(mix(c.rgb, vec3<f32>(grey), u.v.x), c.a);
            }");
            c.screen_shader("lost", [0.85, 0.0, 0.0, 0.0]);
        }
    }

    fn describe() -> Value {
        let f = |k: Kind| Value::Object(defaults(k));
        json!({
            "config": {
                "level_ext": ".json",
                "about": "Headless deterministic top-down arena shooter core (no tile grid). Positions are \
                          integer entity centres, 100 units per pixel, y grows downward; every body is a circle \
                          of radius r; 60 ticks = 1 s. Enemies (drone, brute) come in waves from the arena's edges \
                          and chase the player; the player fires bullets while aiming.",
                "units": "100 units per pixel; positions are centres",
                "inspect_units": "positions/velocities in units (100 per px); r is the radius",
                "trace_fields": ["x", "y", "vx", "vy", "hp"],
            },
            "commands": [
                {"type": "move", "fields": [["dx", {"enum": [-1, 0, 1]}], ["dy", {"enum": [-1, 0, 1]}]],
                 "doc": "held until changed; y grows downward"},
                {"type": "aim", "fields": [["ax", {"enum": [-1, 0, 1]}], ["ay", {"enum": [-1, 0, 1]}]],
                 "doc": "held until changed; fires every 8 ticks while not (0, 0)"},
                {"type": "tune", "fields": [["key", {"enum": ["dark", "glow"]}], ["value", "int"]],
                 "doc": "a value set by taste in the developer tools: dark 0-100 (how dark the arena is), glow 0-200 (the player's light, tenths)"},
                {"type": "dev_spawn", "fields": [["kind", {"enum": ["drone", "brute"]}], ["n", "int"]],
                 "doc": "developer tools: n (1-50) more enemies of that kind come in from the edges now"},
                {"type": "dev_spawn_at", "fields": [["kind", {"enum": ["drone", "brute"]}], ["x", "int"], ["y", "int"]],
                 "doc": "developer tools: one enemy of that kind at that place in the arena (a click on the tools' map)"},
                {"type": "dev_wave", "fields": [], "doc": "developer tools: the enemies of this wave are gone and the next wave starts"},
                {"type": "dev_heal", "fields": [], "doc": "developer tools: the player's hp is full again"},
            ],
            "prefabs": [
                {"kind": "player", "glyph": null, "map_char": null, "tags": ["controllable", "dynamic"], "count": 1,
                 "fields": f(Kind::Player), "brief": [["hp", "hp"], ["inv?", "inv"]]},
                {"kind": "bullet", "glyph": null, "map_char": null, "tags": ["dynamic"], "fields": f(Kind::Bullet), "brief": []},
                {"kind": "drone", "glyph": null, "map_char": null, "tags": ["dynamic", "enemy"], "fields": f(Kind::Drone),
                 "brief": [["hp", "hp"]]},
                {"kind": "brute", "glyph": null, "map_char": null, "tags": ["dynamic", "enemy"], "fields": f(Kind::Brute),
                 "brief": [["hp", "hp"]]},
            ],
            "globals": Self::globals_json(),
        })
    }

    const DEV_COMMANDS: &'static [&'static str] = &["dev_spawn", "dev_spawn_at", "dev_wave", "dev_heal"];

    /// The tools' map (look.json tools.tabs, {"part": "screen", "name": "map"}): the whole arena
    /// small, whatever the game's camera shows. The chosen entity is ringed, and under the mouse
    /// is said what a click would do.
    fn tool_draw(w: &W, t: &dive_core::Tool, c: &mut dive_core::Canvas) {
        if t.name != "map" {
            return;
        }
        let m = ToolMap::of(w, t);
        c.rect(0.0, 0.0, t.size[0], t.size[1], "#0b0f1c");
        c.rect(m.ox, m.oy, m.w * m.k, m.h * m.k, "#111830");
        c.rect_line(m.ox, m.oy, m.w * m.k, m.h * m.k, 1.0, "#3a4670");
        for id in w.ids_where(|e| e.alive && e.kind != Kind::Bullet) {
            let e = w.get(id).unwrap();
            let (x, y) = m.to_screen(e.x, e.y);
            let (colour, least) = match e.kind {
                Kind::Player => ("#5aaaff", 4.0),
                Kind::Brute => ("#8f5fd6", 3.5),
                _ => ("#e0556a", 2.5),
            };
            let r = (e.r as f64 * m.k).max(least);
            c.circle(x, y, r, colour);
            if t.selected == Some(id) {
                c.circle_line(x, y, r + 3.0, 1.5, "#fbbf24");
            }
        }
        if let Some(p) = t.input.mouse.filter(|p| m.holds(p.x, p.y)) {
            c.line(p.x - 5.0, p.y, p.x + 5.0, p.y, 1.0, "#ffffff");
            c.line(p.x, p.y - 5.0, p.x, p.y + 5.0, 1.0, "#ffffff");
            c.text_left(m.ox + 4.0, m.oy + 3.0, &if dive_core::lang::korean() { format!("클릭: {} 소환 · 오른쪽 클릭: 가까운 적 고르기", m.kind) } else { format!("Click: spawn {} · Right click: select the nearest enemy", m.kind) }, 9.0, "#c8d0e8");
        }
    }

    /// A click on the map: an enemy of the tab's chosen kind there; a right click: the enemy
    /// nearest to it is the tools' chosen one.
    fn tool_input(w: &W, t: &dive_core::Tool) -> Vec<Value> {
        let Some(p) = t.input.mouse.filter(|_| t.name == "map") else { return Vec::new() };
        let m = ToolMap::of(w, t);
        if !m.holds(p.x, p.y) {
            return Vec::new();
        }
        let (x, y) = m.to_world(p.x, p.y);
        if p.left.pressed {
            return vec![json!({"type": "dev_spawn_at", "kind": m.kind, "x": x, "y": y})];
        }
        if p.right.pressed {
            let far = |id: &i64| w.get(*id).map(|e| (e.x - x).pow(2) + (e.y - y).pow(2)).unwrap_or(i64::MAX);
            return w.ids_where(|e| e.alive && e.kind.enemy()).into_iter().min_by_key(far).map(dive_core::Tool::select).into_iter().collect();
        }
        Vec::new()
    }

    fn validate(w: &W, cmd: &Value) -> Result<(), String> {
        let pid = w.g.pid;
        match cmd.get("entity") {
            None => {}
            Some(e) if e.as_i64() == Some(pid) && w.get(pid).is_some() => {}
            Some(e) => return Err(format!("entity {e} is not controllable; controllable entity ids: {pid}")),
        }
        let t = cmd["type"].as_str().unwrap_or("");
        if t == "tune" {
            let most = match cmd["key"].as_str() {
                Some("dark") => 100,
                Some("glow") => 200,
                _ => return Err(format!("tune.key {} is not one of 'dark', 'glow'", cmd["key"])),
            };
            return match cmd["value"].as_i64() {
                Some(v) if (0..=most).contains(&v) => Ok(()),
                _ => Err(format!("tune.value must be a whole number from 0 to {most}")),
            };
        }
        match t {
            "dev_wave" | "dev_heal" => return Ok(()),
            "dev_spawn_at" => {
                if !matches!(cmd["kind"].as_str(), Some("drone" | "brute")) {
                    return Err(format!("dev_spawn_at.kind {} is not one of 'drone', 'brute'", cmd["kind"]));
                }
                let (aw, ah) = arena(w);
                return match (cmd["x"].as_i64(), cmd["y"].as_i64()) {
                    (Some(x), Some(y)) if (0..=aw).contains(&x) && (0..=ah).contains(&y) => Ok(()),
                    _ => Err(format!("dev_spawn_at: x and y must be whole numbers inside the arena (0..{aw}, 0..{ah})")),
                };
            }
            "dev_spawn" => {
                if !matches!(cmd["kind"].as_str(), Some("drone" | "brute")) {
                    return Err(format!("dev_spawn.kind {} is not one of 'drone', 'brute'", cmd["kind"]));
                }
                return match cmd["n"].as_i64() {
                    Some(n) if (1..=50).contains(&n) => Ok(()),
                    _ => Err("dev_spawn.n must be a whole number from 1 to 50".into()),
                };
            }
            _ => {}
        }
        let keys = match t {
            "move" => ["dx", "dy"],
            "aim" => ["ax", "ay"],
            _ => return Err(format!("unknown command type {}; expected 'move', 'aim', 'tune' or the developer tools' 'dev_spawn', 'dev_spawn_at', 'dev_wave', 'dev_heal'", cmd["type"])),
        };
        for k in keys {
            match cmd.get(k) {
                Some(v) if v.is_i64() && (-1..=1).contains(&v.as_i64().unwrap()) => {}
                _ => return Err(format!("{t}.{k} must be -1, 0 or 1")),
            }
        }
        Ok(())
    }

    fn command(w: &mut W, cmd: &Value) {
        let i = |k: &str| cmd[k].as_i64().unwrap_or(0);
        match cmd["type"].as_str() {
            Some("move") => (w.g.dx, w.g.dy) = (i("dx"), i("dy")),
            Some("aim") => (w.g.ax, w.g.ay) = (i("ax"), i("ay")),
            Some("tune") if cmd["key"] == "dark" => w.g.dark = i("value"),
            Some("tune") if cmd["key"] == "glow" => w.g.glow = i("value"),
            // the developer tools' own (DEV_COMMANDS)
            Some("dev_spawn") => {
                let kind = if cmd["kind"] == "brute" { Kind::Brute } else { Kind::Drone };
                for _ in 0..i("n") {
                    spawn_enemy(w, kind);
                }
            }
            Some("dev_spawn_at") => {
                let kind = if cmd["kind"] == "brute" { Kind::Brute } else { Kind::Drone };
                let (x, y) = (i("x"), i("y"));
                let id = w.spawn(|id| Ent { x, y, ..Ent::new(id, kind) });
                w.emit("enemy_spawned", id, || json!({"kind": kind.name()}));
            }
            Some("dev_wave") => {
                for id in w.ids_where(|e| e.alive && e.kind.enemy()) {
                    w.despawn(id);
                }
                (w.g.drones_left, w.g.brutes_left, w.g.spawn_timer) = (0, 0, 0);
            }
            Some("dev_heal") => {
                let pid = w.g.pid;
                if let Some(p) = w.get_mut(pid) {
                    p.hp = p.max_hp;
                }
            }
            _ => {}
        }
    }

    fn systems(w: &mut W) {
        if w.g.over || w.g.completed {
            return;
        }
        intent(w);
        movement(w);
        hits(w);
        waves(w);
    }
}

// ------------------------------------------------------------------ systems
fn intent(w: &mut W) {
    let (dx, dy, ax, ay) = (w.g.dx, w.g.dy, w.g.ax, w.g.ay);
    let pid = w.g.pid;
    let (vx, vy) = toward(dx, dy, P_SPEED);
    let p = w.get_mut(pid).expect("player");
    (p.vx, p.vy) = (vx, vy);
    p.t = (p.t - 1).max(0);
    p.cool = (p.cool - 1).max(0);
    if ax == 0 && ay == 0 {
        return;
    }
    (p.fx, p.fy) = (ax, ay);
    if p.cool > 0 {
        return;
    }
    p.cool = FIRE_EVERY;
    let (bvx, bvy) = toward(ax, ay, B_SPEED);
    let (x, y) = (p.x + ax * (P_R + B_R) * 7 / 10, p.y + ay * (P_R + B_R) * 7 / 10);
    let b = w.spawn(|id| Ent { x, y, vx: bvx, vy: bvy, t: B_LIFE, ..Ent::new(id, Kind::Bullet) });
    w.emit("shot", pid, || json!({"bullet": b}));
}

fn movement(w: &mut W) {
    let (aw, ah) = arena(w);
    let pid = w.g.pid;
    let (px, py) = {
        let p = w.get_mut(pid).expect("player");
        p.x = (p.x + p.vx).clamp(p.r, aw - p.r);
        p.y = (p.y + p.vy).clamp(p.r, ah - p.r);
        (p.x, p.y)
    };
    for id in w.ids_where(|e| e.alive && e.kind != Kind::Player) {
        let e = w.get_mut(id).unwrap();
        match e.kind {
            Kind::Bullet => {
                e.x += e.vx;
                e.y += e.vy;
                e.t -= 1;
                if e.t <= 0 || e.x < -e.r || e.y < -e.r || e.x > aw + e.r || e.y > ah + e.r {
                    w.despawn(id);
                }
            }
            k => {
                let speed = if k == Kind::Drone { DRONE.2 } else { BRUTE.2 };
                (e.vx, e.vy) = toward(px - e.x, py - e.y, speed);
                e.x += e.vx;
                e.y += e.vy;
                e.t = (e.t - 1).max(0);
            }
        }
    }
}

fn hits(w: &mut W) {
    let pid = w.g.pid;
    let enemies = w.ids_where(|e| e.alive && e.kind.enemy());
    for b in w.ids_where(|e| e.alive && e.kind == Kind::Bullet) {
        // the whole way the bullet went this tick, not only where it is now: on its first tick that
        // way starts at the player's centre, so an enemy on top of the player is hit too
        let bb = w.get(b).unwrap();
        let (bx, by, br) = (bb.x, bb.y, bb.r);
        let (ax, ay) = if bb.t >= B_LIFE - 1 {
            let p = w.get(pid).unwrap();
            (p.x, p.y)
        } else {
            (bx - bb.vx, by - bb.vy)
        };
        let Some(hit) = enemies.iter().copied()
            .filter_map(|id| w.get(id).filter(|e| e.alive).and_then(|e| along_path(ax, ay, bx, by, br, e)).map(|at| (at, id)))
            .min().map(|h| h.1) else { continue };
        w.despawn(b);
        let e = w.get_mut(hit).unwrap();
        e.hp -= 1;
        e.t = HURT;
        let (x, y, kind, hp) = (e.x, e.y, e.kind, e.hp);
        if hp > 0 {
            w.emit("enemy_hit", hit, || json!({"hp": hp}));
            continue;
        }
        w.get_mut(hit).unwrap().alive = false;
        let points = if kind == Kind::Drone { DRONE.3 } else { BRUTE.3 };
        w.g.score += points;
        w.emit("enemy_killed", hit, || json!({"kind": kind.name(), "x": x, "y": y, "points": points}));
        w.despawn(hit);
    }
    // enemies that reach the player
    if w.get(pid).unwrap().t > 0 {
        return;
    }
    let touched = w.ids_where(|e| e.alive && e.kind.enemy()).into_iter().find(|&id| touching(w.get(id).unwrap(), w.get(pid).unwrap()));
    if let Some(by) = touched {
        let p = w.get_mut(pid).unwrap();
        p.hp -= 1;
        p.t = INVULN;
        let hp = p.hp;
        w.emit("player_hit", pid, || json!({"hp": hp, "by": by}));
        if hp <= 0 {
            w.g.over = true;
            let score = w.g.score;
            w.emit("game_over", pid, || json!({"score": score}));
        }
    }
}

fn waves(w: &mut W) {
    if w.g.drones_left + w.g.brutes_left == 0 {
        if !w.ids_where(|e| e.alive && e.kind.enemy()).is_empty() {
            return;
        }
        // the wave is beaten: the next one after a pause, or the end
        if w.g.wave >= w.g.waves {
            w.g.completed = true;
            let pid = w.g.pid;
            let score = w.g.score;
            w.emit("level_complete", pid, || json!({"score": score}));
            return;
        }
        if w.g.spawn_timer > 0 {
            w.g.spawn_timer -= 1;
            return;
        }
        let g = &mut w.g;
        g.wave += 1;
        g.drones_left = 2 + 2 * g.wave;
        g.brutes_left = g.wave - 1;
        g.spawn_timer = 0;
        let (wave, n) = (g.wave, g.drones_left + g.brutes_left);
        let pid = g.pid;
        w.emit("wave_started", pid, || json!({"wave": wave, "enemies": n}));
        return;
    }
    let g = &mut w.g;
    if g.spawn_timer > 0 {
        g.spawn_timer -= 1;
        return;
    }
    g.spawn_timer = SPAWN_EVERY;
    // a brute every third spawn while any are left
    let kind = if g.brutes_left > 0 && (g.drones_left == 0 || (g.drones_left + g.brutes_left) % 3 == 0) {
        g.brutes_left -= 1;
        Kind::Brute
    } else {
        g.drones_left -= 1;
        Kind::Drone
    };
    if g.drones_left + g.brutes_left == 0 {
        g.spawn_timer = WAVE_PAUSE; // the pause before the next wave once these are beaten
    }
    spawn_enemy(w, kind);
}

/// The tools' map: the arena fitted into the tool screen.
struct ToolMap {
    /// the arena in entity units
    w: f64,
    h: f64,
    /// screen units per entity unit, and where the arena's corner is on the screen
    k: f64,
    ox: f64,
    oy: f64,
    /// the kind the tab's "kind" control is set to
    kind: &'static str,
}

impl ToolMap {
    fn of(w: &W, t: &dive_core::Tool) -> ToolMap {
        let (aw, ah) = arena(w);
        let (aw, ah) = (aw as f64, ah as f64);
        let k = ((t.size[0] - 8.0) / aw).min((t.size[1] - 8.0) / ah);
        ToolMap { w: aw, h: ah, k, ox: (t.size[0] - aw * k) / 2.0, oy: (t.size[1] - ah * k) / 2.0,
              kind: if t.text("kind") == "brute" { "brute" } else { "drone" } }
    }
    fn to_screen(&self, x: i64, y: i64) -> (f64, f64) {
        (self.ox + x as f64 * self.k, self.oy + y as f64 * self.k)
    }
    fn to_world(&self, sx: f64, sy: f64) -> (i64, i64) {
        (((sx - self.ox) / self.k).round() as i64, ((sy - self.oy) / self.k).round() as i64)
    }
    fn holds(&self, sx: f64, sy: f64) -> bool {
        sx >= self.ox && sy >= self.oy && sx <= self.ox + self.w * self.k && sy <= self.oy + self.h * self.k
    }
}

/// One enemy in from a random place on the arena's edge.
fn spawn_enemy(w: &mut W, kind: Kind) {
    let (aw, ah) = arena(w);
    let side = w.rng.below(4);
    let along = w.rng.below(1000);
    let r = Ent::new(0, kind).r;
    let (x, y) = match side {
        0 => (aw * along / 1000, -r),
        1 => (aw + r, ah * along / 1000),
        2 => (aw * along / 1000, ah + r),
        _ => (-r, ah * along / 1000),
    };
    let id = w.spawn(|id| Ent { x, y, ..Ent::new(id, kind) });
    w.emit("enemy_spawned", id, || json!({"kind": kind.name()}));
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_core::step;

    const LEVEL: &str = r#"{"name": "t", "arena": [64000, 36000], "waves": 2, "entities": [{"kind": "player", "x": 32000, "y": 18000}]}"#;

    /// Swarm's rules with a draw hook that fails.
    struct Boom;
    impl Game for Boom {
        type E = Ent;
        type G = G;
        type Scene = JsonScene;
        const NAME: &'static str = "boom";
        const CUSTOM_DRAW: bool = true;
        fn scene(t: &str, n: &str) -> Result<JsonScene, String> { Swarm::scene(t, n) }
        fn new_globals() -> G { Swarm::new_globals() }
        fn populate(w: &mut W) -> Result<(), String> { Swarm::populate(w) }
        fn after_load(w: &mut W) { Swarm::after_load(w) }
        fn validate(w: &W, c: &Value) -> Result<(), String> { Swarm::validate(w, c) }
        fn command(w: &mut W, c: &Value) { Swarm::command(w, c) }
        fn systems(w: &mut W) { Swarm::systems(w) }
        fn draw(_w: &W, _c: &mut dive_core::Canvas) { panic!("bad draw") }
    }

    #[test]
    fn the_draw_hook_paints_without_touching_the_state() {
        use dive_core::serve::Server;
        std::env::set_var("DIVE_QUIET_PANIC", "1");
        let mut s = Server::<Swarm>::new();
        assert_eq!(s.request(&json!({"op": "describe"}))["custom_draw"], json!(true));
        let made = s.request(&json!({"op": "create", "wid": "w", "level": LEVEL, "name": "t", "seed": 1}));
        s.request(&json!({"op": "run", "wid": "w", "ticks": 300, "inputs": [[0, {"type": "aim", "ax": 1, "ay": 0}]]}));
        let before = s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"].clone();
        let d = s.request(&json!({"op": "draw", "wid": "w", "screen": [960, 540]}));
        assert_eq!(d["ok"], json!(true), "{d}");
        let ops = d["ops"].as_array().unwrap();
        assert!(ops.iter().any(|o| o["op"] == "poly" && o["l"] == "over"), "drones are triangles");
        assert!(ops.iter().any(|o| o["op"] == "line" && o["l"] == "under"), "the floor grid");
        assert!(ops.iter().any(|o| o["op"] == "circles" && o["n"].as_array().unwrap().len() == 24), "the aim guide: 8 dots at once");
        assert!(ops[0]["op"] == "picture" && ops[0]["name"] == "glow", "a picture made by code");
        assert!(ops.iter().any(|o| o["op"] == "sprites" && o["image"] == "@glow" && o["b"] == "add"), "added light");
        assert!(!ops.iter().any(|o| o["op"] == "camera"), "the camera is look.json's until the game is lost");
        assert!(ops.iter().any(|o| o["op"] == "target" && o["name"] == "light"), "a picture drawn into: the light");
        assert!(ops.iter().any(|o| o["into"] == "light" && o["b"] == "add"), "lights added in it");
        assert!(ops.iter().any(|o| o["image"] == "@light" && o["b"] == "multiply" && o["into"].is_null()), "multiplied over the arena");
        assert!(!ops.iter().any(|o| o["op"] == "screen_shader"), "the screen's shader only when the game is lost");
        assert_eq!(s.request(&json!({"op": "draw", "wid": "w", "screen": [960, 540]}))["ops"], d["ops"], "same moment, same picture");
        assert_eq!(s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"], before);
        assert!(made["hash"].is_string());

        // the input hook: the mouse held to the upper right aims there, once; letting go stops
        let mouse = |x: i64, y: i64, down: bool, released: bool| json!({"op": "input", "wid": "w", "input": {
            "mouse": {"x": x, "y": y, "sx": 0, "sy": 0, "left": {"down": down, "released": released}}, "screen": [960, 540]}});
        assert_eq!(s.request(&json!({"op": "describe"}))["custom_input"], json!(true));
        s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[300, {"type": "aim", "ax": 0, "ay": 0}]]}));
        let p = s.request(&json!({"op": "snapshot", "wid": "w"}))["snapshot"]["entities"][0].clone();
        let (px, py) = (p["x"].as_i64().unwrap(), p["y"].as_i64().unwrap());
        let before = s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"].clone();
        let r = s.request(&mouse(px + 5000, py - 5000, true, false));
        assert_eq!(r["cmds"], json!([{"type": "aim", "ax": 1, "ay": -1}]), "{r}");
        assert_eq!(s.request(&mouse(px + 5000, py - 200, true, false))["cmds"], json!([{"type": "aim", "ax": 1, "ay": 0}]));
        assert_eq!(s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"], before, "the hook only reads");
        s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[301, {"type": "aim", "ax": 1, "ay": -1}]]}));
        assert_eq!(s.request(&mouse(px + 5000, py - 5000, true, false))["cmds"], json!([]), "already aiming there");
        assert_eq!(s.request(&mouse(px, py, false, true))["cmds"], json!([{"type": "aim", "ax": 0, "ay": 0}]));
        assert_eq!(s.request(&mouse(px, py, false, false))["cmds"], json!([]), "no button: the keys decide");
        assert_eq!(s.request(&json!({"op": "input", "wid": "w", "input": {"mouse": null}}))["cmds"], json!([]));

        // the sound hook: a kill rings higher when fewer enemies are left; the hum comes with damage
        let before = s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"].clone();
        let r = s.request(&json!({"op": "sound", "wid": "w", "events": [{"type": "enemy_killed"}, {"type": "shot"}, {"type": "unknown"}]}));
        let ops = r["ops"].as_array().unwrap().clone();
        assert_eq!((ops[0]["op"].as_str(), ops[0]["name"].as_str()), (Some("play"), Some("kill")));
        let pitch = ops[0]["pitch"].as_f64().unwrap();
        assert!(pitch > 1.0 && pitch <= 2.0, "{pitch}");
        assert_eq!(ops[1]["name"], "shot", "an event with no sound adds nothing: {ops:?}");
        // by now the player has been hit: the hum is held, louder than its floor
        let hp = s.request(&json!({"op": "snapshot", "wid": "w"}))["snapshot"]["entities"][0]["hp"].as_i64().unwrap();
        assert!(hp < 5, "{hp}");
        assert_eq!((ops[2]["op"].as_str(), ops[2]["id"].as_str()), (Some("hold"), Some("danger")));
        assert!(ops[2]["volume"].as_f64().unwrap() > 0.2);
        assert_eq!(ops[3], json!({"op": "music", "volume": 1.0}));
        assert_eq!(ops.len(), 4);
        assert_eq!(s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"], before, "the sound hook changes nothing");

        // a draw hook that panics is an error, and the world lives on
        let mut b = Server::<Boom>::new();
        b.request(&json!({"op": "create", "wid": "w", "level": LEVEL, "name": "t", "seed": 1}));
        let r = b.request(&json!({"op": "draw", "wid": "w", "screen": [960, 540]}));
        assert!(r["ok"] == json!(false) && r["error"].as_str().unwrap().contains("bad draw"), "{r}");
        assert_eq!(b.request(&json!({"op": "run", "wid": "w", "ticks": 5}))["ok"], json!(true));
    }

    #[test]
    fn isqrt_floors() {
        for n in [0, 1, 2, 3, 4, 15, 16, 17, 99, 100, 1 << 40] {
            let r = isqrt(n);
            assert!(r * r <= n && (r + 1) * (r + 1) > n, "{n}");
        }
    }

    #[test]
    fn waves_come_and_aiming_clears_them() {
        let mut w = Swarm::new_world(LEVEL, "t", 1).unwrap();
        step::<Swarm>(&mut w, &[json!({"type": "aim", "ax": 1, "ay": 0})]).unwrap();
        let mut kinds = std::collections::BTreeSet::new();
        // turn the aim towards the nearest enemy each tick: a perfect turret
        for _ in 0..6000 {
            let pid = w.g.pid;
            let p = w.get(pid).unwrap().clone();
            let near = w.ids_where(|e| e.alive && e.kind.enemy()).into_iter().map(|id| w.get(id).unwrap().clone())
                .min_by_key(|e| (e.x - p.x).pow(2) + (e.y - p.y).pow(2));
            let mut cmds = vec![];
            if let Some(e) = near {
                let s = |d: i64| if d.abs() < 1500 { 0 } else { d.signum() };
                let (ax, ay) = (s(e.x - p.x), s(e.y - p.y));
                if (ax, ay) != (0, 0) && (ax, ay) != (w.g.ax, w.g.ay) {
                    cmds.push(json!({"type": "aim", "ax": ax, "ay": ay}));
                }
            }
            step::<Swarm>(&mut w, &cmds).unwrap();
            for e in w.events.drain(..) {
                kinds.insert(e["type"].as_str().unwrap().to_string());
            }
            if w.g.completed || w.g.over {
                break;
            }
        }
        assert!(kinds.contains("wave_started") && kinds.contains("enemy_killed"), "{kinds:?}");
        assert!(w.g.completed || w.g.over, "the game ends");
        assert!(w.g.score > 0);
    }

    #[test]
    fn an_enemy_on_top_of_the_player_is_shot() {
        for (kind, aim) in [("drone", (1, 0)), ("drone", (-1, 1)), ("brute", (0, -1))] {
            let mut w = Swarm::new_world(LEVEL, "t", 1).unwrap();
            step::<Swarm>(&mut w, &[json!({"type": "dev_spawn_at", "kind": kind, "x": 32000, "y": 18000}),
                json!({"type": "aim", "ax": aim.0, "ay": aim.1})]).unwrap();
            let mut killed = false;
            for _ in 0..40 {
                killed |= w.events.drain(..).any(|e| e["type"] == "enemy_killed" && e["kind"] == kind);
                step::<Swarm>(&mut w, &[]).unwrap();
            }
            assert!(killed, "{kind} {aim:?}");
        }
    }

    #[test]
    fn snapshots_restore_to_the_same_world() {
        let mut w = Swarm::new_world(LEVEL, "t", 3).unwrap();
        step::<Swarm>(&mut w, &[json!({"type": "aim", "ax": 0, "ay": -1}), json!({"type": "move", "dx": 1, "dy": 1})]).unwrap();
        for _ in 0..400 {
            step::<Swarm>(&mut w, &[]).unwrap();
        }
        let r = Swarm::restore(LEVEL, "t", &w.snapshot()).unwrap();
        assert_eq!(r.state_hash(), w.state_hash());
        let (mut a, mut b) = (w, r);
        for _ in 0..300 {
            step::<Swarm>(&mut a, &[]).unwrap();
            step::<Swarm>(&mut b, &[]).unwrap();
        }
        assert_eq!(a.state_hash(), b.state_hash());
    }

    #[test]
    fn bad_levels_are_refused() {
        assert!(Swarm::scene(r#"{"arena": [64000, 36000], "entities": []}"#, "x").is_err());
        assert!(Swarm::scene(r#"{"entities": [{"kind": "player"}]}"#, "x").is_err());
        assert!(Swarm::scene(r#"{"arena": [64000, 36000], "entities": [{"kind": "drone"}]}"#, "x").is_err());
        // an arena the player does not fit in, or too long for the light's picture, would end the first tick or the drawing
        let with = |a: &str| Swarm::scene(&format!(r#"{{"arena": {a}, "entities": [{{"kind": "player", "x": 1500, "y": 1500}}]}}"#), "x");
        assert!(with("[2000, 2000]").is_err() && with("[3000, 30000]").is_err() && with("[3000, 3000]").is_ok(), "{:?}", with("[3000, 3000]").err());
    }

    /// Swarm's rules with a tool screen that fails.
    struct BadTool;
    impl Game for BadTool {
        type E = Ent;
        type G = G;
        type Scene = JsonScene;
        const NAME: &'static str = "badtool";
        fn scene(t: &str, n: &str) -> Result<JsonScene, String> { Swarm::scene(t, n) }
        fn new_globals() -> G { Swarm::new_globals() }
        fn populate(w: &mut W) -> Result<(), String> { Swarm::populate(w) }
        fn after_load(w: &mut W) { Swarm::after_load(w) }
        fn validate(w: &W, c: &Value) -> Result<(), String> { Swarm::validate(w, c) }
        fn command(w: &mut W, c: &Value) { Swarm::command(w, c) }
        fn systems(w: &mut W) { Swarm::systems(w) }
        fn tool_draw(_w: &W, _t: &dive_core::Tool, _c: &mut dive_core::Canvas) { panic!("bad tool picture") }
        fn tool_input(_w: &W, _t: &dive_core::Tool) -> Vec<Value> { panic!("bad tool input") }
    }

    #[test]
    fn the_tools_map_is_drawn_by_the_rules_and_its_clicks_are_commands() {
        use dive_core::serve::Server;
        std::env::set_var("DIVE_QUIET_PANIC", "1");
        let mut s = Server::<Swarm>::new();
        s.request(&json!({"op": "create", "wid": "w", "level": LEVEL, "name": "t", "seed": 1}));
        let hash = |s: &mut Server<Swarm>| s.request(&json!({"op": "snapshot", "wid": "w"}))["hash"].clone();
        let before = hash(&mut s);
        let off = json!({"down": false, "pressed": false, "released": false});
        let on = json!({"down": true, "pressed": true, "released": false});
        let tool = |mouse: Value, selected: Value| json!({"name": "map", "size": [320, 180], "values": {"kind": "brute"}, "selected": selected,
                                                          "input": {"mouse": mouse, "screen": [320, 180]}});
        let at = |x: f64, y: f64, left: &Value, right: &Value| json!({"x": x, "y": y, "sx": x, "sy": y, "left": left, "right": right, "middle": off});
        let draw = |s: &mut Server<Swarm>, t: Value| s.request(&json!({"op": "tool_draw", "wid": "w", "tool": t}));
        let input = |s: &mut Server<Swarm>, t: Value| s.request(&json!({"op": "tool_input", "wid": "w", "tool": t}));

        // the picture: the arena and who is in it, in the screen's own units
        let d = draw(&mut s, tool(Value::Null, Value::Null));
        assert_eq!(d["ok"], json!(true), "{d}");
        let ops = d["ops"].as_array().unwrap();
        assert!(ops.iter().filter(|o| o["op"] == "rect").count() >= 2 && ops.iter().filter(|o| o["op"] == "circle").count() == 1, "the arena and the player: {d}");
        assert!(!ops.iter().any(|o| o["op"] == "text"), "nothing is said while the mouse is elsewhere");
        assert_eq!(draw(&mut s, tool(Value::Null, Value::Null))["ops"], d["ops"], "same moment, same picture");
        // under the mouse: what a click would do, with the tab's chosen kind in it
        let hover = draw(&mut s, tool(at(160.0, 90.0, &off, &off), Value::Null));
        assert!(hover["ops"].as_array().unwrap().iter().any(|o| o["op"] == "text" && o["text"].as_str().unwrap().contains("brute")), "{hover}");

        // a click: an enemy of that kind at that place (the middle of the screen is the middle of the arena)
        let r = input(&mut s, tool(at(160.0, 90.0, &on, &off), Value::Null));
        assert_eq!(r["cmds"], json!([{"type": "dev_spawn_at", "kind": "brute", "x": 32000, "y": 18000}]), "{r}");
        assert_eq!(input(&mut s, tool(at(160.0, 90.0, &off, &off), Value::Null))["cmds"], json!([]), "moving over it asks for nothing");
        assert_eq!(input(&mut s, tool(at(1.0, 1.0, &on, &off), Value::Null))["cmds"], json!([]), "beside the arena");
        assert_eq!(input(&mut s, tool(Value::Null, Value::Null))["cmds"], json!([]));
        assert_eq!(hash(&mut s), before, "the tool's code only reads");
        let ran = s.request(&json!({"op": "run", "wid": "w", "ticks": 1, "inputs": [[0, r["cmds"][0].clone()], [0, {"type": "dev_spawn_at", "kind": "drone", "x": 1000, "y": 1000}]]}));
        assert_eq!(ran["ok"], json!(true), "{ran}");
        let snap = s.request(&json!({"op": "snapshot", "wid": "w"}))["snapshot"].clone();
        let brute = snap["entities"].as_array().unwrap().iter().find(|e| e["kind"] == "brute").expect("the brute is there").clone();
        assert!((brute["x"].as_i64().unwrap() - 32000).abs() < 400 && (brute["y"].as_i64().unwrap() - 18000).abs() < 400, "{brute}");
        // a right click: the nearest enemy is the tools' chosen one, and the picture rings it
        let r = input(&mut s, tool(at(150.0, 95.0, &off, &on), Value::Null));
        assert_eq!(r["cmds"], json!([{"tool": "select", "id": brute["id"]}]), "{r}");
        let rings = |d: &Value| d["ops"].as_array().unwrap().iter().filter(|o| o["op"] == "circle" && !o["width"].is_null()).count();
        let (plain, ringed) = (draw(&mut s, tool(Value::Null, Value::Null)), draw(&mut s, tool(Value::Null, brute["id"].clone())));
        assert_eq!((rings(&plain), rings(&ringed)), (0, 1), "{ringed}");
        // what the rules do not take is refused like any command
        for bad in [json!({"type": "dev_spawn_at", "kind": "boss", "x": 1, "y": 1}), json!({"type": "dev_spawn_at", "kind": "drone", "x": -1, "y": 1}),
                    json!({"type": "dev_spawn_at", "kind": "drone", "x": 1})] {
            assert!(s.request(&json!({"op": "validate", "wid": "w", "cmd": bad}))["error"].as_str().unwrap().contains("dev_spawn_at"));
        }
        // a screen the game does not draw: nothing, and no error
        let other = json!({"name": "graph", "size": [100, 50], "input": {"mouse": at(5.0, 5.0, &on, &off)}});
        assert_eq!(s.request(&json!({"op": "tool_draw", "wid": "w", "tool": other.clone()}))["ops"], json!([]));
        assert_eq!(s.request(&json!({"op": "tool_input", "wid": "w", "tool": other}))["cmds"], json!([]));

        // a tool that fails says so and costs nothing else: the world is there and plays on
        let mut b = Server::<BadTool>::new();
        b.request(&json!({"op": "create", "wid": "w", "level": LEVEL, "name": "t", "seed": 1}));
        let e = b.request(&json!({"op": "tool_draw", "wid": "w", "tool": tool(Value::Null, Value::Null)}));
        assert!(e["ok"] == json!(false) && e["error"].as_str().unwrap().contains("bad tool picture") && e.get("world_dropped").is_none(), "{e}");
        // a server made after this one (another test's, on another thread, or here) does not take the message
        let _later = Server::<Swarm>::new();
        let e = b.request(&json!({"op": "tool_input", "wid": "w", "tool": tool(Value::Null, Value::Null)}));
        assert!(e["error"].as_str().unwrap().contains("bad tool input") && e.get("world_dropped").is_none(), "{e}");
        assert_eq!(b.request(&json!({"op": "run", "wid": "w", "ticks": 5}))["ok"], json!(true));
    }
}
