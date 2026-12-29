use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::thread;

use mg_core::{AudioBuffer, BeatGrid, ChordSegment, DrumEvent, PitchTrack, Seconds, StemId};

use crate::manifest::Manifest;
use crate::stages::{BEATS, CHORDS, DRUMS, StageId, pitch_file, read_json, stem_file};
use crate::{Error, Result, STEMS};

/// Everything the cache holds about a song. The original mix is not part of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectData {
    /// Path of the song when it was last analysed.
    pub source: String,
    /// The analysed part of the song. All times below count from its start. The
    /// end is infinite when it is the end of the song.
    pub range: (Seconds, Seconds),
    /// The separation model, or `imported:` and a hash of the imported stems.
    pub model: String,
    /// The stems, all 44.1 kHz stereo and of the same length.
    pub stems: BTreeMap<StemId, Arc<AudioBuffer>>,
    /// Pitch contours of the vocals, bass and guitar, as far as they exist.
    pub pitch: BTreeMap<StemId, PitchTrack>,
    /// Tempo and beats.
    pub beats: Option<BeatGrid>,
    /// Drum hits. `None` without a drums stem.
    pub drums: Option<Vec<DrumEvent>>,
    /// Chords. `None` without a guitar and an other stem.
    pub chords: Option<Vec<ChordSegment>>,
}

/// Reads the project folder that [`crate::Cache::run`] returned.
///
/// An analysis that is missing or damaged is `None`, or left out of
/// [`ProjectData::pitch`]. Fails when the separation was never finished or a
/// stem cannot be read; another run repairs that.
pub fn load(project_dir: &Path) -> Result<ProjectData> {
    let manifest = Manifest::read(project_dir)
        .filter(|manifest| manifest.is_done(StageId::Separate))
        .ok_or_else(|| Error::NotAnalysed {
            dir: project_dir.to_owned(),
        })?;
    Ok(ProjectData {
        source: manifest.source,
        range: manifest.range.bounds(),
        model: manifest.model,
        stems: load_stems(project_dir)?,
        pitch: STEMS
            .into_iter()
            .filter_map(|id| Some((id, read_json(&project_dir.join(pitch_file(id)))?)))
            .collect(),
        beats: read_json(&project_dir.join(BEATS)),
        drums: read_json(&project_dir.join(DRUMS)),
        chords: read_json(&project_dir.join(CHORDS)),
    })
}

/// Reads all stems at the same time, since each takes a moment.
fn load_stems(dir: &Path) -> Result<BTreeMap<StemId, Arc<AudioBuffer>>> {
    let read = |id| {
        let mut audio = mg_io::wav::read(&dir.join(stem_file(id)))?;
        // Six stems of a long song need more than a gigabyte even without the
        // room that was reserved while reading.
        audio.samples.shrink_to_fit();
        Ok((id, Arc::new(audio)))
    };
    let present = STEMS
        .into_iter()
        .filter(|id| dir.join(stem_file(*id)).exists());
    thread::scope(|scope| {
        let threads: Vec<_> = present.map(|id| scope.spawn(move || read(id))).collect();
        threads
            .into_iter()
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}
