//! Whole runs through the public interface.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mg_core::testsignal::{click_track, sine};
use mg_core::{AudioBuffer, SAMPLE_RATE, StemId};
use mg_io::wav;
use mg_project::{
    Cache, Error, FakeSeparator, Outcome, ProgressEvent, ProjectData, Request, StageId, StemSource,
    load,
};
use proptest::prelude::*;
use tempfile::TempDir;

const FAKE: StemSource<'static> = StemSource::Model {
    separator: &FakeSeparator,
    id: FakeSeparator::MODEL_ID,
};

/// A cache and a song in a folder that deletes itself.
struct Setup {
    dir: TempDir,
    cache: Cache,
    song: PathBuf,
}

impl Setup {
    /// The song is a tone with clicks.
    fn new(seconds: f64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let samples = sine(110.0, 0.4, seconds)
            .into_iter()
            .zip(click_track(120.0, seconds))
            .map(|(tone, click)| tone + 0.5 * click)
            .collect();
        let song = dir.path().join("a song.wav");
        wav::write_i16(&song, &AudioBuffer::new(SAMPLE_RATE, 1, samples)).unwrap();
        Self {
            cache: Cache::at(dir.path().join("cache")),
            dir,
            song,
        }
    }

    fn run(&self, range: Option<(f64, f64)>, stems: StemSource<'_>) -> Outcome {
        let request = Request {
            source: &self.song,
            range,
            stems,
            mix: None,
        };
        self.cache.run(&request, &mut |_| {}).unwrap()
    }

    fn write_stem(&self, folder: &str, name: &str, rate: u32, seconds: f64) -> PathBuf {
        let folder = self.dir.path().join(folder);
        fs::create_dir_all(&folder).unwrap();
        let stem = AudioBuffer::new(rate, 1, sine(220.0, 0.5, seconds));
        wav::write_i16(&folder.join(name), &stem).unwrap();
        folder
    }
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn rms(samples: &[f32]) -> f64 {
    let energy: f64 = samples.iter().map(|&s| f64::from(s).powi(2)).sum();
    (energy / samples.len() as f64).sqrt()
}

#[test]
fn ten_seconds_go_through_every_stage() {
    let setup = Setup::new(10.0);
    let outcome = setup.run(None, FAKE);
    assert_eq!(outcome.ran.len(), 6);
    assert_eq!(outcome.failed, []);

    let root = setup.dir.path().join("cache/projects");
    assert_eq!(outcome.dir.parent(), Some(root.as_path()));
    assert_eq!(files(&outcome.dir), ["analysis", "manifest.json", "stems"]);
    assert_eq!(
        files(&outcome.dir.join("analysis")),
        [
            "beats.json",
            "chords.json",
            "drums.json",
            "pitch.bass.json",
            "pitch.guitar.json",
            "pitch.vocals.json",
        ]
    );
    let stems = files(&outcome.dir.join("stems"));
    assert_eq!(
        stems,
        [
            "bass.wav",
            "drums.wav",
            "guitar.wav",
            "other.wav",
            "piano.wav",
            "vocals.wav",
        ]
    );
    for stem in stems {
        let path = outcome.dir.join("stems").join(stem);
        let audio = wav::read(&path).unwrap();
        let format = (audio.sample_rate, audio.channels, audio.frames());
        assert_eq!(format, (SAMPLE_RATE, 2, 441_000));
        // A plain header and two bytes for each sample.
        let header = &fs::read(&path).unwrap()[..44];
        assert_eq!(header[34..36], [16, 0]);
        assert_eq!(fs::metadata(&path).unwrap().len(), 44 + 441_000 * 4);
    }

    let project = load(&outcome.dir).unwrap();
    assert_eq!(project.source, setup.song.to_str().unwrap());
    assert_eq!(project.range, (0.0, f64::INFINITY));
    assert_eq!(project.model, "fake");
    assert_eq!(project.stems.len(), 6);
    // The tone is in the bass and the clicks are in the drums.
    let level = |id| rms(&project.stems[&id].samples);
    assert!(level(StemId::Bass) > 0.2);
    assert!(level(StemId::Drums) > 0.001 && level(StemId::Drums) < 0.1);
    let pitched: Vec<_> = project.pitch.keys().copied().collect();
    assert_eq!(pitched, [StemId::Vocals, StemId::Bass, StemId::Guitar]);
    for track in project.pitch.values() {
        assert_eq!(track.hop_s, 512.0 / 44_100.0);
    }
    assert!(project.beats.is_some() && project.drums.is_some() && project.chords.is_some());
}

#[test]
fn a_second_run_does_nothing_and_is_fast() {
    let setup = Setup::new(10.0);
    let first = setup.run(None, FAKE);
    let start = Instant::now();
    let request = Request {
        source: &setup.song,
        range: None,
        stems: FAKE,
        mix: None,
    };
    let mut events = 0;
    let second = setup.cache.run(&request, &mut |_| events += 1).unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!((second.ran.len(), events), (0, 0));
    assert_eq!(second.dir, first.dir);
}

#[test]
fn another_range_or_model_is_another_project() {
    let setup = Setup::new(2.0);
    let whole = setup.run(None, FAKE);
    let part = setup.run(Some((0.5, 1.25)), FAKE);
    let model = setup.run(
        None,
        StemSource::Model {
            separator: &FakeSeparator,
            id: "fake 2",
        },
    );
    assert_ne!(whole.dir, part.dir);
    assert_ne!(whole.dir, model.dir);
    assert_eq!((part.ran.len(), model.ran.len()), (6, 6));
    let project = load(&part.dir).unwrap();
    assert_eq!(project.range, (0.5, 1.25));
    for stem in project.stems.values() {
        assert_eq!(stem.frames(), 33_075);
    }
}

#[test]
fn a_renamed_song_is_still_known() {
    let mut setup = Setup::new(0.5);
    let first = setup.run(None, FAKE);
    let renamed = setup.dir.path().join("renamed.wav");
    fs::rename(&setup.song, &renamed).unwrap();
    setup.song = renamed;
    let second = setup.run(None, FAKE);
    assert_eq!((&second.dir, second.ran.len()), (&first.dir, 0));
    let source = load(&second.dir).unwrap().source;
    assert!(source.ends_with("renamed.wav"), "{source}");
}

#[test]
fn a_damaged_manifest_means_a_new_start() {
    let setup = Setup::new(0.5);
    let first = setup.run(None, FAKE);
    let before = load(&first.dir).unwrap();
    let manifest = first.dir.join("manifest.json");
    for garbage in [&b""[..], b"{\"source\":", b"[]", b"\xff\x00"] {
        fs::write(&manifest, garbage).unwrap();
        assert!(matches!(load(&first.dir), Err(Error::NotAnalysed { .. })));
        assert_eq!(setup.run(None, FAKE).ran.len(), 6);
        assert_eq!(load(&first.dir).unwrap(), before);
    }
}

#[test]
fn imported_stems_replace_the_model() {
    let setup = Setup::new(1.0);
    // Too short, too long, and at another rate.
    setup.write_stem("in", "drums.wav", SAMPLE_RATE, 0.5);
    setup.write_stem("in", "vocals.wav", SAMPLE_RATE, 1.5);
    let folder = setup.write_stem("in", "piano.wav", SAMPLE_RATE / 2, 0.5);
    let outcome = setup.run(None, StemSource::Folder(&folder));
    assert_eq!((outcome.ran.len(), outcome.failed.len()), (6, 0));

    let project = load(&outcome.dir).unwrap();
    assert!(project.model.starts_with("imported:"), "{}", project.model);
    let ids: Vec<_> = project.stems.keys().copied().collect();
    assert_eq!(ids, [StemId::Vocals, StemId::Drums, StemId::Piano]);
    for stem in project.stems.values() {
        assert_eq!((stem.channels, stem.frames()), (2, 44_100));
    }
    let drums = &project.stems[&StemId::Drums];
    assert!(rms(&drums.slice(0.0, 0.5).samples) > 0.3);
    assert_eq!(rms(&drums.slice(0.5, 1.0).samples), 0.0);

    // Only what the stems allow, and that is no reason to run again.
    let pitched: Vec<_> = project.pitch.keys().copied().collect();
    assert_eq!(pitched, [StemId::Vocals]);
    assert!(project.beats.is_some() && project.drums.is_some());
    assert_eq!(project.chords, None);
    assert_eq!(setup.run(None, StemSource::Folder(&folder)).ran, []);

    // Changed stems are noticed.
    setup.write_stem("in", "piano.wav", SAMPLE_RATE, 0.4);
    let changed = setup.run(None, StemSource::Folder(&folder));
    assert_ne!(changed.dir, outcome.dir);
}

/// The stems are worked on one after the other, each with its name.
#[test]
fn progress_names_the_stem() {
    let setup = Setup::new(0.1);
    setup.write_stem("in", "drums.wav", SAMPLE_RATE, 0.1);
    setup.write_stem("in", "vocals.wav", SAMPLE_RATE, 0.1);
    let folder = setup.write_stem("in", "guitar.wav", SAMPLE_RATE, 0.1);
    let request = Request {
        source: &setup.song,
        range: None,
        stems: StemSource::Folder(&folder),
        mix: None,
    };
    let mut events = Vec::new();
    let mut record = |event: ProgressEvent| events.push(event);
    setup.cache.run(&request, &mut record).unwrap();
    let of = |stage| -> Vec<(f32, &str)> {
        let own = events.iter().filter(|event| event.stage == stage);
        own.map(|event| (event.fraction, event.message.as_str()))
            .collect()
    };
    assert_eq!(
        of(StageId::Separate),
        [
            (0.0, ""),
            (0.0, "vocals"),
            (1.0 / 6.0, "drums"),
            (2.0 / 6.0, "guitar"),
            (1.0, "done"),
        ]
    );
    assert_eq!(
        of(StageId::Pitch),
        [
            (0.0, ""),
            (0.0, "vocals"),
            (1.0 / 3.0, "bass"),
            (2.0 / 3.0, "guitar"),
            (1.0, "done"),
        ]
    );
}

#[test]
fn a_range_applies_to_imported_stems_too() {
    let setup = Setup::new(2.0);
    setup.write_stem("in", "bass.wav", SAMPLE_RATE, 1.5);
    let folder = setup.write_stem("in", "other.wav", SAMPLE_RATE, 0.5);
    let range = Some((1.0, 2.0));
    let project = load(&setup.run(range, StemSource::Folder(&folder)).dir).unwrap();
    let bass = &project.stems[&StemId::Bass];
    assert_eq!(bass.frames(), 44_100);
    assert!(rms(&bass.slice(0.0, 0.5).samples) > 0.3);
    assert_eq!(rms(&bass.slice(0.5, 1.0).samples), 0.0);
    // It ended before the range began.
    assert_eq!(rms(&project.stems[&StemId::Other].samples), 0.0);
}

#[test]
fn problems_with_the_input_are_errors() {
    let setup = Setup::new(0.5);
    let empty = setup.dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let text = setup.dir.path().join("notes.txt");
    fs::write(&text, b"not a song").unwrap();
    let missing = setup.dir.path().join("none.wav");
    let run = |source: &Path, range, stems| {
        let request = Request {
            source,
            range,
            stems,
            mix: None,
        };
        setup.cache.run(&request, &mut |_| {}).unwrap_err()
    };
    assert!(matches!(
        run(&missing, None, FAKE),
        Error::Audio(mg_io::Error::NotFound { .. })
    ));
    assert!(matches!(
        run(&setup.song, Some((2.0, 1.0)), FAKE),
        Error::Audio(mg_io::Error::EmptyRange { .. })
    ));
    assert!(matches!(
        run(&setup.song, None, StemSource::Folder(&empty)),
        Error::NoStems { .. }
    ));
    for (source, range) in [(&text, None), (&setup.song, Some((5.0, 6.0)))] {
        assert!(matches!(
            run(source, range, FAKE),
            Error::Stage {
                stage: StageId::Decode,
                ..
            }
        ));
    }
}

#[test]
fn damaged_analyses_are_left_out() {
    let setup = Setup::new(0.5);
    let dir = setup.run(None, FAKE).dir;
    let analysis = dir.join("analysis");
    fs::write(analysis.join("beats.json"), b"{\"bpm\":").unwrap();
    fs::write(analysis.join("pitch.bass.json"), b"[1]").unwrap();
    fs::remove_file(analysis.join("drums.json")).unwrap();
    let project = load(&dir).unwrap();
    assert_eq!((project.beats, project.drums), (None, None));
    assert!(project.chords.is_some());
    let pitched: Vec<_> = project.pitch.keys().copied().collect();
    assert_eq!(pitched, [StemId::Vocals, StemId::Guitar]);

    // Damage that is not noticed must not keep the chords from being found.
    setup.run(None, FAKE);
    let beats = fs::metadata(analysis.join("beats.json")).unwrap().len();
    fs::write(analysis.join("beats.json"), vec![b'?'; beats as usize]).unwrap();
    fs::remove_file(analysis.join("chords.json")).unwrap();
    let outcome = setup.run(None, FAKE);
    assert_eq!(
        (outcome.ran, outcome.failed),
        (vec![StageId::Chords], vec![])
    );

    // A stem is another matter: without it there is nothing to play.
    fs::write(dir.join("stems/bass.wav"), b"RIFF").unwrap();
    assert!(matches!(load(&dir), Err(Error::Audio(_))));
    assert_eq!(setup.run(None, FAKE).ran.len(), 5);
    assert_eq!(load(&dir).unwrap().stems.len(), 6);
}

/// Contents that are more likely to get far than random bytes.
fn contents() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..200),
        "[\\[\\]{}\",:0-9a-z.-]{0,80}".prop_map(String::into_bytes),
        any::<(f64, i64)>().prop_map(|(bpm, beats_per_bar)| format!(
            "{{\"bpm\":{bpm},\"beats\":[{bpm}],\"downbeats\":[7],\"beats_per_bar\":{beats_per_bar}}}"
        )
        .into_bytes()),
        any::<(u32, u64)>().prop_map(|(version, size)| format!(
            "{{\"source\":\"x\",\"range\":{{\"from\":0,\"to\":null}},\"model\":\"m\",\"stages\":{{\
             \"separate\":{{\"version\":{version},\"status\":\"done\",\
             \"outputs\":{{\"../../x\":{size}}}}}}}}}"
        )
        .into_bytes()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn no_contents_can_crash_the_loader_or_a_run(
        manifest in prop::option::of(contents()),
        analyses in prop::collection::vec(contents(), 6),
    ) {
        let setup = Setup::new(0.02);
        let dir = setup.run(None, FAKE).dir;
        let intact = load(&dir).unwrap();
        for (name, bytes) in files(&dir.join("analysis")).iter().zip(&analyses) {
            fs::write(dir.join("analysis").join(name), bytes).unwrap();
        }
        // Whatever the analyses hold, the stems are there.
        let damaged: ProjectData = load(&dir).unwrap();
        prop_assert_eq!(&damaged.stems, &intact.stems);
        if let Some(manifest) = &manifest {
            fs::write(dir.join("manifest.json"), manifest).unwrap();
            let _ = load(&dir);
        }

        // The next run repairs everything whose size changed, or everything when
        // the manifest is gone.
        let sizes: BTreeMap<_, _> = files(&dir.join("analysis"))
            .into_iter()
            .zip(&analyses)
            .map(|(name, bytes)| (name, bytes.len()))
            .collect();
        let outcome = setup.run(None, FAKE);
        prop_assert_eq!(outcome.failed.len(), 0);
        let same_size = sizes.iter().any(|(name, size)| {
            fs::metadata(dir.join("analysis").join(name)).unwrap().len() == *size as u64
        });
        if manifest.is_some() || !same_size {
            prop_assert_eq!(load(&dir).unwrap(), intact);
        }
    }
}
