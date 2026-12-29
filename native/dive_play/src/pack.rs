//! An exported game's files, inside its executable (M5, docs/dev/exporting.md). `dive/export.py`
//! makes the pack from the game folder; the game's window binary is built with it
//! (`dive_play::play!`, feature `export`) and hands it to `set` before anything is read.
//!
//! A path under `pack:` is read from the pack, any other from the disk, so the window reads
//! every file of a game through `read` and does not care which it is: `pack:/look.json`,
//! `pack:/levels/arena.json`, and what look.json names beside itself.
//!
//!   pack file = "DIVEPACK1\n" + zlib(entries)
//!   entry     = u32 LE path length, path (UTF-8, "/" between folders), u64 LE length, bytes

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const ROOT: &str = "pack:";
const MAGIC: &[u8] = b"DIVEPACK1\n";

static PACK: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();

/// The files of a pack, by path.
pub fn parse(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let body = bytes.strip_prefix(MAGIC).ok_or("not a game pack (or one made by another version of the engine)")?;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(body).read_to_end(&mut raw).map_err(|e| format!("the game pack is damaged: {e}"))?;
    let mut out = BTreeMap::new();
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], String> {
        let end = at.checked_add(n).filter(|e| *e <= raw.len()).ok_or("the game pack is damaged: it ends early")?;
        let s = &raw[at..end];
        at = end;
        Ok(s)
    };
    loop {
        let n = match take(4) {
            Ok(b) => u32::from_le_bytes(b.try_into().unwrap()) as usize,
            Err(_) => break,
        };
        let path = String::from_utf8(take(n)?.to_vec()).map_err(|_| "the game pack is damaged: a file name is not text")?;
        let len = u64::from_le_bytes(take(8)?.try_into().unwrap());
        let data = take(usize::try_from(len).map_err(|_| "the game pack is damaged: a file is too large")?)?.to_vec();
        out.insert(path, data);
    }
    Ok(out)
}

/// This process is an exported game with these files. Once, before anything is read.
pub fn set(bytes: &[u8]) -> Result<(), String> {
    let files = parse(bytes)?;
    PACK.set(files).map_err(|_| "the game pack was already set".to_string())
}

pub fn packed() -> bool {
    PACK.get().is_some()
}

/// The name in the pack of a path under `pack:` ("pack:/levels\\a.json" -> "levels/a.json");
/// None for a path on the disk, and for one that leaves the pack ("..").
fn key(path: &Path) -> Option<String> {
    let s = path.to_string_lossy().replace('\\', "/");
    let rest = s.strip_prefix(ROOT)?;
    let mut parts: Vec<&str> = Vec::new();
    for p in rest.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

/// Is the path inside the pack (whether or not such a file is there)?
pub fn inside(path: &Path) -> bool {
    path.to_string_lossy().starts_with(ROOT)
}

/// The file's bytes: from the pack for a path under `pack:`, else from the disk.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    if !inside(path) {
        return std::fs::read(path);
    }
    key(path).and_then(|k| PACK.get()?.get(&k).cloned())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not among the game's files"))
}

/// The file's text, without the mark of its encoding (U+FEFF) that some editors on Windows put before
/// it: nobody sees it there, and no JSON begins with it.
pub fn read_to_string(path: &Path) -> std::io::Result<String> {
    let mut text = String::from_utf8(read(path)?).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "not text (UTF-8)"))?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

pub fn is_file(path: &Path) -> bool {
    if !inside(path) {
        return path.is_file();
    }
    key(path).is_some_and(|k| PACK.get().is_some_and(|p| p.contains_key(&k)))
}

/// A path in the pack.
pub fn path(name: &str) -> PathBuf {
    PathBuf::from(format!("{ROOT}/{name}"))
}

/// What the pack holds: (path, bytes), by path.
pub fn files() -> Vec<(String, usize)> {
    PACK.get().map(|p| p.iter().map(|(k, v)| (k.clone(), v.len())).collect()).unwrap_or_default()
}

/// Where an exported game keeps what a player makes (saves, keys, settings, reports): the
/// user's own data folder, in a folder named after the game. Never beside the executable, which
/// may sit where nothing can be written.
pub fn user_dir(id: &str) -> PathBuf {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    user_dir_from(id, std::env::consts::OS, &env)
}

fn user_dir_from(id: &str, os: &str, env: &dyn Fn(&str) -> Option<PathBuf>) -> PathBuf {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    let id = if id.is_empty() { "dive-game".to_string() } else { id };
    let base = match os {
        "windows" => env("APPDATA"),
        "macos" => env("HOME").map(|h| h.join("Library").join("Application Support")),
        _ => env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local").join("share"))),
    };
    // (no such folder known: beside where the game was started)
    base.unwrap_or_else(|| PathBuf::from(".")).join(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    pub(crate) fn make(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut raw = Vec::new();
        for (p, d) in files {
            raw.extend((p.len() as u32).to_le_bytes());
            raw.extend(p.as_bytes());
            raw.extend((d.len() as u64).to_le_bytes());
            raw.extend(*d);
        }
        let mut z = flate2::write::ZlibEncoder::new(MAGIC.to_vec(), flate2::Compression::default());
        z.write_all(&raw).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn a_pack_gives_back_its_files_and_says_when_it_is_damaged() {
        let bytes = make(&[("look.json", b"{}"), ("levels/a.json", b"[1]"), ("empty", b"")]);
        let p = parse(&bytes).unwrap();
        assert_eq!(p.keys().collect::<Vec<_>>(), ["empty", "levels/a.json", "look.json"]);
        assert_eq!(p["levels/a.json"], b"[1]");
        assert!(parse(b"something else").unwrap_err().contains("not a game pack"));
        assert!(parse(&bytes[..bytes.len() - 6]).unwrap_err().contains("damaged"));
        // cut inside an entry (after inflating): said, not read as a shorter file
        let mut raw = Vec::new();
        raw.extend(9u32.to_le_bytes());
        raw.extend(b"look.json");
        raw.extend(100u64.to_le_bytes());
        raw.extend(b"{}");
        let mut z = flate2::write::ZlibEncoder::new(MAGIC.to_vec(), flate2::Compression::default());
        z.write_all(&raw).unwrap();
        assert!(parse(&z.finish().unwrap()).unwrap_err().contains("ends early"));
    }

    #[test]
    fn paths_in_the_pack_and_out_of_it() {
        assert_eq!(key(Path::new("pack:/look.json")).as_deref(), Some("look.json"));
        assert_eq!(key(&path("levels/a.json").with_file_name("b.json")).as_deref(), Some("levels/b.json"));
        assert_eq!(key(&path("levels/a.json").parent().unwrap().parent().unwrap().join("look.json")).as_deref(), Some("look.json"));
        assert_eq!(key(&path("look.json").parent().unwrap().join("sprites").join("../sounds/hit.wav")).as_deref(), Some("sounds/hit.wav"));
        assert_eq!(key(Path::new("pack:/../secret")), None, "nothing above the pack");
        assert_eq!(key(Path::new("levels/a.json")), None, "a path on the disk");
        assert!(inside(Path::new("pack:/x")) && !inside(Path::new("C:/pack/x")));
        // no pack set in this test process: a pack path is simply not there
        assert!(!is_file(&path("look.json")));
        assert_eq!(read(&path("look.json")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn a_mark_that_an_editor_put_before_a_text_is_not_part_of_it() {
        let file = std::env::temp_dir().join(format!("dive_mark_{}.json", std::process::id()));
        for text in ["{\"a\": 1}", ""] {
            for mark in ["", "\u{feff}"] {
                std::fs::write(&file, format!("{mark}{text}")).unwrap();
                assert_eq!(read_to_string(&file).unwrap(), text);
            }
        }
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn what_a_player_makes_goes_to_their_own_data_folder() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| PathBuf::from(p.1));
        assert_eq!(user_dir_from("swarm", "windows", &env(&[("APPDATA", "C:/Users/a/AppData/Roaming")])), PathBuf::from("C:/Users/a/AppData/Roaming").join("swarm"));
        assert_eq!(user_dir_from("swarm", "linux", &env(&[("HOME", "/home/a")])), PathBuf::from("/home/a/.local/share/swarm"));
        assert_eq!(user_dir_from("swarm", "linux", &env(&[("HOME", "/home/a"), ("XDG_DATA_HOME", "/data")])), PathBuf::from("/data/swarm"));
        assert_eq!(user_dir_from("swarm", "macos", &env(&[("HOME", "/Users/a")])), PathBuf::from("/Users/a/Library/Application Support/swarm"));
        assert_eq!(user_dir_from("../x y", "linux", &env(&[("HOME", "/home/a")])), PathBuf::from("/home/a/.local/share/xy"), "only a plain name");
        assert_eq!(user_dir_from("", "linux", &env(&[])), PathBuf::from("./dive-game"));
    }
}
