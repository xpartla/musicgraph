//! The mixer, transport and clock.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use mg_core::{AudioBuffer, SAMPLE_RATE, Seconds, StemId};

use crate::PlaybackError;
use crate::backend::Backend;
use crate::mixer::{Command, Renderer, Shared, Slot};

/// Highest gain a track can have (+24 dB), so that the output stays finite.
pub const MAX_GAIN: f32 = 16.0;

/// One lane of audio to play.
#[derive(Debug, Clone)]
pub struct Track {
    /// Names the track in all later calls. Each id may be used once.
    pub id: StemId,
    /// The audio at 44.1 kHz. Mono plays on both sides.
    pub audio: Arc<AudioBuffer>,
}

/// Plays several tracks in sync.
///
/// Playing, pausing, seeking and every change of the mix take effect at the
/// next block the backend asks for, with a crossfade of [`RAMP_FRAMES`](crate::RAMP_FRAMES). The
/// sound also fades in when playback starts and out just before the end,
/// because a loaded range may begin and stop in the middle of a song.
///
/// Calls that name a track the engine does not have are ignored, except where
/// they return an error.
pub struct Engine {
    // First, so that the callback stops before the buffers are freed.
    backend: Mutex<Box<dyn Backend>>,
    shared: Arc<Shared>,
    offset_ms: AtomicI32,
    /// Holds each replacement buffer until the callback has let go of it, so
    /// that memory is never freed in the callback.
    replacements: Mutex<Vec<Arc<AudioBuffer>>>,
}

impl Engine {
    /// Opens the backend, paused at the start.
    ///
    /// `mix` is the original recording. It is played instead of the sum of the
    /// tracks for as long as nothing is muted, soloed or replaced and every gain
    /// is 1.
    ///
    /// # Errors
    ///
    /// Returns an error if the output cannot be opened, in which case the caller
    /// can try again with a [`NullBackend`](crate::NullBackend); if a buffer is
    /// not at 44.1 kHz; or if two tracks have the same id.
    pub fn new(
        backend: impl Backend + 'static,
        mix: Option<Arc<AudioBuffer>>,
        tracks: Vec<Track>,
    ) -> Result<Self, PlaybackError> {
        let mut backend: Box<dyn Backend> = Box::new(backend);
        if let Some(mix) = &mix {
            check_rate(mix)?;
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(tracks.len());
        for Track { id, audio } in tracks {
            check_rate(&audio)?;
            if slots.iter().any(|slot| slot.id == id) {
                return Err(PlaybackError::DuplicateTrack(id));
            }
            slots.push(Slot::new(id, audio));
        }
        let shared = Arc::new(Shared::new(mix, slots));
        backend.start(&|| {
            let mut renderer = Renderer::new(Arc::clone(&shared));
            Box::new(move |out, latency| renderer.render(out, latency))
        })?;
        Ok(Self {
            backend: Mutex::new(backend),
            shared,
            offset_ms: AtomicI32::new(0),
            replacements: Mutex::new(Vec::new()),
        })
    }

    /// Starts or resumes. At the end of the audio this pauses again at once;
    /// seek first to play from somewhere else.
    pub fn play(&self) {
        self.set_playing(true);
    }

    /// Stops, keeping the position.
    pub fn pause(&self) {
        self.set_playing(false);
    }

    fn set_playing(&self, playing: bool) {
        self.shared.update(|command| Command { playing, ..command });
    }

    /// Whether the transport is running. Turns false by itself at the end.
    pub fn is_playing(&self) -> bool {
        self.shared.command().playing
    }

    /// Moves to the frame nearest to `t`, limited to the length of the audio.
    /// Works the same while playing and while paused.
    pub fn seek(&self, t: Seconds) {
        // Float-to-integer casts saturate, and turn NaN into zero.
        let frame = ((t * f64::from(SAMPLE_RATE)).round() as u64).min(self.shared.total);
        self.shared.update(|command| Command {
            seek: command.seek + 1,
            frame,
            ..command
        });
    }

    /// Length of the longest buffer given to [`Engine::new`].
    pub fn duration(&self) -> Seconds {
        self.shared.total as f64 / f64::from(SAMPLE_RATE)
    }

    /// The time being heard: frames rendered, less the device latency and the
    /// user's offset, limited to the length of the audio.
    pub fn position(&self) -> Seconds {
        let heard = self.shared.heard() as f64 / f64::from(SAMPLE_RATE);
        let offset = f64::from(self.offset_ms.load(Ordering::Relaxed)) / 1_000.0;
        (heard - offset).clamp(0.0, self.duration())
    }

    /// Corrects for latency the device does not report. A positive offset makes
    /// [`Engine::position`] smaller. It does not change what is played.
    pub fn set_offset_ms(&self, offset_ms: i32) {
        self.offset_ms.store(offset_ms, Ordering::Relaxed);
    }

    /// Silences a track, unless it is soloed.
    pub fn set_mute(&self, track: StemId, muted: bool) {
        if let Some(slot) = self.slot(track) {
            slot.muted.store(muted, Ordering::Relaxed);
        }
    }

    /// Solos a track. While any track is soloed, only soloed tracks are heard,
    /// muted or not.
    pub fn set_solo(&self, track: StemId, soloed: bool) {
        if let Some(slot) = self.slot(track) {
            slot.soloed.store(soloed, Ordering::Relaxed);
        }
    }

    /// Sets a track's linear gain, limited to 0 to [`MAX_GAIN`]. NaN is ignored.
    pub fn set_gain(&self, track: StemId, gain: f32) {
        if let Some(slot) = self.slot(track)
            && !gain.is_nan()
        {
            let gain = gain.clamp(0.0, MAX_GAIN);
            slot.gain.store(gain.to_bits(), Ordering::Relaxed);
        }
    }

    /// Whether [`Engine::set_mute`] is on for a track.
    pub fn is_muted(&self, track: StemId) -> bool {
        self.slot(track)
            .is_some_and(|slot| slot.muted.load(Ordering::Relaxed))
    }

    /// Whether [`Engine::set_solo`] is on for a track.
    pub fn is_soloed(&self, track: StemId) -> bool {
        self.slot(track)
            .is_some_and(|slot| slot.soloed.load(Ordering::Relaxed))
    }

    /// Plays `audio` in place of a track's own buffer, from the same position.
    /// Safe while playing. The duration does not change: a shorter buffer ends in
    /// silence and a longer one is cut off.
    ///
    /// A replaced buffer is freed by a later call to this or to
    /// [`Engine::restore_audio`], once the audio callback no longer uses it.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such track or the audio is not at
    /// 44.1 kHz.
    pub fn replace_audio(
        &self,
        track: StemId,
        audio: Arc<AudioBuffer>,
    ) -> Result<(), PlaybackError> {
        check_rate(&audio)?;
        let slot = self.slot(track).ok_or(PlaybackError::UnknownTrack(track))?;
        self.swap(slot, audio);
        Ok(())
    }

    /// Goes back to the buffer the track was created with.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such track.
    pub fn restore_audio(&self, track: StemId) -> Result<(), PlaybackError> {
        let slot = self.slot(track).ok_or(PlaybackError::UnknownTrack(track))?;
        self.swap(slot, Arc::clone(&slot.original));
        Ok(())
    }

    /// Returns why the output device stopped, once, if it did. The clock stands
    /// still from then on; to carry on, build a new engine on another backend
    /// and seek to the last position.
    pub fn take_error(&self) -> Option<PlaybackError> {
        self.backend
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take_error()
    }

    fn slot(&self, id: StemId) -> Option<&Slot> {
        self.shared.slots.iter().find(|slot| slot.id == id)
    }

    fn swap(&self, slot: &Slot, audio: Arc<AudioBuffer>) {
        let mut held = self
            .replacements
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Once each: two entries for one buffer would keep each other alive.
        if !held.iter().any(|other| Arc::ptr_eq(other, &audio)) {
            held.push(Arc::clone(&audio));
        }
        slot.current.store(audio);
        // A count of one means only this list has it, so nobody can take a new
        // reference while it is dropped.
        held.retain(|audio| Arc::strong_count(audio) > 1);
    }
}

fn check_rate(audio: &AudioBuffer) -> Result<(), PlaybackError> {
    if audio.sample_rate == SAMPLE_RATE {
        Ok(())
    } else {
        Err(PlaybackError::SampleRate(audio.sample_rate))
    }
}
