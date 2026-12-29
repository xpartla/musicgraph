//! The rules for what runs again, with stages that can be made to fail.

use std::cell::Cell;
use std::time::Duration;

use mg_core::testsignal::white_noise;
use mg_core::{SeparateError, StemId};
use tempfile::TempDir;

use super::*;
use crate::FakeSeparator;
use crate::stages::{About, StageError};

use StageId::{Beats, Chords, Decode, Drums, Pitch, Separate};

const ALL: [StageId; 6] = [Decode, Separate, Pitch, Beats, Drums, Chords];

/// How a test changes one stage.
#[derive(Clone, Copy)]
enum Change {
    Version(u32),
    Fail,
    Panic,
}

struct Changed<S: ?Sized> {
    change: Option<Change>,
    about: &'static About,
    stage: Box<S>,
}

impl<S: Stage + ?Sized> Changed<S> {
    fn new(stage: Box<S>, changes: &[(StageId, Change)]) -> Box<Self> {
        let mut about = *stage.about();
        let mut changes = changes.iter().filter(|(id, _)| *id == about.id);
        let change = changes.next().map(|(_, change)| *change);
        if let Some(Change::Version(version)) = change {
            about.version = version;
        }
        Box::new(Self {
            change,
            about: Box::leak(Box::new(about)),
            stage,
        })
    }
}

impl<S: Stage + ?Sized> Stage for Changed<S> {
    fn about(&self) -> &'static About {
        self.about
    }

    fn run(
        &self,
        project: &Workspace,
        progress: StageProgress<'_>,
    ) -> std::result::Result<(), StageError> {
        // Fails late, when the files are there already.
        self.stage.run(project, progress)?;
        match self.change {
            Some(Change::Fail) => Err("made to fail".into()),
            Some(Change::Panic) => panic!("made to panic"),
            _ => Ok(()),
        }
    }
}

fn changed<'a>(stages: Stages<'a>, changes: &[(StageId, Change)]) -> Stages<'a> {
    let mut result = Stages {
        stems: Vec::new(),
        analyses: Vec::new(),
    };
    for stage in stages.stems {
        result.stems.push(Changed::new(stage, changes));
    }
    for stage in stages.analyses {
        result.analyses.push(Changed::new(stage, changes));
    }
    result
}

struct Song {
    dir: TempDir,
}

impl Song {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let noise = AudioBuffer::new(SAMPLE_RATE, 1, white_noise(1, 0.5, 0.2));
        mg_io::wav::write_i16(&dir.path().join("song.wav"), &noise).unwrap();
        Self { dir }
    }

    fn projects(&self) -> PathBuf {
        self.dir.path().join("projects")
    }

    fn request<'a>(&self, source: &'a Path) -> Request<'a> {
        Request {
            source,
            range: None,
            stems: StemSource::Model {
                separator: &FakeSeparator,
                id: FakeSeparator::MODEL_ID,
            },
            mix: None,
        }
    }

    /// Runs with some stages changed. Checks what holds for every run: each
    /// stage that ran was announced, and ended exactly once.
    fn run(&self, changes: &[(StageId, Change)]) -> Result<Outcome> {
        let source = self.dir.path().join("song.wav");
        let request = self.request(&source);
        let stages = changed(Stages::standard(request.stems), changes);
        let mut events = Vec::new();
        let result = run(&self.projects(), &request, &stages, &mut |event| {
            events.push(event);
        });
        let ended: Vec<_> = (events.iter().filter(|e| e.fraction == 1.0))
            .map(|e| e.stage)
            .collect();
        if let Ok(outcome) = &result {
            assert_eq!(outcome.ran, ended);
        }
        for id in ended {
            let own: Vec<_> = events.iter().filter(|e| e.stage == id).collect();
            assert!(own.len() >= 2 && own[0].fraction == 0.0, "{own:?}");
            assert!(own.is_sorted_by_key(|e| e.fraction), "{own:?}");
            assert!(own[own.len() - 2].fraction < 1.0, "{own:?}");
        }
        result
    }

    /// The stages that run with some of them changed, in the usual order.
    fn ran(&self, changes: &[(StageId, Change)]) -> Vec<StageId> {
        let mut ran = self.run(changes).unwrap().ran;
        ran.sort();
        ran
    }

    /// The only project folder.
    fn project(&self) -> PathBuf {
        let mut entries = fs::read_dir(self.projects()).unwrap();
        let path = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        path
    }

    fn status(&self, stage: StageId) -> Status {
        let manifest = Manifest::read(&self.project()).unwrap();
        manifest.stages[&stage].status.clone()
    }
}

#[test]
fn everything_runs_once() {
    let song = Song::new();
    assert_eq!(song.ran(&[]), ALL);
    assert_eq!(song.ran(&[]), []);
}

#[test]
fn a_new_version_reruns_the_stage_and_its_dependants() {
    let song = Song::new();
    song.run(&[]).unwrap();
    let mut changes = Vec::new();
    for (stage, expected) in [
        (Chords, vec![Chords]),
        (Drums, vec![Drums]),
        (Beats, vec![Beats, Chords]),
        (Pitch, vec![Pitch]),
        (Separate, vec![Separate, Pitch, Beats, Drums, Chords]),
        (Decode, ALL.to_vec()),
    ] {
        changes.push((stage, Change::Version(7)));
        assert_eq!(song.ran(&changes), expected, "{stage}");
        assert_eq!(song.ran(&changes), [], "{stage}");
    }
}

#[test]
fn a_missing_or_shortened_output_reruns_its_stage() {
    let song = Song::new();
    song.run(&[]).unwrap();
    let project = song.project();
    for (file, expected) in [
        ("analysis/chords.json", vec![Chords]),
        ("analysis/pitch.bass.json", vec![Pitch]),
        ("analysis/beats.json", vec![Beats, Chords]),
        (
            "stems/piano.wav",
            vec![Separate, Pitch, Beats, Drums, Chords],
        ),
    ] {
        let path = project.join(file);
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(song.ran(&[]), expected, "{file} missing");
        fs::write(&path, &original[1..]).unwrap();
        assert_eq!(song.ran(&[]), expected, "{file} shortened");
        assert_eq!(fs::read(&path).unwrap(), original, "{file}");
        assert_eq!(song.ran(&[]), []);
    }
}

#[test]
fn a_failed_analysis_is_recorded_and_tried_again() {
    let song = Song::new();
    for (change, message) in [
        (Change::Fail, "made to fail"),
        (Change::Panic, "internal error: made to panic"),
    ] {
        let outcome = song.run(&[(Beats, change)]).unwrap();
        assert_eq!(outcome.failed, [(Beats, message.to_owned())]);
        // Chords need the beats. The others do not mind.
        assert!(!outcome.ran.contains(&Chords));
        assert_eq!(song.status(Beats), Status::Failed(message.to_owned()));
        assert_eq!(song.status(Chords), Status::Pending);
        assert_eq!(song.status(Drums), Status::Done);
        assert!(!song.project().join("analysis/beats.json").exists());
        let project = crate::load(&outcome.dir).unwrap();
        assert!(project.beats.is_none() && project.drums.is_some());
    }
    assert_eq!(song.ran(&[]), [Beats, Chords]);
    assert_eq!(song.ran(&[]), []);
}

#[test]
fn without_stems_the_run_fails_and_resumes_there() {
    let song = Song::new();
    let error = song.run(&[(Separate, Change::Fail)]).unwrap_err();
    assert_eq!(error.to_string(), "separate failed: made to fail");
    assert_eq!(
        song.status(Separate),
        Status::Failed("made to fail".to_owned())
    );
    assert_eq!(song.status(Decode), Status::Done);
    assert!(matches!(
        crate::load(&song.project()),
        Err(Error::NotAnalysed { .. })
    ));
    assert_eq!(song.ran(&[]), [Separate, Pitch, Beats, Drums, Chords]);
}

/// A run that stops after a stage was done again must not leave the stages after
/// it marked as done.
#[test]
fn dependants_stay_pending_until_they_ran() {
    let song = Song::new();
    song.run(&[]).unwrap();
    let newer = (Beats, Change::Version(7));
    let source = song.dir.path().join("song.wav");
    let request = song.request(&source);
    let stages = changed(Stages::standard(request.stems), &[newer]);
    // Stops the way Ctrl-C does: nothing after this point happens.
    let stopped = catch_unwind(AssertUnwindSafe(|| {
        run(&song.projects(), &request, &stages, &mut |event| {
            assert!(event.stage != Chords, "stopped");
        })
    }));
    assert!(stopped.is_err());
    assert_eq!(song.status(Beats), Status::Done);
    assert_eq!(song.status(Chords), Status::Pending);
    assert_eq!(song.ran(&[newer]), [Chords]);
}

/// A separator that returns whatever a test wants, and counts its calls.
struct Returns {
    stems: Vec<(StemId, AudioBuffer)>,
    calls: Cell<u32>,
}

impl Separator for Returns {
    fn separate(
        &self,
        _: &AudioBuffer,
        progress: &mut dyn FnMut(f32),
    ) -> std::result::Result<Vec<(StemId, AudioBuffer)>, SeparateError> {
        self.calls.set(self.calls.get() + 1);
        for fraction in [f32::NAN, -1.0, 2.0] {
            progress(fraction);
        }
        Ok(self.stems.clone())
    }
}

#[test]
fn unusable_stems_are_refused() {
    let song = Song::new();
    let source = song.dir.path().join("song.wav");
    let frames = 8_820;
    let stem = |rate, channels, samples| AudioBuffer::new(rate, channels, vec![0.1; samples]);
    let good = (StemId::Bass, stem(SAMPLE_RATE, 2, frames * 2));
    for (stems, works) in [
        (vec![good.clone()], true),
        (vec![], false),
        (vec![(StemId::Mix, good.1.clone())], false),
        (
            vec![good.clone(), (StemId::Drums, stem(SAMPLE_RATE, 2, frames))],
            false,
        ),
        (
            vec![(StemId::Drums, stem(SAMPLE_RATE, 1, frames * 2))],
            false,
        ),
        (vec![(StemId::Drums, stem(48_000, 2, frames * 2))], false),
    ] {
        let separator = Returns {
            stems,
            calls: Cell::new(0),
        };
        let request = Request {
            stems: StemSource::Model {
                separator: &separator,
                id: if works { "good" } else { "bad" },
            },
            ..song.request(&source)
        };
        let stages = Stages::standard(request.stems);
        let mut separating = Vec::new();
        let mut run = || {
            run(&song.projects(), &request, &stages, &mut |event| {
                if event.stage == Separate {
                    separating.push(event.fraction);
                }
            })
        };
        assert_eq!(run().is_ok(), works);
        assert_eq!(run().is_ok(), works);
        // A cached result does not need the model again.
        assert_eq!(separator.calls.get(), if works { 1 } else { 2 });
        assert_eq!(separating[..5], [0.0, 0.0, 0.0, NEARLY_DONE, 1.0]);
    }
}

#[test]
fn a_decoded_song_is_used_as_it_is() {
    let song = Song::new();
    let source = song.dir.path().join("song.wav");
    let with_mix = |rate, channels, samples| {
        let request = Request {
            mix: Some(Arc::new(AudioBuffer::new(
                rate,
                channels,
                vec![0.1; samples],
            ))),
            ..song.request(&source)
        };
        let stages = Stages::standard(request.stems);
        run(&song.projects(), &request, &stages, &mut |_| {})
    };
    for (rate, channels, samples) in [(48_000, 2, 8), (SAMPLE_RATE, 1, 8), (SAMPLE_RATE, 2, 0)] {
        assert!(matches!(
            with_mix(rate, channels, samples),
            Err(Error::Audio(mg_io::Error::InvalidAudio(_)))
        ));
    }
    // Shorter than the file, which shows that the file was not decoded.
    let outcome = with_mix(SAMPLE_RATE, 2, 8).unwrap();
    let project = crate::load(&outcome.dir).unwrap();
    assert_eq!(project.stems[&StemId::Bass].frames(), 4);
}

/// Clearing the folders by hand between two runs must not stop the second one.
#[test]
fn an_interrupted_run_resumes_without_its_folders() {
    let song = Song::new();
    let stopped = catch_unwind(AssertUnwindSafe(|| {
        let source = song.dir.path().join("song.wav");
        let request = song.request(&source);
        let stages = Stages::standard(request.stems);
        run(&song.projects(), &request, &stages, &mut |event| {
            assert!(event.stage != Separate, "stopped");
        })
    }));
    assert!(stopped.is_err());
    assert_eq!(song.status(Separate), Status::Pending);
    for folder in ["stems", "analysis"] {
        fs::remove_dir_all(song.project().join(folder)).unwrap();
    }
    assert_eq!(song.ran(&[]), [Separate, Pitch, Beats, Drums, Chords]);
    assert_eq!(song.ran(&[]), []);
}

/// Two runs at the same time do the work once: the second waits, then does what
/// the first left. Its message about waiting does not stay on the screen.
#[test]
fn a_second_run_waits_for_the_first() {
    let after_waiting = [Separate, Pitch, Beats, Drums, Chords];
    for (stop_first_at, expected) in [
        (None, &[][..]),
        (Some(Separate), &after_waiting),
        (Some(Decode), &ALL),
    ] {
        let song = Song::new();
        let source = song.dir.path().join("song.wav");
        let start = |progress: &mut dyn FnMut(ProgressEvent)| {
            let request = song.request(&source);
            let stages = Stages::standard(request.stems);
            run(&song.projects(), &request, &stages, progress).unwrap()
        };
        let (is_waiting, waits) = mpsc::channel();
        thread::scope(|scope| {
            let mut second = None;
            let first = catch_unwind(AssertUnwindSafe(|| {
                start(&mut |event| {
                    if second.is_none() {
                        let is_waiting = is_waiting.clone();
                        second =
                            Some(scope.spawn(move || {
                                start(&mut |event| is_waiting.send(event).unwrap())
                            }));
                        let event = waits.recv_timeout(Duration::from_secs(60)).unwrap();
                        assert!(event.message.contains("waiting"), "{event:?}");
                        assert_eq!((event.stage, event.fraction), (Decode, 0.0));
                    }
                    assert!(Some(event.stage) != stop_first_at, "stopped");
                })
            }));
            assert_eq!(first.is_ok(), stop_first_at.is_none());
            let second = second.unwrap().join().unwrap();
            if let Ok(first) = first {
                assert_eq!((first.ran.len(), &first.dir), (6, &second.dir));
            }
            let mut ran = second.ran;
            ran.sort();
            assert_eq!(ran, expected);
        });

        let events: Vec<_> = waits.try_iter().collect();
        let (decode, others): (Vec<_>, Vec<_>) =
            events.into_iter().partition(|event| event.stage == Decode);
        let last = decode.last().expect("the message about waiting stays");
        assert_eq!((last.fraction, last.message.as_str()), (1.0, "done"));
        let ends = decode.iter().filter(|event| event.fraction == 1.0);
        assert_eq!(ends.count(), 1);
        assert_eq!(decode.len() > 1, stop_first_at == Some(Decode));
        assert_eq!(others.is_empty(), stop_first_at.is_none());
    }
}

#[test]
fn every_kind_of_panic_has_a_text() {
    let text = |panic: Box<dyn Any + Send>| panic_text(&*panic).to_owned();
    assert_eq!(text(Box::new("fixed")), "fixed");
    assert_eq!(text(Box::new("made up".to_owned())), "made up");
    assert_eq!(text(Box::new(1)), "unknown");
}
