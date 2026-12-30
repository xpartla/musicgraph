//! The real program in a real terminal: one song, one lane.
#![allow(clippy::unwrap_used)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use mg_core::testsignal::{click_track, sine};
use mg_e2e::{Color, Key, Screen, Session, SessionConfig, bin, read_wav, tone_level_db, write_wav};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(20);
const HINTS: &str = "space play  ←/→ seek  ↑/↓ m s lane  123 +/- zoom  q quit";

/// A folder with a `song.wav` and the path of that file. The folder `stems` next
/// to it holds the same audio as the only stem, which gives one lane and needs no
/// separation.
fn song(samples: &[f32]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    write_wav(&path, samples, 1).unwrap();
    std::fs::create_dir(dir.path().join("stems")).unwrap();
    write_wav(stems(&path).join("other.wav"), samples, 1).unwrap();
    (dir, path)
}

fn stems(song: &Path) -> PathBuf {
    song.with_file_name("stems")
}

/// Starts the program silently on a song from [`song`].
fn start(song: &Path, args: &[&OsStr], config: SessionConfig) -> Session {
    let stems = stems(song);
    let fixed = ["--no-audio".as_ref(), "--stems".as_ref(), stems.as_os_str()];
    let args = [&fixed, args, &[song.as_os_str()]].concat();
    Session::spawn(bin!("musicgraph"), args, config).unwrap()
}

fn size(cols: u16, rows: u16) -> SessionConfig {
    SessionConfig {
        cols,
        rows,
        ..SessionConfig::default()
    }
}

/// Changes to the still picture of the whole song.
fn show_whole_song(session: &mut Session) {
    session.send_text("1").unwrap();
    session.wait_for_text("  Song  ", TIMEOUT).unwrap();
}

/// Opens ten seconds of clicks and waits for the first screen.
fn open_clicks(cols: u16, rows: u16) -> (TempDir, Session) {
    let (dir, path) = song(&click_track(60.0, 10.0));
    let session = start(&path, &[], size(cols, rows));
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    (dir, session)
}

/// The position in the status bar, in seconds.
fn shown_time(screen: &Screen) -> Option<f64> {
    let row = screen.row_text(screen.size().1 - 1);
    let (left, _) = row.split_once(" / ")?;
    let (minutes, seconds) = left.split_whitespace().last()?.split_once(':')?;
    Some(minutes.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?)
}

fn quit(mut session: Session) {
    session.send_text("q").unwrap();
    let status = session.wait_for_exit(TIMEOUT).unwrap();
    let screen = session.screen();
    assert!(status.success(), "{status:?}\n{}", screen.text());
    assert!(!screen.is_alternate());
    assert!(!screen.is_cursor_hidden());
    assert!(!screen.text().contains("panicked"), "{}", screen.text());
}

#[test]
fn shows_the_lane_the_ruler_and_the_keys() {
    for (cols, rows) in [(100, 30), (200, 60)] {
        let (_dir, mut session) = open_clicks(cols, rows);
        show_whole_song(&mut session);
        let screen = session.screen();
        assert!(screen.row_text(0).contains("song.wav"));
        let ruler = screen.row_text(2);
        for label in ["0:00", "0:01", "0:09"] {
            assert!(ruler.contains(label), "{ruler}");
        }
        // Below the ruler, which has a second row for the beats.
        assert!(screen.row_text(4).contains("▸Other"));
        assert!(
            screen
                .row_text(rows - 1)
                .contains("paused  0:00.0 / 0:10.0")
        );
        // The first click reaches almost to the top, silence stays in the middle.
        assert_ne!(screen.cell(5, 1).symbol, " ");
        assert_eq!(screen.cell(5, 5).symbol, " ");
        assert_ne!(screen.cell(rows / 2 + 1, 5).symbol, " ");
        quit(session);
    }
}

#[test]
fn space_plays_and_pauses() {
    let (_dir, mut session) = open_clicks(160, 45);
    session.send_key(Key::Space).unwrap();
    session.wait_for_text("playing", TIMEOUT).unwrap();
    session
        .wait_until(|s| shown_time(s).is_some_and(|t| t >= 0.5), TIMEOUT)
        .unwrap();
    session.send_key(Key::Space).unwrap();
    session.wait_for_text("paused", TIMEOUT).unwrap();
    // The word can arrive just before the time that belongs to it, so the time
    // may change once more, but not twice.
    let changes = (0..2)
        .take_while(|_| {
            let before = shown_time(&session.screen());
            let changed = |s: &Screen| shown_time(s) != before;
            session
                .wait_until(changed, Duration::from_millis(700))
                .is_ok()
        })
        .count();
    assert!(changes < 2, "{}", session.screen_text());
    quit(session);
}

#[test]
fn arrows_seek_and_move_the_cursor() {
    let (_dir, mut session) = open_clicks(160, 45);
    show_whole_song(&mut session);
    let cursor_at = |col: u16| move |s: &Screen| s.cell(20, col).bg != Color::Default;
    assert!(cursor_at(1)(&session.screen()));

    session.send_key(Key::Right).unwrap();
    // 159 columns for ten seconds, after the bar on the left.
    session
        .wait_until(
            |s| shown_time(s) == Some(5.0) && cursor_at(80)(s) && !cursor_at(1)(s),
            TIMEOUT,
        )
        .unwrap();
    session.send_key(Key::Left).unwrap();
    session
        .wait_until(
            |s| shown_time(s) == Some(0.0) && cursor_at(1)(s) && !cursor_at(80)(s),
            TIMEOUT,
        )
        .unwrap();
    quit(session);
}

#[test]
fn colours_fit_the_terminal() {
    let (_dir, path) = song(&click_track(60.0, 1.0));
    for (colorterm, is_rgb) in [("truecolor", true), ("", false)] {
        let config = SessionConfig {
            env: vec![("COLORTERM".into(), colorterm.into())],
            ..SessionConfig::default()
        };
        let session = start(&path, &[], config);
        session.wait_for_text(HINTS, TIMEOUT).unwrap();
        let color = session.cell(20, 0).fg;
        assert_eq!(matches!(color, Color::Rgb(..)), is_rgb, "{color:?}");
        assert_ne!(color, Color::Default);
        quit(session);
    }
}

#[test]
fn files_that_cannot_be_opened_give_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.wav");
    std::fs::write(&text, "not audio").unwrap();
    let folder = dir.path().join("folder.wav");
    std::fs::create_dir(&folder).unwrap();
    for (file, message) in [
        (dir.path().join("missing.wav"), "file not found"),
        (text, "unsupported audio format"),
        (folder, "cannot read"),
    ] {
        let args = ["--no-audio".as_ref(), file.as_os_str()];
        let mut session = Session::spawn(bin!("musicgraph"), args, size(160, 45)).unwrap();
        assert!(!session.wait_for_exit(TIMEOUT).unwrap().success());
        let screen = session.screen();
        assert!(!screen.is_alternate());
        let shown = screen.text();
        assert!(
            shown.starts_with(&format!("musicgraph: {message}")),
            "{shown}"
        );

        // Nothing at all may go to the terminal but the message.
        let output = Command::new(bin!("musicgraph"))
            .arg("--no-audio")
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let message = String::from_utf8(output.stderr).unwrap();
        assert_eq!(message.lines().count(), 1);
        // Reasons given by the system are not repeated.
        assert!(message.matches("os error").count() <= 1, "{message}");
    }
}

#[test]
fn without_a_terminal_it_says_so() {
    let (_dir, path) = song(&sine(440.0, 0.5, 0.1));
    let output = Command::new(bin!("musicgraph")).arg(path).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let message = String::from_utf8(output.stderr).unwrap();
    assert_eq!(message, "musicgraph: the output is not a terminal\n");
}

#[test]
fn without_arguments_it_explains_itself() {
    let output = Command::new(bin!("musicgraph")).output().unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(
        help.contains("Usage: musicgraph [OPTIONS] <FILE>"),
        "{help}"
    );
}

#[test]
fn a_small_terminal_can_be_made_larger() {
    let (_dir, path) = song(&click_track(60.0, 10.0));
    let mut session = start(&path, &[], size(80, 20));
    session
        .wait_for_text("terminal too small", TIMEOUT)
        .unwrap();
    assert!(session.find_text("Other").is_none());

    session.resize(160, 45).unwrap();
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    assert!(session.find_text("▸Other").is_some());
    assert!(session.find_text("terminal too small").is_none());
    quit(session);
}

#[test]
fn records_what_was_played() {
    let (dir, path) = song(&sine(440.0, 0.5, 10.0));
    let bounce = dir.path().join("bounce.wav");
    let args = ["--record-output".as_ref(), bounce.as_os_str()];
    let mut session = start(&path, &args, SessionConfig::default());
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    session.send_key(Key::Space).unwrap();
    session
        .wait_until(|s| shown_time(s).is_some_and(|t| t >= 1.0), TIMEOUT)
        .unwrap();
    quit(session);

    let audio = read_wav(&bounce).unwrap();
    assert_eq!((audio.sample_rate, audio.channels), (44_100, 2));
    let left = audio.channel(0);
    // Before the key was pressed there is silence.
    let start = left.iter().position(|&x| x != 0.0).unwrap();
    let played = &left[start..];
    assert!(played.len() >= 44_000, "{} samples", played.len());
    let level = tone_level_db(played, 44_100, 440.0);
    assert!((level - -6.0).abs() < 0.5, "{level} dB");
}

#[test]
fn a_recording_that_cannot_be_saved_is_reported() {
    let (_dir, path) = song(&sine(440.0, 0.5, 1.0));
    // Opened once before, so that no progress is printed.
    let home = tempfile::tempdir().unwrap();
    let config = || SessionConfig {
        home: Some(home.path().into()),
        ..SessionConfig::default()
    };
    let first = start(&path, &[], config());
    first.wait_for_text(HINTS, TIMEOUT).unwrap();
    quit(first);

    // Can be opened, but every write fails.
    let args = ["--record-output".as_ref(), "/dev/full".as_ref()];
    let mut session = start(&path, &args, config());
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    session.send_text("q").unwrap();
    assert!(!session.wait_for_exit(TIMEOUT).unwrap().success());
    let screen = session.screen();
    assert!(!screen.is_alternate());
    assert_eq!(
        screen.text().trim(),
        "musicgraph: the recording was not saved: cannot write /dev/full: \
         No space left on device (os error 28)"
    );
}

/// Presses random keys for 20 seconds, `q` and Control-C excepted, while the
/// terminal changes its width.
fn survives_random_keys(cols: u16, rows: u16, seed: u32) {
    let (_dir, mut session) = open_clicks(cols, rows);
    let mut state = seed;
    let mut random = |n: u32| {
        // A linear congruential generator; its upper bits are the good ones.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % n
    };
    let texts = [
        "m", "s", "h", "1", "2", "3", "+", "-", "e", "k", "K", "[", "]", "?", "é", "🎵",
    ];
    let start = Instant::now();
    let mut wide = false;
    while start.elapsed() < Duration::from_secs(20) {
        for _ in 0..=random(12) {
            match random(12) {
                0..3 => session.send_key(Key::Space),
                3 | 4 => session.send_key(Key::Right),
                5 | 6 => session.send_key(Key::Left),
                7 => session.send_key(Key::Up),
                8 => session.send_key(Key::Down),
                9 => session.send_key([Key::Tab, Key::Enter][random(2) as usize]),
                10 => session.send_key(Key::Escape),
                _ => session.send_text(texts[random(texts.len() as u32) as usize]),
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
    let text = session.screen_text();
    assert!(
        text.contains("▸Other") && !text.contains("panicked"),
        "{text}"
    );
    quit(session);
}

#[test]
fn survives_random_keys_in_a_small_terminal() {
    survives_random_keys(100, 30, 1);
}

#[test]
fn survives_random_keys_in_a_large_terminal() {
    survives_random_keys(200, 60, 2);
}
