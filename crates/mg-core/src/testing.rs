//! Support for tests that read real recordings.

use std::ffi::OsString;
use std::path::PathBuf;

/// Environment variable that names the folder of real recordings.
const ASSETS_VAR: &str = "MUSICGRAPH_ASSETS";

const AUDIO_EXTENSIONS: [&str; 7] = ["aac", "flac", "m4a", "mp3", "oga", "ogg", "wav"];

/// The audio files directly inside the folder named by `MUSICGRAPH_ASSETS`,
/// sorted by path.
///
/// Empty when the variable is unset or the folder cannot be read. Tests that
/// use this are named `real_*` and marked `#[ignore]`.
pub fn real_recordings() -> Vec<PathBuf> {
    recordings_in(std::env::var_os(ASSETS_VAR))
}

fn recordings_in(dir: Option<OsString>) -> Vec<PathBuf> {
    let Some(entries) = dir.and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            let known = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
            known && path.is_file()
        })
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn lists_only_audio_files_in_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["b song.MP3", "a.flac", "notes.txt", "noextension"] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("folder.wav")).unwrap();
        assert_eq!(
            recordings_in(Some(dir.path().into())),
            [dir.path().join("a.flac"), dir.path().join("b song.MP3")]
        );
    }

    #[test]
    fn unset_or_missing_folder_gives_nothing() {
        assert!(recordings_in(None).is_empty());
        let dir = tempfile::tempdir().unwrap();
        assert!(recordings_in(Some(dir.path().join("missing").into())).is_empty());
    }

    /// Runs `real_recordings_are_found` below in a child process, because a
    /// process cannot safely change its own environment while tests run.
    fn found_with(assets: Option<&std::path::Path>) -> bool {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args([
            "--ignored",
            "--exact",
            "testing::tests::real_recordings_are_found",
        ]);
        match assets {
            Some(dir) => child.env(ASSETS_VAR, dir),
            None => child.env_remove(ASSETS_VAR),
        };
        let output = child.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("running 1 test"), "{stdout}");
        output.status.success()
    }

    #[test]
    fn folder_comes_from_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("song.wav"), b"").unwrap();
        assert!(found_with(Some(dir.path())));
        assert!(!found_with(None));
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_recordings_are_found() {
        let files = real_recordings();
        assert!(!files.is_empty(), "no recordings in {ASSETS_VAR}");
        for file in files {
            println!("{}", file.display());
            assert!(file.is_file(), "{}", file.display());
        }
    }
}
