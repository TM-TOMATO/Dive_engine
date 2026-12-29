//! tilerun-play: the game window (dive_play), built with `--features play`; with `--features export`
//! the game for players, its files inside (dive/export.py).
#![cfg_attr(all(feature = "export", windows), windows_subsystem = "windows")] // no console window

dive_play::play!(tilerun::Tilerun);
