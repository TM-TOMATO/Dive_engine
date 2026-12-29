//! The real clock for games that declare it (dive_core::outside "clock"): seconds since 1970 UTC
//! and how far local time is from UTC. With --clock "YYYY-MM-DD HH:MM" the game instead starts at
//! that local time and it runs with the game's ticks (to try a time of day, and for tests).

use std::time::{SystemTime, UNIX_EPOCH};

/// (unix seconds, local offset in seconds east of UTC) for the game at `tick`.
pub fn now(fixed: Option<i64>, tick: i64) -> (i64, i64) {
    match fixed {
        Some(start) => (start + tick / 60, 0),
        None => {
            let unix = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            (unix, local_offset(unix))
        }
    }
}

/// "YYYY-MM-DD HH:MM" (or with a T) -> seconds since 1970, read as given (offset 0).
pub fn parse(s: &str) -> Result<i64, String> {
    let bad = || format!("--clock: \"YYYY-MM-DD HH:MM\", not {s:?}");
    let (date, time) = s.trim().split_once([' ', 'T']).ok_or_else(bad)?;
    let d: Vec<i64> = date.split('-').map(|p| p.parse().map_err(|_| bad())).collect::<Result<_, _>>()?;
    let t: Vec<i64> = time.split(':').map(|p| p.parse().map_err(|_| bad())).collect::<Result<_, _>>()?;
    match (d.as_slice(), t.as_slice()) {
        (&[y, mo, da], &[h, mi]) if (1970..=9999).contains(&y) && (1..=12).contains(&mo) && (1..=31).contains(&da)
            && (0..24).contains(&h) && (0..60).contains(&mi) => {
            let secs = dive_core::outside::seconds_of(y, mo, da, h, mi, 0);
            // a day the month does not have (31 February) would silently become another date
            let back = dive_core::Clock { unix: secs, offset: 0 }.utc();
            if (back.month, back.day) != (mo, da) { Err(bad()) } else { Ok(secs) }
        }
        _ => Err(bad()),
    }
}

#[cfg(windows)]
fn local_offset(_unix: i64) -> i64 {
    // kernel32 (always linked): the bias in minutes west of UTC, with daylight time when active
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }
    let mut tz = TimeZoneInformation { bias: 0, standard_name: [0; 32], standard_date: [0; 8], standard_bias: 0,
                                       daylight_name: [0; 32], daylight_date: [0; 8], daylight_bias: 0 };
    // SAFETY: the struct is the layout the function fills; it writes nothing else
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let extra = match id {
        1 => tz.standard_bias,
        2 => tz.daylight_bias,
        _ => 0,
    };
    -((tz.bias + extra) as i64) * 60
}

#[cfg(unix)]
fn local_offset(unix: i64) -> i64 {
    // libc (always linked): the local date and time of this moment, compared with UTC's
    #[repr(C)]
    struct Tm {
        sec: i32, min: i32, hour: i32, mday: i32, mon: i32, year: i32, wday: i32, yday: i32, isdst: i32,
        gmtoff: std::ffi::c_long,
        zone: *const std::ffi::c_char,
    }
    extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    // SAFETY: time_t is 64 bits on the 64-bit platforms this builds for; Tm is glibc's and
    // macOS's struct tm, which localtime_r fills
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    if unsafe { localtime_r(&unix, &mut tm) }.is_null() {
        return 0;
    }
    let local = dive_core::outside::seconds_of(tm.year as i64 + 1900, tm.mon as i64 + 1, tm.mday as i64, tm.hour as i64, tm.min as i64, tm.sec as i64);
    local - unix
}

#[cfg(not(any(windows, unix)))]
fn local_offset(_unix: i64) -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_clock_runs_with_the_ticks() {
        let start = parse("2026-12-24 23:59").unwrap();
        assert_eq!(parse("2026-12-24T23:59").unwrap(), start);
        assert_eq!(now(Some(start), 0), (start, 0));
        assert_eq!(now(Some(start), 60 * 90), (start + 90, 0));
        for bad in ["2026-12-24", "2026-13-01 10:00", "soon", "2026-12-24 25:00"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_real_clock_is_now_and_its_offset_is_a_time_zone() {
        let (unix, offset) = now(None, 0);
        assert!(unix > 1_700_000_000);
        assert!((-14 * 3600..=14 * 3600).contains(&offset) && offset % 900 == 0, "{offset}");
    }
}
