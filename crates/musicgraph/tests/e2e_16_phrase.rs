//! The real program at Phrase zoom: spectrogram, contour and the pitch readout.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use mg_core::testsignal::{HarmonicTone, Vibrato};
use mg_e2e::{Color, Key, Screen, Session, SessionConfig, bin, temp_stems, write_wav};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(20);
const HINTS: &str = "space play  ←/→ seek  ↑/↓ m s lane  123 +/- zoom  q quit";
/// Rows and columns of the smallest and of a usual terminal.
const SIZES: [(u16, u16); 2] = [(100, 30), (160, 45)];

fn tone(f0_hz: f64, seconds: f64) -> Vec<f32> {
    HarmonicTone::new(f0_hz, &[0.3, 0.15, 0.08]).render(seconds)
}

/// A3 for 4 s, a break of 4 s and C4 for 4 s.
fn lead() -> Vec<f32> {
    [tone(220.0, 4.0), vec![0.0; 4 * 44_100], tone(261.63, 4.0)].concat()
}

/// Opens the stems, which are their own mix. The folders are deleted with the
/// second result.
fn open(stems: &[(&str, &[f32])], (cols, rows): (u16, u16)) -> (Session, [TempDir; 2]) {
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

/// Moves half a window of 4 s to the right and waits for the time.
fn step(session: &mut Session, seconds: u32) {
    session.send_key(Key::Right).unwrap();
    let time = format!("0:{seconds:02}.0 / ");
    session.wait_for_text(&time, TIMEOUT).unwrap();
}

/// Row of the title of a lane, focused or not.
fn title_row(screen: &Screen, title: &str) -> u16 {
    ["▌ ", "▌▸"]
        .iter()
        .find_map(|start| screen.find_text(&format!("{start}{title}")))
        .unwrap_or_else(|| panic!("no {title}\n{}", screen.text()))
        .0
}

fn title(screen: &Screen, name: &str) -> String {
    screen
        .row_text(title_row(screen, name))
        .trim_end()
        .to_owned()
}

fn is_dots(symbol: &str) -> bool {
    symbol.starts_with(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
}

#[test]
fn the_readout_names_the_note_at_the_cursor() {
    let lead = lead();
    for size in SIZES {
        let (mut session, _dirs) = open(&[("vocals", &lead)], size);
        session.send_text("-").unwrap();
        session.wait_for_text("Phrase 4 s", TIMEOUT).unwrap();
        for seconds in [2, 4, 6, 8, 10] {
            step(&mut session, seconds);
            let title = title(&session.screen(), "Vocals");
            let note = match seconds {
                2 => "  A3 +0¢ · 220.0 Hz · n = ",
                6 => " —",
                10 => "  C4 +0¢ · 261.6 Hz · n = ",
                // Where a note ends or starts.
                _ => continue,
            };
            assert!(title.contains(note), "{title}");
            assert_eq!(title.ends_with('—'), seconds == 6, "{title}");
            assert_eq!(title.contains("conf "), seconds != 6, "{title}");
            assert!(
                !title.contains('…') && !title.contains("vibrato"),
                "{title}"
            );
        }
        quit(session);
    }
}

#[test]
fn the_spectrogram_has_a_contour_with_gaps() {
    let (mut session, _dirs) = open(&[("vocals", &lead())], (160, 45));
    step(&mut session, 3);
    // 6 s in 159 columns, from 1 s on: the note ends at 3 s of the window.
    let plot = title_row(&session.screen(), "Vocals") + 1;
    let colored =
        |screen: &Screen, col| (plot..44).all(|row| screen.cell(row, col).bg != Color::Default);
    session
        .wait_until(|screen| (1..160).all(|col| colored(screen, col)), TIMEOUT)
        .unwrap();
    let screen = session.screen();
    let contour = |col: u16| -> Vec<u16> {
        (plot..44)
            .filter(|&row| is_dots(&screen.cell(row, col).symbol))
            .collect()
    };
    let row = contour(20);
    assert_eq!(row.len(), 1, "{}", screen.text());
    for col in 4..160 {
        match col {
            4..77 => assert_eq!(contour(col), row, "{col}\n{}", screen.text()),
            85..160 => assert!(contour(col).is_empty(), "{col}\n{}", screen.text()),
            _ => {}
        }
    }
    // The band of the note differs from its surroundings.
    assert_ne!(screen.cell(row[0], 20).bg, screen.cell(row[0] + 10, 20).bg);
    assert_eq!(screen.cell(row[0] + 10, 20).symbol, "▀");
    assert!(screen.text().contains("C4"), "{}", screen.text());
    quit(session);
}

#[test]
fn only_a_note_with_vibrato_says_so() {
    let steady = HarmonicTone::new(440.0, &[0.3, 0.15]);
    let moving = HarmonicTone {
        vibrato: Some(Vibrato {
            rate_hz: 6.0,
            depth_cents: 50.0,
        }),
        ..steady.clone()
    };
    let samples = [moving.render(6.0), steady.render(6.0)].concat();
    for size in SIZES {
        let (mut session, _dirs) = open(&[("vocals", &samples)], size);
        step(&mut session, 3);
        session
            .wait_for_text(" · vibrato 6.0 Hz ±", TIMEOUT)
            .unwrap();
        let shown = title(&session.screen(), "Vocals");
        // The formula needs more room than the small terminal has.
        assert_eq!(
            shown.ends_with("f(t) = f₀ + Δf·sin(2π·6.0t)"),
            size.0 == 160,
            "{shown}"
        );
        assert!(!shown.contains('…'), "{shown}");
        step(&mut session, 6);
        step(&mut session, 9);
        let shown = title(&session.screen(), "Vocals");
        assert!(
            shown.contains("A4 +0¢") && !shown.contains("vibrato"),
            "{shown}"
        );
        quit(session);
    }
}

#[test]
fn a_lane_without_a_pitch_has_the_spectrogram_only() {
    let samples = tone(220.0, 12.0);
    let (mut session, _dirs) = open(&[("piano", &samples)], (100, 30));
    step(&mut session, 3);
    let plot = title_row(&session.screen(), "Piano") + 1;
    let is_heatmap = |screen: &Screen| {
        (plot..29).all(|row| {
            (4..100).all(|col| {
                let cell = screen.cell(row, col);
                cell.bg != Color::Default && cell.symbol == "▀"
            })
        })
    };
    session.wait_until(is_heatmap, TIMEOUT).unwrap();
    let screen = session.screen();
    assert_eq!(title(&screen, "Piano"), "▌▸Piano");
    assert!(screen.text().contains("▌C3"), "{}", screen.text());
    quit(session);
}

/// Presses random keys for 20 seconds in Phrase zoom, while the terminal changes
/// its width.
fn survives_random_keys(size: (u16, u16), seed: u32) {
    let lead = lead();
    let (mut session, _dirs) = open(
        &[("vocals", &lead), ("bass", &lead), ("other", &lead)],
        size,
    );
    let mut state = seed;
    let mut random = |n: u32| {
        // A linear congruential generator; its upper bits are the good ones.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % n
    };
    let texts = ["+", "+", "-", "-", "m", "s", "h", " ", " "];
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
        let width = size.0 + u16::from(wide);
        session.resize(width, size.1).unwrap();
        let hints = HINTS.chars().count() as u16 + 1;
        session
            .wait_until(
                |s| s.find_text(HINTS) == Some((size.1 - 1, width - hints)),
                TIMEOUT,
            )
            .unwrap();
    }
    let screen = session.screen();
    for name in ["Vocals", "Bass", "Other"] {
        title_row(&screen, name);
    }
    assert!(screen.text().contains("  Phrase "), "{}", screen.text());
    quit(session);
}

#[test]
fn survives_random_keys_in_a_small_terminal() {
    survives_random_keys((100, 30), 5);
}

#[test]
fn survives_random_keys_in_a_large_terminal() {
    survives_random_keys((200, 60), 6);
}
