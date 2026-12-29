//! hop3d trace|bench|serve (dive_core::cli).

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if !dive_core::cli::run::<hop3d::Hop3d>(&a) {
        dive_core::cli::fail("usage: hop3d trace <level> <seed> <ticks> <inputs.json> | bench <level> <ticks> | serve");
    }
}
