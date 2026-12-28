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

use std::io::{IsTerminal, stdout};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use crossterm::event;
use mg_tui::ColorDepth;

use app::{App, Transport};
use cli::Cli;

/// Time between two frames, about 30 a second.
const FRAME: Duration = Duration::from_millis(33);

fn main() -> ExitCode {
    let result = match Cli::try_parse() {
        Ok(cli) => run(&cli),
        // Without any argument this is a question, not a mistake.
        Err(e) if e.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            Cli::command().print_help().map_err(Into::into)
        }
        Err(e) => e.exit(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("musicgraph: {}", describe(&e));
            ExitCode::FAILURE
        }
    }
}

/// The error and its causes in one line, without the causes that the message
/// before them already gives.
fn describe(e: &anyhow::Error) -> String {
    let mut text = String::new();
    let mut last = String::new();
    for cause in e.chain().map(ToString::to_string) {
        if text.is_empty() {
            text.clone_from(&cause);
        } else if !last.contains(&cause) {
            text = format!("{text}: {cause}");
        }
        last = cause;
    }
    text
}

/// Everything that can fail before the screen is taken over comes first, so
/// that its message stays readable.
fn run(cli: &Cli) -> Result<()> {
    let audio = Arc::new(cli.load()?);
    ensure!(stdout().is_terminal(), "the output is not a terminal");
    cli.check_output()?;

    let mut app = App::new(cli.song_name(), cli.from.unwrap_or(0.0), &audio, {
        let now = Instant::now();
        if cli.no_audio {
            Transport::silent(audio.clone(), cli.record_output.is_some(), now)?
        } else {
            Transport::open(audio.clone(), now)?
        }
    });
    if let Some(problem) = app.notice() {
        eprintln!("musicgraph: {problem}");
    }

    let result = terminal::run(|terminal| event_loop(terminal, &mut app));
    if let Some(path) = &cli.record_output {
        mg_io::wav::write_i16(path, &app.take_recording())
            .context("the recording was not saved")?;
    }
    result
}

/// Draws and handles input until the user quits.
fn event_loop(terminal: &mut terminal::Terminal, app: &mut App) -> Result<()> {
    let depth = ColorDepth::detect();
    // Crossterm listens for resizes from the first call on; one between the
    // first frame and that call would be lost.
    event::poll(Duration::ZERO)?;
    loop {
        let start = Instant::now();
        app.tick(start)?;
        terminal.draw(|frame| {
            app.render(frame);
            depth.quantize(frame.buffer_mut());
        })?;
        while event::poll(FRAME.saturating_sub(start.elapsed()))? {
            app.update(&event::read()?);
            if app.should_quit() {
                // Up to now, for the recording.
                return app.tick(Instant::now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::*;

    #[test]
    fn errors_give_each_cause_once() {
        let plain = anyhow!("disk full").context("cannot write").context("lost");
        assert_eq!(describe(&plain), "lost: cannot write: disk full");
        let repeated = anyhow!("disk full")
            .context("cannot write: disk full")
            .context("lost");
        assert_eq!(describe(&repeated), "lost: cannot write: disk full");
        assert_eq!(describe(&anyhow!("alone")), "alone");
    }
}
