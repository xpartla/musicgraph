use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use mg_analysis::pitch::PitchConfig;
use mg_analysis::{beat, chords, drums, pitch};
use mg_core::{AudioBuffer, BeatGrid, SAMPLE_RATE, StemId};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::manifest::Range;
use crate::{STEMS, StemSource, import_stems};

/// One step of the work on a song.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StageId {
    /// Reading the song.
    Decode,
    /// Splitting it into stems, or reading imported ones.
    Separate,
    /// Pitch contours of the vocals, bass and guitar.
    Pitch,
    /// Tempo and beats.
    Beats,
    /// Drum hits.
    Drums,
    /// Chords.
    Chords,
}

impl fmt::Display for StageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Decode => "decode",
            Self::Separate => "separate",
            Self::Pitch => "pitch",
            Self::Beats => "beats",
            Self::Drums => "drums",
            Self::Chords => "chords",
        })
    }
}

/// Only its text is kept, in the manifest.
pub(crate) type StageError = Box<dyn std::error::Error + Send + Sync>;

/// Takes the completed fraction and what is being worked on.
pub(crate) type StageProgress<'a> = &'a mut dyn FnMut(f32, &str);

/// What the pipeline has to know about a stage.
#[derive(Clone, Copy)]
pub(crate) struct About {
    pub(crate) id: StageId,
    /// Raised whenever the same input would give a different result, so that
    /// projects analysed before are done again from this stage on.
    pub(crate) version: u32,
    /// The stages whose results this one reads.
    pub(crate) inputs: &'static [StageId],
    /// Every file it may write, relative to the project folder. Which of them it
    /// does write depends on the stems there are.
    pub(crate) files: &'static [&'static str],
}

/// A piece of work whose result is kept in files.
pub(crate) trait Stage {
    fn about(&self) -> &'static About;

    fn run(&self, project: &Workspace, progress: StageProgress<'_>) -> Result<(), StageError>;
}

/// All stages of a run, each after its inputs.
pub(crate) struct Stages<'a> {
    /// They make the stems, one after the other. A [`mg_core::Separator`] may
    /// not be usable from other threads.
    pub(crate) stems: Vec<Box<dyn Stage + 'a>>,
    /// They run at the same time where their inputs allow it.
    pub(crate) analyses: Vec<Box<dyn Stage + Sync + 'a>>,
}

impl<'a> Stages<'a> {
    pub(crate) fn standard(source: StemSource<'a>) -> Self {
        Self {
            stems: vec![Box::new(Decode), Box::new(Separate { source })],
            analyses: vec![
                Box::new(Pitch),
                Box::new(Beats),
                Box::new(Drums),
                Box::new(Chords),
            ],
        }
    }
}

pub(crate) const BEATS: &str = "analysis/beats.json";
pub(crate) const DRUMS: &str = "analysis/drums.json";
pub(crate) const CHORDS: &str = "analysis/chords.json";

pub(crate) fn stem_file(id: StemId) -> String {
    format!("stems/{id}.wav")
}

pub(crate) fn pitch_file(id: StemId) -> String {
    format!("analysis/pitch.{id}.json")
}

/// The project folder and the song, as the stages see them.
///
/// Analyses read the stems from the cache even right after they were made, so an
/// interrupted run that is continued gives the same result as one in one go.
pub(crate) struct Workspace {
    dir: PathBuf,
    source: PathBuf,
    range: Range,
    /// Decoded by the first stage that needs it.
    mix: OnceLock<Arc<AudioBuffer>>,
}

impl Workspace {
    pub(crate) fn new(
        dir: PathBuf,
        source: &Path,
        range: Range,
        mix: Option<Arc<AudioBuffer>>,
    ) -> Self {
        Self {
            dir,
            source: source.to_owned(),
            range,
            mix: mix.map_or_else(OnceLock::new, OnceLock::from),
        }
    }

    fn mix(&self) -> Result<Arc<AudioBuffer>, mg_io::Error> {
        if let Some(mix) = self.mix.get() {
            return Ok(mix.clone());
        }
        let mix = Arc::new(mg_io::decode::load(
            &self.source,
            Some(self.range.bounds()),
        )?);
        Ok(self.mix.get_or_init(|| mix).clone())
    }

    /// A stem as mono. `None` when the song has no such stem.
    fn stem(&self, id: StemId) -> Result<Option<Vec<f32>>, mg_io::Error> {
        let path = self.dir.join(stem_file(id));
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(mg_io::wav::read(&path)?.to_mono()))
    }

    fn write_stem(&self, id: StemId, audio: &AudioBuffer) -> Result<(), StageError> {
        replace(&self.dir.join(stem_file(id)), |path| {
            // A stem can go beyond full scale, which 16 bits would clip.
            Ok(mg_io::wav::write_f32(path, audio)?)
        })
    }

    fn write_analysis(&self, name: &str, result: &impl Serialize) -> Result<(), StageError> {
        Ok(write_json(&self.dir.join(name), result)?)
    }

    /// The files of a stage that exist, with their sizes in bytes.
    pub(crate) fn outputs(&self, stage: &dyn Stage) -> BTreeMap<String, u64> {
        let files = stage.about().files.iter();
        files
            .filter_map(|name| {
                let size = fs::metadata(self.dir.join(name)).ok()?.len();
                Some(((*name).to_owned(), size))
            })
            .collect()
    }

    /// Deletes what a stage left, finished or not.
    pub(crate) fn remove_outputs(&self, stage: &dyn Stage) -> crate::Result<()> {
        for name in stage.about().files {
            let path = self.dir.join(name);
            for path in [unfinished(&path), path] {
                match fs::remove_file(&path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => {
                        return Err(crate::Error::io(&path)(e));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Where a file is written before it gets its name.
fn unfinished(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    name.into()
}

/// Writes a file so that nobody ever finds half of it under its name.
fn replace<E: From<io::Error>>(
    path: &Path,
    write: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    let unfinished = unfinished(path);
    write(&unfinished)?;
    Ok(fs::rename(&unfinished, path)?)
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let json = serde_json::to_vec(value)?;
    replace(path, |path| fs::write(path, json))
}

/// Reads what [`write_json`] wrote. A missing or damaged file is `None`.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

const DECODE_STAGE: About = About {
    id: StageId::Decode,
    version: 1,
    inputs: &[],
    // Nothing is kept: a song decodes in a moment.
    files: &[],
};

struct Decode;

impl Stage for Decode {
    fn about(&self) -> &'static About {
        &DECODE_STAGE
    }

    fn run(&self, project: &Workspace, _: StageProgress<'_>) -> Result<(), StageError> {
        project.mix()?;
        Ok(())
    }
}

const SEPARATE_STAGE: About = About {
    id: StageId::Separate,
    // 2: stems are kept as 32-bit float. Version 1 clipped them to 16 bits.
    version: 2,
    inputs: &[StageId::Decode],
    files: &[
        "stems/vocals.wav",
        "stems/drums.wav",
        "stems/bass.wav",
        "stems/guitar.wav",
        "stems/piano.wav",
        "stems/other.wav",
    ],
};

struct Separate<'a> {
    source: StemSource<'a>,
}

impl Stage for Separate<'_> {
    fn about(&self) -> &'static About {
        &SEPARATE_STAGE
    }

    fn run(&self, project: &Workspace, progress: StageProgress<'_>) -> Result<(), StageError> {
        let mix = project.mix()?;
        match self.source {
            StemSource::Model { separator, .. } => {
                let stems = separator.separate(&mix, &mut |fraction| progress(fraction, ""))?;
                if stems.is_empty() {
                    return Err("the model returned no stems".into());
                }
                for (id, stem) in stems {
                    let format = |audio: &AudioBuffer| {
                        (audio.sample_rate, audio.channels, audio.samples.len())
                    };
                    if !STEMS.contains(&id) || format(&stem) != format(&mix) {
                        return Err(format!("the model returned an unusable {id} stem").into());
                    }
                    project.write_stem(id, &stem)?;
                }
            }
            StemSource::Folder(dir) => {
                for (index, stem) in import_stems(dir, Some(project.range.bounds()))?.enumerate() {
                    let (id, mut stem) = stem?;
                    progress(index as f32 / STEMS.len() as f32, id.name());
                    stem.samples.resize(mix.samples.len(), 0.0);
                    project.write_stem(id, &stem)?;
                }
            }
        }
        Ok(())
    }
}

/// The stems with one melody at a time, and where to look for it.
const PITCHED: [(StemId, PitchConfig); 3] = [
    (StemId::Vocals, pitch_config(70.0, 1_100.0, 2_048)),
    // Long enough for two periods of the lowest notes.
    (StemId::Bass, pitch_config(30.0, 400.0, 4_096)),
    (StemId::Guitar, pitch_config(70.0, 1_400.0, 2_048)),
];

const fn pitch_config(fmin: f32, fmax: f32, frame: usize) -> PitchConfig {
    PitchConfig {
        fmin,
        fmax,
        frame,
        hop: 512,
    }
}

const PITCH_STAGE: About = About {
    id: StageId::Pitch,
    version: 1,
    inputs: &[StageId::Separate],
    files: &[
        "analysis/pitch.vocals.json",
        "analysis/pitch.bass.json",
        "analysis/pitch.guitar.json",
    ],
};

struct Pitch;

impl Stage for Pitch {
    fn about(&self) -> &'static About {
        &PITCH_STAGE
    }

    fn run(&self, project: &Workspace, progress: StageProgress<'_>) -> Result<(), StageError> {
        for (index, (id, config)) in PITCHED.iter().enumerate() {
            progress(index as f32 / PITCHED.len() as f32, id.name());
            if let Some(stem) = project.stem(*id)? {
                let track = pitch::track(&stem, SAMPLE_RATE, config);
                project.write_analysis(&pitch_file(*id), &track)?;
            }
        }
        Ok(())
    }
}

const BEATS_STAGE: About = About {
    id: StageId::Beats,
    // 2: beats are tracked. Version 1 always gave an empty grid.
    version: 2,
    inputs: &[StageId::Separate],
    files: &[BEATS],
};

struct Beats;

impl Stage for Beats {
    fn about(&self) -> &'static About {
        &BEATS_STAGE
    }

    fn run(&self, project: &Workspace, _: StageProgress<'_>) -> Result<(), StageError> {
        let grid = beat::track(&rhythm(project)?, SAMPLE_RATE);
        project.write_analysis(BEATS, &grid)
    }
}

/// What the beat is found in: the drums, or everything when there are none.
fn rhythm(project: &Workspace) -> Result<Vec<f32>, mg_io::Error> {
    match project.stem(StemId::Drums)? {
        Some(drums) => Ok(drums),
        None => Ok(project.mix()?.to_mono()),
    }
}

const DRUMS_STAGE: About = About {
    id: StageId::Drums,
    // 2: hits are detected. Version 1 always found none.
    version: 2,
    inputs: &[StageId::Separate],
    files: &[DRUMS],
};

struct Drums;

impl Stage for Drums {
    fn about(&self) -> &'static About {
        &DRUMS_STAGE
    }

    fn run(&self, project: &Workspace, _: StageProgress<'_>) -> Result<(), StageError> {
        match project.stem(StemId::Drums)? {
            Some(stem) => project.write_analysis(DRUMS, &drums::detect(&stem, SAMPLE_RATE)),
            None => Ok(()),
        }
    }
}

const CHORDS_STAGE: About = About {
    id: StageId::Chords,
    // 2: chords are found. Version 1 always gave an empty list.
    version: 2,
    inputs: &[StageId::Separate, StageId::Beats],
    files: &[CHORDS],
};

struct Chords;

impl Stage for Chords {
    fn about(&self) -> &'static About {
        &CHORDS_STAGE
    }

    fn run(&self, project: &Workspace, _: StageProgress<'_>) -> Result<(), StageError> {
        let Some(harmony) = harmony(project)? else {
            return Ok(());
        };
        // Damage that left the size as it was is not noticed before.
        let beats: Option<BeatGrid> = read_json(&project.dir.join(BEATS));
        let segments = chords::detect(&harmony, SAMPLE_RATE, beats.as_ref());
        project.write_analysis(CHORDS, &segments)
    }
}

/// What the chords are found in: guitar and other together, as far as they
/// exist.
fn harmony(project: &Workspace) -> Result<Option<Vec<f32>>, mg_io::Error> {
    let guitar = project.stem(StemId::Guitar)?;
    let other = project.stem(StemId::Other)?;
    Ok(match (guitar, other) {
        (Some(mut sum), Some(other)) => {
            for (sum, sample) in sum.iter_mut().zip(other) {
                *sum += sample;
            }
            Some(sum)
        }
        (guitar, other) => guitar.or(other),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project with these stems, each a constant level in both channels.
    fn project(stems: &[(StemId, f32)]) -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("stems")).unwrap();
        let mix = AudioBuffer::new(SAMPLE_RATE, 2, vec![0.75; 8]);
        let project = Workspace::new(
            dir.path().to_owned(),
            "none.wav".as_ref(),
            Range::new(None).unwrap(),
            Some(Arc::new(mix)),
        );
        for &(id, level) in stems {
            let stem = AudioBuffer::new(SAMPLE_RATE, 2, vec![level; 8]);
            project.write_stem(id, &stem).unwrap();
        }
        (dir, project)
    }

    #[test]
    fn beats_come_from_the_drums_or_else_the_mix() {
        let (_dir, with_drums) = project(&[(StemId::Drums, 0.25), (StemId::Bass, 0.5)]);
        assert_eq!(rhythm(&with_drums).unwrap(), [0.25; 4]);
        let (_dir, without) = project(&[(StemId::Bass, 0.5)]);
        assert_eq!(rhythm(&without).unwrap(), [0.75; 4]);
    }

    #[test]
    fn chords_come_from_guitar_and_other() {
        let (guitar, other) = ((StemId::Guitar, 0.25), (StemId::Other, 0.5));
        for (stems, expected) in [
            (vec![guitar, other, (StemId::Piano, 0.1)], Some(0.75)),
            (vec![guitar], Some(0.25)),
            (vec![other], Some(0.5)),
            (vec![(StemId::Piano, 0.1)], None),
        ] {
            let (_dir, project) = project(&stems);
            let expected = expected.map(|level| vec![level; 4]);
            assert_eq!(harmony(&project).unwrap(), expected);
        }
    }

    #[test]
    fn removing_outputs_includes_unfinished_files() {
        let (dir, project) = project(&[(StemId::Bass, 0.5)]);
        let stage = Separate {
            source: StemSource::Folder(dir.path()),
        };
        let stems = dir.path().join("stems");
        fs::write(stems.join("drums.wav.tmp"), b"half").unwrap();
        fs::write(stems.join("notes.txt"), b"mine").unwrap();
        assert_eq!(
            project.outputs(&stage),
            BTreeMap::from([("stems/bass.wav".to_owned(), 68 + 32)])
        );
        project.remove_outputs(&stage).unwrap();
        assert!(project.outputs(&stage).is_empty());
        let left: Vec<_> = fs::read_dir(&stems)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["notes.txt"]);

        fs::create_dir(stems.join("bass.wav")).unwrap();
        assert!(project.remove_outputs(&stage).is_err());
    }

    #[test]
    fn a_file_is_replaced_only_when_complete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("result.json");
        write_json(&path, &1).unwrap();
        let interrupted = replace(&path, |unfinished| {
            fs::write(unfinished, b"2")?;
            Err::<(), _>(io::Error::other("stopped"))
        });
        assert!(interrupted.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"1");
    }
}
