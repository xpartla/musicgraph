//! The displayed position: the audio clock, smoothed (step 14).

use std::time::Instant;

use mg_core::{SAMPLE_RATE, Seconds};

/// Length of the blocks in which a sound device asks for audio, and so the
/// distance between two readings of its clock (46 ms).
pub(crate) const BLOCK: Seconds = 2_048.0 / SAMPLE_RATE as f64;

/// Time in which an error against the clock shrinks to about a third.
const PULL: Seconds = 0.5;

/// Largest part of its speed by which the display runs fast or slow to catch up.
const MAX_PULL: f64 = 0.4;

/// Speed at which the display follows a clock that runs on after a pause.
const CATCH_UP: f64 = 1.5;

/// A paused clock that has not moved for this long will not move again. Longer
/// than one frame, so that a block between two frames is not taken for the end.
const SETTLED: Seconds = 0.04;

/// Turns the readings of a clock that moves in blocks into even movement.
///
/// While playing, the shown position never runs backwards and is never more than
/// one [`BLOCK`] from the clock. A clock that runs backwards without a
/// [`jump`](Self::jump), because its offset was changed, is followed at once.
#[derive(Debug)]
pub(crate) struct Clock {
    shown: Seconds,
    /// The last reading, and when it was first seen.
    reading: Seconds,
    read_at: Instant,
    ticked_at: Instant,
    playing: bool,
    /// The clock has moved since the start or the last jump. Until then sound is
    /// on its way to the device, and nothing is heard yet.
    moving: bool,
}

impl Clock {
    /// A clock that stands at `position`.
    pub(crate) fn new(position: Seconds, now: Instant) -> Self {
        Self {
            shown: position,
            reading: position,
            read_at: now,
            ticked_at: now,
            playing: false,
            moving: false,
        }
    }

    /// The position to show.
    pub(crate) fn position(&self) -> Seconds {
        self.shown
    }

    /// Shows the target of a seek at once.
    pub(crate) fn jump(&mut self, position: Seconds) {
        self.shown = position;
        self.reading = position;
        self.moving = false;
    }

    /// Takes a reading of the audio clock. Call once per frame.
    pub(crate) fn tick(&mut self, now: Instant, reading: Seconds, playing: bool) {
        let passed = now.saturating_duration_since(self.ticked_at).as_secs_f64();
        self.ticked_at = now;
        if playing && !self.playing {
            self.moving = false;
        }
        self.playing = playing;
        if reading < self.reading {
            self.jump(reading);
        }
        let moved = reading > self.reading;
        if moved {
            self.reading = reading;
            self.read_at = now;
        }
        let since = now.saturating_duration_since(self.read_at).as_secs_f64();

        if !playing {
            if since >= SETTLED {
                self.shown = reading;
            } else if self.shown < reading {
                self.shown = (self.shown + passed * CATCH_UP).min(reading);
            }
        } else if self.moving {
            let error = reading + since - self.shown;
            let pull = (error / PULL).clamp(-MAX_PULL, MAX_PULL);
            self.shown += passed * (1.0 + pull);
        } else if moved {
            self.moving = true;
            self.shown = self.shown.max(reading);
        }
        self.shown = self.shown.clamp(reading - BLOCK, reading + BLOCK);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use proptest::prelude::*;

    use super::*;

    const FRAME: Seconds = 1.0 / 30.0;

    fn after(start: Instant, seconds: Seconds) -> Instant {
        start + Duration::from_secs_f64(seconds)
    }

    /// Reading of a device at `t`, whose first block ends at `phase` and whose
    /// clock runs at `speed`.
    fn blocks(t: Seconds, phase: Seconds, speed: f64) -> Seconds {
        ((t - phase) * speed / BLOCK + 1.0).floor().max(0.0) * BLOCK
    }

    #[test]
    fn a_minute_of_blocks_becomes_even_movement() {
        for speed in [0.999, 1.0, 1.001] {
            for phase in (1..20).map(|i| f64::from(i) * BLOCK / 20.0) {
                let start = Instant::now();
                let mut clock = Clock::new(0.0, start);
                let mut last = 0.0;
                for frame in 0..1_800 {
                    let t = f64::from(frame) * FRAME;
                    let reading = blocks(t, phase, speed);
                    clock.tick(after(start, t), reading, true);
                    let shown = clock.position();
                    if reading >= 2.0 * BLOCK {
                        let step = (shown - last) / FRAME;
                        assert!((0.5..=1.5).contains(&step), "{step} at {t}, {phase}");
                    }
                    assert!(shown >= last);
                    assert!((shown - reading).abs() <= BLOCK + 1e-9, "{shown} {reading}");
                    last = shown;
                }
                // On average it is where the sound is, and not a block behind.
                let heard = (1_799.0 * FRAME - phase) * speed + BLOCK;
                assert!((last - heard).abs() < 0.03, "{last} {heard}");
            }
        }
    }

    #[test]
    fn after_a_pause_it_settles_on_the_clock_and_stands_still() {
        for phase in (1..20).map(|i| f64::from(i) * BLOCK / 20.0) {
            // Paused after two seconds; what was sent before is heard for another
            // 110 ms, and the last block is not a whole one.
            let end = blocks(2.0, phase, 1.0) + 0.11;
            let ended = phase + (end / BLOCK - 1.0).ceil() * BLOCK;
            let start = Instant::now();
            let mut clock = Clock::new(0.0, start);
            let mut last = 0.0;
            for frame in 0..90 {
                let t = f64::from(frame) * FRAME;
                let reading = blocks(t, phase, 1.0).min(end);
                clock.tick(after(start, t), reading, t < 2.0);
                let shown = clock.position();
                // It never overtakes the clock by running on.
                assert!(shown <= f64::max(last, reading) || t < 2.0);
                if t >= ended + 0.1 {
                    assert_eq!(shown, end, "{t}, {phase}");
                }
                last = shown;
            }
            assert_eq!(last, end);
        }
    }

    #[test]
    fn it_waits_until_the_clock_first_moves() {
        let start = Instant::now();
        let mut clock = Clock::new(3.0, start);
        for frame in 0..10 {
            clock.tick(after(start, f64::from(frame) * FRAME), 3.0, true);
            assert_eq!(clock.position(), 3.0);
        }
        clock.tick(after(start, 10.0 * FRAME), 3.01, true);
        assert_eq!(clock.position(), 3.01);
        clock.tick(after(start, 11.0 * FRAME), 3.01, true);
        assert!((clock.position() - 3.01 - FRAME).abs() < 0.1 * FRAME);

        // The same after a seek, in both directions, and the target shows at once.
        for (i, target) in [9.0, 1.0].into_iter().enumerate() {
            let t = 1.0 + i as f64;
            clock.jump(target);
            assert_eq!(clock.position(), target);
            clock.tick(after(start, t), target, true);
            clock.tick(after(start, t + FRAME), target, true);
            assert_eq!(clock.position(), target);
            clock.tick(after(start, t + 2.0 * FRAME), target + 0.02, true);
            assert_eq!(clock.position(), target + 0.02);
        }
    }

    #[test]
    fn it_waits_again_after_each_start() {
        let start = Instant::now();
        let mut clock = Clock::new(0.0, start);
        clock.tick(after(start, 0.1), 0.04, true);
        clock.tick(after(start, 1.0), 0.04, false);
        for t in [2.0, 2.02] {
            clock.tick(after(start, t), 0.04, true);
            assert_eq!(clock.position(), 0.04);
        }
    }

    #[test]
    fn a_clock_that_goes_back_is_followed() {
        let start = Instant::now();
        let mut clock = Clock::new(0.0, start);
        clock.tick(after(start, 0.1), 5.0, true);
        clock.tick(after(start, 0.2), 4.99, true);
        assert_eq!(clock.position(), 4.99);
    }

    #[test]
    fn a_clock_that_stops_holds_the_display() {
        let start = Instant::now();
        let mut clock = Clock::new(0.0, start);
        for frame in 1..90 {
            clock.tick(after(start, f64::from(frame) * FRAME), 1.0, true);
        }
        assert_eq!(clock.position(), 1.0 + BLOCK);
    }

    proptest! {
        #[test]
        fn never_backwards_and_never_far_from_the_clock(
            steps in prop::collection::vec((0.0f64..0.3, 0.0f64..0.3, 0u8..8), 1..80),
        ) {
            let start = Instant::now();
            let mut clock = Clock::new(0.0, start);
            let (mut t, mut reading, mut last) = (0.0, 0.0, 0.0);
            for (passed, moved, kind) in steps {
                t += passed;
                // Often the clock has not moved, and now and then it is paused.
                if kind >= 3 {
                    reading += moved;
                }
                let playing = kind != 7;
                clock.tick(after(start, t), reading, playing);
                let shown = clock.position();
                prop_assert!(shown >= last || !playing, "{} after {}", shown, last);
                prop_assert!((shown - reading).abs() <= BLOCK + 1e-9);
                last = shown;
            }
        }
    }
}
