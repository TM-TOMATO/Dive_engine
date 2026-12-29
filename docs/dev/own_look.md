# Keeping the game yours: direction, choosing, style, tuning

English · [한국어](ko/own_look.md)

Left to an AI, every decision gets the most common answer: a dark navy background, neon colours, three hearts, neat numbers. Each is fine; together they make a game you have seen before. An engine cannot hand out taste. What it can do is **keep the AI from deciding alone, and make deciding cheap for a person**.

| What | Who decides | Where |
| :--- | :--- | :--- |
| direction | you (the AI asks and writes it down) | `games/<game>/direction.md` |
| open choices | you pick among the AI's proposals | a choosing window of its own |
| style | you (the AI may write it for you) | `style` in `look.json` |
| numbers of taste (optional) | you set them while playing | "Tune" in the developer tools, `tune.json` |
| the map and what is placed on it (optional) | you paint it | a tool screen of the game, the level's file (`tool_screen.md` 3.1) |
| fonts and sounds (optional) | you bring them | `font` in `look.json`, `file` in `sounds` |

One rule holds throughout: **what you change by hand stays in the game**, and it is in the shared work log beside the AI's work.

## 1. Direction (`direction.md`)

`direction.md` in the game's folder is a short text on what this game is and how it should look. The form is free, but save it as UTF-8. Usually something like:

```markdown
A bullet-hell game that looks drawn in pencil on paper. A round is 3 minutes.
- Mood: quiet and dry. Few sound effects.
- Colour: paper ground, pencil grey, one accent: red.
- Never: neon, glow, screen shake.
- Reference: the two pictures in direction/.
```

* Reference pictures go in `games/<game>/direction/`.
* **With the file**, the AI follows it when it changes look, levels, texts, sound or feel. It goes along with requests sent from the window's prompt; an agent in a chat reads it with the `get_direction` tool.
* **Without the file**, the AI does not settle the look alone: it asks you or makes proposals, and writes what was settled into `direction.md`. Bug fixes and concrete instructions are done without asking.
* While the file is missing, the developer tools' chat shows "Let's settle this game's direction" first.

## 2. Choosing

Where look or layout is an open choice, the AI does not make one thing but offers **two to four different proposals** (usually three; the `offer_choices` tool). A developer window that was closed opens again then.

1. For each proposal the AI gives a name, a line of description, and the whole content of the files it changes.
2. The window makes a picture of the game for each and shows them side by side in a choosing window of its own ("AI proposals"). Nothing is drawn over the game's screen (except in a window opened without the developer tools, `--no-tools`: it has no other place for them). The game stands still meanwhile.
3. Click one and its files go into the game and show at once. The AI goes on from what you picked.
4. "None of these" changes nothing. Say what you want in the prompt.

* A proposal can hold data files inside the game's folder (`look.json`, levels, `direction.md`, pixel pictures written as text). Not code: each proposal would need a build.
* The picture is the level being played (or the one moved to by a menu or a load) after 1.5 seconds. If the proposal changes that level's file the picture uses the changed level; if it leaves that level alone and gives another level of the game, that one (the first of several).
* If a proposal's `look.json` changes any of `menus`, `start_menu`, `texts` and there is a start menu, the picture has the start menu open over the screen. Other menus (pause, clear), the key screen and the report box are not in the picture, so say such differences in the proposal's description.
* What you pick is part of that request's change and can be undone under "Changed by the AI".
* The window must be open.

## 3. Style (`style` in `look.json`)

```json
"style": {
  "palette": ["#f4ecd8", "#55524c", "#c0392b"],
  "line_widths": [2, 4],
  "text_sizes": [14, 20, 32]
}
```

| Key | Meaning |
| :--- | :--- |
| `palette` | the colours that may be used. Transparency is free |
| `line_widths` | the widths of lines and outlines draw code may use |
| `text_sizes` | the text sizes draw code may use |

* An item left empty is not checked. Without `style` nothing is checked.
* The window finds what strays: colours written in `look.json` when it is read; colours, widths and sizes used by draw code when it draws. The list is under "State" in the developer tools, and a `!` appears by the name.
* The AI gets the same list from the `check_style` tool, and with requests sent from the window's prompt.
* Nothing is blocked. It is only told.
* Limits: draw code is seen only in what was drawn on screen; a scene that has not come up was not checked. Colours inside picture files are not looked at.
* The AI sees the screen of the game window that is open now with the `look_at_game` tool. The picture is taken after what was changed shows in the window, and comes with the level, the tick, and the window's state (paused, a menu, a failed build, a level the window could not read, new rules that wait while the user writes a report). Only the game window is taken; no window is opened or moved, and each look is told in the developer window: "The AI looked at the game window's screen".

## 4. Tuning (`tools.tune` in `look.json`) — optional

Values that may be set by taste (speed, strength, brightness, on and off) are put in the developer tools by the AI, and you set them with the sliders of the "Tune" panel while playing. A new game with a map starts with one: the player's speed.

```json
"tools": {
  "tune": [
    {"label": "Dark", "key": "dark", "value": 44, "min": 0, "max": 100, "step": 1, "note": "how dark the arena is"},
    {"label": "Trails", "key": "trail", "value": true},
    {"label": "Difficulty", "key": "level", "value": "normal", "choices": ["easy", "normal", "hard"]}
  ]
}
```

| Key | Meaning |
| :--- | :--- |
| `label`, `note` | the name in the panel, and the explanation shown on hover |
| `key` | the name the rules take |
| `value` | the value the rules start with. A number is a slider, true/false a switch, with `choices` buttons |
| `min`, `max`, `step` | the slider's range and unit; 0 to 1 if not written. `value` must lie between. For a value that must be whole write `"step": 1` |
| `command` | the name of the command to send; `"tune"` by default |

**The rules take it.** A value comes in as the command `{"type": "tune", "key": ..., "value": ...}`. Like any command it is listed in `describe` and handled in `validate` and `command`. Keep the value in the state; rules and draw code read it from there (Swarm's `dark` and `glow`, a new game's `speed`).

```rust
Some("tune") if cmd["key"] == "dark" => w.g.dark = cmd["value"].as_i64().unwrap_or(44),
```

* It is a command, so it is in recordings: a report replays with the value of that time.
* A changed value is kept in `tune.json` beside `look.json` (values equal to `value` are not written). The window sends these values when a play starts, and again when the game starts over. A `tune.json` that cannot be read is told by the window; set a value then and the old file stays as `tune.json.bad`. The AI sees the values set by hand in `get_direction` (`set_by_the_user`). `tune.json` goes into the exported game.
* The rules' first value and `value` must be the same, because worlds made through the gateway and regression tests do not get `tune.json`. To make tuned values the defaults, tell the AI "make the current tune values the defaults".
* No tuning changes `look.json`'s values directly. Have the draw code read from the state and the same can be done.
* A value you set is a line by "the maker" in the shared work log.

## 5. Fonts and sounds — optional

* `"font": "mine.ttf"` in `look.json`: a font file (ttf, otf) in the game's folder draws the game's text (HUD, messages, menus, text from draw code). Letters the font lacks come from a system font. The developer tools do not change. Change the file and the open window follows.
* For sound, `"file"` in `sounds` uses a recorded file (`look_json.md`).
* The engine downloads no fonts or sounds. You put in files you have the right to use.

## 6. How it is built

* `dive/making.py`: the sentence that puts the direction into the AI's instructions; checking and keeping proposals (`<home>/play_feedback/<game>/choices/`); keeping the style list.
* `dive/play.py`, `Offers`: makes a copy of the game's folder per proposal, opens a window once for each to take its picture, and writes the picked proposal's files into the game. `Router.by_hand`: what was set by hand, into the work log.
* `dive/gateway/server.py`: `get_direction`, `offer_choices`, `wait_for_choice`, `check_style`, `look_at_game`. Off in evaluation runs.
* `look_at_game`: the tool writes a request file (`Inbox.picture` in `dive/feedback.py`), the launcher first passes on to the window all that was changed so far and then asks (`Watcher` in `dive/play.py`), and the window takes the picture (`window/picture.rs`).
* `native/dive_play/src/style.rs` (the check), `window/own.rs` (the list, the tune panel, the choosing screen, fonts), `window/level.rs` (level edits from tool screens).
* Tests: `tests/test_own.py`, `tests/test_look_at_game.py`, the unit tests of `style.rs` and `picture.rs`, Swarm's tune values, `tests/test_new_game.py`.

## 7. What was left out

* Nothing measures "does it look AI-made". That takes a person's eye; an AI asked to judge grades by the same taste.
* A proposal's picture is one still. Differences in motion or feel do not show.
* Proposals whose code differs (two versions of the rules) cannot be made.
* A list of common answers in the AI's instructions was decided against: block one and the next most common comes.
