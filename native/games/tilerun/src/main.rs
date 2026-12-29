//! tilerun trace|bench|serve (dive_core::cli).

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if !dive_core::cli::run::<tilerun::Tilerun>(&a) {
        dive_core::cli::fail("usage: tilerun trace <level> <seed> <ticks> <inputs.json> | bench <level> <ticks> | serve");
    }
}
