//! What can go wrong between a file and a buffer.

use std::io;
use std::path::{Path, PathBuf};

use mg_core::Seconds;

/// Result of an operation in this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Why audio could not be read, converted or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The path does not exist.
    #[error("file not found: {}", path.display())]
    NotFound {
        /// The missing file.
        path: PathBuf,
    },
    /// The file exists but the system could not read it.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// The unreadable file.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The file could not be created or written.
    #[error("cannot write {}: {source}", path.display())]
    Write {
        /// The file being written.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The file is not audio, is damaged beyond use, or uses a format or codec
    /// that is not supported.
    #[error("unsupported audio format in {}: {reason}", path.display())]
    Unsupported {
        /// The rejected file.
        path: PathBuf,
        /// What was wrong with it.
        reason: String,
    },
    /// The file is well formed but contains no audio at all.
    #[error("{} contains no audio", path.display())]
    NoAudio {
        /// The empty file.
        path: PathBuf,
    },
    /// The requested range holds no audio: it is reversed, has no length, or
    /// starts after the end of the file.
    #[error("no audio between {from} s and {to} s")]
    EmptyRange {
        /// Start of the requested range.
        from: Seconds,
        /// End of the requested range.
        to: Seconds,
    },
    /// The buffer has no channels, or a sample rate that cannot be converted.
    #[error("invalid audio: {0}")]
    InvalidAudio(String),
    /// The text is not a time.
    #[error("invalid time \"{0}\": expected ss, mm:ss or hh:mm:ss")]
    InvalidTime(String),
}

impl Error {
    pub(crate) fn read(path: &Path, source: io::Error) -> Self {
        let path = path.to_owned();
        if source.kind() == io::ErrorKind::NotFound {
            Self::NotFound { path }
        } else {
            Self::Read { path, source }
        }
    }

    pub(crate) fn unsupported(path: &Path, reason: impl ToString) -> Self {
        Self::Unsupported {
            path: path.to_owned(),
            reason: reason.to_string(),
        }
    }
}
