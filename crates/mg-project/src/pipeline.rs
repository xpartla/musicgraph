use std::any::Any;
use std::collections::BTreeMap;
use std::fs::{self, File, TryLockError};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;

use mg_core::{AudioBuffer, SAMPLE_RATE, Seconds, Separator};

use crate::cache::{hash_file, project_key};
use crate::import::fingerprint;
use crate::manifest::{Manifest, Range, Record, Status};
use crate::stages::{Stage, StageProgress, Stages, Workspace};
use crate::{Error, ProgressEvent, Result, StageId};

/// Most a stage can report about itself. The rest is for saving its result.
const NEARLY_DONE: f32 = 0.99;

/// Where the stems come from.
#[derive(Clone, Copy)]
pub enum StemSource<'a> {
    /// A separation model.
    Model {
        /// Splits the song. Only used when the stems are not in the cache.
        separator: &'a dyn Separator,
        /// Names the model and its version. Another one makes another project.
        id: &'a str,
    },
    /// A folder of stems that were separated elsewhere; see
    /// [`crate::import_stems`]. Those that are shorter than the song end in
    /// silence, and longer ones are cut.
    Folder(&'a Path),
}

/// What to analyse.
#[derive(Clone)]
pub struct Request<'a> {
    /// The song.
    pub source: &'a Path,
    /// The part of it to analyse, in seconds, as in [`mg_io::decode::load`].
    pub range: Option<(Seconds, Seconds)>,
    /// Where the stems come from.
    pub stems: StemSource<'a>,
    /// This part of the song, if it was decoded already. That saves doing it
    /// again.
    pub mix: Option<Arc<AudioBuffer>>,
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The project folder, for [`crate::load`].
    pub dir: PathBuf,
    /// The stages that ran, in the order in which they ended. Empty when
    /// everything was in the cache.
    pub ran: Vec<StageId>,
    /// The analyses that failed, and why.
    pub failed: Vec<(StageId, String)>,
}

pub(crate) fn run(
    projects: &Path,
    request: &Request<'_>,
    stages: &Stages<'_>,
    progress: &mut dyn FnMut(ProgressEvent),
) -> Result<Outcome> {
    let range = Range::new(request.range)?;
    if let Some(mix) = &request.mix
        && ((mix.sample_rate, mix.channels) != (SAMPLE_RATE, 2) || mix.frames() == 0)
    {
        let reason = "the decoded song must be 44.1 kHz stereo and not empty";
        return Err(mg_io::Error::InvalidAudio(reason.to_owned()).into());
    }
    let model = match request.stems {
        StemSource::Model { id, .. } => id.to_owned(),
        StemSource::Folder(dir) => fingerprint(dir)?,
    };
    let dir = projects.join(project_key(hash_file(request.source)?, range, &model));
    fs::create_dir_all(&dir).map_err(Error::io(&dir))?;
    let (_lock, has_waited) = lock(&dir, progress)?;

    let source = std::path::absolute(request.source).unwrap_or_else(|_| request.source.to_owned());
    let old = Manifest::read(&dir);
    let mut run = Run {
        manifest: Manifest {
            source: source.to_string_lossy().into_owned(),
            range,
            model,
            stages: old
                .as_ref()
                .map_or_else(BTreeMap::new, |old| old.stages.clone()),
        },
        workspace: Arc::new(Workspace::new(
            dir.clone(),
            request.source,
            range,
            request.mix.clone(),
        )),
        outcome: Outcome {
            dir,
            ran: Vec::new(),
            failed: Vec::new(),
        },
    };
    run.prepare(old, stages)?;
    if has_waited && run.manifest.is_done(StageId::Decode) {
        // No stage will replace the message about waiting.
        progress(ended(StageId::Decode, "done".to_owned()));
    }
    run.make_stems(&stages.stems, progress)?;
    run.analyse(&stages.analyses, progress)?;
    Ok(run.outcome)
}

/// Keeps other runs away from a project until the file is dropped. File systems
/// without locks do without. Also says whether it had to wait for another run.
fn lock(dir: &Path, progress: &mut dyn FnMut(ProgressEvent)) -> Result<(File, bool)> {
    let handle = File::open(dir).map_err(Error::io(dir))?;
    let must_wait = matches!(handle.try_lock(), Err(TryLockError::WouldBlock));
    if must_wait {
        progress(ProgressEvent {
            stage: StageId::Decode,
            fraction: 0.0,
            message: "waiting for another run on this song".to_owned(),
        });
        let _ = handle.lock();
    }
    Ok((handle, must_wait))
}

struct Run {
    manifest: Manifest,
    workspace: Arc<Workspace>,
    outcome: Outcome,
}

impl Run {
    /// Marks every stage that has to run as pending and deletes what it left.
    ///
    /// This is saved before the work starts. Otherwise, a run that is stopped
    /// after a stage was done again would leave later stages marked as done,
    /// with results from the old input.
    fn prepare(&mut self, old: Option<Manifest>, stages: &Stages<'_>) -> Result<()> {
        let analyses = stages.analyses.iter().map(|stage| &**stage as &dyn Stage);
        let mut stale = Vec::new();
        for stage in stages.stems.iter().map(|stage| &**stage).chain(analyses) {
            if !self.is_current(stage) {
                self.set(stage, Status::Pending);
                stale.push(stage);
            }
        }
        // With everything in the cache, a full disk is no problem. After an
        // interrupted run the manifest is the same too, but there is work to do.
        if stale.is_empty() && old.as_ref() == Some(&self.manifest) {
            return Ok(());
        }
        for name in ["stems", "analysis"] {
            let path = self.outcome.dir.join(name);
            fs::create_dir_all(&path).map_err(Error::io(&path))?;
        }
        self.save()?;
        stale
            .into_iter()
            .try_for_each(|stage| self.workspace.remove_outputs(stage))
    }

    /// Whether a stage's result is there and still valid. Its inputs must have
    /// been looked at before.
    fn is_current(&self, stage: &dyn Stage) -> bool {
        self.are_inputs_done(stage)
            && self.manifest.is_done(stage.about().id)
            && self
                .manifest
                .stages
                .get(&stage.about().id)
                .is_some_and(|record| {
                    record.version == stage.about().version
                        && record.outputs == self.workspace.outputs(stage)
                })
    }

    fn are_inputs_done(&self, stage: &dyn Stage) -> bool {
        let mut inputs = stage.about().inputs.iter();
        inputs.all(|input| self.manifest.is_done(*input))
    }

    fn set(&mut self, stage: &dyn Stage, status: Status) {
        let outputs = match status {
            Status::Done => self.workspace.outputs(stage),
            _ => BTreeMap::new(),
        };
        let record = Record {
            version: stage.about().version,
            status,
            outputs,
        };
        self.manifest.stages.insert(stage.about().id, record);
    }

    fn save(&self) -> Result<()> {
        self.manifest.write(&self.outcome.dir)
    }

    fn make_stems(
        &mut self,
        stages: &[Box<dyn Stage + '_>],
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<()> {
        for stage in stages {
            let id = stage.about().id;
            if self.manifest.is_done(id) {
                continue;
            }
            progress(started(id));
            let result = attempt(&**stage, &self.workspace, &mut |fraction, message| {
                progress(under_way(id, fraction, message));
            });
            self.finish(&**stage, result, progress)?;
            if let Some((stage, message)) = self.outcome.failed.pop() {
                return Err(Error::Stage { stage, message });
            }
        }
        Ok(())
    }

    /// Runs each analysis on a thread of its own as soon as its inputs are done.
    /// One whose input failed stays pending.
    fn analyse(
        &mut self,
        stages: &[Box<dyn Stage + Sync + '_>],
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<()> {
        enum Message<'s> {
            Progress(ProgressEvent),
            Finished(&'s (dyn Stage + Sync), std::result::Result<(), String>),
        }

        let workspace = &*self.workspace.clone();
        let mut waiting: Vec<&(dyn Stage + Sync)> = stages
            .iter()
            .map(|stage| &**stage as &(dyn Stage + Sync))
            .filter(|stage| !self.manifest.is_done(stage.about().id))
            .collect();
        thread::scope(|scope| {
            let (sender, messages) = mpsc::channel();
            let mut running = 0;
            loop {
                let (ready, blocked): (Vec<_>, Vec<_>) = waiting
                    .into_iter()
                    .partition(|stage| self.are_inputs_done(*stage));
                waiting = blocked;
                for stage in ready {
                    let id = stage.about().id;
                    progress(started(id));
                    running += 1;
                    let sender = sender.clone();
                    scope.spawn(move || {
                        let result = attempt(stage, workspace, &mut |fraction, message| {
                            let event = under_way(id, fraction, message);
                            // Nobody listens any more when saving failed.
                            let _ = sender.send(Message::Progress(event));
                        });
                        let _ = sender.send(Message::Finished(stage, result));
                    });
                }
                if running == 0 {
                    return Ok(());
                }
                match messages.recv() {
                    Ok(Message::Progress(event)) => progress(event),
                    Ok(Message::Finished(stage, result)) => {
                        running -= 1;
                        self.finish(stage, result, progress)?;
                    }
                    // Cannot happen: this thread has a sender itself.
                    Err(_) => return Ok(()),
                }
            }
        })
    }

    /// Records how a stage ended.
    fn finish(
        &mut self,
        stage: &dyn Stage,
        result: std::result::Result<(), String>,
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<()> {
        let id = stage.about().id;
        self.outcome.ran.push(id);
        let message = match result {
            Ok(()) => {
                self.set(stage, Status::Done);
                "done".to_owned()
            }
            Err(message) => {
                self.set(stage, Status::Failed(message.clone()));
                self.outcome.failed.push((id, message.clone()));
                format!("failed: {message}")
            }
        };
        self.save()?;
        progress(ended(id, message));
        if self.manifest.is_done(id) {
            return Ok(());
        }
        // Half a result is no use, and may have filled the disk.
        self.workspace.remove_outputs(stage)
    }
}

/// Runs a stage. A mistake in one analysis must not take the program down, so a
/// panic counts as a failure.
fn attempt(
    stage: &dyn Stage,
    workspace: &Workspace,
    progress: StageProgress<'_>,
) -> std::result::Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| stage.run(workspace, progress)))
        .unwrap_or_else(|panic| Err(format!("internal error: {}", panic_text(&*panic)).into()))
        .map_err(|error| error.to_string())
}

fn panic_text(panic: &(dyn Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    text.or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown")
}

fn started(stage: StageId) -> ProgressEvent {
    under_way(stage, 0.0, "")
}

fn ended(stage: StageId, message: String) -> ProgressEvent {
    ProgressEvent {
        stage,
        fraction: 1.0,
        message,
    }
}

fn under_way(stage: StageId, fraction: f32, message: &str) -> ProgressEvent {
    // Turns what is not a number into zero, which `clamp` would not.
    let fraction = fraction.max(0.0);
    ProgressEvent {
        stage,
        fraction: fraction.min(NEARLY_DONE),
        message: message.to_owned(),
    }
}

#[cfg(test)]
mod tests;
