//! The sinusoidal model behind "the equation" (step 15).

use mg_core::Partial;

/// Estimates the `k` strongest sinusoids in a window, strongest first.
///
/// Not implemented yet: always returns no partials.
pub fn analyze_frame(window: &[f32], sr: u32, k: usize) -> Vec<Partial> {
    let _ = (window, sr, k);
    Vec::new()
}

/// Rebuilds a signal from the `k` strongest sinusoids of each frame.
///
/// Not implemented yet: always returns no samples.
pub fn resynthesize(mono: &[f32], sr: u32, k: usize) -> Vec<f32> {
    let _ = (mono, sr, k);
    Vec::new()
}

/// Level of what the model misses, in dB relative to the original. More
/// negative is better.
///
/// Not implemented yet: always returns 0 dB, which means nothing is explained.
pub fn residual_db(original: &[f32], model: &[f32]) -> f32 {
    let _ = (original, model);
    0.0
}

/// Writes partials as one line of text at most `max_width` columns wide.
///
/// Not implemented yet: always returns an empty line.
pub fn format_equation(partials: &[Partial], max_width: usize) -> String {
    let _ = (partials, max_width);
    String::new()
}
