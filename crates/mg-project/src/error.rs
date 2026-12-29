use std::io;
use std::path::{Path, PathBuf};

use crate::StageId;

/// Result of an operation in this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Why a song could not be analysed or loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The song or a stem could not be read, or the range is empty.
    #[error(transparent)]
    Audio(#[from] mg_io::Error),
    /// Neither `XDG_CACHE_HOME` nor `HOME` names an absolute path.
    #[error("no cache folder: set HOME or XDG_CACHE_HOME to an absolute path")]
    NoCacheDir,
    /// A file or folder of the cache could not be read or written.
    #[error("cannot access {}: {source}", path.display())]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The folder holds no file named after a stem.
    #[error(
        "no stems in {}: expected audio files named vocals, drums, bass, guitar, piano or other",
        dir.display()
    )]
    NoStems {
        /// The folder that was searched.
        dir: PathBuf,
    },
    /// A stage without which there are no stems failed. The next run starts
    /// again from it.
    #[error("{stage} failed: {message}")]
    Stage {
        /// The stage.
        stage: StageId,
        /// What went wrong.
        message: String,
    },
    /// The folder is not a finished project.
    #[error("{} is not an analysed song", dir.display())]
    NotAnalysed {
        /// The folder.
        dir: PathBuf,
    },
}

impl Error {
    /// Adds the path to an error of the system.
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}
