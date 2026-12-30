//! "Hear the equation": rebuilds a stem from the strongest sinusoids on a
//! background thread (step 18).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use mg_analysis::sinusoid;
use mg_core::{AudioBuffer, StemId};

/// The numbers of terms to choose from. With more than 64, ten minutes take
/// longer than 2 s.
pub(crate) const TERMS: [usize; 7] = [1, 2, 4, 8, 16, 32, 64];

struct Request {
    number: u64,
    stem: Arc<AudioBuffer>,
    terms: usize,
}

/// Number of a request, and the sound, or `None` if computing it panicked.
type Rendered = (u64, Option<AudioBuffer>);

/// What is heard in place of a stem, or will be as soon as it is computed.
struct Current {
    stem: StemId,
    /// A sound is being computed.
    rendering: bool,
    /// A sound was handed out by [`Equation::poll`], perhaps one with another
    /// number of terms.
    heard: bool,
}

/// The equation of one stem as sound. Only the newest request counts: older ones
/// that are waiting are skipped, and the result of one that is running is dropped.
pub(crate) struct Equation {
    /// To the thread, which starts with the first request.
    requests: Option<Sender<Request>>,
    results: (Sender<Rendered>, Receiver<Rendered>),
    newest: Arc<AtomicU64>,
    current: Option<Current>,
}

impl Default for Equation {
    fn default() -> Self {
        Self {
            requests: None,
            results: channel(),
            newest: Arc::default(),
            current: None,
        }
    }
}

impl Equation {
    /// Starts to compute `audio` from `terms` sinusoids, in place of whatever was
    /// asked for before.
    pub(crate) fn start(&mut self, stem: StemId, audio: Arc<AudioBuffer>, terms: usize) {
        let number = self.newest.fetch_add(1, Ordering::Relaxed) + 1;
        let request = Request {
            number,
            stem: audio,
            terms,
        };
        let requests = self
            .requests
            .get_or_insert_with(|| spawn(self.results.0.clone(), Arc::clone(&self.newest)));
        if requests.send(request).is_err() {
            // The thread could not be started. That counts as a failure.
            let _ = self.results.0.send((number, None));
        }
        self.current = Some(Current {
            stem,
            rendering: true,
            heard: self.stem() == Some(stem) && self.current.as_ref().is_some_and(|c| c.heard),
        });
    }

    /// Goes back to the stem itself. What is still waiting is not computed.
    pub(crate) fn stop(&mut self) {
        self.newest.fetch_add(1, Ordering::Relaxed);
        self.current = None;
    }

    /// The stem whose equation is heard or being computed.
    pub(crate) fn stem(&self) -> Option<StemId> {
        self.current.as_ref().map(|current| current.stem)
    }

    /// The sound to play from now on in place of a stem, once for each request
    /// that was not replaced. `None` instead of a sound means that it could not be
    /// computed; the equation is off then. Never waits.
    pub(crate) fn poll(&mut self) -> Option<(StemId, Option<Arc<AudioBuffer>>)> {
        let newest = self.newest.load(Ordering::Relaxed);
        let (_, sound) = self.results.1.try_iter().find(|(n, _)| *n == newest)?;
        let current = self.current.as_mut()?;
        let stem = current.stem;
        current.rendering = false;
        current.heard = true;
        if sound.is_none() {
            self.current = None;
        }
        Some((stem, sound.map(Arc::new)))
    }

    /// Text for the badge of the lane.
    pub(crate) fn badge(&self) -> &'static str {
        match &self.current {
            None => "",
            Some(current) => match (current.heard, current.rendering) {
                (false, _) => "…",
                (true, false) => "♪ equation",
                (true, true) => "♪ equation …",
            },
        }
    }
}

fn spawn(results: Sender<Rendered>, newest: Arc<AtomicU64>) -> Sender<Request> {
    let (sender, requests) = channel::<Request>();
    // Without the thread, sending fails.
    let _ = thread::Builder::new()
        .name("mg-equation".into())
        .spawn(move || {
            for request in requests {
                if request.number == newest.load(Ordering::Relaxed) {
                    let render = || render(&request.stem, request.terms);
                    let sound = catch_unwind(AssertUnwindSafe(render)).ok();
                    // Nobody listens any more if the program is ending.
                    let _ = results.send((request.number, sound));
                }
            }
        });
    sender
}

/// One channel, which the engine plays on both sides.
fn render(stem: &AudioBuffer, terms: usize) -> AudioBuffer {
    let model = sinusoid::resynthesize(&stem.to_mono(), stem.sample_rate, terms);
    AudioBuffer::new(stem.sample_rate, 1, model)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use mg_core::SAMPLE_RATE;
    use mg_core::testsignal::HarmonicTone;

    use super::*;

    fn stem() -> Arc<AudioBuffer> {
        let mono = HarmonicTone::new(110.0, &[0.3, 0.2, 0.1]).render(0.5);
        let stereo = mono.iter().flat_map(|&x| [x, x]).collect();
        Arc::new(AudioBuffer::new(SAMPLE_RATE, 2, stereo))
    }

    fn wait(equation: &mut Equation) -> (StemId, Option<Arc<AudioBuffer>>) {
        let start = Instant::now();
        loop {
            if let Some(result) = equation.poll() {
                return result;
            }
            assert!(start.elapsed().as_secs() < 60, "still computing");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Each one takes a second for a long song, so quick changes would add up.
    #[test]
    fn requests_that_were_replaced_are_not_computed() {
        let (sender, results) = channel();
        let requests = spawn(sender, Arc::new(AtomicU64::new(3)));
        for number in 1..=3 {
            let stem = stem();
            let request = Request {
                number,
                stem,
                terms: 1,
            };
            requests.send(request).unwrap();
        }
        // The thread ends after the last one.
        drop(requests);
        let computed: Vec<u64> = results.iter().map(|(number, _)| number).collect();
        assert_eq!(computed, [3]);
    }

    #[test]
    fn only_the_newest_request_is_answered() {
        let audio = stem();
        let mut equation = Equation::default();
        assert_eq!((equation.badge(), equation.stem()), ("", None));
        for terms in TERMS {
            equation.start(StemId::Bass, audio.clone(), terms);
        }
        equation.start(StemId::Bass, audio.clone(), 2);
        assert_eq!(equation.badge(), "…");
        let (id, sound) = wait(&mut equation);
        assert_eq!(id, StemId::Bass);
        let sound = sound.unwrap();
        assert_eq!(*sound, render(&audio, 2));
        assert_ne!(*sound, render(&audio, 1));
        assert_eq!((sound.channels, sound.frames()), (1, audio.frames()));
        assert_eq!(equation.badge(), "♪ equation");

        // The old one is heard until the next one is ready.
        equation.start(StemId::Bass, audio.clone(), 1);
        assert_eq!(equation.badge(), "♪ equation …");
        assert_eq!(*wait(&mut equation).1.unwrap(), render(&audio, 1));
        assert!(equation.poll().is_none());

        // Another stem has nothing to be heard yet.
        equation.start(StemId::Vocals, audio, 1);
        assert_eq!(equation.badge(), "…");
        assert_eq!(wait(&mut equation).0, StemId::Vocals);
    }

    #[test]
    fn after_a_stop_nothing_arrives() {
        let mut equation = Equation::default();
        equation.start(StemId::Bass, stem(), 1);
        equation.stop();
        assert_eq!((equation.badge(), equation.stem()), ("", None));
        // Even if it was finished before the stop.
        let number = equation.newest.load(Ordering::Relaxed) - 1;
        let sound = AudioBuffer::new(SAMPLE_RATE, 1, vec![]);
        equation.results.0.send((number, Some(sound))).unwrap();
        assert!(equation.poll().is_none());
        equation.start(StemId::Drums, stem(), 1);
        assert_eq!(wait(&mut equation).0, StemId::Drums);
    }

    #[test]
    fn a_failure_turns_it_off() {
        let mut equation = Equation {
            // Without a thread behind it.
            requests: Some(channel().0),
            ..Equation::default()
        };
        equation.start(StemId::Bass, stem(), 1);
        assert_eq!(equation.poll(), Some((StemId::Bass, None)));
        assert_eq!((equation.badge(), equation.stem()), ("", None));
    }
}
