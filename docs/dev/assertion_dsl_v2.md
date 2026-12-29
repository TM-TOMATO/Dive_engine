# The assertion language, continued

This page goes on from [assertion_dsl.md](assertion_dsl.md), whose sections 1 to 5 hold the basics.

## 6. v2: building blocks (compose these instead of adding predicates)

A new feature should never need a new predicate. Compose the building blocks below.
`dive/assertions.py` is the engine's, shared by every game: do not edit it.

| Form | Meaning |
| :--- | :--- |
| `{"op": "+"\|"-"\|"*"\|"/", "args": [a, b]}` | Integer arithmetic (`/` truncates toward 0). `None` if an argument is missing |
| `{"fn": "abs", "arg": a}`, `{"fn": "min"\|"max", "args": [a, b, ...]}` | Functions |
| `{"tile_at": [x, y]}` | Level map character under the point (x, y) in sub-pixels, e.g. the tile under the player's feet: `{"tile_at": [{"path": "player.cx"}, {"path": "player.bottom"}]}` |
| `{"path": "world.<key>.<sub>..."}` | Any non-entity snapshot state, e.g. `world.tick`, `world.completed`, or state a feature keeps in the world snapshot (`world.<its key>.<cell>.<field>`). A list is read by place, from 0: `world.board.12` |
| `"define": {"name": value-or-pred}` + `{"use": "name"}` | Named helpers inside one assertion (usable as a value or a predicate) |

`player` is the controllable entity with the lowest id. Who that is when there are several, when one dies
or when the player takes over another: section 7.

`tile_at` reads the **level map** (what the level file says). State that changes at runtime belongs in
the world snapshot, so it is read with `world.*` paths.

Example: "on ice, each tick of holding right adds at most 16 to vx":
```json
{"kind": "never", "range": {"from": "keyframe", "to": "end"},
 "define": {"on_ice": {"and": [{"cmp": [{"prev": "player.grounded"}, "==", true]},
                               {"cmp": [{"tile_at": [{"path": "player.cx"}, {"path": "player.bottom"}]}, "==", "~"]}]}},
 "pred": {"and": [{"use": "on_ice"}, {"cmp": [{"path": "input.move"}, "==", 1]},
                  {"cmp": [{"delta": "player.vx", "window": 1}, ">", 16]}]}}
```

**A rule, not a recording:** do not assert how many times something happened in your recording or on which
tick. `check_assertion_robustness` replays your report with perturbed inputs and shows whether the assertion
still holds.

## 7. Dive Engine games: lists, who the player is, names without a value

**Lists.** A hand of cards, a board, a queue of orders, in the globals or in an entity:

| Form | Meaning |
| :--- | :--- |
| `{"path": "world.board.12"}`, `{"path": "world.hand.0.suit"}`, `{"path": "player.bag.0"}` | The item at a place, from 0, and what is in it |
| `{"fn": "len", "arg": a}` | How many items a list has (an object: entries; a text: characters) |
| `{"fn": "sum"\|"min"\|"max", "arg": a}` | Of the numbers in a list (no value for `min` and `max` of an empty one) |
| `{"fn": "distinct", "arg": a}` | How many different items it has |
| `{"contains": [a, item]}` | A predicate: the item is in the list (an object: has that name; a text: has that part) |

```json
{"kind": "always", "pred": {"cmp": [{"fn": "distinct", "arg": {"path": "world.hand"}}, "==",
                                    {"fn": "len", "arg": {"path": "world.hand"}}]}}
```

("No card is in the hand twice.") There is no form that asks a predicate of each item of a list, or of
each pair of entities: let the rules count it into the state, and assert on that number.

**Who `player` is.** The controllable entity with the lowest id at the start. While that one is dead, gone
or no longer of a kind that can be controlled (the player took over another), it is the living controllable
entity with the lowest id. When none lives it is the one who lived last
(`player.alive` is false), or has no value when that one was taken out. `prev`, `delta`, `streak` and
`since_start` look back at the one who is the player now (no value where that one was not there). A death
is asked by its event or by `e:<id>.alive`: `player.alive` is not false while another player lives. For
several players of one kind say `{"all": "paddle", "pred": ...}`, or `e:3.x` for one of them.

**Names without a value.** A comparison with a path that has no value is false: a `never` about a misspelt
field passes whatever the game does. The result then names it: `no_value` lists the paths of the assertion
that have a value in no frame of the recording (also those behind a condition that never held), whom
`overlaps_solid`, `crossed_oneway` and `overlaps` ask about when no frame has that one (`player`, `e:99`),
and the kinds the game does not know; `warning` says it in words. A kind the game knows is not named when
there merely was none. An event is told apart from that, for "this never happens" is a good rule: `no_event`
lists the events that no frame has, and what `where` or `distinct` asks of an event and none of them says.

**Ticks the recording does not have.** A `range` that holds no recorded tick is an error that names the
ticks there are. An `after` that fails because the recording ends before its `within` ticks are over says
so in `cut_off`, with the number of `extra_ticks` to ask for.

**Null.** `==` and `!=` with a `null` that the assertion writes itself ask whether what is there is null (no
winner yet: `{"cmp": [{"path": "world.winner"}, "==", null]}`), `{"contains": [a, null]}` whether a list has
an empty place. A path that is not there is neither. Every other comparison with a null value is false.

**Bodies.** In `overlaps_solid`, `overlaps` and `entities_overlap` a body with `w` and `h` is a box from its
top left corner, one with `r` instead a circle around `x`, `y`, one with neither a point. Bodies that only
touch do not overlap. Positions may be real numbers (then 1e-9 of overlap is still touching). `tile_at`
takes world units, also where entities hold cells: `{"tile_at": [{"path": "$e.col"}, {"path": "$e.row"}]}`
is right in a game whose config says `"tile": 1`. A field of the entity itself goes before a derived one of
that name (`right`, `bottom`, `cx`, `cy`). An entity without the fields a form needs is an error that names
the field.

**What is held.** `input.*` is the global `input`; `world.input.*` is the same.
