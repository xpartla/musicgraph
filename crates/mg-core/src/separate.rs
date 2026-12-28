use std::path::PathBuf;

use crate::{AudioBuffer, StemId};

/// Splits a mix into instrument stems.
pub trait Separator {
    /// Separates `mix` into stems of the same length and alignment.
    ///
    /// `progress` is called with the completed fraction, from 0 to 1.
    fn separate(
        &self,
        mix: &AudioBuffer,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<(StemId, AudioBuffer)>, SeparateError>;
}

/// Why a separation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SeparateError {
    /// The model file is not where it should be and could not be fetched.
    #[error("separation model not found at {}", path.display())]
    ModelMissing {
        /// Where the model was expected.
        path: PathBuf,
    },
    /// The model could not be downloaded, verified or loaded.
    #[error("separation model unusable: {0}")]
    Model(String),
    /// The audio cannot be separated, for example because it is empty.
    #[error("audio cannot be separated: {0}")]
    InvalidInput(String),
    /// Running the model failed.
    #[error("separation failed: {0}")]
    Inference(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Halves;

    impl Separator for Halves {
        fn separate(
            &self,
            mix: &AudioBuffer,
            progress: &mut dyn FnMut(f32),
        ) -> Result<Vec<(StemId, AudioBuffer)>, SeparateError> {
            if mix.frames() == 0 {
                return Err(SeparateError::InvalidInput("no audio".into()));
            }
            progress(1.0);
            Ok(vec![(StemId::Bass, mix.clone())])
        }
    }

    #[test]
    fn separator_works_as_a_trait_object() {
        let separator: &dyn Separator = &Halves;
        let mix = AudioBuffer::new(44_100, 1, vec![0.5]);
        let mut seen = Vec::new();
        let stems = separator.separate(&mix, &mut |p| seen.push(p)).unwrap();
        assert_eq!(stems, vec![(StemId::Bass, mix)]);
        assert_eq!(seen, [1.0]);

        let empty = AudioBuffer::new(44_100, 1, vec![]);
        let error = separator.separate(&empty, &mut |_| {}).unwrap_err();
        assert_eq!(error.to_string(), "audio cannot be separated: no audio");
    }

    #[test]
    fn missing_model_error_names_the_path() {
        let error = SeparateError::ModelMissing {
            path: "/models/x.onnx".into(),
        };
        assert!(error.to_string().contains("/models/x.onnx"));
    }
}
