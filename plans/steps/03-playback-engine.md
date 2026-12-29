# Step 03 — Playback engine

Status: done
Wave: 1 · Depends on: 01, 23 · Parallel with: 02, 04, 06, 07, 22
Owns: `crates/mg-playback/`

## Goal

A mixer that plays several stems in sync, with mute, solo, seek and a
trustworthy clock. The clock is the spine of the whole app.

## Tasks

1. `Backend` trait with two implementations:
   - `CpalBackend`: real output device.
   - `NullBackend`: no device; the test or app pulls audio by calling
     `advance(frames)`. Used for tests and `--no-audio`. It can optionally
     capture everything it renders (`with_capture()`, `take_captured() ->
     AudioBuffer`); the app's `--record-output` flag is built on this.
2. `Engine::new(backend, mix: Option<Arc<AudioBuffer>>, tracks: Vec<Track>)`
   where `Track { id: StemId, audio: Arc<AudioBuffer> }`.
3. Transport: `play()`, `pause()`, `seek(Seconds)`, `is_playing()`,
   `duration()`. Reaching the end pauses at the end.
4. Mixing: `set_mute(track, bool)`, `set_solo(track, bool)`, `set_gain(track, f32)`.
   Solo overrides mute. When nothing is muted, soloed or replaced and a `mix`
   buffer exists, play `mix` instead of the sum of tracks.
5. `replace_audio(track, Arc<AudioBuffer>)` and `restore_audio(track)`: atomic
   swap of a track's buffer, safe while playing. Step 15 uses this.
6. Clock: `position() -> Seconds` = frames rendered ÷ rate − device latency −
   user offset, clamped to the range. `set_offset_ms(i32)`.
7. Real-time safety in the callback: no locks, no allocation, no logging.
   Use atomics and `arc-swap`. Apply a 5 ms gain ramp on mute, solo, seek and
   pause to avoid clicks.
8. Device errors (no device, stream failure) are returned, not panicked; the
   app must be able to fall back to `NullBackend`.

## Acceptance

All with `NullBackend`:

- After `advance(44_100)` while playing, `position()` is 1.0 s (offset zero).
- Paused: `advance` does not move the position.
- `seek(3.0)` then `advance(n)` renders samples starting at frame 132 300.
- Two tracks, one muted: output equals the other track sample for sample
  (outside the ramp).
- Solo on track A with B and C unmuted: output equals A.
- With nothing muted and a `mix` buffer present, output equals `mix`.
- `replace_audio` during playback: output switches to the new buffer with no
  discontinuity larger than the ramp allows, and no panic.
- Positive offset makes `position()` smaller by that amount.
- With capture on, `take_captured()` returns exactly the frames rendered, in
  order, including across a seek and a mute.
- Nothing in the default test run opens a sound device (CI has none).
- For the milestone review (does not block merging): `cargo run -p mg-playback --example beep` plays a 1 s tone
  on the real device (for the human to run).

## Notes

- On WSL2 the sound server is PulseAudio over WSLg. Check whether the current
  `cpal` has a native PulseAudio host; prefer it if so. Otherwise ALSA with the
  Pulse plugin is needed (PLAN.md section 11). Record what works in "Decisions".
- Device latency: use what the backend reports; if it reports nothing, use 0
  and rely on the user offset.

## Decisions

**Using it** (steps 08, 14, 18, 19)

- `NullBackend` is a handle: keep a clone and give the other to `Engine::new`.
  `advance` and `take_captured` are called on the clone.
- `Engine::new` returns an error when no device can be opened; build another
  engine on `NullBackend` then. If the device fails later, `take_error()` says so
  once and the clock stands still. Poll it, build a new engine, seek to the last
  position.
- All methods take `&self`. Tracks are named by `StemId`; unknown ids are ignored,
  except by `replace_audio` and `restore_audio`, which return an error.
- Everything must be at 44.1 kHz; anything else is refused. Mono, such as
  resynthesised audio, plays on both sides. Output is always stereo.
- `play()` at the end pauses again at once; seek first.
- **Relative seeks with an offset.** `position()` has the user offset taken off and
  `seek` does not add it back. For "5 s forward" seek to
  `position() + offset + 5`, or every key press loses the offset.

**Behaviour the plan left open**

- Every change is a 5 ms (220 frame) crossfade between the old and the new sound,
  so a seek or a pause moves the playhead exactly at once. The sound also fades in
  on `play()` and out over the last 5 ms before the end, because a `--from/--to`
  range can start and stop mid-song. Compare samples outside those ramps.
- A gain other than 1 also switches from the original mix to the sum of tracks;
  otherwise it would have no effect. Gains are limited to 0 to 16.
- Any solo leaves the mix for the soloed tracks.
- The stream keeps running, silent, while paused. The clock runs on for one device
  latency after a pause, until what was sent has been heard, and holds at a seek
  target for as long. It never steps back except by a seek.
- `position()` moves in steps of one device block, 46 ms.

**Real-time safety**: `tests/no_alloc.rs` aborts, in debug and release builds, if
the callback allocates or frees; removing the list that keeps replaced buffers alive makes it fail. One
exception: `arc-swap` allocates once per thread, in the first callback, which is
normally silent.

**Found in review**: a replacement used more than once was never freed, because the
list held it twice. `a_replacement_used_again_and_again_is_still_freed` covers it.

**Found in review, device errors** (tests in `src/backend/tests.rs`). `take_error()`
could call a working device dead. Each attempt to open a device now has its own
error state, and a failed attempt no longer renders. An error that the device can
recover from counts only if no block follows it within a second, measured from the
error or from the start of the device, whichever is later.

**Sound on WSL2.** `cpal` 0.18 has a native PulseAudio host. Outputs are tried in
this order: ALSA's `pulse` plugin, native PulseAudio, ALSA default. No
`~/.asoundrc` is needed. (Until v0.2.0 the native host came first; see the next
paragraph.)

- The native host fails while there is no `~/.config/pulse/cookie`: the client
  sends an empty cookie and the server hangs up. That was the case on the
  development machine. The ALSA plugin works then, and its library creates the
  file.
- `tests/device.rs` (ignored; plays silence) passed on both routes. At blocks of
  1024 frames WSLg dropped out, at 2048 it did not once the machine was quiet.
- WSLg's reported latency is not steady: about 110 ms on the native route, but it
  grew by up to 0.5 s in some runs, mostly on the ALSA route. The clock follows it.
  Whether that matches what is heard needs a person.

**Fixed for v0.2.0: playback froze on WSLg, with no message.** Through the native
host the position stood still or crept (0.7 s in 20 s) in some runs, and only
fragments were heard. The server's buffer for the stream was empty, and no error was
reported. ALSA's plugin played the same file steadily each time, so it now comes
first (`every_output_is_tried_until_one_works`). Why the native client freezes is not
known. A device that asks for less than half of real time over 4 s now counts as
failed, `PlaybackError::NotResponding`, and the program says so and goes on in
silence (`a_device_that_silently_stops_asking_is_reported_once_and_closed` and the
tests after it). A device that failed for any reason is closed on a thread of its
own, since closing waits for the server
(`closing_a_device_that_failed_is_not_waited_for`).

**Outside "Owns"**: one mutation exclusion with its reason in `mutants.toml`.

**For the milestone review**: `cargo run -p mg-playback --example beep` plays a
one-second tone. It was compiled but not run.
