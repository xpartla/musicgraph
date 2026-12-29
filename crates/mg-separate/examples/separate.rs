//! Separates a recording and writes one WAV file per stem.
//!
//! `cargo run -p mg-separate --release --example separate -- in.wav outdir/ [from] [to]`
//!
//! `from` and `to` are times such as `1:20`. The model is about 260 MB and is
//! downloaded on first use.

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use mg_core::{AudioBuffer, Separator};
use mg_io::{decode, parse_timecode, wav};
use mg_separate::OnnxSeparator;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (input, output, times) = match &arguments[..] {
        [input, output, times @ ..] if times.len() <= 2 => {
            (Path::new(input), Path::new(output), times)
        }
        _ => return Err("usage: separate <audio file> <output folder> [from] [to]".into()),
    };
    let time = |index: usize, default| times.get(index).map_or(Ok(default), |t| parse_timecode(t));
    let range = (time(0, 0.0)?, time(1, f64::INFINITY)?);
    let mix = decode::load(input, Some(range))?;

    let separator = OnnxSeparator::new()?;
    let mut shown = 101;
    separator.prepare(&mut |file| {
        let percent = 100 * file.done / file.total;
        if percent != shown {
            shown = percent;
            eprint!("\rDownloading {}: {percent} %   ", file.name);
        }
    })?;
    let started = Instant::now();
    let stems = separator.separate(&mix, &mut |done| {
        eprint!("\rSeparating: {:.0} %          ", 100.0 * done);
    })?;
    let seconds = started.elapsed().as_secs_f64();
    eprintln!();

    std::fs::create_dir_all(output)?;
    println!("stem     peak    RMS");
    println!("mix      {}", levels(&mix));
    let mut difference = mix.clone();
    for (stem, audio) in &stems {
        println!("{stem:<8} {}", levels(audio));
        if audio.frames() != mix.frames() {
            return Err(format!("{stem} has {} frames", audio.frames()).into());
        }
        for (rest, sample) in difference.samples.iter_mut().zip(&audio.samples) {
            *rest -= sample;
        }
        wav::write_i16(&output.join(format!("{stem}.wav")), audio)?;
    }
    println!("mix minus all stems: {}", levels(&difference));
    println!(
        "{:.1} s of audio in {seconds:.1} s: real-time factor {:.2}, peak memory {}",
        mix.duration(),
        seconds / mix.duration(),
        peak_memory().as_deref().unwrap_or("unknown"),
    );
    Ok(())
}

fn levels(audio: &AudioBuffer) -> String {
    let peak = audio.samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
    let energy: f64 = audio.samples.iter().map(|&s| f64::from(s).powi(2)).sum();
    let rms = 10.0 * (energy / audio.samples.len() as f64).log10();
    format!("{peak:.3} {rms:6.1} dB")
}

/// The most memory this process has used.
fn peak_memory() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kilobytes: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(format!("{:.2} GB", kilobytes / 1048576.0))
}
