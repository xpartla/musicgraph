//! The real program with several stems: lanes, zoom levels, mute and solo.
#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mg_core::testsignal::{click_track, sine};
use mg_e2e::{
    Color, Key, Screen, Session, SessionConfig, bin, read_wav, temp_stems, tone_level_db, write_wav,
};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(20);
const HINTS: &str = "space play  ←/→ seek  ↑/↓ m s lane  123 +/- zoom  q quit";
const SECONDS: f64 = 10.0;

/// A song, its stems and a home folder with the cache.
struct Song {
    stems: TempDir,
    home: TempDir,
}

impl Song {
    /// Bass (110 Hz), vocals (440 Hz) and drums (two clicks a second).
    fn new() -> Self {
        let bass = sine(110.0, 0.3, SECONDS);
        let vocals = sine(440.0, 0.3, SECONDS);
        let drums = click_track(120.0, SECONDS);
        let mix: Vec<f32> = (0..bass.len())
            .map(|i| (bass[i] + vocals[i] + drums[i]) * 0.6)
            .collect();
        let stems = [("bass", &bass[..]), ("vocals", &vocals), ("drums", &drums)];
        let home = tempfile::tempdir().unwrap();
        write_wav(home.path().join("song.wav"), &mix, 1).unwrap();
        Self {
            stems: temp_stems(&stems).unwrap(),
            home,
        }
    }

    fn path(&self) -> PathBuf {
        self.home.path().join("song.wav")
    }

    /// Starts the program without waiting for anything.
    fn start(&self, args: &[&OsStr], cols: u16, rows: u16) -> Session {
        let config = SessionConfig {
            cols,
            rows,
            home: Some(self.home.path().into()),
            ..SessionConfig::default()
        };
        let path = self.path();
        let fixed = [
            "--no-audio".as_ref(),
            "--stems".as_ref(),
            self.stems.path().as_os_str(),
            path.as_os_str(),
        ];
        Session::spawn(bin!("musicgraph"), [&fixed, args].concat(), config).unwrap()
    }

    fn open(&self, cols: u16, rows: u16) -> Session {
        let session = self.start(&[], cols, rows);
        session.wait_for_text(HINTS, TIMEOUT).unwrap();
        session
    }
}

fn quit(mut session: Session) {
    session.send_text("q").unwrap();
    let status = session.wait_for_exit(TIMEOUT).unwrap();
    let screen = session.screen();
    assert!(status.success(), "{status:?}\n{}", screen.text());
    assert!(!screen.text().contains("panicked"), "{}", screen.text());
}

/// The position in the status bar, in seconds.
fn shown_time(screen: &Screen) -> Option<f64> {
    let row = screen.row_text(screen.size().1 - 1);
    let (left, _) = row.split_once(" / ")?;
    let (minutes, seconds) = left.split_whitespace().last()?.split_once(':')?;
    Some(minutes.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?)
}

/// Row of the title of a lane, focused or not.
fn title_row(screen: &Screen, title: &str) -> u16 {
    ["▌ ", "▌▸"]
        .iter()
        .find_map(|start| screen.find_text(&format!("{start}{title}")))
        .unwrap_or_else(|| panic!("no {title}\n{}", screen.text()))
        .0
}

/// The columns of a row that the cursor covers.
fn cursor_columns(screen: &Screen, row: u16) -> Vec<u16> {
    (1..screen.size().0)
        .filter(|&col| screen.cell(row, col).bg != Color::Default)
        .collect()
}

fn wait_for_time(session: &Session, time: f64) {
    session
        .wait_until(|s| shown_time(s) == Some(time), TIMEOUT)
        .unwrap();
}

#[test]
fn lanes_are_in_order_and_the_focus_moves() {
    let song = Song::new();
    for (cols, rows) in [(100, 30), (160, 45)] {
        let mut session = song.open(cols, rows);
        let screen = session.screen();
        let titles = ["Vocals", "Bass", "Drums"].map(|title| title_row(&screen, title));
        assert!(titles.is_sorted(), "{}", screen.text());
        assert!(screen.find_text("▌▸Vocals").is_some());

        session.send_key(Key::Down).unwrap();
        session.wait_for_text("▌▸Bass", TIMEOUT).unwrap();
        session.wait_for_text("▌ Vocals", TIMEOUT).unwrap();
        session.send_key(Key::Up).unwrap();
        session.wait_for_text("▌▸Vocals", TIMEOUT).unwrap();
        quit(session);
    }
}

#[test]
fn mute_and_solo_show_their_badges() {
    let song = Song::new();
    let mut session = song.open(100, 30);
    session.send_key(Key::Down).unwrap();
    for (key, title) in [
        ("m", "▸Bass [M] "),
        ("s", "▸Bass [M] [S] "),
        ("m", "▸Bass [S] "),
        ("s", "▸Bass  "),
    ] {
        session.send_text(key).unwrap();
        session.wait_for_text(title, TIMEOUT).unwrap();
        assert!(session.find_text("Vocals  ").is_some());
    }
    quit(session);
}

/// Presses `key` on the vocals lane, plays for a second, and returns the levels
/// of the 110 Hz and the 440 Hz tone in what would have been heard.
fn levels_after(key: &str, badge: &str) -> (f64, f64) {
    let song = Song::new();
    let bounce = song.home.path().join("bounce.wav");
    let args = ["--record-output".as_ref(), bounce.as_os_str()];
    let mut session = song.start(&args, 160, 45);
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    session.send_text(key).unwrap();
    session
        .wait_for_text(&format!("▸Vocals {badge}"), TIMEOUT)
        .unwrap();
    session.send_key(Key::Space).unwrap();
    session
        .wait_until(|s| shown_time(s).is_some_and(|t| t >= 1.0), TIMEOUT)
        .unwrap();
    quit(session);

    let left = read_wav(&bounce).unwrap().channel(0);
    let start = left.iter().position(|&x| x != 0.0).unwrap();
    // Between two clicks, which hold a little of every frequency, and a whole
    // number of periods of both tones.
    let part = &left[start + 4_410..start + 4_410 + 13_230];
    let level = |freq| tone_level_db(part, 44_100, freq);
    (level(110.0), level(440.0))
}

#[test]
fn a_muted_lane_is_not_heard() {
    let (bass, vocals) = levels_after("m", "[M]");
    assert!((bass - -10.5).abs() < 0.5, "{bass} dB");
    assert!(vocals < bass - 40.0, "{vocals} dB");
}

#[test]
fn only_a_soloed_lane_is_heard() {
    let (bass, vocals) = levels_after("s", "[S]");
    assert!((vocals - -10.5).abs() < 0.5, "{vocals} dB");
    assert!(bass < vocals - 40.0, "{bass} dB");
}

#[test]
fn zoom_keys_change_the_indicator_and_the_window() {
    // At Cycle zoom, whole periods of the vocals: 4, 5 and 4 of 440 Hz.
    let song = Song::new();
    let mut session = song.open(100, 30);
    assert!(session.find_text("  Phrase 6 s  ").is_some());
    for (key, shown) in [
        ("+", "  Phrase 10 s  "),
        ("-", "  Phrase 6 s  "),
        ("-", "  Phrase 4 s  "),
        ("1", "  Song  "),
        ("3", "  Cycle 9 ms  "),
        ("+", "  Cycle 11 ms  "),
        ("-", "  Cycle 9 ms  "),
        ("2", "  Phrase 4 s  "),
    ] {
        session.send_text(key).unwrap();
        session.wait_for_text(shown, TIMEOUT).unwrap();
        assert!(session.find_text(HINTS).is_some());
    }
    quit(session);
}

#[test]
fn the_lanes_scroll_while_the_song_plays() {
    let song = Song::new();
    let mut session = song.open(160, 45);
    let first = title_row(&session.screen(), "Drums") + 1;
    let picture =
        |screen: &Screen| -> Vec<String> { (first..44).map(|row| screen.row_text(row)).collect() };
    session.send_key(Key::Space).unwrap();
    let mut pictures = HashSet::new();
    let mut started = None;
    session
        .wait_until(
            |screen| {
                let now = shown_time(screen).unwrap();
                let started = *started.get_or_insert(now);
                assert!(now < started + 2.0, "{} pictures", pictures.len());
                // 159 columns, of which 53 are before the cursor.
                assert_eq!(cursor_columns(screen, first), [54]);
                pictures.insert(picture(screen));
                pictures.len() >= 10
            },
            TIMEOUT,
        )
        .unwrap();

    session.send_key(Key::Space).unwrap();
    session.wait_for_text("paused", TIMEOUT).unwrap();
    // The last frame can arrive in two parts, so the picture may change once more.
    let changes = (0..2)
        .take_while(|_| {
            let before = picture(&session.screen());
            let changed = |s: &Screen| picture(s) != before;
            session
                .wait_until(changed, Duration::from_millis(700))
                .is_ok()
        })
        .count();
    assert!(changes < 2, "{}", session.screen_text());
    quit(session);
}

#[test]
fn a_seek_moves_the_time_and_the_mark_but_not_the_cursor() {
    let song = Song::new();
    let mut session = song.open(100, 30);
    let lane = title_row(&session.screen(), "Drums") + 1;
    // Its symbol and its background are white in the strip.
    let mark =
        |screen: &Screen| (1..100).find(|&col| screen.cell(1, col).bg == Color::Rgb(255, 255, 255));
    assert_eq!(mark(&session.screen()), Some(1));
    assert_eq!(cursor_columns(&session.screen(), lane), [34]);
    // Half a window, of 10 s in 99 columns.
    for (time, column) in [(3.0, 30), (6.0, 60)] {
        session.send_key(Key::Right).unwrap();
        session
            .wait_until(
                |s| shown_time(s) == Some(time) && mark(s) == Some(column),
                TIMEOUT,
            )
            .unwrap();
        assert_eq!(cursor_columns(&session.screen(), lane), [34]);
    }
    session.send_key(Key::Left).unwrap();
    wait_for_time(&session, 3.0);
    quit(session);
}

/// The files of the only project in the cache with the time each was written.
fn cached(home: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let projects = home.join("cache/musicgraph/projects");
    let project = std::fs::read_dir(projects).unwrap().next().unwrap();
    let mut files: Vec<_> = ["", "stems", "analysis"]
        .iter()
        .flat_map(|folder| {
            std::fs::read_dir(project.as_ref().unwrap().path().join(folder)).unwrap()
        })
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.path().is_file())
        .map(|entry| (entry.path(), entry.metadata().unwrap().modified().unwrap()))
        .collect();
    files.sort();
    files
}

#[test]
fn the_first_launch_analyses_and_the_second_does_not() {
    let song = Song::new();
    // Progress is on the ordinary screen, which is back after the program ends.
    let mut session = song.open(100, 30);
    session.send_text("q").unwrap();
    assert!(session.wait_for_exit(TIMEOUT).unwrap().success());
    let screen = session.screen();
    for stage in ["decode", "separate", "pitch", "beats", "drums", "chords"] {
        let (row, col) = screen.find_text(stage).unwrap();
        assert_eq!(col, 0);
        assert!(screen.row_text(row).ends_with("done"), "{}", screen.text());
    }
    let files = cached(song.home.path());
    assert!(files.len() > 6);

    let mut session = song.open(100, 30);
    title_row(&session.screen(), "Drums");
    session.send_text("q").unwrap();
    assert!(session.wait_for_exit(TIMEOUT).unwrap().success());
    assert_eq!(session.screen_text(), "");
    assert_eq!(cached(song.home.path()), files);
}

#[test]
fn a_folder_without_stems_gives_a_message() {
    let song = Song::new();
    let empty = tempfile::tempdir().unwrap();
    let path = song.path();
    for (folder, message) in [
        (empty.path().to_owned(), "no stems in"),
        (empty.path().join("missing"), "cannot access"),
    ] {
        let args = [
            "--no-audio".as_ref(),
            "--stems".as_ref(),
            folder.as_os_str(),
            path.as_os_str(),
        ];
        let mut session =
            Session::spawn(bin!("musicgraph"), args, SessionConfig::default()).unwrap();
        assert!(!session.wait_for_exit(TIMEOUT).unwrap().success());
        let shown = session.screen_text();
        let expected = format!("musicgraph: {message}");
        assert!(shown.starts_with(&expected), "{shown}");
        assert!(!session.screen().is_alternate());
    }
}

/// Fails before it needs the network: there is a file where the folder of the
/// model should be.
#[test]
fn a_model_that_cannot_be_stored_gives_a_message() {
    let song = Song::new();
    let cache = song.home.path().join("cache/musicgraph");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("models"), "").unwrap();
    let path = song.path();
    let config = SessionConfig {
        cols: 200,
        home: Some(song.home.path().into()),
        ..SessionConfig::default()
    };
    let args = ["--no-audio".as_ref(), path.as_os_str()];
    let mut session = Session::spawn(bin!("musicgraph"), args, config).unwrap();
    let status = session.wait_for_exit(TIMEOUT).unwrap();
    assert_eq!(status.exit_code(), 1);
    let screen = session.screen();
    let shown = screen.text();
    assert!(shown.contains("separate  failed: "), "{shown}");
    assert_eq!(shown.matches("musicgraph: ").count(), 1, "{shown}");
    assert!(shown.contains("htdemucs_6s.onnx"), "{shown}");
    assert!(!screen.is_alternate());
}

/// Starts the program on the song itself, with the model from the user's cache.
/// The results go to the folder of the song.
fn separate(song: &Song) -> Session {
    let user = std::env::var_os("XDG_CACHE_HOME").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache"),
        PathBuf::from,
    );
    let cache = song.home.path().join("cache/musicgraph");
    std::fs::create_dir_all(&cache).unwrap();
    for folder in ["models", "runtime"] {
        let link = cache.join(folder);
        if !link.exists() {
            std::os::unix::fs::symlink(user.join("musicgraph").join(folder), link).unwrap();
        }
    }
    let config = SessionConfig {
        home: Some(song.home.path().into()),
        ..SessionConfig::default()
    };
    let path = song.path();
    let args = ["--no-audio".as_ref(), path.as_os_str()];
    Session::spawn(bin!("musicgraph"), args, config).unwrap()
}

/// Loads the model twice, one after the other.
#[test]
#[ignore = "needs the separation model and 2 GB of memory"]
fn needs_model_a_song_is_separated_and_the_memory_given_back() {
    const LONG: Duration = Duration::from_secs(200);
    let song = Song::new();
    let mut session = separate(&song);
    session.wait_for_text("loading the model", LONG).unwrap();
    session.send_text("\x03").unwrap();
    assert!(!session.wait_for_exit(TIMEOUT).unwrap().success());
    assert!(!session.screen().is_alternate());

    let session = separate(&song);
    // The model hears no voice in a sine wave, so that lane is hidden.
    session.wait_for_text("▌ Drums", LONG).unwrap();
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    let status = format!("/proc/{}/status", session.process_id().unwrap());
    let status = std::fs::read_to_string(status).unwrap();
    let held = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    let held: u64 = held
        .unwrap()
        .trim()
        .trim_end_matches(" kB")
        .parse()
        .unwrap();
    println!("{} MB held", held / 1024);
    // Without the restart it is 500 MB and more.
    assert!(held < 300 * 1024, "{} MB held", held / 1024);
    quit(session);

    let session = separate(&song);
    session.wait_for_text(HINTS, TIMEOUT).unwrap();
    quit(session);
}

/// Presses random keys for 20 seconds, `q` and Control-C excepted, while the
/// terminal changes its width.
fn survives_random_keys(cols: u16, rows: u16, seed: u32) {
    let song = Song::new();
    let mut session = song.open(cols, rows);
    let mut state = seed;
    let mut random = |n: u32| {
        // A linear congruential generator; its upper bits are the good ones.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) % n
    };
    let texts = ["m", "s", "h", "1", "2", "3", "+", "-", "x", "é"];
    let keys = [Key::Space, Key::Right, Key::Left, Key::Up, Key::Down];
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
    for title in ["Vocals", "Bass", "Drums"] {
        title_row(&screen, title);
    }
    assert!(!screen.text().contains("panicked"), "{}", screen.text());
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
