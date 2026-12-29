# The assertion language

English · [한국어](../phase0/assertion_dsl.md)

> v1.0. Implementation: `dive/assertions.py` (first written for the prototype). A JSON language that turns a bug report into "a condition by which a machine can tell whether it is fixed". It runs no code of its own: it is evaluated only against the frames of a replay (the state of each tick and its events). What was added later (arithmetic, tiles, lists) is in [assertion_dsl_v2.md](assertion_dsl_v2.md).

## 1. Shape
```json
{"kind": "never", "range": {"from": "keyframe", "to": "end"}, "pred": {"overlaps_solid": "player"}}
```
* `range.from` / `range.to`: a tick as an integer, `"keyframe"`, `"end"`, `"trigger"`, `"trigger+60"`, `"trigger-30"`. To put `to` after the end of the report, use `evaluate_assertion(..., extra_ticks=N)`.
* `kind`:
  | kind | meaning |
  | :--- | :--- |
  | `always` / `never` | `pred` is true / false in every tick of the range |
  | `eventually` | true at least once |
  | `count` | the number of ticks where it is true, compared with `op` and `value` |
  | `after` | for every tick t where `when` is true, `pred` is true somewhere in [t, t+`within`] |

## 2. Predicates (pred)

`overlaps_solid`, `crossed_oneway`, `overlaps` and `entities_overlap` belong to games that use the tile physics (Tilerun, Delve, a new game with a map). A game without it (Swarm, a `--plain` game) answers them with an error: there, compare fields with `cmp`.

| Form | Meaning |
| :--- | :--- |
| `{"cmp": [A, op, B]}` | `== != < <= > >=`. False when either side has no value (None) |
| `{"and": [...]}` `{"or": [...]}` `{"not": p}` | logic |
| `{"event": "player_damaged", "where": {"by": 7}}` | the event happened in this tick. `"$e"` may be used in the values of `where` |
| `{"overlaps_solid": ref}` | the entity overlaps a solid tile |
| `{"crossed_oneway": ref}` | in this tick it passed down through the top of a one-way platform (tile `=` or a moving platform) |
| `{"overlaps": ["player", "$e"]}` | the two entities overlap |
| `{"entities_overlap": ["walker", "walker"]}` | two entities of those kinds overlap |
| `{"any": kind, "pred": p}` / `{"all": ...}` | quantifies over the living entities of that kind; `p` refers to each as `$e` |

## 3. Values
| Form | Meaning |
| :--- | :--- |
| `{"path": "player.vy"}` | the value in the current tick. ref: `player`, `e:7`, `$e`. Fields: every field of the entity and the derived `bottom`, `right`, `cx`, `cy` |
| `{"path": "input.move"}` | the state of the input (`move`, `jump`) |
| `{"prev": "player.bottom"}` | the value in the tick before |
| `{"delta": "$e.x", "window": 40}` | the change since N ticks ago |
| `{"streak": "$e.x"}` | the number of frames the current value has held without a break (the current one included) |
| `{"since_start": "player.score"}` | the change since the start of the range |
| `{"ticks_since": "jumped", "exclude_current": true}` | ticks since the last such event (10^9 if there was none) |
| `{"count_events": "coin_collected", "distinct": "coin_id"}` | the number of events from the start of the range until now (distinct: the number of different values) |
| a number / a string / a bool | a literal |

Units: time is in ticks (60 per second). Positions and speeds are in the game's own units: in a game with the tile physics, subpixels (256 per pixel, 4096 per tile, as in Tilerun); in another game whatever its rules count in.

## 4. Result
```json
{"pass": false, "first_fail_tick": 1534, "witness": {"player.y@1534": 16000, "solid_tile@1534": [12, 6]},
 "replay": {"same_build": true, "divergence_tick": null}}
```

## 5. What makes a good assertion
1. **It FAILS on the build with the bug and PASSES on the sound build.**
2. It also PASSES on other recordings of the sound code (it is not fitted to one particular tick).
3. It describes the symptom and not the implementation (not "this function writes this value" but "the player does not fall through the platform").
