use serde::{Deserialize, Serialize};

use crate::Seconds;

/// Interleaved floating-point audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioBuffer {
    /// Frames per second.
    pub sample_rate: u32,
    /// Samples per frame.
    pub channels: u16,
    /// Interleaved samples, nominally in -1..1.
    pub samples: Vec<f32>,
}

impl AudioBuffer {
    /// Wraps interleaved samples.
    pub fn new(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Self {
        Self {
            sample_rate,
            channels,
            samples,
        }
    }

    /// Number of complete frames. Zero when there are no channels.
    pub fn frames(&self) -> usize {
        self.samples
            .len()
            .checked_div(usize::from(self.channels))
            .unwrap_or(0)
    }

    /// Length in seconds. Zero when the sample rate is zero.
    pub fn duration(&self) -> Seconds {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f64 / f64::from(self.sample_rate)
        }
    }

    /// Averages all channels into one.
    pub fn to_mono(&self) -> Vec<f32> {
        if self.channels == 0 {
            return Vec::new();
        }
        let scale = 1.0 / f32::from(self.channels);
        self.samples
            .chunks_exact(usize::from(self.channels))
            .map(|frame| frame.iter().sum::<f32>() * scale)
            .collect()
    }

    /// Copies out one channel, counted from zero. Empty when `index` is out of
    /// range.
    pub fn channel(&self, index: usize) -> Vec<f32> {
        let channels = usize::from(self.channels);
        if index >= channels {
            return Vec::new();
        }
        self.samples
            .chunks_exact(channels)
            .map(|frame| frame[index])
            .collect()
    }

    /// Copies the frames from `t0` up to but not including `t1`.
    ///
    /// Both ends round to the nearest frame, so adjacent slices join without a
    /// gap or an overlap. Times outside the buffer are clamped, and an empty or
    /// reversed range gives an empty buffer. The result never holds more than
    /// `(t1 - t0) * sample_rate` frames, rounded up.
    pub fn slice(&self, t0: Seconds, t1: Seconds) -> Self {
        let rate = f64::from(self.sample_rate);
        // Float-to-integer casts saturate, and turn NaN into zero.
        let frame_at = |t: Seconds| ((t * rate).round() as usize).min(self.frames());
        let start = frame_at(t0);
        let end = frame_at(t1).max(start);
        let channels = usize::from(self.channels);
        Self {
            sample_rate: self.sample_rate,
            channels: self.channels,
            samples: self.samples[start * channels..end * channels].to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn stereo() -> AudioBuffer {
        AudioBuffer::new(4, 2, vec![0.0, 1.0, 0.5, 0.0, -1.0, -0.5, 0.25, 0.75])
    }

    #[test]
    fn stereo_helpers() {
        let buffer = stereo();
        assert_eq!(buffer.frames(), 4);
        assert_eq!(buffer.duration(), 1.0);
        assert_eq!(buffer.to_mono(), [0.5, 0.25, -0.75, 0.5]);
        assert_eq!(buffer.channel(0), [0.0, 0.5, -1.0, 0.25]);
        assert_eq!(buffer.channel(1), [1.0, 0.0, -0.5, 0.75]);
        assert!(buffer.channel(2).is_empty());
    }

    #[test]
    fn slice_takes_whole_frames() {
        let part = stereo().slice(0.25, 0.75);
        assert_eq!(part, AudioBuffer::new(4, 2, vec![0.5, 0.0, -1.0, -0.5]));
    }

    #[test]
    fn slice_clamps_and_rejects_bad_ranges() {
        let buffer = stereo();
        assert_eq!(buffer.slice(-5.0, f64::INFINITY), buffer);
        assert_eq!(buffer.slice(0.75, 0.25).frames(), 0);
        assert_eq!(buffer.slice(9.0, 10.0).frames(), 0);
        assert_eq!(buffer.slice(f64::NAN, f64::NAN).frames(), 0);
    }

    #[test]
    fn degenerate_buffers_do_not_panic() {
        let no_channels = AudioBuffer::new(44_100, 0, vec![1.0]);
        assert_eq!(no_channels.frames(), 0);
        assert!(no_channels.to_mono().is_empty());
        assert!(no_channels.channel(0).is_empty());
        assert_eq!(no_channels.slice(0.0, 1.0).frames(), 0);
        assert_eq!(AudioBuffer::new(0, 1, vec![1.0]).duration(), 0.0);
        // A trailing partial frame is ignored.
        assert_eq!(AudioBuffer::new(1, 2, vec![0.0; 5]).frames(), 2);
    }

    #[test]
    fn json_round_trip() {
        let buffer = stereo();
        let json = serde_json::to_string(&buffer).unwrap();
        assert_eq!(serde_json::from_str::<AudioBuffer>(&json).unwrap(), buffer);
    }

    proptest! {
        #[test]
        fn slice_never_returns_more_than_requested(
            frames in 0usize..5_000,
            channels in 1u16..4,
            t0 in -0.05f64..0.2,
            length in -0.05f64..0.2,
        ) {
            let samples = (0..frames * usize::from(channels)).map(|i| i as f32).collect();
            let buffer = AudioBuffer::new(44_100, channels, samples);
            let t1 = t0 + length;
            let requested = ((t1 - t0).max(0.0) * 44_100.0).ceil() as usize;
            let part = buffer.slice(t0, t1);
            prop_assert!(part.frames() <= requested);
            prop_assert_eq!(part.samples.len() % usize::from(channels), 0);
        }

        #[test]
        fn adjacent_slices_join_exactly(a in 0.0f64..0.05, b in 0.0f64..0.05) {
            let buffer = AudioBuffer::new(44_100, 1, (0..4_410).map(|i| i as f32).collect());
            let (first, second) = (buffer.slice(0.0, a), buffer.slice(a, a + b));
            let joined = [first.samples, second.samples].concat();
            prop_assert_eq!(joined, buffer.slice(0.0, a + b).samples);
        }
    }
}
