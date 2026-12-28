//! The error type.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

/// Shorthand for results of this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Everything that can go wrong in the harness.
///
/// `Debug` prints the same text as `Display`, so that `unwrap` in a test shows
/// the screen as lines instead of one long escaped string.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The program could not be started.
    #[error("could not start {program}: {reason}")]
    Spawn {
        /// The program as given to `Session::spawn`.
        program: String,
        /// What the system said.
        reason: String,
    },
    /// A terminal needs at least one column and one row.
    #[error("a {cols}x{rows} terminal is not possible")]
    InvalidSize {
        /// Requested columns.
        cols: u16,
        /// Requested rows.
        rows: u16,
    },
    /// Talking to the pseudo-terminal or the process failed.
    #[error("terminal: {0}")]
    Terminal(String),
    /// The awaited thing did not happen in time.
    #[error("timed out after {timeout:?} waiting for {awaited}; the screen was:\n{screen}")]
    Timeout {
        /// What was awaited.
        awaited: String,
        /// How long the harness waited.
        timeout: Duration,
        /// The screen text at the end of the wait.
        screen: String,
    },
    /// The program closed its terminal, so the awaited thing can no longer
    /// happen.
    #[error("the program ended while waiting for {awaited}; the last screen was:\n{screen}")]
    Ended {
        /// What was awaited.
        awaited: String,
        /// The final screen text.
        screen: String,
    },
    /// A file could not be read or written.
    #[error("{}: {source}", path.display())]
    Wav {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: hound::Error,
    },
    /// A temporary directory could not be created or used.
    #[error("temporary files: {0}")]
    TempFiles(#[from] std::io::Error),
    /// The samples cannot be stored as they are.
    #[error("unusable samples: {0}")]
    InvalidSamples(String),
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
