//! The part of the engine that runs in the audio callback, and the state it
//! shares with the control side.
//!
//! The callback takes no locks, does not log and does not allocate or free,
//! with one exception: `arc-swap` allocates a small record the first time a
//! thread reads through it. That happens in the first callback of a new audio
//! thread. The engine starts paused, so that callback is normally silent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use arc_swap::ArcSwap;
use mg_core::{AudioBuffer, StemId};

use crate::{CHANNELS, RAMP_FRAMES};

type Frame = [f32; CHANNELS as usize];

/// Bits of a packed word that hold a frame number: 288 days at 44.1 kHz.
const FRAME_BITS: u32 = 40;
const FRAME_MASK: u64 = (1 << FRAME_BITS) - 1;
const PLAYING: u64 = 1 << FRAME_BITS;
const SEEK_SHIFT: u32 = FRAME_BITS + 1;

/// The transport state asked for, packed into one word so that the callback
/// never sees half a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Command {
    /// Counts seeks; `frame` is only acted on when this changes.
    pub(crate) seek: u64,
    pub(crate) playing: bool,
    pub(crate) frame: u64,
}

impl Command {
    pub(crate) fn unpack(word: u64) -> Self {
        Self {
            seek: word >> SEEK_SHIFT,
            playing: word & PLAYING != 0,
            frame: word & FRAME_MASK,
        }
    }

    fn pack(self) -> u64 {
        let playing = if self.playing { PLAYING } else { 0 };
        // The seek counter wraps by losing its top bits in the shift.
        (self.seek << SEEK_SHIFT) + playing + self.frame.min(FRAME_MASK)
    }
}

/// One track as seen by both sides.
pub(crate) struct Slot {
    pub(crate) id: StemId,
    pub(crate) original: Arc<AudioBuffer>,
    /// What plays now: the original or a replacement.
    ///
    /// The control side must keep its own reference to everything it puts here
    /// until the callback has let go, or the callback could be the one to free
    /// it.
    pub(crate) current: ArcSwap<AudioBuffer>,
    /// The gain as `f32` bits.
    pub(crate) gain: AtomicU32,
    pub(crate) muted: AtomicBool,
    pub(crate) soloed: AtomicBool,
}

impl Slot {
    pub(crate) fn new(id: StemId, audio: Arc<AudioBuffer>) -> Self {
        Self {
            id,
            current: ArcSwap::new(Arc::clone(&audio)),
            original: audio,
            gain: AtomicU32::new(1.0_f32.to_bits()),
            muted: AtomicBool::new(false),
            soloed: AtomicBool::new(false),
        }
    }
}

/// State shared between the control side and the callback.
pub(crate) struct Shared {
    pub(crate) slots: Vec<Slot>,
    mix: Option<Arc<AudioBuffer>>,
    /// Length in frames of the longest buffer.
    pub(crate) total: u64,
    /// Written by the control side; the callback only clears "playing" when it
    /// reaches the end.
    command: AtomicU64,
    /// Written by the callback: the frame being heard, with the number of the
    /// seek it belongs to.
    clock: AtomicU64,
}

impl Shared {
    pub(crate) fn new(mix: Option<Arc<AudioBuffer>>, slots: Vec<Slot>) -> Self {
        let buffers = slots.iter().map(|slot| &slot.original).chain(&mix);
        let total = buffers.map(|audio| audio.frames()).max().unwrap_or(0) as u64;
        Self {
            slots,
            mix,
            total,
            command: AtomicU64::new(0),
            clock: AtomicU64::new(0),
        }
    }

    pub(crate) fn command(&self) -> Command {
        Command::unpack(self.command.load(Ordering::Acquire))
    }

    /// Changes the requested transport state. Never blocks the callback.
    pub(crate) fn update(&self, change: impl Fn(Command) -> Command) {
        let mut word = self.command.load(Ordering::Acquire);
        while let Err(current) = self.command.compare_exchange_weak(
            word,
            change(Command::unpack(word)).pack(),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            word = current;
        }
    }

    /// The frame being heard. A seek counts at once, before the callback has
    /// seen it.
    pub(crate) fn heard(&self) -> u64 {
        let command = self.command();
        let clock = Command::unpack(self.clock.load(Ordering::Acquire));
        if clock.seek == command.seek {
            clock.frame
        } else {
            command.frame
        }
    }

    /// Copies what should be playing now into `voice`, without allocating.
    fn read_voice(&self, voice: &mut Voice) {
        let any_solo = self.slots.iter().any(|s| s.soloed.load(Ordering::Relaxed));
        let mut untouched = true;
        for (slot, source) in self.slots.iter().zip(&mut voice.sources) {
            let current = slot.current.load();
            if !Arc::ptr_eq(&current, &source.audio) {
                source.audio = Arc::clone(&current);
            }
            let gain = f32::from_bits(slot.gain.load(Ordering::Relaxed));
            let muted = slot.muted.load(Ordering::Relaxed);
            let audible = if any_solo {
                slot.soloed.load(Ordering::Relaxed)
            } else {
                !muted
            };
            source.gain = if audible { gain } else { 0.0 };
            untouched &= !muted && gain == 1.0 && Arc::ptr_eq(&source.audio, &slot.original);
        }
        voice.use_mix = self.mix.is_some() && untouched && !any_solo;
    }

    /// The mixed frame at `frame`, faded out over the last ramp before the end
    /// and silent after it.
    fn sample(&self, voice: &Voice, frame: u64) -> Frame {
        let left = self.total.saturating_sub(frame);
        if left == 0 {
            return Frame::default();
        }
        let gain = ramp(left);
        let sum = match &self.mix {
            Some(mix) if voice.use_mix => stereo(mix, frame),
            _ => voice
                .sources
                .iter()
                .filter(|source| source.gain != 0.0)
                .fold(Frame::default(), |sum, source| {
                    add(sum, stereo(&source.audio, frame), source.gain)
                }),
        };
        sum.map(|x| x * gain)
    }
}

/// Which buffers are heard, and how loud.
#[derive(Clone)]
struct Voice {
    use_mix: bool,
    sources: Vec<Source>,
}

#[derive(Clone)]
struct Source {
    audio: Arc<AudioBuffer>,
    gain: f32,
}

impl Voice {
    fn sounds_like(&self, other: &Self) -> bool {
        self.use_mix == other.use_mix
            && self
                .sources
                .iter()
                .zip(&other.sources)
                .all(|(a, b)| a.gain == b.gain && Arc::ptr_eq(&a.audio, &b.audio))
    }
}

/// Renders the output. Owned by the audio callback.
///
/// Every change that could click is a crossfade: the old sound fades out while
/// the new one fades in. The fade-out is rendered into `tail` at the moment of
/// the change, so any number of changes can overlap and the playhead moves
/// exactly when asked.
pub(crate) struct Renderer {
    shared: Arc<Shared>,
    voice: Voice,
    /// Scratch for the voice being asked for.
    next: Voice,
    seek: u64,
    playing: bool,
    frame: u64,
    /// Frames of fade-in done so far.
    fade: u64,
    /// Ring of the fade-outs still to be heard, starting at `tail_at`.
    tail: [Frame; RAMP_FRAMES],
    tail_at: usize,
    heard: u64,
    /// Frames rendered since the last one that moved the playhead.
    idle: u64,
}

impl Renderer {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        let voice = Voice {
            use_mix: false,
            sources: shared
                .slots
                .iter()
                .map(|slot| Source {
                    audio: Arc::clone(&slot.original),
                    gain: 0.0,
                })
                .collect(),
        };
        Self {
            shared,
            next: voice.clone(),
            voice,
            seek: 0,
            playing: false,
            frame: 0,
            fade: 0,
            tail: [Frame::default(); RAMP_FRAMES],
            tail_at: 0,
            heard: 0,
            idle: 0,
        }
    }

    /// Fills `out` with interleaved stereo. `latency` is how many frames, up to
    /// the end of `out`, have not been heard yet.
    pub(crate) fn render(&mut self, out: &mut [f32], latency: u64) {
        let command = self.shared.command();
        self.follow(command);

        for out in out.chunks_exact_mut(usize::from(CHANNELS)) {
            let tail = std::mem::take(&mut self.tail[self.tail_at]);
            self.tail_at = (self.tail_at + 1) % RAMP_FRAMES;
            let mut frame = tail;
            if self.playing && self.frame < self.shared.total {
                let live = self.shared.sample(&self.voice, self.frame);
                frame = add(tail, live, ramp(self.fade));
                self.frame += 1;
                self.fade += 1;
                self.idle = 0;
            } else {
                self.idle += 1;
            }
            out.copy_from_slice(&frame);
        }

        if self.playing && self.frame >= self.shared.total {
            self.playing = false;
            let paused = Command {
                playing: false,
                ..command
            };
            // Fails if the user did something meanwhile; that then wins.
            let _ = self.shared.command.compare_exchange(
                command.pack(),
                paused.pack(),
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
        }

        // What was rendered before a pause is still draining from the device,
        // so the clock runs on until all of it has been heard. It never runs
        // backwards, even when the reported latency jumps.
        let unheard = latency.saturating_sub(self.idle);
        self.heard = self.heard.max(self.frame.saturating_sub(unheard));
        let clock = Command {
            seek: self.seek,
            playing: false,
            frame: self.heard,
        };
        self.shared.clock.store(clock.pack(), Ordering::Release);
    }

    /// Adopts the requested state, starting a crossfade if anything changed.
    fn follow(&mut self, command: Command) {
        self.shared.read_voice(&mut self.next);
        let seeking = command.seek != self.seek;
        if !seeking && command.playing == self.playing && self.next.sounds_like(&self.voice) {
            return;
        }
        if self.playing {
            self.fade_out();
        }
        self.fade = 0;
        std::mem::swap(&mut self.voice, &mut self.next);
        self.playing = command.playing;
        if seeking {
            self.seek = command.seek;
            self.frame = command.frame;
            self.heard = command.frame;
        }
    }

    /// Adds the next frames of the current sound to the tail, fading to zero.
    fn fade_out(&mut self) {
        let start = ramp(self.fade);
        for i in 0..RAMP_FRAMES {
            let frame = self.shared.sample(&self.voice, self.frame + i as u64);
            let gain = start * (1.0 - ramp(i as u64));
            let slot = &mut self.tail[(self.tail_at + i) % RAMP_FRAMES];
            *slot = add(*slot, frame, gain);
        }
    }
}

/// Gain after `frames` frames of a fade-in.
fn ramp(frames: u64) -> f32 {
    (frames as f32 / RAMP_FRAMES as f32).min(1.0)
}

fn add(sum: Frame, frame: Frame, gain: f32) -> Frame {
    [sum[0] + frame[0] * gain, sum[1] + frame[1] * gain]
}

/// One frame of a buffer as stereo, silent past its end. Mono goes to both
/// sides; channels after the second are ignored.
fn stereo(audio: &AudioBuffer, frame: u64) -> Frame {
    let channels = usize::from(audio.channels);
    if frame >= audio.frames() as u64 {
        return Frame::default();
    }
    let at = frame as usize * channels;
    let left = audio.samples[at];
    let right = if channels > 1 {
        audio.samples[at + 1]
    } else {
        left
    };
    [left, right]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_survive_packing() {
        for seek in [0, 1, (1 << 23) - 1] {
            for playing in [false, true] {
                for frame in [0, 1, 132_300, FRAME_MASK] {
                    let command = Command {
                        seek,
                        playing,
                        frame,
                    };
                    assert_eq!(Command::unpack(command.pack()), command);
                }
            }
        }
    }

    #[test]
    fn packing_wraps_the_seek_counter_and_limits_the_frame() {
        let command = Command {
            seek: 1 << 23,
            playing: false,
            frame: u64::MAX,
        };
        let packed = Command::unpack(command.pack());
        assert_eq!((packed.seek, packed.frame), (0, FRAME_MASK));
        assert!(!packed.playing);
    }

    fn renderer(frames: usize) -> (Arc<Shared>, Renderer) {
        let audio = Arc::new(AudioBuffer::new(44_100, 1, vec![0.5; frames]));
        let shared = Arc::new(Shared::new(None, vec![Slot::new(StemId::Mix, audio)]));
        let renderer = Renderer::new(Arc::clone(&shared));
        (shared, renderer)
    }

    fn set_playing(shared: &Shared, playing: bool) {
        shared.update(|command| Command { playing, ..command });
    }

    #[test]
    fn the_clock_trails_by_the_latency_and_catches_up_when_paused() {
        let (shared, mut renderer) = renderer(10_000);
        let mut out = [0.0; 2_000]; // 1000 frames
        set_playing(&shared, true);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 0);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 500);

        set_playing(&shared, false);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 1_500);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 2_000);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 2_000);

        // Playing on starts to trail again, without stepping back.
        set_playing(&shared, true);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 2_000);
        renderer.render(&mut out, 1_500);
        assert_eq!(shared.heard(), 2_500);
    }

    #[test]
    fn the_playhead_stops_exactly_at_the_end() {
        let (shared, mut renderer) = renderer(1_500);
        let mut out = [0.0; 2_000];
        set_playing(&shared, true);
        renderer.render(&mut out, 0);
        renderer.render(&mut out, 0);
        assert_eq!(shared.heard(), 1_500);
        assert!(!shared.command().playing);
    }

    #[test]
    fn a_latency_jump_does_not_turn_the_clock_back() {
        let (shared, mut renderer) = renderer(10_000);
        let mut out = [0.0; 2_000];
        set_playing(&shared, true);
        renderer.render(&mut out, 100);
        assert_eq!(shared.heard(), 900);
        renderer.render(&mut out, 1_800);
        assert_eq!(shared.heard(), 900);
        renderer.render(&mut out, 1_800);
        assert_eq!(shared.heard(), 1_200);
    }

    #[test]
    fn the_clock_holds_at_a_seek_target_until_it_is_heard() {
        let (shared, mut renderer) = renderer(10_000);
        let mut out = [0.0; 2_000];
        set_playing(&shared, true);
        renderer.render(&mut out, 300);
        shared.update(|command| Command {
            seek: command.seek + 1,
            frame: 5_000,
            ..command
        });
        assert_eq!(shared.heard(), 5_000);
        renderer.render(&mut out, 1_200);
        assert_eq!(shared.heard(), 5_000);
        renderer.render(&mut out, 1_200);
        assert_eq!(shared.heard(), 5_800);
    }
}
