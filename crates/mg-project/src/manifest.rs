use std::collections::BTreeMap;
use std::path::Path;

use mg_core::Seconds;
use serde::{Deserialize, Serialize};

use crate::stages::{self, StageId};
use crate::{Error, Result};

const FILE_NAME: &str = "manifest.json";

/// What a project folder holds and how far the work on it has come.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Manifest {
    /// Path of the song, for people. Not used to find it again.
    pub(crate) source: String,
    pub(crate) range: Range,
    pub(crate) model: String,
    pub(crate) stages: BTreeMap<StageId, Record>,
}

/// The state of one stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) version: u32,
    pub(crate) status: Status,
    /// Size in bytes of each file the stage left, so that a missing or
    /// shortened one is noticed.
    pub(crate) outputs: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Pending,
    Done,
    Failed(String),
}

/// Part of a song. The end is missing when it is the end of the song, because
/// JSON has no infinity.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Range {
    pub(crate) from: Seconds,
    pub(crate) to: Option<Seconds>,
}

impl Range {
    /// Ranges that mean the same become equal. Fails on those that
    /// [`mg_io::decode::load`] refuses without looking at the file.
    pub(crate) fn new(range: Option<(Seconds, Seconds)>) -> Result<Self> {
        let (from, to) = range.unwrap_or((0.0, f64::INFINITY));
        if from.is_nan() || to.is_nan() || from.max(0.0) >= to {
            return Err(mg_io::Error::EmptyRange { from, to }.into());
        }
        Ok(Self {
            // Not `max`, which may keep a negative zero.
            from: if from > 0.0 { from } else { 0.0 },
            to: to.is_finite().then_some(to),
        })
    }

    pub(crate) fn end(self) -> Seconds {
        self.to.unwrap_or(f64::INFINITY)
    }

    pub(crate) fn bounds(self) -> (Seconds, Seconds) {
        (self.from, self.end())
    }
}

impl Manifest {
    /// Reads the manifest of a project. A missing or damaged one is `None`.
    pub(crate) fn read(dir: &Path) -> Option<Self> {
        stages::read_json(&dir.join(FILE_NAME))
    }

    pub(crate) fn write(&self, dir: &Path) -> Result<()> {
        let path = dir.join(FILE_NAME);
        stages::write_json(&path, self).map_err(Error::io(&path))
    }

    pub(crate) fn is_done(&self, stage: StageId) -> bool {
        self.stages
            .get(&stage)
            .is_some_and(|record| record.status == Status::Done)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn ranges_are_normalised() {
        let all = Range {
            from: 0.0,
            to: None,
        };
        for same in [
            None,
            Some((0.0, f64::INFINITY)),
            Some((-3.0, f64::INFINITY)),
            Some((-0.0, f64::INFINITY)),
        ] {
            let range = Range::new(same).unwrap();
            assert_eq!(range, all);
            assert!(range.from.is_sign_positive());
        }
        assert_eq!(all.bounds(), (0.0, f64::INFINITY));
        let part = Range::new(Some((1.5, 2.0))).unwrap();
        assert_eq!(part.bounds(), (1.5, 2.0));
        for empty in [
            (2.0, 1.0),
            (1.0, 1.0),
            (-2.0, -1.0),
            (-1.0, 0.0),
            (f64::NAN, 1.0),
            (0.0, f64::NAN),
            (f64::INFINITY, f64::INFINITY),
        ] {
            assert!(Range::new(Some(empty)).is_err(), "{empty:?}");
        }
    }

    #[test]
    fn survives_the_disk() {
        let record = |status| Record {
            version: 3,
            status,
            outputs: BTreeMap::from([("stems/bass.wav".to_owned(), 44)]),
        };
        let manifest = Manifest {
            source: "/music/a song.mp3".into(),
            range: Range::new(Some((0.1, f64::INFINITY))).unwrap(),
            model: "fake".into(),
            stages: BTreeMap::from([
                (StageId::Decode, record(Status::Done)),
                (StageId::Separate, record(Status::Failed("no model".into()))),
                (StageId::Pitch, record(Status::Pending)),
            ]),
        };
        let dir = tempfile::tempdir().unwrap();
        manifest.write(dir.path()).unwrap();
        assert_eq!(Manifest::read(dir.path()), Some(manifest.clone()));
        assert!(manifest.is_done(StageId::Decode));
        assert!(!manifest.is_done(StageId::Separate) && !manifest.is_done(StageId::Pitch));
        assert!(!manifest.is_done(StageId::Beats));

        let text = fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        for part in ["\"decode\"", "\"done\"", "\"failed\"", "\"no model\""] {
            assert!(text.contains(part), "{text}");
        }
        let nowhere = manifest.write(&dir.path().join("none")).unwrap_err();
        assert!(nowhere.to_string().contains("none/manifest.json"));
    }
}
