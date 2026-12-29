//! The separator itself: the model, run by ONNX Runtime.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use mg_core::{AudioBuffer, SAMPLE_RATE, SeparateError, Separator, StemId};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::{TensorRef, ValueType};

use crate::download::DownloadProgress;
use crate::model::{ModelSource, stem_order};
use crate::runtime;
use crate::segments::{self, CHANNELS};

/// Held while a model is in memory. It takes more than 1 GB, so a second separation
/// in the same process waits for the first.
static IN_USE: Mutex<()> = Mutex::new(());

/// Separates a mix with a Demucs model.
///
/// Creating one costs nothing. [`separate`](Separator::separate) loads the model
/// and frees it again before it returns.
#[derive(Debug, Clone)]
pub struct OnnxSeparator {
    model: ModelSource,
    cache_dir: PathBuf,
    threads: usize,
}

impl OnnxSeparator {
    /// Uses the default model, one thread per physical processor core, and
    /// `$XDG_CACHE_HOME/musicgraph` or `~/.cache/musicgraph`.
    pub fn new() -> Result<Self, SeparateError> {
        let absolute = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let caches = absolute("XDG_CACHE_HOME")
            .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
            .ok_or_else(|| {
                let reason = "no folder for it: neither XDG_CACHE_HOME nor HOME is set";
                SeparateError::Model(reason.into())
            })?;
        Ok(Self::with_cache_dir(caches.join("musicgraph")))
    }

    /// The same with another folder for downloaded files.
    pub fn with_cache_dir(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            model: ModelSource::default(),
            cache_dir: cache_dir.into(),
            threads: physical_cores(),
        }
    }

    /// Uses another model.
    #[must_use]
    pub fn model(mut self, model: ModelSource) -> Self {
        self.model = model;
        self
    }

    /// Sets the number of threads, at least one.
    #[must_use]
    pub fn threads(mut self, threads: usize) -> Self {
        self.threads = threads.max(1);
        self
    }

    /// Identifies the model, for use in cache keys. Two models that can give
    /// different stems have different identifiers.
    ///
    /// Reads the whole file when the model is [`ModelSource::File`].
    pub fn model_id(&self) -> Result<String, SeparateError> {
        self.model.id()
    }

    /// Where the model file is expected.
    pub fn model_path(&self) -> PathBuf {
        self.model.path(&self.cache_dir)
    }

    /// Downloads whatever is missing, about 270 MB the first time.
    ///
    /// [`separate`](Separator::separate) does the same without reporting it.
    pub fn prepare(&self, progress: &mut dyn FnMut(DownloadProgress)) -> Result<(), SeparateError> {
        self.files(progress).map(|_| ())
    }

    /// The paths of the model and of the runtime library.
    fn files(
        &self,
        progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<(PathBuf, PathBuf), SeparateError> {
        let model = self.model.ensure(&self.cache_dir, progress)?;
        let library = runtime::locate(&self.cache_dir, progress)?;
        Ok((model, library))
    }

    fn load(&self) -> Result<Model, SeparateError> {
        let (path, library) = self.files(&mut |_| {})?;
        let environment = runtime::load(&library)?;
        let failed = |e: &dyn std::fmt::Display| {
            SeparateError::Model(format!("cannot load {}: {e}", path.display()))
        };
        // These settings keep the peak near 1.3 GB. With the defaults it is 6 GB
        // after one segment and 8 GB after two, for a gain in speed of about a
        // quarter: the optimiser computes 4 GB of constants in advance, and the
        // arena keeps what every run has used.
        let providers = [
            #[cfg(feature = "cuda")]
            ort::ep::CUDA::default().build(),
            ort::ep::CPU::default().with_arena_allocator(false).build(),
        ];
        let session = Session::builder(environment)
            .map_err(|e| failed(&e))?
            .with_execution_providers(providers)
            .map_err(|e| failed(&e))?
            .with_optimization_level(GraphOptimizationLevel::Disable)
            .map_err(|e| failed(&e))?
            .with_memory_pattern(false)
            .map_err(|e| failed(&e))?
            .with_intra_threads(self.threads)
            .map_err(|e| failed(&e))?
            .with_deterministic_compute(true)
            .map_err(|e| failed(&e))?
            .commit_from_file(&path)
            .map_err(|e| failed(&e))?;
        Model::new(session).map_err(|reason| failed(&reason))
    }
}

impl Separator for OnnxSeparator {
    /// Separates 44.1 kHz audio with one or two channels. The stems are always
    /// stereo. `progress` is called after each segment of about 6 seconds.
    fn separate(
        &self,
        mix: &AudioBuffer,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<(StemId, AudioBuffer)>, SeparateError> {
        check(mix)?;
        let _in_use = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut model = self.load()?;
        let segment = model.segment;
        let mut run = |input: &[f32], output: &mut Vec<f32>| model.run(input, output);
        let stems = segments::separate(mix, segment, &mut run, progress)?;
        let names = stem_order(stems.len())?;
        Ok(names.iter().copied().zip(stems).collect())
    }
}

/// Rejects audio that the model cannot take.
fn check(mix: &AudioBuffer) -> Result<(), SeparateError> {
    let reason = if mix.sample_rate != SAMPLE_RATE {
        format!(
            "the sample rate is {} Hz instead of {SAMPLE_RATE}",
            mix.sample_rate
        )
    } else if !(1..=2).contains(&mix.channels) {
        format!("it has {} channels instead of one or two", mix.channels)
    } else if mix.frames() == 0 {
        "it is empty".into()
    } else if !mix.samples.iter().all(|s| s.is_finite()) {
        "it contains values that are not numbers".into()
    } else {
        return Ok(());
    };
    Err(SeparateError::InvalidInput(reason))
}

/// A loaded model that takes and gives waveforms.
struct Model {
    session: Session,
    input: String,
    /// Frames the model takes at a time.
    segment: usize,
}

impl Model {
    fn new(session: Session) -> Result<Self, String> {
        let ([input], [_]) = (session.inputs(), session.outputs()) else {
            return Err(format!(
                "it has {} inputs and {} outputs instead of one each",
                session.inputs().len(),
                session.outputs().len()
            ));
        };
        let segment = match input.dtype() {
            ValueType::Tensor { shape, .. } => match shape[..] {
                [1, 2, segment] => usize::try_from(segment).ok().filter(|&s| s > 0),
                _ => None,
            },
            _ => None,
        };
        let Some(segment) = segment else {
            return Err(format!("its input is not stereo audio: {}", input.dtype()));
        };
        Ok(Self {
            input: input.name().to_owned(),
            segment,
            session,
        })
    }

    fn run(&mut self, input: &[f32], output: &mut Vec<f32>) -> Result<(), SeparateError> {
        let failed = |e: ort::Error| SeparateError::Inference(e.to_string());
        let shape = [1, CHANNELS, self.segment];
        let tensor = TensorRef::from_array_view((shape, input)).map_err(failed)?;
        let outputs = self
            .session
            .run(ort::inputs![self.input.as_str() => tensor])
            .map_err(failed)?;
        let (shape, stems) = outputs[0].try_extract_tensor::<f32>().map_err(failed)?;
        match shape[..] {
            [1, count, 2, frames] if frames == self.segment as i64 => {
                stem_order(usize::try_from(count).unwrap_or(0))?;
            }
            _ => {
                let reason = format!("its output has the unexpected shape {shape}");
                return Err(SeparateError::Model(reason));
            }
        }
        output.clear();
        output.extend_from_slice(stems);
        Ok(())
    }
}

/// Processor cores, not counting those that two threads share twice.
fn physical_cores() -> usize {
    let logical = std::thread::available_parallelism().map_or(1, usize::from);
    let listed = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    match cores_in(&listed) {
        0 => logical,
        // Fewer may be available to this process than there are.
        cores => cores.min(logical),
    }
}

/// Counts the distinct cores in the text of `/proc/cpuinfo`.
fn cores_in(cpuinfo: &str) -> usize {
    let mut cores = BTreeSet::new();
    let mut package = "";
    for line in cpuinfo.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "physical id" => package = value,
            "core id" => {
                cores.insert((package, value));
            }
            _ => {}
        }
    }
    cores.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_cores_and_not_threads() {
        let thread = |package, core| {
            format!("processor\t: 9\nphysical id\t: {package}\ncore id\t\t: {core}\nflags\t: x\n\n")
        };
        let two_packages = [(0, 0), (0, 0), (0, 1), (0, 1), (1, 0), (1, 0)]
            .map(|(package, core)| thread(package, core))
            .concat();
        assert_eq!(cores_in(&two_packages), 3);
        assert_eq!(cores_in("processor : 0\nmodel name : something\n"), 0);
        assert!(physical_cores() >= 1);
    }

    #[test]
    fn unusable_audio_is_rejected_before_anything_is_loaded() {
        let folder = tempfile::tempdir().unwrap();
        // A download or a missing file would give another kind of error.
        let separator = OnnxSeparator::with_cache_dir(folder.path())
            .model(ModelSource::File("/nowhere/x.onnx".into()));
        for (rate, channels, samples) in [
            (48_000, 2, vec![0.1; 8]),
            (44_100, 0, vec![0.1; 8]),
            (44_100, 3, vec![0.1; 9]),
            (44_100, 2, vec![]),
            (44_100, 2, vec![0.1]),
            (44_100, 2, vec![0.1, f32::NAN]),
        ] {
            let mix = AudioBuffer::new(rate, channels, samples);
            let error = separator.separate(&mix, &mut |_| {}).unwrap_err();
            assert!(matches!(error, SeparateError::InvalidInput(_)), "{error}");
        }
        let mix = AudioBuffer::new(44_100, 2, vec![0.1; 8]);
        let error = separator.separate(&mix, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("/nowhere/x.onnx"), "{error}");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
