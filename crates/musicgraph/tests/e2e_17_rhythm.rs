//! The real program on stems with a beat: tempo, bars, hits and chords.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use mg_core::testsignal::{hat, kick, sine, snare};
use mg_e2e::{Key, Screen, Session, SessionConfig, bin, temp_stems, write_wav};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(20);
const HINTS: &str = "space play  ←/→ seek  ↑/↓ m s lane  123 +/- zoom  q quit";
const SECONDS: f64 = 16.0;
const BEAT: f64 = 0.5;

/// Adds `sound` at `t` seconds.
fn add(samples: &mut [f32], t: f64, sound: &[f32], gain: f32) {
    let start = (t * 44_100.0).round() as usize;
    for (sample, x) in samples[start..].iter_mut().zip(sound) {
        *sample += x * gain;
    }
}

/// Kick and snare in turn at 120 BPM with hi-hats between them. In place
/// of the one after 7.5 s there is a snare that is 20 ms late, and then a break until
/// 8.5 s. It is not on a beat, because the beats follow the hits.
fn drums() -> Vec<f32> {
    let mut samples = vec![0.0; (SECONDS * 44_100.0) as usize];
    let (kick, snare, hat) = (kick(), snare(), hat());
    for beat in 0..32 {
        let t = f64::from(beat) * BEAT;
        if beat == 16 {
            continue;
        }
        match beat % 2 {
            0 => add(&mut samples, t, &kick, 0.8),
            _ => add(&mut samples, t, &snare, 0.8),
        }
        if beat == 15 {
            add(&mut samples, t + BEAT / 2.0 + 0.02, &snare, 0.8);
        } else {
            add(&mut samples, t + BEAT / 2.0, &hat, 0.5);
        }
    }
    samples
}

/// C, G, Am and F, for four seconds each.
fn pad() -> Vec<f32> {
    [
        [261.63, 329.63, 392.0],
        [196.0, 246.94, 293.66],
        [220.0, 261.63, 329.63],
        [174.61, 220.0, 261.63],
    ]
    .iter()
    .flat_map(|chord| {
        let notes = chord.map(|freq| sine(freq, 0.2, SECONDS / 4.0));
        (0..notes[0].len())
            .map(|i| notes.iter().map(|note| note[i]).sum())
            .collect::<Vec<f32>>()
    })
    .collect()
}

/// Opens the stems, which are their own mix. The folders are deleted with the
/// second result.
fn open(stems: &[(&str, &[f32])], cols: u16, rows: u16) -> (Session, [TempDir; 2]) {
    let folder = temp_stems(stems).unwrap();
    let home = tempfile::tempdir().unwrap();
    let song = home.path().join("song.wav");
    let mix: Vec<f32> = (0..stems[0].1.len())
        .map(|i| stems.iter().map(|(_, stem)| stem[i]).sum::<f32>() * 0.5)
        .collect();
    write_wav(&song, &mix, 1).unwrap();
    let config = SessionConfig {
        cols,
        rows,
        home: Some(home.path().into()),
        ..SessionConfig::default()
    };
    let args = [
        "--no-audio".as_ref(),
        "--stems".as_ref(),
        folder.path().as_os_str(),
        Path::as_os_str(&song),
    ];
    let session = Session::spawn(bin!("musicgraph"), args, config).unwrap();
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    (session, [folder, home])
}

fn quit(mut session: Session) {
    session.send_text("q").unwrap();
    let status = session.wait_for_exit(TIMEOUT).unwrap();
    let screen = session.screen();
    assert!(status.success(), "{status:?}\n{}", screen.text());
    assert!(!screen.text().contains("panicked"), "{}", screen.text());
}

/// Rows of the screen from the title of a lane on.
fn rows_from(screen: &Screen, title: &str) -> Vec<String> {
    let rows = (0..screen.size().1).map(|row| screen.row_text(row));
    let is_title = |row: &String| {
        ["▌ ", "▌▸"]
            .iter()
            .any(|start| row.starts_with(&format!("{start}{title}")))
    };
    let rows: Vec<_> = rows.skip_while(|row| !is_title(row)).collect();
    assert!(!rows.is_empty(), "no {title}\n{}", screen.text());
    rows
}

/// Moves by `presses` half windows of 3 s.
fn seek(session: &mut Session, presses: usize) {
    for _ in 0..presses {
        session.send_key(Key::Right).unwrap();
    }
    let time = format!("0:{:02}.0 / ", presses * 3);
    session.wait_for_text(&time, TIMEOUT).unwrap();
}

/// The number between two texts.
fn number(text: &str, before: &str, after: &str) -> Option<f64> {
    let start = text.find(before)? + before.len();
    text[start..].split(after).next()?.trim().parse().ok()
}

#[test]
fn tempo_bar_and_beat_are_shown() {
    let drums = drums();
    // In the small terminal they are in the top row.
    for (cols, rows, line) in [(160, 45, 44), (100, 30, 0)] {
        let (mut session, _dirs) = open(&[("drums", &drums)], cols, rows);
        seek(&mut session, 1);
        let text = session.screen().row_text(line);
        let start = text.find(" BPM · bar ").unwrap_or_else(|| panic!("{text}"));
        let bpm: f64 = text[..start].rsplit(' ').next().unwrap().parse().unwrap();
        assert!((bpm - 120.0).abs() < 1.0, "{text}");
        let bar = number(&text, "· bar ", " beat").unwrap();
        // 3 s are six beats. Which of four starts a bar is a guess.
        assert!((1.0..=2.0).contains(&bar), "{text}");
        let rest = text.split(" beat ").nth(1).unwrap();
        assert!(rest.starts_with(['1', '2', '3', '4']), "{text}");
        assert_eq!(text.contains("tₙ = t₀ + 60n/BPM"), cols == 160);
        quit(session);
    }
}

#[test]
fn each_drum_has_a_row_with_dots() {
    let drums = drums();
    for (cols, rows) in [(160, 45), (100, 30)] {
        let (mut session, _dirs) = open(&[("drums", &drums)], cols, rows);
        seek(&mut session, 1);
        let shown = rows_from(&session.screen(), "Drums");
        for (name, least) in [("Kick", 4), ("Snare", 4), ("Hi-hat", 8)] {
            let row = shown
                .iter()
                .find(|row| row.starts_with(&format!("▌{name} ")));
            let row = row.unwrap_or_else(|| panic!("no {name} in {shown:#?}"));
            assert!(row.matches('●').count() >= least, "{row}");
        }
        // The song zoom has one row of dots instead.
        session.send_text("1").unwrap();
        session.wait_for_text("  Song  ", TIMEOUT).unwrap();
        let shown = rows_from(&session.screen(), "Drums");
        let dots = shown.iter().filter(|row| row.contains('●')).count();
        assert_eq!(dots, 1, "{shown:#?}");
        quit(session);
    }
}

#[test]
fn a_late_snare_is_called_late() {
    let drums = drums();
    let (mut session, _dirs) = open(&[("drums", &drums)], 160, 45);
    // A window of 4 s has steps of 2 s; the hit is at 7.77 s.
    session.send_text("-").unwrap();
    session.wait_for_text("Phrase 4 s", TIMEOUT).unwrap();
    for _ in 0..4 {
        session.send_key(Key::Right).unwrap();
    }
    session.wait_for_text("0:08.0 / ", TIMEOUT).unwrap();
    let title = rows_from(&session.screen(), "Drums").remove(0);
    let late = number(&title, "snare · +", " ms late").unwrap_or_else(|| panic!("{title}"));
    assert!((15.0..=25.0).contains(&late), "{title}");
    assert!(title.contains(" · strength "), "{title}");
    quit(session);
}

#[test]
fn chords_are_named_in_order() {
    let pad = pad();
    for (cols, rows) in [(160, 45), (100, 30)] {
        let (mut session, _dirs) = open(&[("guitar", &pad), ("drums", &drums())], cols, rows);
        session.send_text("1").unwrap();
        session.wait_for_text("  Song  ", TIMEOUT).unwrap();
        let shown = rows_from(&session.screen(), "Guitar");
        assert!(shown[0].contains("C · confidence 0."), "{}", shown[0]);
        let labels: Vec<_> = shown[1]
            .trim_start_matches('▌')
            .split_whitespace()
            .collect();
        assert_eq!(labels, ["C", "G", "Am", "F"], "{}", shown[1]);
        quit(session);
    }
}

#[test]
fn without_a_beat_there_are_no_bars() {
    let tone = sine(110.0, 0.3, SECONDS);
    let (mut session, _dirs) = open(&[("bass", &tone), ("drums", &tone)], 160, 45);
    for key in ["1", "2", "3", "2"] {
        session.send_text(key).unwrap();
        let zoom = ["  Song  ", "  Phrase 6 s  ", "  Cycle 20 ms  "];
        let index = key.parse::<usize>().unwrap() - 1;
        session.wait_for_text(zoom[index], TIMEOUT).unwrap();
        let screen = session.screen();
        assert!(!screen.text().contains("BPM"), "{}", screen.text());
        // The first lane comes right after the seconds.
        assert!(
            screen.row_text(3).starts_with("▌▸Bass"),
            "{}",
            screen.text()
        );
    }
    quit(session);
}

/// Presses random keys for 20 seconds in two zoom levels, while the terminal
/// changes its width.
fn survives_random_keys(cols: u16, rows: u16, seed: u32) {
    let (mut session, _dirs) = open(&[("guitar", &pad()), ("drums", &drums())], cols, rows);
    let mut state = seed;
    let mut random = |n: u32| {
        // A linear congruential generator; its upper bits are the good ones.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % n
    };
    let texts = ["1", "2", "2", "+", "-", "m", "s", "h", " "];
    let keys = [Key::Right, Key::Left, Key::Up, Key::Down];
    let start = Instant::now();
    let mut wide = false;
    while start.elapsed() < Duration::from_secs(20) {
        for _ in 0..=random(12) {
            if random(2) == 0 {
                session.send_key(keys[random(keys.len() as u32) as usize])
            } else {
                session.send_text(texts[random(texts.len() as u32) as usize])
            }
            .unwrap();
        }
        // It still reacts: the hints move to the new right edge.
        wide = !wide;
        let width = cols + u16::from(wide);
        session.resize(width, rows).unwrap();
        let hints = HINTS.chars().count() as u16 + 1;
        session
            .wait_until(
                |s| s.find_text(HINTS) == Some((rows - 1, width - hints)),
                TIMEOUT,
            )
            .unwrap();
    }
    let screen = session.screen();
    rows_from(&screen, "Guitar");
    rows_from(&screen, "Drums");
    assert!(screen.text().contains(" BPM"), "{}", screen.text());
    quit(session);
}

#[test]
fn survives_random_keys_in_a_small_terminal() {
    survives_random_keys(100, 30, 3);
}

#[test]
fn survives_random_keys_in_a_large_terminal() {
    survives_random_keys(200, 60, 4);
}
