use std::fs;
use std::path::{Path, PathBuf};

use mg_core::{AudioBuffer, SAMPLE_RATE, Seconds, StemId};

use crate::cache::hash_file;
use crate::{Error, Result, STEMS};

/// Endings of the files that `mg-io` can read.
const EXTENSIONS: [&str; 8] = ["aac", "flac", "m4a", "mka", "mp3", "oga", "ogg", "wav"];

/// Reads stems that were separated elsewhere, one at a time.
///
/// Uses the files directly inside `dir` that are named after a stem, whatever
/// their case and format: `bass.wav`, `Vocals.mp3`. Of several files for one
/// stem, the first in alphabetical order counts. Stems without a file are left
/// out; without any file at all this is [`Error::NoStems`].
///
/// All stems start together with the song, and `range` is a part of that song,
/// as in [`mg_io::decode::load`]. The audio is 44.1 kHz stereo and can be
/// shorter than the range, or empty, where the file ends early.
pub fn import_stems(
    dir: &Path,
    range: Option<(Seconds, Seconds)>,
) -> Result<impl Iterator<Item = Result<(StemId, AudioBuffer)>>> {
    Ok(find_stems(dir)?.into_iter().map(move |(id, path)| {
        match mg_io::decode::load(&path, range) {
            Err(mg_io::Error::EmptyRange { .. }) => Ok(AudioBuffer::new(SAMPLE_RATE, 2, vec![])),
            result => result.map_err(Error::from),
        }
        .map(|audio| (id, audio))
    }))
}

/// Stands for the model in the key of imported stems: other files, or the same
/// ones for other stems, make another project.
pub(crate) fn fingerprint(dir: &Path) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    for (id, path) in find_stems(dir)? {
        // The hash has a fixed length, so the names cannot run together.
        hasher
            .update(hash_file(&path)?.as_bytes())
            .update(id.name().as_bytes());
    }
    Ok(format!("imported:{}", hasher.finalize()))
}

fn find_stems(dir: &Path) -> Result<Vec<(StemId, PathBuf)>> {
    let mut files = fs::read_dir(dir)
        .and_then(|entries| {
            entries
                .map(|entry| Ok(entry?.path()))
                .collect::<std::io::Result<Vec<_>>>()
        })
        .map_err(Error::io(dir))?;
    files.sort();
    let matches = |path: &Path, id: StemId| {
        let is = |part: Option<&std::ffi::OsStr>, name| {
            part.is_some_and(|part| part.eq_ignore_ascii_case(name))
        };
        is(path.file_stem(), id.name())
            && EXTENSIONS.iter().any(|e| is(path.extension(), e))
            && path.is_file()
    };
    let found: Vec<_> = STEMS
        .into_iter()
        .filter_map(|id| Some((id, files.iter().find(|path| matches(path, id))?.clone())))
        .collect();
    if found.is_empty() {
        return Err(Error::NoStems {
            dir: dir.to_owned(),
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::sine;
    use mg_io::wav;

    use super::*;

    fn write(dir: &Path, name: &str, rate: u32, seconds: f64) {
        let tone = sine(440.0, 0.5, seconds);
        wav::write_i16(&dir.join(name), &AudioBuffer::new(rate, 1, tone)).unwrap();
    }

    #[test]
    fn loads_the_stems_that_are_there() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "bass.wav", SAMPLE_RATE, 1.0);
        write(dir.path(), "Vocals.WAV", SAMPLE_RATE, 0.5);
        // As many samples, but at half the rate: twice as long.
        write(dir.path(), "other.wav", SAMPLE_RATE / 2, 1.0);
        for ignored in ["drums.txt", "guitar solo.wav", "mix.wav", "piano"] {
            fs::write(dir.path().join(ignored), b"not a stem").unwrap();
        }
        fs::create_dir(dir.path().join("drums.wav")).unwrap();

        let load = |range| {
            import_stems(dir.path(), range)
                .unwrap()
                .map(|stem| stem.map(|(id, audio)| (id, audio.channels, audio.frames())))
                .collect::<Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(
            load(None),
            [
                (StemId::Vocals, 2, 22_050),
                (StemId::Bass, 2, 44_100),
                (StemId::Other, 2, 88_200),
            ]
        );
        // The range is cut from every stem; one that ends before it is empty.
        assert_eq!(
            load(Some((0.75, 1.5))),
            [
                (StemId::Vocals, 2, 0),
                (StemId::Bass, 2, 11_025),
                (StemId::Other, 2, 33_075),
            ]
        );
    }

    #[test]
    fn reports_folders_and_files_that_cannot_be_used() {
        let dir = tempfile::tempdir().unwrap();
        let empty = import_stems(dir.path(), None).err().unwrap();
        assert!(matches!(empty, Error::NoStems { .. }));
        let missing = import_stems(&dir.path().join("none"), None).err().unwrap();
        assert!(matches!(missing, Error::Io { .. }));

        fs::write(dir.path().join("bass.wav"), b"not audio").unwrap();
        let mut stems = import_stems(dir.path(), None).unwrap();
        let damaged = stems.next().unwrap().unwrap_err();
        assert!(damaged.to_string().contains("bass.wav"), "{damaged}");
    }

    #[test]
    fn the_fingerprint_follows_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name| dir.path().join(name);
        write(dir.path(), "bass.wav", SAMPLE_RATE, 0.1);
        let bass = fingerprint(dir.path()).unwrap();
        assert_eq!(bass, fingerprint(dir.path()).unwrap());

        // Alphabetically later, so it does not count.
        write(dir.path(), "bass.wav.wav", SAMPLE_RATE, 0.2);
        fs::rename(path("bass.wav"), path("bass.flac")).unwrap();
        fs::rename(path("bass.wav.wav"), path("bass.wav")).unwrap();
        assert_eq!(bass, fingerprint(dir.path()).unwrap());

        fs::remove_file(path("bass.flac")).unwrap();
        let longer = fingerprint(dir.path()).unwrap();
        assert_ne!(longer, bass);
        fs::rename(path("bass.wav"), path("drums.wav")).unwrap();
        assert_ne!(fingerprint(dir.path()).unwrap(), longer);
    }
}
