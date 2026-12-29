# Finding bugs automatically

English · [한국어](ko/hunting.md)

> Code: `dive/hunt.py`; the window's part is `native/dive_play/src/window/hunt.rs`.

The game is played at random many times, and every play is checked for "things that must not happen". What is found piles up as **candidates**; a person looks at each and files it as a report or throws it away. No AI is used for this.

## How to use it

**In the window.** The developer window's "Bugs" tab has a "Hunt for bugs" button at the top. Pressing it runs 400 plays (about a minute), with the progress beside the button. Pressing it again stops (during the AI's judging it reads only the one play it was asking about, then stops). Closing the window stops it too. What is found piles up in the same tab as candidates (`h001`…).

* ▶: look at that play again on the timeline, as with a report.
* "To report": it is a bug. It becomes a bug report (`r…`) that can be handed to an AI.
* "Drop": it is not a bug. The same rule does not come up again.

**By command.**

```
uv run python -m dive.hunt <game>                       # 1,000 plays × 900 ticks, on every level
uv run python -m dive.hunt <game> --episodes 200 --level arena_1
uv run python -m dive.hunt <game> --seconds 600         # after 10 minutes, ends with what was found so far
uv run python -m dive.hunt <game> --list                # the candidates
uv run python -m dive.hunt <game> --promote h003        # file as a report
uv run python -m dive.hunt <game> --dismiss h003        # throw away
```

It uses the levels in `levels/` and `rooms/` of `--home` (else `DIVE_HOME`, else the current folder) and in `games/<game>/levels/`. Levels that could not be read (another game's in the same folder, broken ones, files that are not UTF-8) and levels that read but do not open (wrong `props`) are listed with the reason in `unread_levels` of the result, and the hunt goes on with the rest. With more levels than plays, only the levels `--seed` picks are played, and the others are listed in `unplayed_levels`. The number of processes is `--workers` or `DIVE_HUNT_WORKERS` (default 4).

A hunt runs to its end on the rules it started with. If the rules are changed meanwhile the plays go on as they were, and the result has `rules_changed`. What was found then belongs to the build before the change.

**For an AI.** The gateway's `hunt_bugs` does the same, without the AI judging: the AI that called the tool can read plays itself (`summarize_recording`), and the tool should not take minutes. In a game that takes long it ends after 14 minutes with what was found so far (`time_up`). To look into a candidate, make it a report with `promote_candidate`. When something found before comes up again, `known` gives the candidate's number and state, and a waiting candidate can be filed by that number. Both tools are off in evaluation runs.

## What it finds

The more a game has prepared, the more is found.

| The game has | What is found |
|---|---|
| nothing at all | plays in which the rules die (a Rust panic, also one while checking whether a command may be taken), plays in which the rules do not answer (a loop that never ends), plays whose end state differs when the same commands are run again, plays whose mid-way save cannot be loaded or goes on differently once loaded |
| `games/<game>/invariants.json` | plays that break an assertion written there |
| the game's spec documents (`<home>/docs/*.md`) and AI help turned on | of the plays that none of the checks above caught, Haiku reads 20 against the spec (see "The AI's judging" below) |

The `always`/`never` assertions over a whole play among the regression tests in `<home>/regression/` are checked as well: a rule made while fixing a bug is kept by later hunts. When several games share one folder, only the tests made from this game's reports are used (a test without a report in it counts as this game's).

## Writing assertions (`invariants.json`)

```json
{
  "invariants": [
    {"name": "hp_never_negative",
     "why": "health does not go below 0",
     "assertion": {"kind": "never", "pred": {"cmp": [{"path": "player.hp"}, "<", 0]}}}
  ],
  "skip_commands": ["tune"]
}
```

* `assertion` is in the language of the regression tests. The basics are in [assertion_dsl.md](assertion_dsl.md), what was added (arithmetic, tiles, lists and globals) in `docs/dev/assertion_dsl_v2.md`, which continues it. `kind` is `always` or `never`, and the range must be the whole play (it is when no `range` is written). Write rules that hold in any play, not in one particular play.
* **A comparison with a value that is not there is always false.** In a tick where the player is gone, `player.hp` has no value. So `always player.hp >= 0` trips as soon as the player disappears, however healthy. Written as `never player.hp < 0`, as in the example above, it means the same and does not trip while the value is missing. In a game where the player or units can be absent, write `never`. When a rule tripped for want of a value, the candidate's description says `player.hp had no value at this tick (no player)`.
* An assertion that trips in a correct game is a wrong assertion. After writing a new one, run a hunt once and see that no play trips it.
* Assertions written wrongly and so unusable are listed in `unusable_invariants` and `invariant_errors` of the result. So are names in `skip_commands` that the game has no command for. An assertion that reads a name which had no value in any play is listed in `blind_rules` with that name (with a misspelt field name a `never` always looks kept).
* A play whose state cannot be held whole, with thousands of things changing every tick, is not checked against the assertions. `invariant_errors` says how many plays that was, and the other checks still run. With the very numerous kinds named in the game's `MANY` (`draw_hook.md`), they are left out of the check unless an assertion looks at them.
* Tilerun has 33 taken from its spec (`games/tilerun/invariants.json`).

## Random play

Of the commands the game declares, only those whose fields say which values they take are given (a choice of values, true/false, a number with a least and a most).

* A value that holds, such as a direction, changes every 3–90 ticks. Each play has one "direction it mostly goes", so that the play gets somewhere.
* A button (a single true/false) is pressed and let go. How often differs from play to play.
* A command that holds is given only when its value changes. A command that does not hold (one step, picking a card) is given with the same value twice in a row about one time in three. A command counts as holding when the game's global `input` has its name, or has all of its fields.
* In a game where two or more things take commands at once (a game for two, a squad), commands carry `"entity"` and each is steered separately. A button one of them pressed is let go as that one's. About one time in six the `"entity"` is left out (as a tool that forgot it would). The number of commands is about that of a game for one, shared among them.
* Who takes commands is looked at again every 300 ticks: the things alive then, up to 8 in order of their numbers. A soldier placed mid-way, or a player that came back under another number, gets its commands from the next 300 ticks on. If a command declares the field `entity` as any number, it is given one of these numbers.
* The world's seed is 0 for the first play of each level and different for every other play. What the game leaves to chance, such as shuffled cards, differs from play to play too.
* A command whose values are open (any number, any text) is not given, and is listed in `left_out_commands` of the result and in the output. For a number, writing a range in `describe()` such as `{"int": [0, 24]}` brings it in (at most 64 values, both ends included). `skip_commands` leaves out more (for example `tune`, which the developer tools use).
* A command the game refuses at that moment is not counted as a bug. The play goes on without that command, however often it is refused.
* `commands` in the result has for each command how often the game took it (`taken`) and refused it (`refused`). A command **never taken** is listed in `never_taken` with the reason (also when no play had a thing to take commands at any of the 300-tick looks).
* The very last line of the output (the text that stays in the window) says what this hunt did not see: problems that could not be kept as candidates for want of a recording (time ran out while looking for the tick of a death, the level died while opening, a re-run died earlier), known problems that came up again (candidate numbers), plays not done because time ran out, rules that changed during the run, levels of this game that did not open, levels never played, the number of assertions with problems, that some plays were too large to check against the assertions, commands not tried, commands the game never took, plays the AI could not read and why. With such a line, do not read "no new candidates" as clean.

The same `--seed` runs the same plays.

## Candidates

`<home>/candidates/hNNN.json`. The format is that of a bug report, so the window and the gateway replay it as it is. It ends 60 ticks after the tick of the finding. A play that went on differently when run again, or after saving and loading, is kept whole (it may show only much later), with the first tick and field that differed in the description. One candidate per rule: the play in which the rule tripped earliest.

* A candidate for a play that dies or hangs ends in the tick **just before**. One tick more and it dies. The commands given in that deadly tick are in the report too. When the rules die checking whether a command may be taken, the play goes on without the command, and the candidate ends in that tick with the command in it. Each way of dying has its own rule name. The short mark after `crash:` is made from the error text and the content of the source line it points at. So the same error text in another place is another name, and a fix above it that only moves the line number keeps the name. A death without any text (a stack overflow, say) is told apart by the commands given in that tick, or by the level in a tick without commands.
* Rules of waiting candidates, dismissed rules and rules already filed as a report in the same build are not raised again (what came up again is in `known` of the result). A dismissal carries over to the next build for broken assertions and for the AI's judging. Dismissing a death, a hang or a replay difference holds for that build only (in the next build it may be another fault). A dismissed assertion that is rewritten is raised again.
* A candidate may be a bug, or a wrong assertion. That is why it does not go straight in as a report.
* A candidate that broke the same assertion as an existing report gets a line `Similar: r003 (…)`. It may mean the hunt found again what a person reported. Reports get the same mark among themselves. It is a hint; nothing is closed or merged by it.

## The AI's judging

Assertions see only the rules that were written down. A play that breaks an unwritten rule passes. With AI help turned on (`engine_ai.md`) and a spec document in the game, after the hunt Haiku reads 20 of the plays that tripped nothing, one at a time, and answers "which rule of the spec does this differ from".

* Which plays are read: half are those whose numbers stand out most (counts of events, the end state of the thing that was steered), half are random. Plays already read in the same build are left out (`<home>/hunt_read.json`). A hunt of the same build runs the same plays, so hunting again reads the next 20. A play that tripped only dismissed rules counts as one that tripped nothing. A play too large to show is swapped for another, and a play whose answer could not be understood does not count as read, so the next hunt asks again.
* A play it calls "different" becomes a candidate (`the AI finds it differs from the spec`), with the rule and the tick it gave as grounds. Like any candidate it is looked at with ▶ and filed or dismissed.
* **It can be wrong.** Measured on Tilerun, it caught 48 of 81 plays with a bug and called 1 of 40 clean plays a bug. That is with `judge_notes` filled in. In a game where it is first turned on, wrong calls are more frequent (one play in four before the notes). That is why it only raises candidates.
* The spec is shown up to 40,000 characters and a JSON level (whatever its extension) up to 6,000. What overflows is cut, with a note at the cut of what is missing and how many characters, also in the hunt's output and result (`left_out` in `judged`). A rule that was cut off was seen by nobody. When the spec overflows, files with `spec`, `rule`, `명세` or `규칙` in their names go in first. Long texts and lists inside commands and events are shortened, with their original length noted.
* Behaviour that is not in the spec but is meant can be written in `"judge_notes": ["…"]` of `invariants.json`, and the judge will not take it for a bug. When a wrong candidate comes up, one line saying why is the way to have fewer. What is written must be what the game really does.
* One hunt asks up to 20 times (`hunt_judge_per_ref`), and they count toward the daily limit (`per_day`). On the command line `--no-judge` turns it off, and `--judge` makes it say why it cannot. If AI help is on but the `claude` command is missing, the login has lapsed, a limit was reached or time ran out before it could read, the last line says so even without `--judge`.

## Limits

* Random play does not get deep. The far end of a level, or a situation that takes several steps to reach, is touched only rarely. A small room (a level) that tries one mechanic finds much more.
* Without assertions only deaths, hangs and replays that differ are found. What "looks odd" is not.
* Only the Rust rules are run (not under `DIVE_BACKEND=python`).
