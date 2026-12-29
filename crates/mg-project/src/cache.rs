use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::manifest::Range;
use crate::pipeline::{self, Outcome, Request};
use crate::stages::Stages;
use crate::{Error, ProgressEvent, Result};

/// The folder that holds analysed songs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    root: PathBuf,
}

impl Cache {
    /// The user's cache: `$XDG_CACHE_HOME/musicgraph`, or `~/.cache/musicgraph`
    /// when that variable is not an absolute path.
    pub fn from_env() -> Result<Self> {
        Self::locate(env::var_os("XDG_CACHE_HOME"), env::var_os("HOME"))
    }

    fn locate(xdg: Option<OsString>, home: Option<OsString>) -> Result<Self> {
        let absolute = |path: Option<OsString>| path.map(PathBuf::from).filter(|p| p.is_absolute());
        absolute(xdg)
            .or_else(|| Some(absolute(home)?.join(".cache")))
            .map(|base| Self::at(base.join("musicgraph")))
            .ok_or(Error::NoCacheDir)
    }

    /// A cache in a folder of its own. It is created when needed.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Does whatever work on a song has not been done before.
    ///
    /// `progress` is called on this thread, and only for stages that run: when
    /// everything is in the cache already, it is not called. The exception is a
    /// second run on the same song at the same time, also from another process.
    /// It waits for the first, and says so as progress of [`StageId::Decode`],
    /// which then ends even if that stage does not have to run.
    ///
    /// [`StageId::Decode`]: crate::StageId::Decode
    ///
    /// Fails when there are no stems in the end. An analysis that fails is
    /// listed in [`Outcome::failed`] instead, and tried again by the next run.
    pub fn run(
        &self,
        request: &Request<'_>,
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<Outcome> {
        pipeline::run(
            &self.projects(),
            request,
            &Stages::standard(request.stems),
            progress,
        )
    }

    /// Deletes all analysed songs. Downloaded models stay.
    pub fn clear(&self) -> Result<()> {
        let projects = self.projects();
        match fs::remove_dir_all(&projects) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(Error::io(&projects)(e)),
            _ => Ok(()),
        }
    }

    fn projects(&self) -> PathBuf {
        self.root.join("projects")
    }
}

/// Fingerprint of a file's contents.
pub(crate) fn hash_file(path: &Path) -> Result<blake3::Hash> {
    let hash = || {
        Ok(blake3::Hasher::new()
            .update_reader(File::open(path)?)?
            .finalize())
    };
    hash().map_err(|source: io::Error| {
        let path = path.to_owned();
        Error::Audio(if source.kind() == io::ErrorKind::NotFound {
            mg_io::Error::NotFound { path }
        } else {
            mg_io::Error::Read { path, source }
        })
    })
}

/// Name of the folder for one song, range and model. The model comes last,
/// because it is the only part whose length varies.
pub(crate) fn project_key(song: blake3::Hash, range: Range, model: &str) -> String {
    blake3::Hasher::new()
        .update(song.as_bytes())
        .update(&range.from.to_le_bytes())
        .update(&range.end().to_le_bytes())
        .update(model.as_bytes())
        .finalize()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_xdg_rules() {
        let locate = |xdg: Option<&str>, home: Option<&str>| {
            Cache::locate(xdg.map(Into::into), home.map(Into::into)).map(|cache| cache.root)
        };
        let xdg = locate(Some("/x"), Some("/home/me")).unwrap();
        assert_eq!(xdg, Path::new("/x/musicgraph"));
        for unusable in [None, Some(""), Some("relative")] {
            let home = locate(unusable, Some("/home/me")).unwrap();
            assert_eq!(home, Path::new("/home/me/.cache/musicgraph"));
        }
        assert!(matches!(locate(None, None), Err(Error::NoCacheDir)));
        assert!(matches!(locate(None, Some("me")), Err(Error::NoCacheDir)));
    }

    #[test]
    fn the_environment_decides_where_the_cache_is() {
        let expected = Cache::locate(env::var_os("XDG_CACHE_HOME"), env::var_os("HOME"));
        assert_eq!(Cache::from_env().ok(), expected.ok());
    }

    #[test]
    fn the_key_depends_on_every_part() {
        let range = |range| Range::new(range).unwrap();
        let (song, all) = (blake3::hash(b"song"), range(None));
        let key = project_key(song, all, "model");
        assert_eq!(key.len(), 64);
        assert_eq!(key, project_key(song, all, "model"));
        assert_eq!(
            key,
            project_key(song, range(Some((-1.0, f64::INFINITY))), "model")
        );
        for other in [
            project_key(blake3::hash(b"other"), all, "model"),
            project_key(song, range(Some((1.0, f64::INFINITY))), "model"),
            project_key(song, range(Some((0.0, 1.0))), "model"),
            project_key(song, all, "model 2"),
        ] {
            assert_ne!(key, other);
        }
    }

    #[test]
    fn unreadable_songs_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let missing = hash_file(&dir.path().join("none.wav")).unwrap_err();
        assert!(matches!(
            missing,
            Error::Audio(mg_io::Error::NotFound { .. })
        ));
        let folder = hash_file(dir.path()).unwrap_err();
        assert!(matches!(folder, Error::Audio(mg_io::Error::Read { .. })));
    }

    #[test]
    fn clearing_keeps_the_models() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::at(dir.path());
        cache.clear().unwrap();
        for folder in ["projects/abc/stems", "models"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        cache.clear().unwrap();
        assert!(!dir.path().join("projects").exists());
        assert!(dir.path().join("models").exists());

        // Something that is not a folder cannot be cleared, and is not hidden.
        fs::write(dir.path().join("projects"), b"").unwrap();
        assert!(matches!(cache.clear(), Err(Error::Io { .. })));
    }
}
