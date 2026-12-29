# The AI the engine calls by itself

English · [한국어](ko/engine_ai.md)

> M6-3 (2026-12-22). Code: `dive/ai.py`.

A few of the engine's helpers ask a model a short question by themselves (tidying an F12 report, judging a play of the hunt). All of these calls go through one place (`dive/ai.py`).

* **Nothing is called until you turn it on.** It is off by default.
* **Every call is written down.** Not what was asked: only when, for which kind of work, and how many tokens it used.
* **There are limits.** For the whole day, and for each kind of work.

Every other feature of the engine works with this turned off. These calls are something added on top.

## What is called

Haiku, through the `claude` command (Claude Code) you are signed in to. It uses your subscription's allowance. API keys in the environment are removed before the call, so no API charge is made. Without the `claude` command the helpers only say that they are not available.

The model sees the question alone, with no tools, in an empty folder. It cannot read or change files. One call costs about a thousand tokens beside the question.

## Turning it on and off, seeing the use

**The game window.** There is one line at the bottom of the developer tools' "Bugs" tab.

```
AI help off  [Turn on]
AI help on · today 3/60 calls · 42k tokens · prompt runs 2, 950k tokens  [Turn off]
```

"Prompt runs" are requests written in the prompt window that the launcher handled with Claude Code. You asked for that work yourself, so it is not counted against the limits; its use is only shown beside them.

**Commands.**

```
uv run python -m dive.ai status
uv run python -m dive.ai on
uv run python -m dive.ai off
uv run python -m dive.ai limit per_day 100
```

**A PC without the `claude` command.** Turned on is the same as turned off. The rest of the engine runs as it does, and a helper that would ask says "there is no `claude` command". What could not be asked is not counted.

**A call that failed.** A call that was made and got no answer (offline, signed out, no answer within 5 minutes) counts against the day's limit and not against the count of that report or change, so the same report can be tidied again later. The engine ends a call that takes more than 5 minutes.

**Asking at the same time.** Checking whether a call is allowed and writing down "asking" happen as one step. The window and the gateway asking at the same moment cannot go over a limit. Closing the window while an answer is awaited ends that call too, but it is counted (the question was already sent).

## Limits

| Name | Default | Meaning |
| :--- | :--- | :--- |
| `per_day` | 60 | all calls the engine makes by itself in a day |
| `report_cleanup_per_ref` | 1 | times one report is tidied |
| `hunt_judge_per_ref` | 20 | plays judged in one hunt |
| `review_aid_per_ref` | 1 | times one change is read again |

When a limit is reached the helper says so and does what it does without AI. The numbers are changed with the `limit` command or in `<home>/ai.json`.

## Tidying a report (M6-4, `dive/tidy.py`)

An F12 report is often one line, "something is off", and a recording of several minutes. With AI help on, Haiku reads the recording and adds two things to the report.

* **The stretch where the problem shows** (a range of ticks, two seconds at most). Pressing ▶ in the window opens the timeline at the start of that stretch.
* **A description written again precisely**: what happened, when, to which entity, and what would be right. It is written in the language of the report.

The words of the report are left as they are. What is added goes into the report's `tidy`, and the gateway's `get_bug_report` gives it to the AI along with the report, so the AI starts from that stretch and does not search the whole recording.

* A report written while AI help is on and the window is open is tidied by itself. An earlier report (written before the window was opened, or while AI help was off) is tidied with the "Tidy" button of the list. Turning AI help on does not ask about all the reports that have piled up.
* One report is asked about once. If the answer could not be used, that one time is still spent.
* Reports made by the automatic hunt are not tidied: their words are not a person's.
* What the model sees: the game's specification (`<home>/docs/*.md`, if there is one), the level (without its name), the words of the report, and a summary of the recording run again with the present rules (the commands given, the events, the state at regular intervals).
* Command: `uv run python -m dive.tidy <game> <report id>`. With `--show` it shows the question and does not ask.
* Measured on 22 reports, it found the stretch and the description in 19.

## Judging the hunt (M6-5, `dive/judge.py`)

Of the plays the automatic hunt did not flag, Haiku reads 20 against the specification. A play it calls "different from the specification" becomes a candidate. A play whose answer could not be understood is not counted as read and is asked about again in the next hunt. More in "AI judging" of `hunting.md`. Measured on Tilerun: 48 of 81 plays with a bug were caught, and 1 of 40 clean plays was called a bug (after the game's `judge_notes` were filled in).

## Reading a change again (M6, `dive/caution.py`)

When a request from the prompt window changes files, the change waits to be kept or undone under "Changed by the AI" in the "AI chat" tab. With AI help on, Haiku (not the AI that made the change) reads the change once against the specification and the request. If something deserves a look, a caution and its reason appear under the change.

* Only three things are marked: a behaviour the specification states is removed or weakened; a rule is changed in a place the request has nothing to do with; a particular case is stepped around without the rule being fixed.
* It decides nothing. Keeping and undoing stay with you. No mark does not mean safe.
* What the model sees: the words of the request, the game's specification (`<home>/docs/*.md`, if there is one), and the diff of the change. It does not see whole files. When the change is long, code files (`.rs`, `.py`) come first and as much as fits is given; the window then says that only the first part was read.
* One change is asked about once.
* Measured: all 25 bad fixes were marked, and 3 of 57 sound fixes were marked wrongly.

## Files

* `<home>/ai.json`: whether it is on, the model, the limits.
* `<home>/ai_usage.jsonl`: one line per call (time, kind of work, what it was about, tokens, time taken, whether it succeeded).
