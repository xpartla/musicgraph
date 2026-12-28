# Step 03 — Playback engine

Status: todo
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

(fill in)
