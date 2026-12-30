//! The real program at Cycle zoom: the wave, the equation, and its sound.
#![allow(clippy::unwrap_used)]

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use mg_core::testsignal::{HarmonicTone, click_track};
use mg_e2e::{
    Key, Screen, Session, SessionConfig, bin, read_wav, temp_stems, tone_level_db, write_wav,
};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(30);
const HINTS: &str = "space play  ←/→ seek  ↑/↓ m s lane  123 +/- zoom  q quit";
/// Columns and rows of the smallest and of a usual terminal.
const SIZES: [(u16, u16); 2] = [(100, 30), (160, 45)];
const SECONDS: f64 = 8.0;
const SOUND: &str = "[♪ equation]";

/// Opens a bass of 110 Hz with harmonics, and drums, at Cycle zoom. What is played
/// goes to `out.wav` in the second folder.
fn open((cols, rows): (u16, u16)) -> (Session, [TempDir; 2]) {
    let bass = HarmonicTone::new(110.0, &[0.3, 0.2, 0.1, 0.05]).render(SECONDS);
    let drums = click_track(120.0, SECONDS);
    let folder = temp_stems(&[("bass", &bass), ("drums", &drums)]).unwrap();
    let home = tempfile::tempdir().unwrap();
    let song = home.path().join("song.wav");
    let mix: Vec<f32> = bass
        .iter()
        .zip(&drums)
        .map(|(a, b)| (a + b) * 0.5)
        .collect();
    write_wav(&song, &mix, 1).unwrap();
    let config = SessionConfig {
        cols,
        rows,
        home: Some(home.path().into()),
        ..SessionConfig::default()
    };
    let out = home.path().join("out.wav");
    let args: [&OsStr; 6] = [
        "--no-audio".as_ref(),
        "--record-output".as_ref(),
        out.as_os_str(),
        "--stems".as_ref(),
        folder.path().as_os_str(),
        Path::as_os_str(&song),
    ];
    let mut session = Session::spawn(bin!("musicgraph"), args, config).unwrap();
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    session.send_text("3").unwrap();
    session.wait_for_text("  Cycle 36 ms  ", TIMEOUT).unwrap();
    (session, [folder, home])
}

fn quit(session: &mut Session) {
    session.send_text("q").unwrap();
    let status = session.wait_for_exit(TIMEOUT).unwrap();
    let screen = session.screen();
    assert!(status.success(), "{status:?}\n{}", screen.text());
    assert!(!screen.text().contains("panicked"), "{}", screen.text());
}

/// The text after `name` up to the next blank, in the row that contains `row`.
fn value(screen: &Screen, row: &str, name: &str) -> f64 {
    let (row, _) = screen.find_text(row).unwrap();
    let text = screen.row_text(row);
    let rest = text.split(name).nth(1).unwrap();
    let number = rest.split([' ', 't']).next().unwrap().replace('−', "-");
    number.parse().unwrap()
}

fn residual(screen: &Screen) -> f64 {
    value(screen, " K = ", "residual ")
}

fn resolution(screen: &Screen) -> f64 {
    value(screen, " K = ", "Δf = ")
}

#[test]
fn the_readout_and_the_equation_name_the_fundamental() {
    for size in SIZES {
        let (mut session, _dirs) = open(size);
        for _ in 0..5 {
            session.send_key(Key::Right).unwrap();
        }
        session.wait_for_text("0:00.1 / ", TIMEOUT).unwrap();
        let screen = session.screen();
        let f0 = value(&screen, " K = ", "f₀ = ");
        assert!((f0 - 110.0).abs() < 0.5, "{}", screen.text());
        assert!(screen.find_text(" Hz (A2)").is_some());
        assert!(screen.find_text("window 36.4 ms (4 periods)").is_some());
        let (row, _) = screen.find_text("x(t) ≈ ").unwrap();
        let text = screen.row_text(row);
        // Before the equation only the time at which the window starts.
        assert!(text.starts_with("▌ at 0:00.1"), "{text}");
        assert_eq!(text.split("  ").nth(1).unwrap().find("x(t) ≈ 0."), Some(0));
        let first = value(&screen, "x(t) ≈ ", "cos(2π·");
        assert!((first - 110.0).abs() < 0.5, "{text}");
        assert!(screen.find_text("16f₀").is_some(), "{}", screen.text());
        quit(&mut session);
    }
}

#[test]
fn more_terms_and_longer_windows_show_in_the_readout() {
    let (mut session, _dirs) = open(SIZES[0]);
    for _ in 0..3 {
        session.send_text("k").unwrap();
    }
    session.wait_for_text(" K = 1 ", TIMEOUT).unwrap();
    let mut last = residual(&session.screen());
    let first = last;
    for terms in [2, 4, 8, 16, 32, 64] {
        session.send_text("K").unwrap();
        session
            .wait_for_text(&format!(" K = {terms} "), TIMEOUT)
            .unwrap();
        let now = residual(&session.screen());
        assert!(now <= last, "{terms}: {now} after {last}");
        last = now;
    }
    assert!(last < first - 30.0, "{first} to {last}");

    let before = resolution(&session.screen());
    assert!((before - 27.5).abs() < 0.2, "{before}");
    session.send_text("+").unwrap();
    session.wait_for_text("(5 periods)", TIMEOUT).unwrap();
    // The status row is drawn last.
    session.wait_for_text("  Cycle 45 ms  ", TIMEOUT).unwrap();
    let after = resolution(&session.screen());
    assert!((after - 22.0).abs() < 0.2, "{after}");
    quit(&mut session);
}

/// Levels at 110 and 220 Hz of the bass alone, after these keys and the badge that
/// they lead to.
fn levels(steps: &[(&str, bool)]) -> (f64, f64) {
    let (mut session, dirs) = open(SIZES[0]);
    session.send_text("skkk").unwrap();
    session.wait_for_text(" K = 1 ", TIMEOUT).unwrap();
    session.wait_for_text("[S]", TIMEOUT).unwrap();
    for (keys, on) in steps {
        session.send_text(keys).unwrap();
        session
            .wait_until(|s| s.find_text(SOUND).is_some() == *on, TIMEOUT)
            .unwrap();
    }
    session.send_key(Key::Space).unwrap();
    session.wait_for_text("0:01.5 / ", TIMEOUT).unwrap();
    quit(&mut session);
    let heard = read_wav(dirs[1].path().join("out.wav")).unwrap();
    let left = heard.channel(0);
    // The last second, all of it played.
    let part = &left[left.len() - 44_100..];
    let level = |hz| tone_level_db(part, 44_100, hz);
    (level(110.0), level(220.0))
}

#[test]
fn e_plays_the_equation_and_then_the_original() {
    let original = levels(&[]);
    assert!((original.0 - -10.5).abs() < 0.5, "{original:?}");
    assert!((original.1 - -14.0).abs() < 0.5, "{original:?}");
    let equation = levels(&[("e", true)]);
    assert!((equation.0 - original.0).abs() < 0.5, "{equation:?}");
    assert!(equation.1 < original.1 - 30.0, "{equation:?}");
    let restored = levels(&[("e", true), ("e", false)]);
    assert!((restored.0 - original.0).abs() < 0.1, "{restored:?}");
    assert!((restored.1 - original.1).abs() < 0.1, "{restored:?}");
}

#[test]
fn drums_have_no_fundamental() {
    let (mut session, _dirs) = open(SIZES[0]);
    session.send_key(Key::Down).unwrap();
    session.wait_for_text("▌▸Drums", TIMEOUT).unwrap();
    session.wait_for_text(" · no pitch", TIMEOUT).unwrap();
    // The status row is drawn last, so everything above it is complete.
    session.wait_for_text("  Cycle 20 ms  ", TIMEOUT).unwrap();
    let screen = session.screen();
    assert!(screen.find_text("f₀").is_none(), "{}", screen.text());
    assert!(screen.find_text("window 20.0 ms · Δf = 50.0 Hz").is_some());
    assert!(screen.find_text("1 kHz").is_some(), "{}", screen.text());
    assert!(screen.find_text("x(t) ≈ ").is_some());
    quit(&mut session);
}

/// Presses random keys for 20 seconds in Cycle zoom, while the terminal changes its
/// width.
fn survives_random_keys(size: (u16, u16), seed: u32) {
    let (mut session, _dirs) = open(size);
    let mut state = seed;
    let mut random = |n: u32| {
        // A linear congruential generator; its upper bits are the good ones.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % n
    };
    let texts = [
        "+", "-", "e", "e", "k", "K", "K", "m", "s", "h", " ", " ", "2",
    ];
    let keys = [Key::Right, Key::Left, Key::Up, Key::Down];
    let start = Instant::now();
    let mut wide = false;
    while start.elapsed() < Duration::from_secs(20) {
        for _ in 0..=random(12) {
            if random(3) == 0 {
                session.send_key(keys[random(keys.len() as u32) as usize])
            } else {
                session.send_text(texts[random(texts.len() as u32) as usize])
            }
            .unwrap();
        }
        session.send_text("3").unwrap();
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
    session.wait_for_text("  Cycle ", TIMEOUT).unwrap();
    session.wait_for_text(" K = ", TIMEOUT).unwrap();
    quit(&mut session);
}

#[test]
fn survives_random_keys_in_a_small_terminal() {
    survives_random_keys(SIZES[0], 7);
}

#[test]
fn survives_random_keys_in_a_large_terminal() {
    survives_random_keys((200, 60), 8);
}
