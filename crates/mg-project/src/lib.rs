//! The project cache, the staged analysis pipeline and the loader.
//!
//! [`Cache::run`] does the slow work on a song once and keeps the result in a
//! folder of its own; [`load`] reads that folder back.
//!
//! ```no_run
//! use mg_project::{Cache, FakeSeparator, ProgressPrinter, Request, StemSource, load};
//!
//! let mut printer = ProgressPrinter::stderr();
//! let request = Request {
//!     source: "song.flac".as_ref(),
//!     range: None,
//!     stems: StemSource::Model {
//!         separator: &FakeSeparator,
//!         id: FakeSeparator::MODEL_ID,
//!     },
//!     mix: None,
//! };
//! let outcome = Cache::from_env()?.run(&request, &mut |event| printer.show(&event))?;
//! let project = load(&outcome.dir)?;
//! println!("{} stems", project.stems.len());
//! # Ok::<(), mg_project::Error>(())
//! ```
#![forbid(unsafe_code)]

mod cache;
mod error;
mod fake;
mod import;
mod load;
mod manifest;
mod pipeline;
mod progress;
mod stages;

use mg_core::StemId;

pub use cache::Cache;
pub use error::{Error, Result};
pub use fake::FakeSeparator;
pub use import::import_stems;
pub use load::{ProjectData, load};
pub use pipeline::{Outcome, Request, StemSource};
pub use progress::{ProgressEvent, ProgressPrinter};
pub use stages::StageId;

/// Every stem a project can have. The mix is not one of them.
pub(crate) const STEMS: [StemId; 6] = [
    StemId::Vocals,
    StemId::Drums,
    StemId::Bass,
    StemId::Guitar,
    StemId::Piano,
    StemId::Other,
];
