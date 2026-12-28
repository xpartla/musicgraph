use serde::{Deserialize, Serialize};

use crate::Seconds;

/// Pitch at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PitchFrame {
    /// Fundamental frequency in Hz. Exactly 0.0 means unvoiced.
    pub f0_hz: f32,
    /// How sure the tracker is, from 0 to 1.
    pub confidence: f32,
}

/// A pitch contour sampled at a constant interval. Frame `i` is at `i * hop_s`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PitchTrack {
    /// Seconds between frames.
    pub hop_s: f64,
    /// The contour.
    pub frames: Vec<PitchFrame>,
}

/// Vibrato found around one instant.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VibratoEstimate {
    /// Centre of the window the estimate describes.
    pub t: Seconds,
    /// Modulation rate.
    pub rate_hz: f32,
    /// Peak deviation from the centre pitch: 50 means ±50 cents.
    pub depth_cents: f32,
}

/// Tempo, beat times and bar starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeatGrid {
    /// Tempo in beats per minute. Zero when no beat was found.
    pub bpm: f32,
    /// Beat times, strictly increasing.
    pub beats: Vec<Seconds>,
    /// Indices into `beats` of the first beat of each bar.
    pub downbeats: Vec<u32>,
    /// Beats in a bar.
    pub beats_per_bar: u8,
}

impl Default for BeatGrid {
    /// An empty grid: no beats, tempo zero, four beats to the bar.
    fn default() -> Self {
        Self {
            bpm: 0.0,
            beats: Vec::new(),
            downbeats: Vec::new(),
            beats_per_bar: 4,
        }
    }
}

/// Which drum was hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DrumKind {
    /// Bass drum.
    Kick,
    /// Snare drum.
    Snare,
    /// Hi-hat, open or closed.
    HiHat,
    /// A hit that fits none of the above, such as a tom or a crash.
    Other,
}

/// One drum hit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrumEvent {
    /// When it starts.
    pub t: Seconds,
    /// Which drum.
    pub kind: DrumKind,
    /// Loudness relative to the strongest hit, from 0 to 1.
    pub strength: f32,
    /// How clearly the hit fits its kind, from 0 to 1.
    pub confidence: f32,
}

/// A stretch of time with one chord.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChordSegment {
    /// Start time.
    pub start: Seconds,
    /// End time.
    pub end: Seconds,
    /// Chord name, sharps only: `"E"`, `"Am"`, or `"N"` for no chord.
    pub label: String,
    /// How clearly the chord was recognised, from 0 to 1.
    pub confidence: f32,
}

/// One term of the sinusoidal model: `amp * cos(2π * freq_hz * t + phase)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Partial {
    /// Frequency in Hz.
    pub freq_hz: f32,
    /// Linear peak amplitude.
    pub amp: f32,
    /// Phase in radians at the start of the analysis window.
    pub phase: f32,
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;

    use proptest::prelude::*;
    use serde::de::DeserializeOwned;

    use super::*;

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T) {
        let json = serde_json::to_string(&value).unwrap();
        assert_eq!(serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
    }

    #[test]
    fn every_analysis_type_survives_json() {
        let frame = PitchFrame {
            f0_hz: 440.1,
            confidence: 0.93,
        };
        round_trip(frame);
        round_trip(PitchTrack {
            hop_s: 512.0 / 44_100.0,
            frames: vec![frame],
        });
        round_trip(VibratoEstimate {
            t: 1.1,
            rate_hz: 5.8,
            depth_cents: 35.0,
        });
        round_trip(BeatGrid {
            bpm: 118.4,
            beats: vec![0.1, 0.6067],
            downbeats: vec![0],
            beats_per_bar: 3,
        });
        for kind in [
            DrumKind::Kick,
            DrumKind::Snare,
            DrumKind::HiHat,
            DrumKind::Other,
        ] {
            round_trip(DrumEvent {
                t: 0.3,
                kind,
                strength: 0.8,
                confidence: 0.7,
            });
        }
        round_trip(ChordSegment {
            start: 0.0,
            end: 1.9,
            label: "C#m".into(),
            confidence: 0.4,
        });
        round_trip(Partial {
            freq_hz: 440.2,
            amp: 0.31,
            phase: -0.4,
        });
    }

    #[test]
    fn default_grid_is_empty() {
        let grid = BeatGrid::default();
        assert_eq!((grid.bpm, grid.beats_per_bar), (0.0, 4));
        assert!(grid.beats.is_empty() && grid.downbeats.is_empty());
    }

    proptest! {
        #[test]
        fn json_keeps_every_bit(hop_s in 0.0f64..1e6, f0_hz in 0.0f32..2e4, confidence in 0.0f32..1.0) {
            round_trip(PitchTrack { hop_s, frames: vec![PitchFrame { f0_hz, confidence }] });
        }
    }
}
