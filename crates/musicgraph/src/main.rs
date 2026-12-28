//! A terminal microscope for songs.
#![forbid(unsafe_code)]

mod app;
mod cli;
mod config;
mod help;
mod lanes;
mod resynth;
mod terminal;
mod views;

/// Not implemented yet: only says so.
fn main() {
    println!(
        "musicgraph {}: nothing to run yet, see plans/ for progress",
        env!("CARGO_PKG_VERSION")
    );
}
