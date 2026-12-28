//! Reducing any channel layout to stereo.

use std::f32::consts::FRAC_1_SQRT_2;

use symphonia::core::audio::{Channels, Position};

const LEFT: Position = Position::FRONT_LEFT
    .union(Position::REAR_LEFT)
    .union(Position::FRONT_LEFT_CENTER)
    .union(Position::SIDE_LEFT)
    .union(Position::TOP_FRONT_LEFT)
    .union(Position::TOP_REAR_LEFT)
    .union(Position::TOP_SIDE_LEFT)
    .union(Position::BOTTOM_FRONT_LEFT)
    .union(Position::FRONT_LEFT_WIDE);

const RIGHT: Position = Position::FRONT_RIGHT
    .union(Position::REAR_RIGHT)
    .union(Position::FRONT_RIGHT_CENTER)
    .union(Position::SIDE_RIGHT)
    .union(Position::TOP_FRONT_RIGHT)
    .union(Position::TOP_REAR_RIGHT)
    .union(Position::TOP_SIDE_RIGHT)
    .union(Position::BOTTOM_FRONT_RIGHT)
    .union(Position::FRONT_RIGHT_WIDE);

const LOW_FREQUENCY: Position = Position::LFE1.union(Position::LFE2);

/// How much of one source channel goes to the left and the right.
type Gains = [f32; 2];

/// Appends interleaved `samples` to `out` as stereo.
///
/// One channel is copied to both sides and two are kept as they are. With more,
/// left and right channels keep their side, centre channels go to both sides at
/// -3 dB, and low-frequency effects are left out, as is usual. The result is
/// scaled so that it cannot clip when the source did not. Channels without a
/// known position alternate between left and right.
pub(crate) fn append_stereo(samples: &[f32], channels: &Channels, out: &mut Vec<f32>) {
    match channels.count() {
        0 => {}
        1 => out.extend(samples.iter().flat_map(|&s| [s, s])),
        2 => out.extend_from_slice(samples),
        count => {
            let gains = gains(channels);
            for frame in samples.chunks_exact(count) {
                for side in 0..2 {
                    out.push(
                        frame
                            .iter()
                            .zip(&gains)
                            .map(|(s, gain)| s * gain[side])
                            .sum(),
                    );
                }
            }
        }
    }
}

fn gains(channels: &Channels) -> Vec<Gains> {
    let mut gains: Vec<Gains> = match channels {
        // Samples are stored in the order of the position bits.
        Channels::Positioned(positions) => positions.iter().map(position_gains).collect(),
        other => (0..other.count())
            .map(|index| {
                if index % 2 == 0 {
                    [1.0, 0.0]
                } else {
                    [0.0, 1.0]
                }
            })
            .collect(),
    };
    let sum = |side: usize| gains.iter().map(|gain| gain[side]).sum::<f32>();
    // Both sides share one scale, so the balance does not change.
    let scale = 1.0 / sum(0).max(sum(1)).max(1.0);
    for gain in gains.iter_mut().flatten() {
        *gain *= scale;
    }
    gains
}

fn position_gains(position: Position) -> Gains {
    if LEFT.contains(position) {
        [1.0, 0.0]
    } else if RIGHT.contains(position) {
        [0.0, 1.0]
    } else if LOW_FREQUENCY.contains(position) {
        [0.0, 0.0]
    } else {
        [FRAC_1_SQRT_2, FRAC_1_SQRT_2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(samples: &[f32], channels: Channels) -> Vec<f32> {
        let mut out = vec![9.0];
        append_stereo(samples, &channels, &mut out);
        assert_eq!(out.remove(0), 9.0, "existing samples are kept");
        out
    }

    #[test]
    fn mono_is_duplicated_and_stereo_is_untouched() {
        let mono = Channels::Positioned(Position::FRONT_CENTER);
        assert_eq!(stereo(&[0.5, -1.0], mono), [0.5, 0.5, -1.0, -1.0]);
        assert_eq!(stereo(&[0.5, -1.0], Channels::Discrete(2)), [0.5, -1.0]);
        // Two channels are never mixed, whatever they are called.
        let odd = Channels::Positioned(Position::FRONT_LEFT | Position::FRONT_CENTER);
        assert_eq!(stereo(&[0.5, -1.0], odd), [0.5, -1.0]);
        assert!(stereo(&[0.5], Channels::None).is_empty());
    }

    #[test]
    fn five_point_one_keeps_sides_and_drops_the_low_frequency_channel() {
        let layout = Position::FRONT_LEFT
            | Position::FRONT_RIGHT
            | Position::FRONT_CENTER
            | Position::LFE1
            | Position::REAR_LEFT
            | Position::REAR_RIGHT;
        let scale = 1.0 / (2.0 + FRAC_1_SQRT_2);
        let centre = FRAC_1_SQRT_2 * scale;
        for (channel, expected) in [
            [scale, 0.0],
            [0.0, scale],
            [centre, centre],
            [0.0, 0.0],
            [scale, 0.0],
            [0.0, scale],
        ]
        .into_iter()
        .enumerate()
        {
            let mut frame = [0.0; 6];
            frame[channel] = 1.0;
            let out = stereo(&frame, Channels::Positioned(layout));
            assert_eq!(out, expected, "channel {channel}");
        }
        // Everything at full scale stays within full scale.
        let loud = stereo(&[1.0; 6], Channels::Positioned(layout));
        assert!(loud.iter().all(|s| (s - 1.0).abs() < 1e-6), "{loud:?}");
    }

    #[test]
    fn every_position_goes_to_its_own_side() {
        for position in Position::all().iter() {
            let name = format!("{position:?}");
            let expected = if name.contains("LFE") {
                [0.0, 0.0]
            } else if name.contains("LEFT") {
                [1.0, 0.0]
            } else if name.contains("RIGHT") {
                [0.0, 1.0]
            } else {
                [FRAC_1_SQRT_2; 2]
            };
            assert_eq!(position_gains(position), expected, "{name}");
        }
    }

    #[test]
    fn unlabelled_channels_alternate() {
        let out = stereo(&[1.0, 0.5, 0.5, 0.25], Channels::Discrete(4));
        assert_eq!(out, [0.75, 0.375]);
        // Three channels: two left, one right, one scale for both.
        assert_eq!(stereo(&[1.0, 1.0, 1.0], Channels::Discrete(3)), [1.0, 0.5]);
    }

    #[test]
    fn quiet_layouts_are_not_amplified() {
        let layout = Position::FRONT_CENTER | Position::LFE1 | Position::LFE2;
        let out = stereo(&[1.0, 1.0, 1.0], Channels::Positioned(layout));
        assert_eq!(out, [FRAC_1_SQRT_2; 2]);
    }
}
