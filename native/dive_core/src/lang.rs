//! The language a game's own words are shown in, where the game wrote them in two.
//!
//! The rules never ask this: what a game does is the same in every language. It is for the words a game
//! draws for a person (a tool screen's hint, a label), which the window shows in English, or in Korean where
//! the system or `DIVE_LANG` says so. The window says which it is (`set`); a process that was not told goes
//! by `DIVE_LANG` alone and speaks English without it (the rules' own process, a test of a game).

use std::sync::atomic::{AtomicU8, Ordering};

const UNSET: u8 = 0;
const EN: u8 = 1;
const KO: u8 = 2;
static LANG: AtomicU8 = AtomicU8::new(UNSET);

/// Say which language is spoken from here on (the window, once it knows).
pub fn set(korean: bool) {
    LANG.store(if korean { KO } else { EN }, Ordering::Relaxed);
}

/// Is Korean being spoken?
pub fn korean() -> bool {
    match LANG.load(Ordering::Relaxed) {
        UNSET => std::env::var("DIVE_LANG").is_ok_and(|l| l.trim().to_ascii_lowercase().starts_with("ko")),
        l => l == KO,
    }
}

/// One of two wordings of the same thing: the Korean one, the English one.
pub fn t<'a>(ko: &'a str, en: &'a str) -> &'a str {
    if korean() { ko } else { en }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wording_follows_what_was_said_last() {
        set(true);
        assert_eq!(t("a", "b"), "a");
        set(false);
        assert_eq!(t("a", "b"), "b");
    }
}
