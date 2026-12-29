//! Stem separation with a neural model run by ONNX Runtime.
//!
//! [`OnnxSeparator`] is the way in. It needs two large files, the model and the
//! ONNX Runtime library. Both are downloaded on first use, checked against a
//! pinned SHA-256 and kept under `~/.cache/musicgraph/`.
//!
//! ```no_run
//! use mg_core::{AudioBuffer, SeparateError, Separator};
//! use mg_separate::OnnxSeparator;
//!
//! # fn run(mix: AudioBuffer) -> Result<(), SeparateError> {
//! let separator = OnnxSeparator::new()?;
//! separator.prepare(&mut |file| eprintln!("{}: {} of {}", file.name, file.done, file.total))?;
//! for (stem, audio) in separator.separate(&mix, &mut |done| eprintln!("{done:.2}"))? {
//!     println!("{stem}: {} frames", audio.frames());
//! }
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]

mod download;
mod model;
pub mod runtime;
mod segments;
mod separator;

pub use download::DownloadProgress;
pub use model::{HTDEMUCS, HTDEMUCS_6S, KnownModel, ModelSource};
pub use separator::OnnxSeparator;
