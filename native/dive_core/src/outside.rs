//! Outside values: what the rules may know of the world outside the game (the real clock; later
//! files and more), without breaking replay.
//!
//! The rules never read the outside themselves. A game declares what it wants (`Game::OUTSIDE`)
//! and the command that carries it; whoever runs the game live (the window) sends that command,
//! at the start and then every `every` ticks. It is an ordinary command of the game: validated,
//! recorded, in bug reports, replayed as it was. Only declared values are read and recorded. The
//! AI (gateway) can send the same command with any value, to try a time of day.
//!
//! Sources:
//!   "clock"   fields `unix` (seconds since 1970-01-01 UTC) and `offset` (local time's seconds
//!             east of UTC). `Clock` turns them into a date and time.

use serde_json::{json, Value};

/// One declared outside value.
#[derive(Clone, Copy, Debug)]
pub struct Outside {
    pub source: &'static str,
    /// the game's command that receives it (declared in `describe` like any command)
    pub command: &'static str,
    /// ticks between two sendings (60 = every second); at least 1
    pub every: i64,
}

pub fn describe(list: &[Outside]) -> Value {
    Value::Array(list.iter().map(|o| json!({"source": o.source, "command": o.command, "every": o.every.max(1)})).collect())
}

/// The real clock, as the "clock" source's command carries it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub unix: i64,
    pub offset: i64,
}

/// A date and time. weekday: 0 = Monday .. 6 = Sunday.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DateTime {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub weekday: i64,
}

impl Clock {
    /// From a "clock" command; None when its fields are missing or out of range.
    pub fn from_cmd(cmd: &Value) -> Option<Clock> {
        let (unix, offset) = (cmd["unix"].as_i64()?, cmd["offset"].as_i64()?);
        ((0..=253_402_300_799).contains(&unix) && (-64_800..=64_800).contains(&offset)).then_some(Clock { unix, offset })
    }

    pub fn utc(&self) -> DateTime {
        civil(self.unix)
    }

    /// Where the player is.
    pub fn local(&self) -> DateTime {
        civil(self.unix + self.offset)
    }
}

/// Seconds since 1970-01-01 of a date and time (the inverse of `civil`).
pub fn seconds_of(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400 + hour * 3600 + minute * 60 + second
}

fn civil(secs: i64) -> DateTime {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    DateTime { year, month, day, hour: rem / 3600, minute: rem % 3600 / 60, second: rem % 60, weekday: (days + 3).rem_euclid(7) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times() {
        // 2026-12-19 was a Saturday
        let c = Clock { unix: seconds_of(2026, 12, 19, 14, 30, 5), offset: 9 * 3600 };
        assert_eq!(c.utc(), DateTime { year: 2026, month: 12, day: 19, hour: 14, minute: 30, second: 5, weekday: 5 });
        assert_eq!(c.local(), DateTime { year: 2026, month: 12, day: 19, hour: 23, minute: 30, second: 5, weekday: 5 });
        // past midnight where the player is
        let c = Clock { unix: seconds_of(2024, 2, 28, 20, 0, 0), offset: 9 * 3600 };
        assert_eq!((c.local().month, c.local().day, c.local().hour, c.local().weekday), (2, 29, 5, 3), "leap day, a Thursday");
        assert_eq!(Clock { unix: 0, offset: 0 }.utc(), DateTime { year: 1970, month: 1, day: 1, hour: 0, minute: 0, second: 0, weekday: 3 });
        assert_eq!(seconds_of(2000, 3, 1, 0, 0, 0), 951_868_800);
        for s in [0, 86_399, 951_868_800, 1_797_690_605, 4_102_444_800] {
            let d = civil(s);
            assert_eq!(seconds_of(d.year, d.month, d.day, d.hour, d.minute, d.second), s);
        }
    }

    #[test]
    fn commands_out_of_range_are_not_clocks() {
        assert_eq!(Clock::from_cmd(&json!({"type": "clock", "unix": 100, "offset": 3600})), Some(Clock { unix: 100, offset: 3600 }));
        assert_eq!(Clock::from_cmd(&json!({"unix": -1, "offset": 0})), None);
        assert_eq!(Clock::from_cmd(&json!({"unix": 1, "offset": 90_000})), None);
        assert_eq!(Clock::from_cmd(&json!({"unix": 1})), None);
    }
}
