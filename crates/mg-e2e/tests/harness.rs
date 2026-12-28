//! The harness, tested against the fixture program and a few shell commands.
#![allow(clippy::unwrap_used, reason = "test helpers outside #[test] functions")]

use std::path::Path;
use std::time::{Duration, Instant};

use mg_e2e::{Color, Error, Key, Screen, Session, SessionConfig, bin};

const TIMEOUT: Duration = Duration::from_secs(20);
const NO_ARGS: [&str; 0] = [];

/// The fixture program, once its first frame is complete.
fn fixture(config: SessionConfig) -> Session {
    let session = Session::spawn(bin!("mg-e2e-fixture"), NO_ARGS, config).unwrap();
    session.wait_until(frame_complete, TIMEOUT).unwrap();
    session
}

/// The fixture draws its bottom right corner last.
fn frame_complete(screen: &Screen) -> bool {
    let (cols, rows) = screen.size();
    screen.cell(rows - 1, cols - 1).symbol == "#"
}

fn shell(script: &str) -> Session {
    Session::spawn("/bin/sh", ["-c", script], SessionConfig::default()).unwrap()
}

/// Whether a process exists and has not merely been left for its parent to
/// collect.
fn is_running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| !stat.rsplit(')').next().unwrap().starts_with(" Z"))
}

fn assert_stops(pid: u32) {
    let start = Instant::now();
    while is_running(pid) {
        assert!(start.elapsed() < TIMEOUT, "process {pid} is still running");
        std::thread::yield_now();
    }
}

#[test]
fn the_readme_shows_the_tested_example() {
    assert!(include_str!("../README.md").contains(include_str!("readme_example.rs")));
}

#[test]
fn keys_change_the_screen_and_q_exits() {
    let mut app = fixture(SessionConfig::default());
    assert_eq!(app.row_text(1), "count: 0.");
    assert_eq!(app.find_text("fixture"), Some((0, 2)));
    assert!(app.screen_text().starts_with("  fixture\ncount: 0.\n"));
    assert!(app.screen().is_alternate() && app.screen().is_cursor_hidden());

    app.send_key(Key::Space).unwrap();
    assert_eq!(app.wait_for_text("count: 1.", TIMEOUT).unwrap(), (1, 0));
    app.send_key(Key::Down).unwrap();
    app.send_key(Key::Down).unwrap();
    app.wait_for_text("count: -1.", TIMEOUT).unwrap();

    app.send_text("q").unwrap();
    let status = app.wait_for_exit(TIMEOUT).unwrap();
    assert!(status.success());
    assert_eq!(status.exit_code(), 0);
    // The status can be asked for again, and the restored screen is complete.
    assert!(app.wait_for_exit(Duration::ZERO).unwrap().success());
    assert_eq!(app.screen_text(), "goodbye");
    assert!(!app.screen().is_alternate() && !app.screen().is_cursor_hidden());
}

#[test]
fn every_named_key_arrives_as_itself() {
    let mut app = fixture(SessionConfig::default());
    for (key, name) in [
        (Key::Up, "Up"),
        (Key::Down, "Down"),
        (Key::Left, "Left"),
        (Key::Right, "Right"),
        (Key::Space, "Char(' ')"),
        (Key::Tab, "Tab"),
        (Key::Escape, "Esc"),
        (Key::Enter, "Enter"),
    ] {
        app.send_key(key).unwrap();
        app.wait_for_text(&format!("last key: {name}."), TIMEOUT)
            .unwrap();
    }
    app.send_text("é").unwrap();
    app.wait_for_text("last key: Char('é').", TIMEOUT).unwrap();
}

#[test]
fn arrows_follow_the_application_cursor_mode() {
    // `cat -v` shows the bytes it receives, once per line.
    let mut app = shell("stty -echo; printf '\\033[?1hready\\n'; exec cat -v");
    app.wait_for_text("ready", TIMEOUT).unwrap();
    app.send_key(Key::Left).unwrap();
    app.send_text("\n").unwrap();
    app.wait_for_text("^[OD", TIMEOUT).unwrap();
}

#[test]
fn an_exit_code_other_than_zero_is_reported() {
    let mut app = fixture(SessionConfig::default());
    app.send_text("x").unwrap();
    let status = app.wait_for_exit(TIMEOUT).unwrap();
    assert_eq!((status.success(), status.exit_code()), (false, 3));
}

#[test]
fn cells_report_truecolor() {
    let app = fixture(SessionConfig::default());
    let coloured = app.cell(0, 2);
    assert_eq!(coloured.symbol, "f");
    assert_eq!(coloured.fg, Color::Rgb(255, 128, 0));
    assert_eq!(coloured.bg, Color::Rgb(0, 0, 64));
    let plain = app.cell(1, 0);
    assert_eq!(plain.symbol, "c");
    assert_eq!((plain.fg, plain.bg), (Color::Default, Color::Default));
}

#[test]
fn resize_redraws_at_the_new_size() {
    let mut app = fixture(SessionConfig::default());
    assert_eq!(app.row_text(3), "size: 160x45.");
    for (cols, rows) in [(100, 30), (200, 60), (20, 6)] {
        app.resize(cols, rows).unwrap();
        let size = format!("size: {cols}x{rows}.");
        app.wait_until(|s| s.row_text(3) == size && frame_complete(s), TIMEOUT)
            .unwrap();
        assert_eq!(app.screen().size(), (cols, rows));
    }
}

#[test]
fn a_resize_right_after_the_first_frame_is_not_lost() {
    // The pause makes sure that the resize comes before the program first asks
    // for events.
    let config = SessionConfig::default();
    let mut app = Session::spawn(bin!("mg-e2e-fixture"), ["slow"], config).unwrap();
    app.wait_until(frame_complete, TIMEOUT).unwrap();
    app.resize(100, 30).unwrap();
    app.wait_for_text("size: 100x30.", TIMEOUT).unwrap();
}

#[test]
fn a_size_of_zero_is_refused() {
    let config = SessionConfig {
        rows: 0,
        ..SessionConfig::default()
    };
    let error = Session::spawn(bin!("mg-e2e-fixture"), NO_ARGS, config).err();
    assert!(matches!(error, Some(Error::InvalidSize { .. })));

    let mut app = fixture(SessionConfig::default());
    let error = app.resize(0, 30).unwrap_err();
    assert!(matches!(error, Error::InvalidSize { cols: 0, rows: 30 }));
    assert_eq!(app.screen().size(), (160, 45));
}

#[test]
fn a_wait_that_cannot_succeed_reports_the_screen() {
    let mut app = fixture(SessionConfig::default());
    let timeout = Duration::from_millis(300);

    let start = Instant::now();
    let error = app.wait_for_text("no such text", timeout).unwrap_err();
    assert!(start.elapsed() >= timeout);
    assert!(matches!(error, Error::Timeout { .. }));
    // `unwrap` prints the debug form, so it has to be readable too.
    for message in [error.to_string(), format!("{error:?}")] {
        assert!(message.contains("\"no such text\""), "{message}");
        assert!(message.contains("300ms"), "{message}");
        assert!(message.contains(&app.screen_text()), "{message}");
    }

    let error = app.wait_until(|_| false, timeout).unwrap_err();
    assert!(error.to_string().contains("count: 0."), "{error}");
    let error = app.wait_for_exit(timeout).unwrap_err();
    assert!(error.to_string().contains("count: 0."), "{error}");
    assert!(app.process_id().is_some_and(is_running));
}

#[test]
fn a_wait_ends_on_time_while_the_program_keeps_drawing() {
    let app = shell("while :; do echo tick; done");
    app.wait_for_text("tick", TIMEOUT).unwrap();
    // Each look takes longer than the program needs to change the screen again,
    // and at 20 ms or more a look, 300 ms are over after 15 of them.
    let mut looks = 0;
    let slow = |_: &Screen| {
        looks += 1;
        std::thread::sleep(Duration::from_millis(20));
        looks > 100
    };
    let result = app.wait_until(slow, Duration::from_millis(300));
    assert!(matches!(result, Err(Error::Timeout { .. })));
    assert!(looks <= 15, "{looks}");
}

#[test]
fn a_wait_ends_early_when_the_program_does() {
    let app = shell("echo last words");
    let start = Instant::now();
    let error = app
        .wait_for_text("never", Duration::from_secs(600))
        .unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(60));
    assert!(matches!(error, Error::Ended { .. }));
    assert!(error.to_string().contains("last words"), "{error}");
    // What was on the screen can still be found.
    app.wait_for_text("last words", Duration::ZERO).unwrap();
}

#[test]
fn the_last_output_is_on_screen_after_the_exit() {
    let mut app = shell("seq 1 20000; echo end");
    assert!(app.wait_for_exit(TIMEOUT).unwrap().success());
    assert_eq!(app.row_text(43), "end");
    assert_eq!(app.row_text(42), "20000");
}

#[test]
fn a_program_can_ask_for_the_cursor_position() {
    let mut app = fixture(SessionConfig::default());
    app.send_text("c").unwrap();
    app.wait_for_text("cursor at (7, 3).", TIMEOUT).unwrap();
}

#[test]
fn dropping_a_session_stops_the_program() {
    let app = fixture(SessionConfig::default());
    let pid = app.process_id().unwrap();
    let home = app.home().to_owned();
    assert!(is_running(pid) && home.is_dir());
    drop(app);
    // Gone at once and not even a zombie: the harness has collected it.
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    assert!(!home.exists());
}

#[test]
fn a_panic_in_a_test_stops_the_program() {
    let mut pid = 0;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let app = fixture(SessionConfig::default());
        pid = app.process_id().unwrap();
        assert!(app.find_text("no such text").is_some(), "expected panic");
    }));
    assert!(result.is_err());
    assert!(pid != 0 && !Path::new(&format!("/proc/{pid}")).exists());
}

#[test]
fn dropping_reaches_programs_that_ignore_a_hang_up_and_their_children() {
    let app = shell("trap '' HUP INT TERM; sleep 600 & echo \"child=$!.\"; wait");
    app.wait_until(|s| s.row_text(0).ends_with('.'), TIMEOUT)
        .unwrap();
    let parent = app.process_id().unwrap();
    let line = app.row_text(0);
    let child = line.strip_prefix("child=").unwrap().trim_end_matches('.');
    let child: u32 = child.parse().unwrap();
    assert!(is_running(parent) && is_running(child));
    drop(app);
    assert!(!is_running(parent));
    assert_stops(child);
}

#[test]
fn parallel_sessions_do_not_interfere() {
    let mut sessions = [3, 8].map(|presses| (presses, fixture(SessionConfig::default())));
    std::thread::scope(|scope| {
        for (presses, app) in &mut sessions {
            scope.spawn(move || {
                for n in 1..=*presses {
                    app.send_key(Key::Space).unwrap();
                    app.wait_for_text(&format!("count: {n}."), TIMEOUT).unwrap();
                }
            });
        }
    });
    // Both are still running, each with its own count and cache.
    for (presses, app) in &sessions {
        assert_eq!(app.row_text(1), format!("count: {presses}."));
        let cache = app.cache_dir();
        assert_eq!(app.row_text(4), format!("cache: {}.", cache.display()));
    }
    assert_ne!(sessions[0].1.cache_dir(), sessions[1].1.cache_dir());
}

#[test]
fn sending_to_a_program_that_stopped_reading_fails_with_the_screen() {
    let timeout = Duration::from_millis(300);
    let config = SessionConfig {
        send_timeout: timeout,
        ..SessionConfig::default()
    };
    let script = "stty raw -echo; echo ready; exec sleep 600";
    let mut app = Session::spawn("/bin/sh", ["-c", script], config).unwrap();
    app.wait_for_text("ready", TIMEOUT).unwrap();
    let pid = app.process_id().unwrap();

    // Far more than the terminal holds for a program that does not read.
    let start = Instant::now();
    let error = app.send_text(&"x".repeat(1 << 20)).unwrap_err();
    assert!(start.elapsed() >= timeout);
    assert!(matches!(error, Error::Timeout { .. }));
    let message = error.to_string();
    assert!(message.contains("read its input"), "{message}");
    assert!(message.contains("ready"), "{message}");
    // Keys do not get past the text that is stuck, and fail in the same way.
    let error = app.send_key(Key::Up).unwrap_err();
    assert!(matches!(error, Error::Timeout { .. }));

    drop(app);
    assert!(!is_running(pid));
}

#[test]
fn a_long_text_arrives_whole() {
    let mut app = shell("stty raw -echo; echo ready; head -c 300000 | wc -c; echo done");
    app.wait_for_text("ready", TIMEOUT).unwrap();
    app.send_text(&"x".repeat(300_000)).unwrap();
    app.wait_for_text("300000", TIMEOUT).unwrap();
}

#[test]
fn sending_after_the_exit_is_not_an_error() {
    let mut app = shell("exit 0");
    app.wait_for_exit(TIMEOUT).unwrap();
    app.send_key(Key::Up).unwrap();
    app.send_text(&"x".repeat(100_000)).unwrap();
}

#[test]
fn the_environment_is_isolated_and_can_be_changed() {
    let script = "echo $TERM $COLORTERM ${NO_COLOR-unset} $EXTRA; \
                  echo $XDG_CACHE_HOME; echo $XDG_CONFIG_HOME; pwd; echo end";
    let work = tempfile::tempdir().unwrap();
    let config = SessionConfig {
        cwd: Some(work.path().to_owned()),
        env: vec![("EXTRA".into(), "yes".into())],
        ..SessionConfig::default()
    };
    let mut app = Session::spawn("/bin/sh", ["-c", script], config).unwrap();
    app.wait_for_exit(TIMEOUT).unwrap();
    let home = app.home().display().to_string();
    let work = work.path().canonicalize().unwrap().display().to_string();
    let expected =
        format!("xterm-256color truecolor unset yes\n{home}/cache\n{home}/config\n{work}\nend");
    assert_eq!(app.screen_text(), expected);
    assert!(app.cache_dir().is_dir() && app.config_dir().is_dir());
}

#[test]
fn sessions_can_share_a_home() {
    let home = tempfile::tempdir().unwrap();
    let run = |script: &str| {
        let config = SessionConfig {
            home: Some(home.path().to_owned()),
            ..SessionConfig::default()
        };
        let mut app = Session::spawn("/bin/sh", ["-c", script], config).unwrap();
        assert!(app.wait_for_exit(TIMEOUT).unwrap().success());
        app.screen_text()
    };
    run("echo warm > $XDG_CACHE_HOME/state");
    assert_eq!(run("cat $XDG_CACHE_HOME/state"), "warm");
    assert!(home.path().join("cache/state").is_file());
}

#[test]
fn a_program_that_cannot_start_is_an_error() {
    let missing = Session::spawn("/no/such/program", NO_ARGS, SessionConfig::default()).err();
    assert!(missing.unwrap().to_string().contains("/no/such/program"));

    let config = SessionConfig {
        cwd: Some("/no/such/directory".into()),
        ..SessionConfig::default()
    };
    let error = Session::spawn("/bin/sh", NO_ARGS, config).err().unwrap();
    assert!(error.to_string().contains("/no/such/directory"), "{error}");
}
