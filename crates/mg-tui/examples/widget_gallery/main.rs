//! Shows every widget with synthetic, moving data. `q` quits.
//!
//! `cargo run --release -p mg-tui --example widget_gallery`

mod gallery;

use std::io;
use std::time::{Duration, Instant};

use mg_tui::ColorDepth;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode};

fn main() -> io::Result<()> {
    ratatui::run(show)
}

fn show(terminal: &mut DefaultTerminal) -> io::Result<()> {
    let depth = ColorDepth::detect();
    let start = Instant::now();
    loop {
        terminal.draw(|frame| {
            gallery::draw(frame, start.elapsed().as_secs_f64());
            depth.quantize(frame.buffer_mut());
        })?;
        if event::poll(Duration::from_millis(33))?
            && let Event::Key(key) = event::read()?
            && key.code == KeyCode::Char('q')
        {
            return Ok(());
        }
    }
}
