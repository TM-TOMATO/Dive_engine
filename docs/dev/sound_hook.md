# The sound hook: game code that makes its own sounds

English · [한국어](ko/sound_hook.md)

`look.json` plays a fixed sound when an event happens. It cannot say a sound that depends on the situation. A game that needs one uses the sound hook.

* a hit sound that rises with every kill in a row
* an engine hum whose pitch follows the speed
* a warning that grows as health gets low, music that fades when the game is over

Like drawing code, the sound hook is for showing only. It reads the world and nothing else, so it has no effect on rules, recordings or hashes.

## 1. How to use it

```rust
const CUSTOM_SOUND: bool = true;

fn sound(w: &W, events: &[Value], m: &mut dive_core::Mix) {
    for e in events {
        if e["type"] == "enemy_killed" {
            m.play("kill", 1.0, 1.0 + w.g.combo as f64 * 0.1);   // name, volume, pitch
        }
    }
    let speed = ...;
    m.hold("engine", "hum", 0.5, 0.5 + speed);                    // a sound that goes on
    m.music(if w.g.over { 0.3 } else { 1.0 });                     // the music's volume
}
```

Each time the window runs ticks it calls the hook with the events of those ticks.

| Function | Meaning |
| :--- | :--- |
| `play(name, volume, pitch)` | plays a sound once |
| `hold(id, name, volume, pitch)` | plays a sound over and over. It goes on only while every call says the same `id` again. Volume and pitch follow the last call. Not said, it stops |
| `music(volume)` | the volume of the background music. It changes smoothly |

* The names are those in `sounds` of `look.json` (synth sounds and files alike).
* Volume is 0–2; 1.0 is what `look.json` says.
* Pitch is 0.25–4 times. 2.0 is an octave up and half as long.
* Up to 64 calls at a time. Up to 8 held sounds.

## 2. Together with look.json

The sounds written under `events` in `look.json` still play. An event written in both places sounds twice. For an event the hook plays, leave `sound` out in `look.json`.

## 3. The rules

* **Read only.** It cannot change the world.
* **No memory.** The hook works everything out anew each call. "Higher than last time" is worked out from the state of the world (the combo count, the enemies left).
* **Not called without a sound device.** With `--mute`, screenshots and replayed inputs the hook is not called.
* **A pause stops it.** During the game's pause the music, held sounds and sounds already playing wait, and go on afterwards. The hook is still called meanwhile, and a sound it plays then is heard at once. A sound repeated by counting ticks (footsteps) should not play while `w.paused`.
* **Sound on the title screen.** The title is a menu, so music and held sounds wait behind it. Short sounds are heard (wind, a crackle, a bell). Let the rules say when, `fn paused(w: &mut W, _: &[Value]) { if !w.g.begun && w.tick % 180 == 0 { w.emit("bell", 0, || json!({})); } }`, and `play` one on that event: a slow computer calls the hook once for several ticks, and a hook that looks at `w.tick` itself misses some. `systems`, which is not called while a menu is open, sets `begun`: without it the bell rings in the pause menu too. A title opened again from the pause menu stays silent: the rules do not know which menu is open. For music there: `making_a_game.md`, section 7.
* **An error does not stop the game.** The window says so and plays only the sounds of `look.json`. A name that does not exist is reported in the window.

## 4. Example: Swarm

`sound` in `native/games/swarm/src/lib.rs`:
* The kill sound is higher the fewer enemies are left (the last one an octave up).
* Losing health brings in a low tone, louder and higher the more is lost.
* When the game is over the music gets quieter.
