//! Lanes and the data they show (step 14).

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;

use mg_core::{AudioBuffer, ChordSegment, DrumEvent, PitchTrack, Seconds, StemId};
use mg_dsp::envelope::{EnvelopePyramid, rms_db};
use mg_project::ProjectData;

/// The stems in the order of their lanes, from top to bottom.
const ORDER: [StemId; 6] = [
    StemId::Vocals,
    StemId::Guitar,
    StemId::Bass,
    StemId::Drums,
    StemId::Other,
    StemId::Piano,
];

/// A stem this much quieter than the mix is hidden at first.
const QUIET_DB: f32 = 40.0;

/// Part of a lane's height that the loudest sample of all stems fills.
pub(crate) const HEADROOM: f32 = 0.95;

/// Peak level below which a song counts as silent (-60 dB). It is then drawn at
/// its true size, because enlarging it would show only noise.
const SILENT_PEAK: f32 = 0.001;

/// Everything known about one stem.
pub(crate) struct LaneData {
    pub(crate) id: StemId,
    pub(crate) title: &'static str,
    /// The samples, 44.1 kHz stereo.
    #[allow(dead_code, reason = "for step 18")]
    pub(crate) audio: Arc<AudioBuffer>,
    /// Peaks and loudness.
    pub(crate) envelope: EnvelopePyramid,
    /// Largest sample, whatever its sign.
    pub(crate) peak: f32,
    /// Loudness (RMS) of the loudest 256 samples of a channel.
    pub(crate) loudest: f32,
    /// Far quieter than the mix, so hidden unless the user asks for it.
    pub(crate) quiet: bool,
    /// Pitch contour, for the stems that have one.
    pub(crate) pitch: Option<PitchTrack>,
    /// Hits, for the drums.
    pub(crate) drums: Option<Vec<DrumEvent>>,
    /// Chords, for the guitar, or without a guitar for the other instruments.
    pub(crate) chords: Option<Vec<ChordSegment>>,
}

impl LaneData {
    /// A lane without results of an analysis. `mix_db` is the level of the mix.
    pub(crate) fn new(id: StemId, audio: Arc<AudioBuffer>, mix_db: f32) -> Self {
        let envelope =
            EnvelopePyramid::from_interleaved(&audio.samples, audio.channels, audio.sample_rate);
        let peak = envelope
            .query(0.0, audio.duration(), 1)
            .first()
            .map_or(0.0, |(low, high)| high.max(-low));
        // One column for each block of the envelope.
        let blocks = audio.frames().div_ceil(256);
        let end = blocks as f64 * 256.0 / f64::from(audio.sample_rate);
        let loudest = envelope
            .query_rms(0.0, end, blocks)
            .into_iter()
            .fold(0.0, f32::max);
        Self {
            id,
            title: title(id),
            quiet: rms_db(&audio.samples) < mix_db - QUIET_DB,
            audio,
            envelope,
            peak,
            loudest,
            pitch: None,
            drums: None,
            chords: None,
        }
    }
}

/// One lane for each stem of the project, in the order they are shown.
pub(crate) fn lanes(project: &mut ProjectData, mix: &AudioBuffer) -> Vec<LaneData> {
    let mix_db = rms_db(&mix.samples);
    let chords_on = [StemId::Guitar, StemId::Other]
        .into_iter()
        .find(|id| project.stems.contains_key(id));
    // Reading a long stem takes a moment, so all are read at the same time.
    let mut lanes: Vec<LaneData> = thread::scope(|scope| {
        let threads: Vec<_> = ORDER
            .into_iter()
            .filter_map(|id| Some((id, project.stems.get(&id)?.clone())))
            .map(|(id, audio)| scope.spawn(move || LaneData::new(id, audio, mix_db)))
            .collect();
        threads
            .into_iter()
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    for lane in &mut lanes {
        lane.pitch = project.pitch.remove(&lane.id);
        if lane.id == StemId::Drums {
            lane.drums = project.drums.take();
        }
        if Some(lane.id) == chords_on {
            lane.chords = project.chords.take();
        }
    }
    lanes
}

/// Amplitude at the top and bottom edge of every lane, so that their levels can
/// be compared: the loudest sample of any of them reaches [`HEADROOM`].
pub(crate) fn full_scale<'a>(lanes: impl IntoIterator<Item = &'a LaneData>) -> f32 {
    let peak = lanes.into_iter().map(|lane| lane.peak).fold(0.0, f32::max);
    if peak > SILENT_PEAK {
        peak / HEADROOM
    } else {
        1.0
    }
}

fn title(id: StemId) -> &'static str {
    match id {
        StemId::Mix => "Mix",
        StemId::Vocals => "Vocals",
        StemId::Drums => "Drums",
        StemId::Bass => "Bass",
        StemId::Guitar => "Guitar",
        StemId::Piano => "Piano",
        StemId::Other => "Other",
    }
}

/// Threads that compute tiles.
const WORKERS: usize = 3;

/// Tiles that one lane computes at the same time. The others are asked for again
/// in the next frame, if they are still wanted then: after a seek, nothing that
/// is out of date is left in the queue.
const MAX_PENDING: usize = 3;

/// Tiles that are computed before they scroll into view.
const AHEAD: u64 = 2;

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on one of a few background threads, which start with the first job.
fn run_in_background(job: Job) {
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (sender, jobs) = channel::<Job>();
        let jobs = Arc::new(Mutex::new(jobs));
        for _ in 0..WORKERS {
            let jobs = Arc::clone(&jobs);
            // Without the thread its tiles stay unfinished; the views do without.
            let _ = thread::Builder::new()
                .name("mg-worker".into())
                .spawn(move || {
                    loop {
                        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
                        let Ok(job) = job else { return };
                        job();
                    }
                });
        }
        sender
    });
    // Fails only if no thread could be started.
    let _ = jobs.send(job);
}

/// Pictures or numbers for fixed stretches of a song, computed off the UI thread
/// and kept for as long as there is room.
///
/// Tile `i` covers the time from `i · length` to `(i + 1) · length`, whatever is
/// in view, so scrolling and other window lengths use the same tiles again.
pub(crate) struct Tiles<T> {
    length: Seconds,
    capacity: usize,
    compute: Arc<dyn Fn(Seconds, Seconds) -> T + Send + Sync>,
    /// Where the finished ones arrive.
    results: (Sender<Computed<T>>, Receiver<Computed<T>>),
    pending: BTreeSet<u64>,
    finished: BTreeMap<u64, Finished<T>>,
    /// Counts calls of `view`.
    frame: u64,
}

/// Number of a tile, and the tile, or `None` if computing it panicked.
type Computed<T> = (u64, Option<Arc<T>>);

struct Finished<T> {
    tile: Option<Arc<T>>,
    /// The last frame that wanted it.
    used: u64,
}

impl<T: Send + Sync + 'static> Tiles<T> {
    /// Tiles of `length` seconds. `compute` makes the one between two times; it
    /// runs on another thread. Of the tiles that are not in view, the ones used
    /// last are kept, `capacity` in all.
    pub(crate) fn new(
        length: Seconds,
        capacity: usize,
        compute: impl Fn(Seconds, Seconds) -> T + Send + Sync + 'static,
    ) -> Self {
        Self {
            length,
            capacity,
            compute: Arc::new(compute),
            results: channel(),
            pending: BTreeSet::new(),
            finished: BTreeMap::new(),
            frame: 0,
        }
    }

    /// The tiles of a window, with the time at which each starts, as far as they
    /// lie in a song of this duration. Those that are not finished are `None`.
    /// They are computed from now on, and after them the ones that scroll into
    /// view next. Call this once per frame; it never waits.
    pub(crate) fn view(
        &mut self,
        (t0, t1): (Seconds, Seconds),
        duration: Seconds,
    ) -> Vec<(Seconds, Option<Arc<T>>)> {
        self.frame += 1;
        for (index, tile) in self.results.1.try_iter() {
            self.pending.remove(&index);
            self.finished.insert(index, Finished { tile, used: 0 });
        }

        // Casts turn negative numbers into zero.
        let tiles_until = |t: Seconds| (t.min(duration) / self.length).ceil() as u64;
        let first = (t0 / self.length).floor() as u64;
        let end = tiles_until(t1).max(first);
        let end_ahead = (end + AHEAD).min(tiles_until(duration)).max(end);
        for index in first..end_ahead {
            if let Some(finished) = self.finished.get_mut(&index) {
                finished.used = self.frame;
            } else if self.pending.len() < MAX_PENDING && self.pending.insert(index) {
                self.start(index);
            }
        }
        while self.finished.len() > self.capacity {
            let oldest = self.finished.iter().min_by_key(|(_, tile)| tile.used);
            match oldest.map(|(&index, tile)| (index, tile.used)) {
                Some((index, used)) if used < self.frame => self.finished.remove(&index),
                // All that is left is wanted now.
                _ => break,
            };
        }
        (first..end)
            .map(|index| {
                let tile = self.finished.get(&index).and_then(|f| f.tile.clone());
                (index as f64 * self.length, tile)
            })
            .collect()
    }

    /// Whether nothing is being computed.
    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        self.pending.is_empty()
    }

    fn start(&self, index: u64) {
        let (compute, results) = (Arc::clone(&self.compute), self.results.0.clone());
        let (t0, t1) = (index as f64 * self.length, (index + 1) as f64 * self.length);
        run_in_background(Box::new(move || {
            // A tile that cannot be computed must not end the thread.
            let tile = catch_unwind(AssertUnwindSafe(|| compute(t0, t1))).ok();
            // Nobody listens any more if the lane is gone.
            let _ = results.send((index, tile.map(Arc::new)));
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use mg_core::SAMPLE_RATE;
    use mg_core::testsignal::sine;

    use super::*;

    fn stereo(left: &[f32], right_gain: f32) -> Arc<AudioBuffer> {
        let samples = left.iter().flat_map(|&x| [x, x * right_gain]).collect();
        Arc::new(AudioBuffer::new(SAMPLE_RATE, 2, samples))
    }

    fn project(stems: &[(StemId, Arc<AudioBuffer>)]) -> ProjectData {
        ProjectData {
            source: "song.wav".into(),
            range: (0.0, f64::INFINITY),
            model: "test".into(),
            stems: stems.iter().cloned().collect(),
            pitch: BTreeMap::new(),
            beats: None,
            drums: None,
            chords: None,
        }
    }

    #[test]
    fn lanes_have_a_fixed_order_and_a_title() {
        let audio = stereo(&sine(440.0, 0.5, 0.1), 1.0);
        let stems = [
            (StemId::Piano, "Piano"),
            (StemId::Drums, "Drums"),
            (StemId::Vocals, "Vocals"),
            (StemId::Other, "Other"),
            (StemId::Guitar, "Guitar"),
            (StemId::Bass, "Bass"),
        ];
        let mut project = project(&stems.map(|(id, _)| (id, audio.clone())));
        let shown = lanes(&mut project, &audio);
        let titles: Vec<_> = shown.iter().map(|lane| lane.title).collect();
        assert_eq!(
            titles,
            ["Vocals", "Guitar", "Bass", "Drums", "Other", "Piano"]
        );
        for lane in &shown {
            assert!(stems.contains(&(lane.id, lane.title)));
            assert!(Arc::ptr_eq(&lane.audio, &audio));
        }
        project.stems.retain(|id, _| *id == StemId::Bass);
        assert_eq!(lanes(&mut project, &audio)[0].title, "Bass");
        assert_eq!(LaneData::new(StemId::Mix, audio, 0.0).title, "Mix");
    }

    #[test]
    fn each_lane_gets_its_own_results() {
        let audio = stereo(&[0.5; 100], 1.0);
        let all = [StemId::Vocals, StemId::Guitar, StemId::Drums, StemId::Other];
        let track = PitchTrack {
            hop_s: 0.25,
            frames: Vec::new(),
        };
        let results = |ids: &[StemId]| {
            let stems: Vec<_> = ids.iter().map(|&id| (id, audio.clone())).collect();
            let mut project = ProjectData {
                pitch: [(StemId::Vocals, track.clone())].into(),
                drums: Some(Vec::new()),
                chords: Some(Vec::new()),
                ..project(&stems)
            };
            lanes(&mut project, &audio)
                .iter()
                .map(|l| {
                    (
                        l.id,
                        l.pitch.is_some(),
                        l.drums.is_some(),
                        l.chords.is_some(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            results(&all),
            [
                (StemId::Vocals, true, false, false),
                (StemId::Guitar, false, false, true),
                (StemId::Drums, false, true, false),
                (StemId::Other, false, false, false),
            ]
        );
        assert_eq!(
            results(&[StemId::Bass, StemId::Other]),
            [
                (StemId::Bass, false, false, false),
                (StemId::Other, false, false, true)
            ]
        );
    }

    #[test]
    fn stems_forty_decibels_below_the_mix_are_quiet() {
        let tone = |level| sine(440.0, level, 0.5);
        let mix = stereo(&tone(0.5), 1.0);
        let mix_db = rms_db(&mix.samples);
        let quiet = |audio| LaneData::new(StemId::Bass, audio, mix_db).quiet;
        assert!(!quiet(mix.clone()));
        assert!(!quiet(stereo(&tone(0.005_1), 1.0)));
        assert!(quiet(stereo(&tone(0.004_9), 1.0)));
        assert!(quiet(stereo(&[0.0; 100], 1.0)));
        // Opposite channels are as loud as equal ones.
        assert!(!quiet(stereo(&tone(0.005_1), -1.0)));
        // Nothing is quieter than a silent song.
        assert!(!LaneData::new(StemId::Bass, stereo(&[0.0; 9], 1.0), f32::NEG_INFINITY).quiet);
    }

    #[test]
    fn the_loudest_block_is_found_wherever_it_is() {
        let mut samples = vec![0.01; 256 * 40 + 10];
        samples[256 * 7..256 * 8].fill(-0.5);
        let loudest = |samples: &[f32]| LaneData::new(StemId::Bass, stereo(samples, 1.0), 0.0);
        assert_eq!(loudest(&samples).loudest, 0.5);
        // The last block is a short one.
        samples[256 * 40..].fill(0.75);
        assert_eq!(loudest(&samples).loudest, 0.75);
        assert_eq!(loudest(&samples).peak, 0.75);
        assert_eq!(loudest(&[]).loudest, 0.0);
    }

    #[test]
    fn the_scale_follows_the_loudest_stem() {
        let lane = |level: f32| LaneData::new(StemId::Bass, stereo(&[level; 9], 1.0), 0.0);
        let scale = |levels: &[f32]| {
            let lanes: Vec<_> = levels.iter().map(|&level| lane(level)).collect();
            full_scale(&lanes)
        };
        assert_eq!(scale(&[0.2, -0.8, 0.5]), 0.8 / HEADROOM);
        // Separated stems can be louder than full scale.
        assert_eq!(scale(&[0.2, -1.33]), 1.33 / HEADROOM);
        assert_eq!(scale(&[0.002]), 0.002 / HEADROOM);
        assert_eq!(scale(&[0.001, 0.0]), 1.0);
        assert_eq!(scale(&[]), 1.0);
    }

    /// Tiles of 2 s that hold their own start and end, and how many were made.
    fn numbered(capacity: usize) -> (Tiles<(f64, f64)>, Arc<AtomicUsize>) {
        let made = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&made);
        let tiles = Tiles::new(2.0, capacity, move |t0, t1| {
            count.fetch_add(1, Ordering::SeqCst);
            assert!(t0 != 666.0, "expected by a test");
            (t0, t1)
        });
        (tiles, made)
    }

    /// Looks at a window until nothing is being computed any more.
    fn finish<T: Send + Sync + 'static>(
        tiles: &mut Tiles<T>,
        window: (f64, f64),
        duration: f64,
    ) -> Vec<(f64, Option<Arc<T>>)> {
        let start = Instant::now();
        loop {
            let view = tiles.view(window, duration);
            if tiles.pending.is_empty() {
                return view;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "still computing");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn starts<T>(view: &[(f64, Option<Arc<T>>)]) -> Vec<f64> {
        view.iter().map(|(start, _)| *start).collect()
    }

    #[test]
    fn tiles_are_computed_in_the_background_and_ahead() {
        let (mut tiles, made) = numbered(50);
        let first = tiles.view((-1.0, 5.0), 100.0);
        assert_eq!(starts(&first), [0.0, 2.0, 4.0]);
        let view = finish(&mut tiles, (-1.0, 5.0), 100.0);
        for (start, tile) in &view {
            assert_eq!(tile.as_deref(), Some(&(*start, start + 2.0)));
        }
        // Three in view and two more.
        assert_eq!(made.load(Ordering::SeqCst), 5);

        // Scrolling on finds them finished.
        let view = tiles.view((5.0, 9.9), 100.0);
        assert_eq!(starts(&view), [4.0, 6.0, 8.0]);
        assert!(view.iter().all(|(_, tile)| tile.is_some()));
        finish(&mut tiles, (5.0, 9.9), 100.0);
        assert_eq!(made.load(Ordering::SeqCst), 7);
        // Moving inside finished tiles or changing the length makes no new ones.
        finish(&mut tiles, (6.5, 9.0), 100.0);
        finish(&mut tiles, (0.0, 10.0), 100.0);
        assert_eq!(made.load(Ordering::SeqCst), 7);
    }

    #[test]
    fn there_are_no_tiles_outside_the_song() {
        let (mut tiles, made) = numbered(50);
        assert_eq!(starts(&finish(&mut tiles, (2.0, 8.0), 5.0)), [2.0, 4.0]);
        assert_eq!(made.load(Ordering::SeqCst), 2);
        assert!(finish(&mut tiles, (6.0, 8.0), 5.0).is_empty());
        assert!(finish(&mut tiles, (-9.0, -1.0), 5.0).is_empty());
        assert!(finish(&mut tiles, (0.0, 8.0), 0.0).is_empty());
    }

    #[test]
    fn only_a_few_tiles_wait_at_a_time() {
        let (mut tiles, _) = numbered(50);
        tiles.view((0.0, 60.0), 100.0);
        assert_eq!(tiles.pending, BTreeSet::from([0, 1, 2]));
        assert_eq!(finish(&mut tiles, (0.0, 60.0), 100.0).len(), 30);
    }

    #[test]
    fn the_tiles_used_last_are_kept() {
        let (mut tiles, _) = numbered(4);
        finish(&mut tiles, (0.0, 4.0), 100.0);
        assert_eq!(tiles.finished.len(), 4);
        finish(&mut tiles, (4.0, 5.0), 100.0);
        // Tiles 2, 3 and 4 are wanted now; 0 and 1 are equally old.
        let kept: Vec<_> = tiles.finished.keys().copied().collect();
        assert_eq!(kept, [1, 2, 3, 4]);
        // More than fit are kept while they are in view.
        finish(&mut tiles, (0.0, 20.0), 20.0);
        assert_eq!(tiles.finished.len(), 10);
        finish(&mut tiles, (0.0, 2.0), 2.0);
        assert_eq!(tiles.finished.len(), 4);
        assert!(tiles.finished.contains_key(&0));
    }

    #[test]
    fn a_tile_that_panics_stays_empty_and_the_others_work() {
        let (mut tiles, made) = numbered(50);
        for _ in 0..2 {
            let view = finish(&mut tiles, (666.0, 670.0), 670.0);
            assert!(view[0].1.is_none());
            assert!(view[1].1.is_some());
            // It is not tried again and again.
            assert_eq!(made.load(Ordering::SeqCst), 2);
        }
    }
}
