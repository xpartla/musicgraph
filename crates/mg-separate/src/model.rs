//! Which separation models exist and where their files are.

use std::fs::File;
use std::path::{Path, PathBuf};

use mg_core::{SeparateError, StemId};

use crate::download::{DownloadProgress, RemoteFile, ensure, sha256};

/// Order of the outputs of the 6-stem model.
///
/// The model file does not name them. This is the `sources` list of the
/// `htdemucs_6s` checkpoint it was exported from, confirmed by the tests in
/// `tests/model.rs`.
const SIX_STEMS: [StemId; 6] = [
    StemId::Drums,
    StemId::Bass,
    StemId::Other,
    StemId::Vocals,
    StemId::Guitar,
    StemId::Piano,
];

/// A model this crate can download.
#[derive(Debug)]
pub struct KnownModel {
    pub(crate) name: &'static str,
    pub(crate) file: RemoteFile,
}

/// The default model: drums, bass, vocals, guitar, piano and the rest.
pub static HTDEMUCS_6S: KnownModel = KnownModel {
    name: "htdemucs_6s",
    file: RemoteFile {
        name: "separation model",
        url: "https://huggingface.co/StemSplitio/htdemucs-6s-onnx/resolve/49df9b6989cf2150840ea65b0bef77a2e471b678/htdemucs_6s.onnx",
        size: 258_159_781,
        sha256: "48f8e84945579f8ab340e083339e9221e03785dbe733a52c388200b6d3ca779a",
    },
};

/// The fallback: drums, bass, vocals and the rest, which then holds the guitar
/// and the piano. Used only when it is asked for.
pub static HTDEMUCS: KnownModel = KnownModel {
    name: "htdemucs",
    file: RemoteFile {
        name: "separation model",
        url: "https://huggingface.co/StemSplitio/htdemucs-onnx/resolve/d54ed9eb60e258ea82131c6ee14578628816456a/htdemucs.onnx",
        size: 316_446_953,
        sha256: "68d0bf16428ef66e692cdff8a9ccf28f1ef3f69440d57e58605a4cc55fcc5e74",
    },
};

/// Where the model comes from.
#[derive(Debug, Clone)]
pub enum ModelSource {
    /// A published model, downloaded on first use.
    Known(&'static KnownModel),
    /// A file on this machine, for example from a `--model` option. It must be
    /// an export of the same kind: waveforms in and out, with 4 or 6 stems.
    File(PathBuf),
}

impl Default for ModelSource {
    fn default() -> Self {
        Self::Known(&HTDEMUCS_6S)
    }
}

impl ModelSource {
    /// Where the model file is, or will be after the download.
    pub(crate) fn path(&self, cache_dir: &Path) -> PathBuf {
        match self {
            Self::Known(model) => cache_dir.join(format!("models/{}.onnx", model.name)),
            Self::File(path) => path.clone(),
        }
    }

    /// Makes sure the model file is there and returns its path.
    pub(crate) fn ensure(
        &self,
        cache_dir: &Path,
        progress: &mut dyn FnMut(DownloadProgress),
    ) -> Result<PathBuf, SeparateError> {
        let path = self.path(cache_dir);
        match self {
            Self::Known(model) => ensure(&model.file, &path, progress)?,
            Self::File(_) if !path.is_file() => return Err(SeparateError::ModelMissing { path }),
            Self::File(_) => {}
        }
        Ok(path)
    }

    /// A short text that differs between models with different results.
    pub(crate) fn id(&self) -> Result<String, SeparateError> {
        let (name, hash) = match self {
            Self::Known(model) => (model.name, model.file.sha256.to_owned()),
            Self::File(path) => {
                if !path.is_file() {
                    return Err(SeparateError::ModelMissing { path: path.clone() });
                }
                let hash = File::open(path).and_then(|mut file| sha256(&mut file));
                let unreadable =
                    |e| SeparateError::Model(format!("cannot read {}: {e}", path.display()));
                ("custom", hash.map_err(unreadable)?)
            }
        };
        Ok(format!("{name}-{}", &hash[..16]))
    }
}

/// Names the outputs of a model with this many stems.
pub(crate) fn stem_order(count: usize) -> Result<&'static [StemId], SeparateError> {
    match count {
        // Without guitar and piano, the order is otherwise the same.
        4 => Ok(&SIX_STEMS[..4]),
        6 => Ok(&SIX_STEMS),
        _ => Err(SeparateError::Model(format!(
            "it gives {count} stems; only models with 4 or 6 are supported"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_models_live_in_the_cache_and_have_distinct_ids() {
        let source = ModelSource::default();
        let path = source.path(Path::new("/cache"));
        assert_eq!(path, Path::new("/cache/models/htdemucs_6s.onnx"));
        assert_eq!(source.id().unwrap(), "htdemucs_6s-48f8e84945579f8a");
        let fallback = ModelSource::Known(&HTDEMUCS).id().unwrap();
        assert_eq!(fallback, "htdemucs-68d0bf16428ef66e");
    }

    #[test]
    fn known_models_are_pinned() {
        for model in [&HTDEMUCS_6S, &HTDEMUCS] {
            // A branch name in the address could start to mean another file.
            let revision = model.file.url.split('/').nth(6).unwrap();
            assert!(revision.len() == 40 && revision.chars().all(|c| c.is_ascii_hexdigit()));
            assert_eq!(model.file.sha256.len(), 64);
        }
    }

    #[test]
    fn a_file_is_identified_by_its_contents() {
        let folder = tempfile::tempdir().unwrap();
        let (a, b) = (folder.path().join("a.onnx"), folder.path().join("b.onnx"));
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(&b, b"one").unwrap();
        let id = |path: &Path| ModelSource::File(path.into()).id().unwrap();
        assert_eq!(id(&a), id(&b));
        std::fs::write(&b, b"two").unwrap();
        assert_ne!(id(&a), id(&b));
    }

    #[test]
    fn a_missing_file_is_named_and_never_downloaded() {
        let source = ModelSource::File("/nowhere/x.onnx".into());
        let missing = |error| match error {
            SeparateError::ModelMissing { path } => path == Path::new("/nowhere/x.onnx"),
            _ => false,
        };
        assert!(missing(source.id().unwrap_err()));
        let ensured = source.ensure(Path::new("/cache"), &mut |_| panic!("download"));
        assert!(missing(ensured.unwrap_err()));
    }

    #[test]
    fn only_known_layouts_get_names() {
        assert_eq!(stem_order(6).unwrap()[4], StemId::Guitar);
        assert_eq!(
            stem_order(4).unwrap(),
            [StemId::Drums, StemId::Bass, StemId::Other, StemId::Vocals]
        );
        for count in [0, 1, 5, 7] {
            assert!(stem_order(count).is_err());
        }
    }
}
