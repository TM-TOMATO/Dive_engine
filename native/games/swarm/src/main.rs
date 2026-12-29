//! swarm trace|bench|serve (dive_core::cli).

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if !dive_core::cli::run::<swarm::Swarm>(&a) {
        dive_core::cli::fail("usage: swarm trace <level> <seed> <ticks> <inputs.json> | bench <level> <ticks> | serve");
    }
}
