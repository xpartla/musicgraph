//! Separating a song into its stems. The one place that chooses the model.

use std::cell::RefCell;
use std::ffi::OsStr;

use mg_core::{AudioBuffer, SeparateError, Separator, StemId};
use mg_separate::{DownloadProgress, OnnxSeparator};

/// The model, with a note on what it is doing while there is no progress to show.
///
/// Creating one costs nothing. Only a separation needs the files of the model.
pub(crate) struct Model {
    separator: OnnxSeparator,
    id: String,
    note: RefCell<String>,
}

impl Model {
    pub(crate) fn new() -> Result<Self, SeparateError> {
        let separator = OnnxSeparator::new()?;
        Ok(Self {
            id: separator.model_id()?,
            separator,
            note: RefCell::default(),
        })
    }

    /// Identifies the model in the cache.
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// What is going on besides the separation itself. Empty if nothing is.
    pub(crate) fn note(&self) -> String {
        self.note.borrow().clone()
    }
}

impl Separator for Model {
    fn separate(
        &self,
        mix: &AudioBuffer,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<(StemId, AudioBuffer)>, SeparateError> {
        let mut note = |text: String| {
            self.note.replace(text);
            progress(0.0);
        };
        note("loading the model".to_owned());
        self.separator.prepare(&mut |file| note(download(&file)))?;
        note("loading the model".to_owned());
        self.separator.separate(mix, &mut |fraction| {
            self.note.take();
            progress(fraction);
        })
    }
}

fn download(file: &DownloadProgress) -> String {
    let megabytes = |bytes: u64| bytes / 1_000_000;
    let (done, total) = (megabytes(file.done), megabytes(file.total));
    format!("downloading {}, {done} of {total} MB", file.name)
}

/// What the C library reads when a program starts: blocks of this size and more go
/// back to the system when they are freed. By default it soon keeps larger and
/// larger ones, which after a separation are hundreds of megabytes.
const ALLOCATOR: [&str; 2] = ["MALLOC_MMAP_THRESHOLD_", "MALLOC_TRIM_THRESHOLD_"];
const THRESHOLD: &str = "131072";

/// The settings that are not in the environment yet. Those of the user stay.
fn missing_settings(is_set: impl Fn(&str) -> bool) -> Vec<&'static str> {
    ALLOCATOR.into_iter().filter(|name| !is_set(name)).collect()
}

/// Starts the program again in this very process, with settings that make it give
/// memory back. The process, its terminal and its exit code stay the same. Returns
/// if the settings are there already, or cannot be made.
pub(crate) fn restart_to_free_memory() {
    let missing = missing_settings(|name| std::env::var_os(name).is_some());
    if !missing.is_empty() {
        restart(&missing);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn restart(missing: &[&str]) {
    use std::os::unix::process::CommandExt;

    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let mut arguments = std::env::args_os();
    let name = arguments.next().unwrap_or_else(|| program.clone().into());
    // Comes back only if it fails. The program then works as well, but keeps more
    // memory.
    let _ = std::process::Command::new(program)
        .arg0(name)
        .args(arguments)
        .envs(missing.iter().map(|name| (OsStr::new(name), THRESHOLD)))
        .exec();
}

/// Other C libraries do not know the settings.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn restart(_missing: &[&str]) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_shown_in_megabytes() {
        let progress = DownloadProgress {
            name: "the model",
            done: 12_900_000,
            total: 258_159_781,
        };
        assert_eq!(download(&progress), "downloading the model, 12 of 258 MB");
    }

    #[test]
    fn only_missing_settings_are_made() {
        assert_eq!(missing_settings(|_| false), ALLOCATOR);
        assert_eq!(
            missing_settings(|name| name == ALLOCATOR[0]),
            [ALLOCATOR[1]]
        );
        // Otherwise the program would start itself again without end.
        assert!(missing_settings(|_| true).is_empty());
    }
}
