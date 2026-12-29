//! Runs the whole pipeline on a song and says what is in the cache afterwards.
//!
//! `cargo run -p mg-project --example analyze -- <file> [--stems dir] [--from time] [--to time]`

use std::error::Error;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Instant;

use mg_project::{Cache, FakeSeparator, ProgressPrinter, Request, StemSource, load};

const USAGE: &str = "usage: analyze <file> [--stems dir] [--from time] [--to time]";

fn main() -> Result<(), Box<dyn Error>> {
    let mut file = None;
    let mut stems = None;
    let (mut from, mut to) = (0.0, f64::INFINITY);
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        let time = |text: OsString| mg_io::parse_timecode(&text.to_string_lossy());
        match arg.to_str() {
            Some("--stems") => stems = Some(PathBuf::from(value()?)),
            Some("--from") => from = time(value()?)?,
            Some("--to") => to = time(value()?)?,
            _ if file.is_none() => file = Some(PathBuf::from(arg)),
            _ => return Err(USAGE.into()),
        }
    }

    let request = Request {
        source: &file.ok_or(USAGE)?,
        range: Some((from, to)),
        stems: match &stems {
            Some(dir) => StemSource::Folder(dir),
            None => StemSource::Model {
                separator: &FakeSeparator,
                id: FakeSeparator::MODEL_ID,
            },
        },
        mix: None,
    };
    let mut printer = ProgressPrinter::stderr();
    let start = Instant::now();
    let outcome = Cache::from_env()?.run(&request, &mut |event| printer.show(&event))?;
    let seconds = start.elapsed().as_secs_f64();
    if outcome.ran.is_empty() {
        println!("Cache hit after {seconds:.2} s.");
    } else {
        println!("Ran {} stages in {seconds:.2} s.", outcome.ran.len());
    }

    let start = Instant::now();
    let project = load(&outcome.dir)?;
    println!("Loaded in {:.2} s.", start.elapsed().as_secs_f64());
    println!("Project: {}", outcome.dir.display());
    for (id, stem) in &project.stems {
        println!("  {id:<7} {:.2} s", stem.duration());
    }
    println!(
        "  pitch tracks: {}, beats: {}, drum hits: {}, chords: {}",
        project.pitch.len(),
        project.beats.map_or(0, |grid| grid.beats.len()),
        project.drums.map_or(0, |hits| hits.len()),
        project.chords.map_or(0, |chords| chords.len()),
    );
    Ok(())
}
