//! Test harness that runs a real program in a pseudo-terminal, sends it keys,
//! reads its screen and checks the audio it wrote.
//!
//! See the crate's `README.md` for a complete example test.
//!
//! - [`Session`] runs the program; [`bin!`] finds it.
//! - [`Screen`] is what the terminal shows; [`Cell`] is one character of it.
//! - [`write_wav`] and [`temp_stems`] create input files.
//! - [`read_wav`], [`rms_db`], [`correlation`] and [`tone_level_db`] check
//!   bounced output.
#![forbid(unsafe_code)]

mod audio;
mod error;
mod fixtures;
mod screen;
mod session;

pub use audio::{correlation, read_wav, rms_db, tone_level_db};
pub use error::{Error, Result};
pub use fixtures::{temp_stems, write_wav};
pub use portable_pty::ExitStatus;
pub use screen::{Cell, Screen};
pub use session::{Key, Session, SessionConfig};
pub use tempfile::TempDir;
pub use vt100::Color;

/// Absolute path of a program built by the crate whose integration test this
/// is used in, as a `&'static str`.
///
/// Cargo builds a package's programs before its integration tests and gives
/// their paths to the compiler as `CARGO_BIN_EXE_<name>`. That is why this is a
/// macro, why it only works in files under `tests/`, and why it can only find
/// programs of the same package. A name that does not exist is a compile error.
///
/// ```text
/// let program = mg_e2e::bin!("musicgraph");
/// ```
#[macro_export]
macro_rules! bin {
    ($name:literal) => {
        env!(concat!("CARGO_BIN_EXE_", $name))
    };
}
