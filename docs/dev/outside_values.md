# Outside values: how rules see what is outside the game

English · [한국어](ko/outside_values.md)

Rules see only the state and the commands. That is what makes a report replay. A value from outside the game, such as the real time of day, reaches the rules **as a command**. Commands are in the recording, so a replay runs on the values that were received then.

Only the outside values a game declares are read and recorded. Without a declaration the engine does not read the value, and it is not in a report.

## 1. How to use it

**Declare it.** What, by which command, and every how many ticks.

```rust
const OUTSIDE: &'static [Outside] = &[Outside { source: "clock", command: "clock", every: 3600 }]; // once a minute
```

**Take the command.** As with any command: name it in `describe`, handle it in `validate` and `command`. Keep what came in the state.

```rust
fn validate(w, cmd) -> Result<(), String> {
    match cmd["type"].as_str() {
        Some("clock") => Clock::from_cmd(cmd).map(|_| ()).ok_or_else(|| "clock: unix, offset".to_string()),
        ...
    }
}
fn command(w, cmd) {
    if let Some(c) = Clock::from_cmd(cmd) {
        w.g.hour = c.local().hour;          // the time where the player is
        w.g.night = !(6..20).contains(&w.g.hour);
    }
}
```

**Rules look at the state only.** `systems` reads `w.g.night`. It never reads the clock itself.

## 2. Who puts the value in

| When | The value |
| :--- | :--- |
| Playing in the window | the window puts the real value in once at the start, then every `every` ticks |
| Replaying a report, regression tests | nobody does: the commands in the recording run as they are |
| An AI trying things through the gateway | the AI sends the same command with the value it wants (a time at night, say) |
| `--clock "2026-12-24 23:59"` | starts at that time and goes on with the game's ticks. For looking at a night scene by day |

Before the first tick there is no value. Treat the default (for example `hour = -1`) as "not known yet".

## 3. Sources

| `source` | Fields of the command | Helpers |
| :--- | :--- | :--- |
| `clock` | `unix` (seconds since 1970, UTC), `offset` (seconds the local time is ahead of UTC) | `Clock::from_cmd`, `.local()`, `.utc()` → year, month, day, hour, minute, second, weekday (0 = Monday) |

This is the only source there is now. There is none that reads files or the network. Saving and loading are not outside values: the window's menus do them (menus in `look_json.md`).

## 4. Not needed for showing only

Drawing code and sound do not change the state. A clock drawn in a corner of the screen needs no declaration. Declare a value only when the outcome of the rules depends on it.

## 5. Take care

* If game code reads the operating system's clock itself, the value is not in the recording. The replay goes another way, and the hashes show it.
* A small `every` makes recordings large. For the time of day, once a minute (3600 ticks) is usually enough.
