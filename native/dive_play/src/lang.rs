//! The language of the engine's own words: English, or Korean where the system or `DIVE_LANG` says so.
//!
//! A game's words (its menus, its tabs, its level names) are the game's and are not touched here. This is
//! for what the engine itself says: the developer window, notices, errors about `look.json`, and the
//! default words of a player's screens (key settings, the report box) that a game has not written over.
//!
//! `DIVE_LANG=ko` or `DIVE_LANG=en` decides. Without it the system's language does: Korean on a Korean
//! system, English everywhere else.

use std::sync::atomic::{AtomicU8, Ordering};

const UNSET: u8 = 0;
const EN: u8 = 1;
const KO: u8 = 2;
static LANG: AtomicU8 = AtomicU8::new(UNSET);
// (a test that speaks the other language does so for itself, not for the tests that run beside it)
#[cfg(test)]
thread_local!(static HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) });

/// Is the engine speaking English?
pub fn en() -> bool {
    #[cfg(test)]
    if let Some(korean) = HERE.get() {
        return !korean;
    }
    match LANG.load(Ordering::Relaxed) {
        UNSET => {
            let found = if found_korean() { KO } else { EN };
            LANG.store(found, Ordering::Relaxed);
            dive_core::lang::set(found == KO);   // (the words a game wrote in two languages follow)
            found == EN
        }
        l => l == EN,
    }
}

/// One of two wordings of the same thing.
pub fn t(ko: &'static str, en_: &'static str) -> &'static str {
    if en() { en_ } else { ko }
}

/// Say which language to speak from here on (a test of the other language; a launcher that was told).
pub fn set(korean: bool) {
    #[cfg(test)]
    HERE.set(Some(korean));
    #[cfg(not(test))]
    LANG.store(if korean { KO } else { EN }, Ordering::Relaxed);
    dive_core::lang::set(korean);
}

/// What `DIVE_LANG`, or a locale name like `ko_KR.UTF-8`, asks for.
fn named(name: &str) -> Option<bool> {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() || n == "c" || n == "posix" {
        return None;
    }
    Some(n.starts_with("ko"))
}

fn found_korean() -> bool {
    // (the engine's own tests were written against the Korean words, whatever this machine speaks)
    if cfg!(test) {
        return true;
    }
    if let Some(k) = std::env::var("DIVE_LANG").ok().as_deref().and_then(named) {
        return k;
    }
    system_korean()
}

#[cfg(windows)]
fn system_korean() -> bool {
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // (the low ten bits are the language; 0x12 is Korean)
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x12 }
}

#[cfg(not(windows))]
fn system_korean() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().as_deref().and_then(named)).unwrap_or(false)
}

/// `format!` in the language being spoken: the Korean wording, the English wording, then the arguments.
#[macro_export]
macro_rules! say {
    ($ko:literal, $en:literal $(, $($a:tt)*)?) => {
        if $crate::lang::en() { format!($en $(, $($a)*)?) } else { format!($ko $(, $($a)*)?) }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_is_named_by_its_first_letters_and_c_names_none() {
        assert_eq!(named("ko"), Some(true));
        assert_eq!(named("ko_KR.UTF-8"), Some(true));
        assert_eq!(named("en_US.UTF-8"), Some(false));
        assert_eq!(named("C"), None);
        assert_eq!(named(""), None);
    }

    #[test]
    fn a_test_speaks_korean_until_it_says_otherwise_and_then_for_itself_alone() {
        let beside = || std::thread::spawn(|| t("닫기", "Close")).join().unwrap();
        assert_eq!((t("닫기", "Close"), beside()), ("닫기", "닫기"), "DIVE_LANG: {:?}", std::env::var("DIVE_LANG"));
        set(false);
        assert_eq!((t("닫기", "Close"), beside()), ("Close", "닫기"));
        // the same where the shell says English: in a process of its own, for the variable is one for all tests
        if std::env::var("DIVE_LANG").as_deref() != Ok("en") {
            let me = std::thread::current().name().unwrap().to_string();
            let again = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &me]).env("DIVE_LANG", "en").output().unwrap();
            let said = String::from_utf8_lossy(&again.stdout);
            assert!(said.contains("1 passed"), "{said}");
        }
    }

    /// A game's own words written in two languages (look_json.md, "Words in two languages").
    #[test]
    fn a_text_a_game_wrote_in_two_languages_is_shown_in_the_one_spoken() {
        let text = r##"{"title": {"ko": "분대", "en": "Squad"}, "background": "#101010",
            "tools": {"suggest": [{"ko": "더 느리게", "en": "Slower"}, "as it is"]}}"##;
        for (korean, title, first) in [(true, "분대", "더 느리게"), (false, "Squad", "Slower")] {
            set(korean);
            let look = crate::look::Look::parse(text).unwrap();
            assert_eq!((look.title.as_str(), look.tools.suggest[0].as_str(), look.tools.suggest[1].as_str()), (title, first, "as it is"));
            assert_eq!(look.text, text, "the file is kept as it was written");
        }
        // one language alone is not a text, and a look that has none still names the line of what is wrong
        assert!(crate::look::Look::parse(r#"{"title": {"ko": "분대"}}"#).is_err());
        assert!(crate::look::Look::parse("{\n\"nope\": 1}").unwrap_err().contains("line 2"));
    }

    /// The win message and the key screen's words, as both pages on look.json say it ("overlays", "texts").
    #[test]
    fn the_words_a_game_leaves_alone_are_in_the_language_of_the_players_system() {
        let pages = [include_str!("../../../docs/dev/look_json.md"), include_str!("../../../docs/dev/ko/look_json.md")];
        for (korean, clear, hint) in [(false, "Clear!", "↑↓ choose · Enter or click change · Backspace reset · Esc or a click outside: back"), (true, "클리어!", "↑↓ 고르기 · Enter나 클릭 바꾸기 · Backspace 처음 값 · Esc나 바깥 클릭 돌아가기")] {
            set(korean);
            let look = crate::look::Look::parse("{}").unwrap();
            let said = look.overlays[0].text.render(&crate::expr::Ctx::new(&Default::default(), &Default::default()));
            assert_eq!((said.as_str(), look.text("keys_hint")), (clear, hint));
            assert!(pages.iter().all(|p| p.contains(&format!("\"{clear}\""))), "a page does not name {clear:?}");
        }
    }
}
