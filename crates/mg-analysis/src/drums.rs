//! Kick, snare and hi-hat events (step 12).

use mg_core::DrumEvent;

/// Finds drum hits in a drum stem, sorted by time.
///
/// Not implemented yet: always returns no events.
pub fn detect(mono: &[f32], sr: u32) -> Vec<DrumEvent> {
    let _ = (mono, sr);
    Vec::new()
}
