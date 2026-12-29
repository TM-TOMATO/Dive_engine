//! dive_play: the game window for any Dive game (M3). How the game looks and which keys send
//! which commands come from games/<name>/look.json (look.rs); the window talks to the rules only
//! through the serve protocol (backend.rs), 60 ticks per second; F12 files a bug report the MCP
//! gateway replays (session.rs). Two binaries:
//!
//!   <game>-play ...                  a game crate's own window, rules in-process
//!                                    (`dive_play::main::<TheGame>()`): what a player gets
//!   dive-window --serve <exe> ...    the development window: rules in a `<exe> serve` process.
//!                                    With --agent the prompt can go to an AI agent: it writes
//!                                    {"t":"agent","text","report"} / {"t":"agent_stop"} on stdout.
//!                                    With --live it reads control lines on stdin from the
//!                                    launcher (dive/play.py), which watches the sources:
//!                                    {"t": "swap", "exe", "build_id"} new rules at this moment,
//!                                    {"t": "building"}, {"t": "build_failed", "error"},
//!                                    {"t": "look"} look.json, a picture or a sound changed,
//!                                    {"t": "level", "name"} this level's file changed,
//!                                    {"t": "notice", "text"} a line for the user;
//!                                    and it says {"t": "playing", "level", "path"} at the start and
//!                                    when a menu or a save has opened another level
//!
//!   (without --seed, a hand's play begins with a new seed each time; a scripted run with 0)
//!
//!   <game>-play <level file> [--seed N] [--look look.json] [--home DIR] [--build-id ID] [--no-tools]
//!               [--window WxH] [--mute]
//!   <game>-play <level file> --sound NAME=out.wav     one look.json sound (or "music") as a WAV
//!       window; reports go to DIR/bug_reports (default: current directory). The game window shows
//!       only the game; the developer tools are a window of their own, with the bug report prompt
//!       (window.rs). --no-tools: the game alone, as a player gets it
//!   <game>-play --headless <level file> --inputs inputs.json --ticks N --report out.json
//!               [--comment TEXT] [--seed N] [--build-id ID]
//!       no window: the same recording, inputs from a file ([{"tick": t, "cmd": {...}}]); tests
//!       check that such a report replays in the gateway with every hash equal.
//!       [--swap-at T --swap-exe EXE [--swap-replay]]: at tick T continue on EXE's rules, as the
//!       live window does (tests: the game goes on with the same states)
//!   <game>-play <level file> --inputs inputs.json --ticks N --screenshot out.png
//!       window driven by the inputs instead of the keyboard; after N ticks it saves the game window
//!       to out.png (and the developer window to out_tools.png) and exits: lets the AI and tests see them
//!       [--float]: the developer panels stick to the game window as when played (Windows), each
//!       saved by itself (out_tools.png, out_prompt.png, out_menu.png)
//!   ... --devtool
//!       not for a hand: the game's window starts the developer window so, as a process of its
//!       own that talks with it over stdin and stdout (window/far.rs)

pub mod backend;
pub mod expr;
pub mod look;
pub mod tooltabs;
pub mod session;
pub mod synth;
pub mod audio;
pub mod audiofile;
pub mod canvas;
pub mod aseprite;
pub mod clock;
pub mod pad;
pub mod style;
pub mod pack;
pub mod wire;
pub mod lang;
pub mod trace;
mod window;
pub use window::key_known;

use backend::{Backend, InProc, Remote};

use dive_core::Game;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Args {
    pub level: PathBuf,
    /// --seed N (see `Args::seed`)
    pub seed: Option<u64>,
    pub look: Option<PathBuf>,
    pub home: PathBuf,
    pub build_id: Option<String>,
    pub headless: bool,
    pub inputs: Option<PathBuf>,
    pub ticks: i64,
    pub report: Option<PathBuf>,
    pub comment: String,
    pub screenshot: Option<PathBuf>,
    /// the developer window apart from the game's; off with --no-tools: the game alone
    pub tools: bool,
    /// --window WxH: the window's first size (default: look.json "screen"); the game scales to fit
    pub window: Option<[f32; 2]>,
    /// --point X,Y (with --screenshot): point at this game-screen pixel after the ticks, as a
    /// click with the tools' pointer would; what was pointed at is printed as a `pointed` line
    pub point: Option<[f32; 2]>,
    /// --clock "YYYY-MM-DD HH:MM": a game that declares the clock starts at this local time
    /// instead of the real one, and it runs with the game's ticks
    pub clock: Option<i64>,
    /// --menu NAME: open this look.json menu at the start (also in screenshots); --skip-menu: do
    /// not open the start menu
    pub menu: Option<String>,
    pub skip_menu: bool,
    /// --mute: no sound device at all (screenshots and tests never open one either)
    pub mute: bool,
    /// --sound NAME=out.wav: write one look.json sound (or "music") as a WAV and exit
    pub render_sound: Option<(String, PathBuf)>,
    /// the rules run in this `serve` binary (dive-window only)
    pub serve: Option<PathBuf>,
    /// control lines from the launcher on stdin (hot reload)
    pub live: bool,
    /// --agent: the prompt can go to an AI agent the launcher runs (requests on stdout)
    pub agent: bool,
    /// --headless tests of the live swap: at this tick, continue on the rules of `swap_exe`
    pub swap_at: Option<i64>,
    pub swap_exe: Option<PathBuf>,
    /// ... rebuilding the state by replaying the commands instead of handing over the snapshot
    pub swap_replay: bool,
    /// --replay REPORT.json: play this filed report again and look at it on the timeline
    pub replay: Option<PathBuf>,
    /// --look-at TICK: start looking back at this tick (with --replay: default its first tick)
    pub look_at: Option<i64>,
    /// --control FILE: the launcher's control lines (as --live reads them on stdin) from a file
    pub control: Option<PathBuf>,
    /// an exported game (`main_export`): its files are in the executable, no developer tools,
    /// what the player makes goes to their own data folder
    pub exported: bool,
    /// this process is the developer window of the game's window that started it (window/far.rs)
    pub devtool: bool,
    /// --float: a scripted run too has the developer panels stick to the game's window
    pub float: bool,
}

impl Args {
    /// The seed of the play about to start: --seed's; without it a new one for a hand's play, so
    /// what the rules leave to chance (`World::rng`) differs from play to play. The recording and
    /// the saves carry it. Scripted runs start with 0: the same each time.
    pub fn seed(&self) -> u64 {
        let scripted = self.headless || self.inputs.is_some() || self.screenshot.is_some() || self.control.is_some();
        self.seed.unwrap_or_else(|| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
            // (31 bits: a number a person can read out)
            if scripted { 0 } else { now.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33 }
        })
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(2)
}

pub fn parse_args(a: &[String]) -> Result<Args, String> {
    parse_args_for(a, true)
}

/// `need_level` false: an exported game, which has its level inside.
fn parse_args_for(a: &[String], need_level: bool) -> Result<Args, String> {
    let mut out = Args { level: PathBuf::new(), seed: None, look: None, home: PathBuf::from("."), build_id: None,
                         headless: false, inputs: None, ticks: 0, report: None, comment: String::new(), screenshot: None, tools: true,
                         window: None, point: None, clock: None, menu: None, skip_menu: false, mute: false, render_sound: None, serve: None, live: false, agent: false,
                         swap_at: None, swap_exe: None, swap_replay: false, replay: None, look_at: None, control: None, exported: false, devtool: false, float: false };
    let mut it = a.iter().skip(1);
    let mut level = None;
    while let Some(x) = it.next() {
        let mut val = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match x.as_str() {
            "--seed" => out.seed = Some(val("--seed")?.parse().map_err(|_| "--seed: not a number")?),
            "--look" => out.look = Some(val("--look")?.into()),
            "--home" => out.home = val("--home")?.into(),
            "--build-id" => out.build_id = Some(val("--build-id")?),
            "--headless" => out.headless = true,
            "--inputs" => out.inputs = Some(val("--inputs")?.into()),
            "--ticks" => out.ticks = val("--ticks")?.parse().map_err(|_| "--ticks: not a number")?,
            "--report" => out.report = Some(val("--report")?.into()),
            "--comment" => out.comment = val("--comment")?,
            "--screenshot" => out.screenshot = Some(val("--screenshot")?.into()),
            "--no-tools" => out.tools = false,
            "--devtool" => out.devtool = true,
            "--float" => out.float = true,
            "--menu" => out.menu = Some(val("--menu")?),
            "--skip-menu" => out.skip_menu = true,
            "--serve" => out.serve = Some(val("--serve")?.into()),
            "--live" => out.live = true,
            "--agent" => out.agent = true,
            "--swap-at" => out.swap_at = Some(val("--swap-at")?.parse().map_err(|_| "--swap-at: not a number")?),
            "--swap-exe" => out.swap_exe = Some(val("--swap-exe")?.into()),
            "--swap-replay" => out.swap_replay = true,
            "--mute" => out.mute = true,
            "--control" => out.control = Some(val("--control")?.into()),
            "--replay" => out.replay = Some(val("--replay")?.into()),
            "--look-at" => out.look_at = Some(val("--look-at")?.parse().map_err(|_| "--look-at: not a number")?),
            "--sound" => {
                let v = val("--sound")?;
                let (n, p) = v.split_once('=').ok_or("--sound NAME=out.wav")?;
                out.render_sound = Some((n.to_string(), p.into()));
            }
            "--window" => {
                let v = val("--window")?;
                let (w, h) = v.split_once(['x', 'X']).ok_or("--window WIDTHxHEIGHT")?;
                let n = |t: &str| t.trim().parse::<f32>().ok().filter(|x| (160.0..=8192.0).contains(x)).ok_or("--window WIDTHxHEIGHT");
                out.window = Some([n(w)?, n(h)?]);
            }
            "--point" => {
                let v = val("--point")?;
                let (x, y) = v.split_once(',').ok_or("--point X,Y")?;
                let n = |t: &str| t.trim().parse::<f32>().ok().filter(|x| x.is_finite()).ok_or("--point X,Y");
                out.point = Some([n(x)?, n(y)?]);
            }
            "--clock" => out.clock = Some(clock::parse(&val("--clock")?)?),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            s => level = Some(PathBuf::from(s)),
        }
    }
    out.level = match level {
        Some(l) => l,
        None if !need_level => PathBuf::new(),
        None => return Err("which level? give a level file".into()),
    };
    if out.screenshot.is_some() && out.ticks <= 0 && out.replay.is_none() {
        return Err("--screenshot needs --ticks".into());
    }
    Ok(out)
}

/// The build id a report carries. The Python launcher passes the gateway's (dive.recorder.build_id);
/// a game run on its own has only its Rust sources to name.
pub fn build_id(a: &Args) -> String {
    a.build_id.clone().unwrap_or_else(|| format!("rust-{}", dive_core::BUILT_FOR.unwrap_or("unknown")))
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The scripted inputs (--inputs), [{"tick": t, "cmd": {...}}]; empty without the option.
pub fn read_inputs(a: &Args) -> Result<Vec<Value>, String> {
    let Some(p) = &a.inputs else { return Ok(Vec::new()) };
    let text = pack::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let all: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("inputs: {}: {e}", p.display()))?;
    // (one without a tick would never come, and nobody would be told)
    match all.iter().position(|i| i["tick"].as_i64().is_none() || !i["cmd"].is_object()) {
        Some(n) => Err(format!("inputs: number {}: {} is not of the form {{\"tick\": 30, \"cmd\": {{\"type\": \"...\"}}}}", n + 1, all[n])),
        None => Ok(all),
    }
}

/// Runs the headless recording and writes the report; Err on bad inputs or rules errors.
pub fn headless(be: Box<dyn Backend>, a: &Args) -> Result<(), String> {
    let text = pack::read_to_string(&a.level).map_err(|e| format!("{}: {e}", a.level.display()))?;
    let mut s = session::Session::new(be, &text, &stem(&a.level), a.seed())?;
    if let Some(p) = &a.look {      // nothing is drawn, but a look.json the window would refuse is said
        window::look_fits(&look::Look::parse(&pack::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)?, &s.decl)?;
    }
    let inputs = read_inputs(a)?;
    for _ in 0..a.ticks {
        let t = s.tick();
        if a.swap_at == Some(t) {
            let exe = a.swap_exe.as_ref().ok_or("--swap-at needs --swap-exe")?;
            let how = s.swap_with(Box::new(Remote::spawn(exe)?), a.swap_replay)?;
            eprintln!("swapped at tick {t}: {how:?}");
        }
        for i in inputs.iter().filter(|i| i["tick"].as_i64() == Some(t)) {
            s.dispatch(i["cmd"].clone())?;
        }
        s.advance(1, None)?;
    }
    let out = a.report.as_ref().ok_or("--headless needs --report")?;
    let rep = s.make_report(&a.comment, &stem(out), &build_id(a))?;
    session::write_whole(out, rep.to_string()).map_err(|e| format!("{}: {e}", out.display()))
}

/// What makes a backend: restarts (R) and the first start use it.
pub type MakeBackend = Box<dyn Fn() -> Result<Box<dyn Backend>, String>>;

fn start(a: Args, make: MakeBackend) {
    if let Some((name, out)) = &a.render_sound {
        window::write_sound(&a, name, out).unwrap_or_else(|e| fail(&e));
        return;
    }
    if a.headless {
        let be = make().unwrap_or_else(|e| fail(&e));
        headless(be, &a).unwrap_or_else(|e| fail(&e));
        return;
    }
    window::run(a, make);
}

/// A game crate's own window (`<game>-play`): the rules in this process.
pub fn main<GM: Game + 'static>() {
    let argv: Vec<String> = std::env::args().collect();
    let a = parse_args(&argv).unwrap_or_else(|e| fail(&e));
    start(a, Box::new(|| Ok(Box::new(InProc::<GM>::new()) as Box<dyn Backend>)));
}

/// The development window (`dive-window --serve <exe>`): the rules in a serve process.
pub fn main_dev() {
    let argv: Vec<String> = std::env::args().collect();
    let a = parse_args(&argv).unwrap_or_else(|e| fail(&e));
    let exe = a.serve.clone().unwrap_or_else(|| fail("dive-window needs --serve <game binary>"));
    start(a, Box::new(move || Ok(Box::new(Remote::spawn(&exe)?) as Box<dyn Backend>)));
}

/// A game crate's window binary, whole: `dive_play::play!(my_game::MyGame);` in src/play.rs.
/// Built with the crate's `export` feature it is the exported game, its files inside
/// (`dive/export.py` sets DIVE_PACK to the pack it made); otherwise the `<game>-play` window.
#[macro_export]
macro_rules! play {
    ($game:ty) => {
        fn main() {
            #[cfg(feature = "export")]
            $crate::main_export::<$game>(include_bytes!(env!("DIVE_PACK")));
            #[cfg(not(feature = "export"))]
            $crate::main::<$game>();
        }
    };
}

/// A startup error of an exported game: a player started it with a double click and sees no
/// terminal, so on Windows it is a message box (unless the run is a scripted one).
pub(crate) fn fail_export(msg: &str, quiet: bool) -> ! {
    eprintln!("error: {msg}");
    #[cfg(windows)]
    if !quiet {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (text, caption) = (wide(msg), wide(crate::lang::t("오류", "Error")));
        // SAFETY: both strings are NUL-terminated UTF-16 that live through the call; no owner window
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), 0x10);
        }
    }
    let _ = quiet;
    std::process::exit(2)
}

/// Are the pictures that the game's own drawing names at this moment among the packed files? Only
/// here is it asked: names in code are not in look.json, and the maker's Windows opens
/// `cards/ace.png` for `cards/Ace.png` where the pack (and Linux) does not. A player would see
/// nothing there, and no word.
fn pictures_packed(s: &mut session::Session, look: &look::Look) -> Result<(), String> {
    if !s.custom_draw {
        return Ok(());
    }
    let d = s.draw_ops(look.screen.size).and_then(canvas::parse_owned).map_err(|e| format!("the drawing code at tick {}: {e}", s.tick()))?;
    for op in &d.ops {
        let (canvas::Shape::Sprite { image, .. } | canvas::Shape::Sprites { image, .. }) = &op.shape else { continue };
        if image.starts_with('@') || pack::is_file(&pack::path(image)) {
            continue;
        }
        let like = pack::files().into_iter().map(|f| f.0).find(|f| f.to_lowercase() == image.to_lowercase());
        return Err(match like {
            Some(f) => format!("the drawing code names the picture {image:?}, but the file is {f:?}: write both the same (capital letters count in the exported game)"),
            None => format!("the drawing code names the picture {image:?}, which is not among the game's files"),
        });
    }
    Ok(())
}

/// What `--check` does: the pack is read, look.json is read as the window reads it, the start
/// level is played for `ticks` ticks without a window, and the pictures its drawing code names at
/// the first and the last of them are looked for; then each level that a menu goes to is opened. One
/// JSON line for the exporter.
pub fn check<GM: Game + 'static>(a: &Args, manifest: &Value, ticks: i64) -> Result<Value, String> {
    let look = a.look.clone().unwrap_or_else(|| pack::path("look.json"));
    let look = look::Look::parse(&pack::read_to_string(&look).map_err(|e| format!("look.json: {e}"))?)?;
    let text = pack::read_to_string(&a.level).map_err(|e| format!("{}: {e}", a.level.display()))?;
    let mut s = session::Session::new(Box::new(InProc::<GM>::new()), &text, &stem(&a.level), a.seed.unwrap_or(0))?;
    window::look_fits(&look, &s.decl)?;
    pictures_packed(&mut s, &look)?;
    s.advance(ticks, None)?;
    pictures_packed(&mut s, &look)?;
    // (the levels a menu goes to: a player would choose one that does not open, and nothing would happen)
    for item in look.menus.values().flat_map(|m| &m.items) {
        let Ok(look::Action::Level(name)) = item.action() else { continue };
        let file = a.level.with_file_name(format!("{name}.{}", a.level.extension().unwrap_or_default().to_string_lossy()));
        pack::read_to_string(&file).map_err(|e| e.to_string())
            .and_then(|text| session::Session::new(Box::new(InProc::<GM>::new()), &text, &name, 0))
            .map_err(|e| format!("level {name}, which a menu goes to: {e}"))?;
    }
    let files = pack::files();
    Ok(serde_json::json!({
        "ok": true,
        "game": s.game,
        "level": manifest["level"],
        "build_id": build_id(a),
        "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        "files": files.len(),
        "bytes": files.iter().map(|f| f.1).sum::<usize>(),
        "tick": s.tick(),
        "hash": dive_core::world::hash_snapshot(&s.full_snap()?),
    }))
}

/// An exported game (`play!` with the crate's `export` feature): `pack` holds its files.
///
///   <Game> [--window WxH] [--mute] [--seed N] [--home DIR] [--skip-menu]
///   <Game> --check [TICKS]     no window: read everything, play the start level, print the state's hash
///   <Game> --notices           print the notices of what is inside (licences)
///   and, for tests, what `<game>-play` takes: --headless, --inputs, --ticks, --screenshot, --report
pub fn main_export<GM: Game + 'static>(pack_bytes: &[u8]) {
    let argv: Vec<String> = std::env::args().collect();
    let scripted = argv.iter().any(|a| matches!(a.as_str(), "--check" | "--notices" | "--headless" | "--screenshot" | "--inputs" | "--control" | "--report"));
    let fail = |e: &str| -> ! { fail_export(e, scripted) };
    pack::set(pack_bytes).unwrap_or_else(|e| fail(&e));
    let manifest: Value = pack::read_to_string(&pack::path("export.json")).map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        .unwrap_or_else(|e| fail(&format!("export.json: {e}")));
    if argv.iter().any(|a| a == "--notices") {
        print!("{}", pack::read_to_string(&pack::path("NOTICES.txt")).unwrap_or_default());
        return;
    }
    // --check [TICKS] is ours; the rest goes to the usual options
    let mut rest: Vec<String> = Vec::new();
    let mut check_ticks = None;
    let mut it = argv.iter().peekable();
    while let Some(x) = it.next() {
        if x == "--check" {
            check_ticks = Some(it.next_if(|n| n.parse::<i64>().is_ok()).and_then(|n| n.parse().ok()).unwrap_or(600));
        } else {
            rest.push(x.clone());
        }
    }
    let home_given = rest.iter().any(|a| a == "--home");
    let mut a = parse_args_for(&rest, false).unwrap_or_else(|e| fail(&e));
    if a.level.as_os_str().is_empty() {
        a.level = pack::path(manifest["level"].as_str().unwrap_or_else(|| fail("export.json: no level")));
    }
    a.look.get_or_insert_with(|| pack::path("look.json"));
    if !home_given {
        a.home = pack::user_dir(manifest["id"].as_str().unwrap_or("dive-game"));
    }
    if a.build_id.is_none() {
        a.build_id = manifest["build_id"].as_str().map(str::to_string);
    }
    // a player's game: none of the developer's tools, whatever the options say
    dive_core::refuse_dev_commands();
    a.exported = true;
    a.tools = false;
    (a.serve, a.live, a.agent, a.replay) = (None, false, false, None);
    (a.swap_at, a.swap_exe, a.look_at) = (None, None, None);
    if let Some(ticks) = check_ticks {
        match check::<GM>(&a, &manifest, ticks) {
            Ok(v) => println!("{v}"),
            Err(e) => {
                println!("{}", serde_json::json!({"ok": false, "error": e}));
                std::process::exit(1);
            }
        }
        return;
    }
    start(a, Box::new(|| Ok(Box::new(InProc::<GM>::new()) as Box<dyn Backend>)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command that would never be given is said before the run, by its number.
    #[test]
    fn a_file_of_inputs_that_is_not_of_the_right_form_is_refused() {
        let file = std::env::temp_dir().join(format!("dive_inputs_{}.json", std::process::id()));
        let args = parse_args_for(&["game".to_string(), "--inputs".into(), file.display().to_string()], false).unwrap();
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            read_inputs(&args)
        };
        // (as a bug report's input_history has them, too)
        assert_eq!(read(r#"[{"tick": 0, "cmd": {"type": "a"}}, {"tick": 30, "src": "human", "cmd": {"type": "b"}}]"#).unwrap().len(), 2);
        assert_eq!(read("[]").unwrap().len(), 0);
        assert_eq!(read("\u{feff}[]").unwrap().len(), 0, "(the mark some editors put before the text)");
        let good = r#"{"tick": 3, "cmd": {"type": "a"}}"#;
        for wrong in [r#"{"at": 3, "cmd": {"type": "a"}}"#, r#"{"tick": 3, "command": {"type": "a"}}"#, r#"{"tick": 1.5, "cmd": {}}"#, r#"{"tick": 3, "cmd": "a"}"#, "3"] {
            let e = read(&format!("[{good}, {wrong}]")).unwrap_err();
            assert!(e.contains("number 2") && e.contains(r#"{"tick": 30, "cmd":"#), "{wrong}: {e}");
        }
        assert!(read("{}").unwrap_err().starts_with("inputs: "));
        std::fs::remove_file(&file).unwrap();
        assert!(read_inputs(&args).unwrap_err().contains("dive_inputs_"));
    }
}
