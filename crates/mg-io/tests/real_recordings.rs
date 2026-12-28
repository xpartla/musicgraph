//! What must be true of any real recording. Run by `scripts/test-real.sh`.
#![allow(clippy::unwrap_used)]

use mg_core::SAMPLE_RATE;
use mg_core::testing::real_recordings;
use mg_io::decode::load;

#[test]
#[ignore = "needs MUSICGRAPH_ASSETS"]
fn real_recordings_decode_to_plausible_audio() {
    let recordings = real_recordings();
    assert!(!recordings.is_empty());
    for path in recordings {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let audio = load(&path, None).unwrap();
        assert_eq!((audio.sample_rate, audio.channels), (SAMPLE_RATE, 2));
        let seconds = audio.duration();
        assert!((10.0..7_200.0).contains(&seconds), "{name}: {seconds} s");
        // Compressed music runs at 32 to 1500 kbit/s.
        let bits = std::fs::metadata(&path).unwrap().len() as f64 * 8.0;
        let bit_rate = bits / seconds;
        assert!(
            (32e3..1.5e6).contains(&bit_rate),
            "{name}: {bit_rate} bit/s"
        );
        assert!(audio.samples.iter().all(|s| s.is_finite()), "{name}");
        let peak = audio.samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
        assert!((0.1..2.0).contains(&peak), "{name}: peak {peak}");
        let energy: f64 = audio.samples.iter().map(|&s| f64::from(s).powi(2)).sum();
        let rms_db = 10.0 * (energy / audio.samples.len() as f64).log10();
        assert!((-50.0..0.0).contains(&rms_db), "{name}: {rms_db} dB");
        println!("{name}: {seconds:.2} s, peak {peak:.3}, {rms_db:.1} dB");

        assert_eq!(load(&path, None).unwrap(), audio, "{name}: decoded twice");

        for from in [0.0, 1.0, seconds / 2.0, seconds - 5.0] {
            let part = load(&path, Some((from, from + 2.5))).unwrap();
            let expected = audio.slice(from, from + 2.5);
            assert_eq!(part.frames(), expected.frames(), "{name} from {from}");
            for (a, b) in part.samples.iter().zip(&expected.samples) {
                assert!((a - b).abs() < 1e-4, "{name} from {from}: {a} and {b}");
            }
        }
    }
}
