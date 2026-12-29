//! A terminal microscope for songs.
#![forbid(unsafe_code)]

mod app;
mod cli;
mod clock;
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
use mg_core::AudioBuffer;
use mg_project::{Cache, FakeSeparator, ProgressEvent, ProgressPrinter, ProjectData};
use mg_project::{Request, StageId, StemSource};
use mg_tui::ColorDepth;

use app::{App, Audio, Transport};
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

    let project = analyse(cli, &audio)?;

    let sound = Audio::new(audio.clone(), &project);
    let now = Instant::now();
    let transport = if cli.no_audio {
        Transport::silent(sound, cli.record_output.is_some(), now)?
    } else {
        Transport::open(sound, now)?
    };
    let from = cli.from.unwrap_or(0.0);
    let mut app = App::new(cli.song_name(), from, &audio, project, transport);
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

/// Where the stems of a song come from. The one place that chooses a separator.
fn stem_source(cli: &Cli) -> StemSource<'_> {
    match &cli.stems {
        Some(folder) => StemSource::Folder(folder),
        None => StemSource::Model {
            separator: &FakeSeparator,
            id: FakeSeparator::MODEL_ID,
        },
    }
}

/// Separates and analyses the song, or finds the results in the cache. Shows how
/// far it is while it works, and nothing if there is no work.
fn analyse(cli: &Cli, mix: &Arc<AudioBuffer>) -> Result<ProjectData> {
    let request = Request {
        source: &cli.file,
        range: cli.range(),
        stems: stem_source(cli),
        mix: Some(Arc::clone(mix)),
    };
    let mut printer = ProgressPrinter::stderr();
    let columns = crossterm::terminal::size().map_or(80, |(columns, _)| columns);
    let mut waited = false;
    let outcome = Cache::from_env()?.run(&request, &mut |mut event| {
        waited = true;
        fit(&mut event, columns);
        printer.show(&event);
    })?;
    if waited && outcome.ran.is_empty() {
        // Another run did the work, and the line that says so is out of date.
        printer.show(&ProgressEvent {
            stage: StageId::Decode,
            fraction: 1.0,
            message: "done by another run".to_owned(),
        });
    }
    for (stage, problem) in &outcome.failed {
        eprintln!("musicgraph: no {stage}: {problem}");
    }
    Ok(mg_project::load(&outcome.dir)?)
}

/// Cuts a message so that its line is shorter than the terminal. One that wraps
/// could not be updated in place.
fn fit(event: &mut ProgressEvent, columns: u16) {
    /// The name of the stage, the percentage and the last column.
    const REST: usize = 18;
    let room = usize::from(columns).saturating_sub(REST);
    event.message = event.message.chars().take(room).collect();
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
    fn progress_fits_a_narrow_terminal() {
        let message = "é".repeat(100);
        for (columns, length) in [(100, 82), (60, 42), (18, 0), (5, 0), (200, 100)] {
            let mut event = ProgressEvent {
                stage: StageId::Separate,
                fraction: 0.5,
                message: message.clone(),
            };
            fit(&mut event, columns);
            assert_eq!(event.message.chars().count(), length);
        }
        let mut printed = Vec::new();
        let mut event = ProgressEvent {
            stage: StageId::Separate,
            fraction: 0.99,
            message,
        };
        fit(&mut event, 60);
        ProgressPrinter::new(&mut printed, true).show(&event);
        let line = String::from_utf8(printed).unwrap();
        assert_eq!(line.trim_end().chars().count(), 59);
    }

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
