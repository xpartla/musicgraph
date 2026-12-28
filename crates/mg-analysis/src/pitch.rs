//! Fundamental-frequency tracking and vibrato (step 10).

use mg_core::{PitchTrack, VibratoEstimate};

/// Search range and framing of the pitch tracker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchConfig {
    /// Lowest fundamental to look for, in Hz.
    pub fmin: f32,
    /// Highest fundamental to look for, in Hz.
    pub fmax: f32,
    /// Analysis window, in samples.
    pub frame: usize,
    /// Distance between frames, in samples.
    pub hop: usize,
}

/// Tracks the pitch of a monophonic signal.
///
/// Not implemented yet: returns a track with the right hop and no frames.
pub fn track(mono: &[f32], sr: u32, cfg: &PitchConfig) -> PitchTrack {
    let _ = mono;
    PitchTrack {
        hop_s: cfg.hop as f64 / f64::from(sr.max(1)),
        frames: Vec::new(),
    }
}

/// Finds the stretches of a contour that have a clear vibrato.
///
/// Not implemented yet: always returns no estimates.
pub fn vibrato(track: &PitchTrack) -> Vec<VibratoEstimate> {
    let _ = track;
    Vec::new()
}
