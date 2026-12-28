/// Converts a frequency to a fractional MIDI note number (A4 = 440 Hz = 69).
///
/// Returns NaN for zero, negative or NaN input, so an unvoiced pitch frame
/// becomes a gap rather than a very low note.
pub fn hz_to_midi(hz: f32) -> f32 {
    if hz > 0.0 {
        (69.0 + 12.0 * (f64::from(hz) / 440.0).log2()) as f32
    } else {
        f32::NAN
    }
}

/// Converts a fractional MIDI note number to a frequency in Hz.
pub fn midi_to_hz(midi: f32) -> f32 {
    (440.0 * ((f64::from(midi) - 69.0) / 12.0).exp2()) as f32
}

/// Names a MIDI note in scientific pitch notation, sharps only: 40 is `E2`.
pub fn midi_to_name(midi: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let class = NAMES[midi.rem_euclid(12) as usize];
    let octave = midi.div_euclid(12) - 1;
    format!("{class}{octave}")
}

/// Interval from one frequency to another in cents, positive when `to_hz` is
/// higher. Returns NaN unless both frequencies are positive.
pub fn cents_between(from_hz: f32, to_hz: f32) -> f32 {
    if from_hz > 0.0 && to_hz > 0.0 {
        (1200.0 * (f64::from(to_hz) / f64::from(from_hz)).log2()) as f32
    } else {
        f32::NAN
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn known_notes() {
        assert_eq!(hz_to_midi(440.0), 69.0);
        assert_eq!(hz_to_midi(880.0), 81.0);
        assert_eq!(midi_to_hz(69.0), 440.0);
        assert!((midi_to_hz(28.0) - 41.203).abs() < 0.001);
    }

    #[test]
    fn note_names() {
        for (midi, name) in [
            (40, "E2"),
            (60, "C4"),
            (69, "A4"),
            (61, "C#4"),
            (0, "C-1"),
            (-1, "B-2"),
        ] {
            assert_eq!(midi_to_name(midi), name);
        }
    }

    #[test]
    fn cents_are_signed_from_first_to_second() {
        assert_eq!(cents_between(220.0, 440.0), 1200.0);
        assert_eq!(cents_between(440.0, 220.0), -1200.0);
        assert!((cents_between(440.0, 466.1638) - 100.0).abs() < 0.01);
    }

    #[test]
    fn unvoiced_input_gives_nan() {
        for bad in [0.0, -1.0, f32::NAN] {
            assert!(hz_to_midi(bad).is_nan());
            assert!(cents_between(bad, 440.0).is_nan());
            assert!(cents_between(440.0, bad).is_nan());
        }
    }

    proptest! {
        #[test]
        fn midi_and_hz_are_inverses_over_the_audible_range(hz in 20.0f32..20_000.0) {
            let midi = hz_to_midi(hz);
            prop_assert!(cents_between(hz, midi_to_hz(midi)).abs() < 0.01);
            prop_assert!((hz_to_midi(midi_to_hz(midi)) - midi).abs() < 1e-4);
        }
    }
}
