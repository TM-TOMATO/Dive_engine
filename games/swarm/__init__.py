"""Swarm: a top-down arena shooter on Dive Engine with no tile grid (M3 step 3).

The rules live in Rust (native/games/swarm/); this file only picks the tool modules. The window
draws it from games/swarm/look.json alone (circles, bars, waves, effects), with no client code."""

from dive import rust_game
from dive.modules import scene3d

game = rust_game("swarm", modules=[scene3d], level_ext=".json")
