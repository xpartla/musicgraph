//! The example shown in the README; keep the two the same.

use std::time::Duration;

use mg_e2e::{Key, Session, SessionConfig, bin};

const TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn space_counts_up_and_q_quits() {
    let config = SessionConfig {
        cols: 100,
        rows: 30,
        ..SessionConfig::default()
    };
    let no_args: [&str; 0] = [];
    let mut app = Session::spawn(bin!("mg-e2e-fixture"), no_args, config).unwrap();
    app.wait_for_text("count: 0", TIMEOUT).unwrap();

    app.send_key(Key::Space).unwrap();
    app.wait_for_text("count: 1", TIMEOUT).unwrap();

    app.send_text("q").unwrap();
    assert!(app.wait_for_exit(TIMEOUT).unwrap().success());
}
