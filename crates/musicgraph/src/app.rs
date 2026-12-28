//! Application state: what keys do and what the screen shows.

use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mg_core::{AudioBuffer, SAMPLE_RATE, Seconds, StemId};
use mg_dsp::envelope::EnvelopePyramid;
use mg_playback::{Backend, CpalBackend, Engine, NullBackend, PlaybackError, Track};
use mg_tui::{CursorOverlay, EnvelopeWidget, LaneFrame, Theme, TimeAxis, TimeRuler};
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

/// The smallest terminal the program can use.
const MIN_COLS: u16 = 100;
const MIN_ROWS: u16 = 30;

/// Part of a lane's height that its loudest sample fills.
const HEADROOM: f32 = 0.95;

/// Peak level below which a lane counts as silent (-60 dB). It is then drawn at
/// its true size, because enlarging it would show only noise.
const SILENT_PEAK: f32 = 0.001;

/// How much of the song is on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zoom {
    /// The whole loaded range.
    Song,
}

impl Zoom {
    /// How far one press of an arrow key moves.
    fn seek_step(self) -> Seconds {
        match self {
            Self::Song => 5.0,
        }
    }
}

/// One horizontal strip of the screen.
struct Lane {
    id: StemId,
    title: &'static str,
    envelope: EnvelopePyramid,
    /// Amplitude at the top and bottom edge of the lane.
    full_scale: f32,
}

impl Lane {
    fn new(id: StemId, title: &'static str, audio: &AudioBuffer) -> Self {
        let envelope =
            EnvelopePyramid::from_interleaved(&audio.samples, audio.channels, audio.sample_rate);
        let peak = envelope
            .query(0.0, audio.duration(), 1)
            .first()
            .map_or(0.0, |(low, high)| high.max(-low));
        let full_scale = if peak > SILENT_PEAK {
            peak / HEADROOM
        } else {
            1.0
        };
        Self {
            id,
            title,
            envelope,
            full_scale,
        }
    }
}

/// The whole state of the program between two frames.
///
/// [`App::update`] changes it in answer to input, [`App::tick`] as time passes,
/// and [`App::render`] only reads it. None of them needs a terminal.
pub(crate) struct App {
    song: String,
    /// Where in the file the loaded range starts. All other times count from
    /// there.
    from: Seconds,
    transport: Transport,
    lanes: Vec<Lane>,
    /// Index of the lane that lane keys act on.
    focus: usize,
    zoom: Zoom,
    theme: Theme,
    quit: bool,
}

impl App {
    /// Shows `audio`, which `transport` plays, in a single lane.
    pub(crate) fn new(
        song: String,
        from: Seconds,
        audio: &AudioBuffer,
        transport: Transport,
    ) -> Self {
        Self {
            song,
            from,
            transport,
            lanes: vec![Lane::new(StemId::Mix, "Mix", audio)],
            focus: 0,
            zoom: Zoom::Song,
            theme: Theme::default(),
            quit: false,
        }
    }

    /// Reacts to a key. Everything else, resizes included, needs no change of
    /// state: each frame is drawn for the size the terminal has.
    pub(crate) fn update(&mut self, event: &Event) {
        let Event::Key(KeyEvent {
            code,
            modifiers,
            kind,
            ..
        }) = *event
        else {
            return;
        };
        if kind == KeyEventKind::Release {
            return;
        }
        // Alt is not looked at: a terminal reports it when a key quickly follows
        // Escape.
        if modifiers.contains(KeyModifiers::CONTROL) {
            // In raw mode the terminal no longer turns this into a signal.
            self.quit |= code == KeyCode::Char('c');
            return;
        }
        let step = self.zoom.seek_step();
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char(' ') => self.transport.toggle(),
            KeyCode::Left => self.transport.seek_by(-step),
            KeyCode::Right => self.transport.seek_by(step),
            _ => {}
        }
    }

    /// Lets time pass; call once per frame, before drawing. Playback itself
    /// follows the audio clock and not the calls to this.
    pub(crate) fn tick(&mut self, now: Instant) -> Result<()> {
        Ok(self.transport.tick(now)?)
    }

    /// Whether the user asked to leave.
    pub(crate) fn should_quit(&self) -> bool {
        self.quit
    }

    /// A problem the user should know about.
    pub(crate) fn notice(&self) -> Option<&str> {
        self.transport.problem.as_deref()
    }

    /// What was played so far, if the transport records.
    pub(crate) fn take_recording(&self) -> AudioBuffer {
        match &self.transport.silent {
            Some(clock) => clock.output.take_captured(),
            None => NullBackend::new().take_captured(),
        }
    }

    /// The time range on the screen.
    fn visible(&self) -> TimeAxis {
        match self.zoom {
            Zoom::Song => TimeAxis::new(0.0, self.transport.duration()),
        }
    }

    /// Draws one frame, at any size.
    pub(crate) fn render(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.width < MIN_COLS || area.height < MIN_ROWS {
            self.render_too_small(frame);
            return;
        }
        let [header, ruler, lanes, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.render_header(frame, header);

        let axis = self.visible();
        // The columns that every lane uses for its plot.
        let plot = LaneFrame::inner(lanes);
        let ruler = Rect {
            x: plot.x,
            width: plot.width,
            ..ruler
        };
        frame.render_widget(TimeRuler::new(axis, &self.theme), ruler);
        self.render_cursor(frame, axis, ruler);

        let areas = Layout::vertical(self.lanes.iter().map(|_| Constraint::Fill(1))).split(lanes);
        for (index, (lane, area)) in self.lanes.iter().zip(areas.iter()).enumerate() {
            self.render_lane(frame, axis, lane, index == self.focus, *area);
        }
        self.render_status(frame, status);
    }

    fn render_too_small(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let text = vec![
            Line::from("terminal too small").fg(self.theme.text),
            Line::from(format!(
                "{}×{}, needs {MIN_COLS}×{MIN_ROWS}",
                area.width, area.height
            ))
            .fg(self.theme.dim),
        ];
        let [middle] = Layout::vertical([Constraint::Max(4)])
            .flex(Flex::Center)
            .areas(area);
        let text = Paragraph::new(text).centered().wrap(Wrap { trim: true });
        frame.render_widget(text, middle);
    }

    fn render_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let notice = self.notice().map(|text| format!(" {text} "));
        let notice = Line::from(notice.unwrap_or_default()).fg(self.theme.muted);
        // The song keeps at least half of the row.
        let room = (notice.width() as u16).min(area.width / 2);
        let [left, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(room)]).areas(area);
        let mut song = vec![" ".into(), self.song.as_str().fg(self.theme.text).bold()];
        if self.from > 0.0 {
            let from = format!("  from {}", format_time(self.from));
            song.push(from.fg(self.theme.dim));
        }
        frame.render_widget(Line::from(song), left);
        frame.render_widget(notice, right);
    }

    fn render_lane(
        &self,
        frame: &mut Frame<'_>,
        axis: TimeAxis,
        lane: &Lane,
        focused: bool,
        area: Rect,
    ) {
        let color = self.theme.stem(lane.id);
        frame.render_widget(
            LaneFrame::new(lane.title, color, &self.theme).focused(focused),
            area,
        );
        let plot = LaneFrame::inner(area);
        // Two columns of dots fit in a cell.
        let columns = lane
            .envelope
            .query(axis.t0, axis.t1, usize::from(plot.width) * 2);
        frame.render_widget(
            EnvelopeWidget::new(&columns, color).full_scale(lane.full_scale),
            plot,
        );
        self.render_cursor(frame, axis, plot);
    }

    fn render_cursor(&self, frame: &mut Frame<'_>, axis: TimeAxis, area: Rect) {
        let cursor = CursorOverlay::new(axis, self.transport.position(), &self.theme);
        frame.render_widget(cursor, area);
    }

    fn render_status(&self, frame: &mut Frame<'_>, area: Rect) {
        let state: Span<'_> = if self.transport.is_playing() {
            " ▶ playing ".fg(self.theme.guitar).bold()
        } else {
            " ❚❚ paused ".fg(self.theme.soloed).bold()
        };
        let time = format!(
            " {} / {}",
            format_time(self.transport.position()),
            format_time(self.transport.duration())
        );
        let step = self.zoom.seek_step();
        let hints = format!("space play/pause   ←/→ seek {step} s   q quit ");
        let [left, right] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(Line::from(hints.as_str()).width() as u16),
        ])
        .areas(area);
        frame.render_widget(Line::from(vec![state, time.fg(self.theme.text)]), left);
        frame.render_widget(hints.fg(self.theme.dim), right);
    }
}

/// Minutes, seconds and tenths, cut off and not rounded, like a clock.
fn format_time(t: Seconds) -> String {
    // Through milliseconds, because 0.3 s is slightly less than three tenths.
    let tenths = (t * 1_000.0).round() as u64 / 100;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// Plays the song, on a sound device or silently in real time.
pub(crate) struct Transport {
    engine: Engine,
    /// Kept to go on without a device if it fails.
    audio: Arc<AudioBuffer>,
    /// Set when no device is used.
    silent: Option<SilentClock>,
    /// Why there is no sound although it was wanted.
    problem: Option<String>,
    /// Playing was started and not paused since. If the engine no longer plays,
    /// it has reached the end, although the last of it may not be heard yet.
    started: bool,
}

/// Plays into nothing at the speed of the wall clock.
struct SilentClock {
    output: NullBackend,
    started: Instant,
    /// Frames rendered since then.
    rendered: u64,
}

impl SilentClock {
    fn advance(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f64();
        let due = (elapsed * f64::from(SAMPLE_RATE)).round() as u64;
        let frames = due.saturating_sub(self.rendered);
        self.output.advance(frames as usize);
        self.rendered += frames;
    }
}

impl Transport {
    /// Plays on the default sound device, or silently if that fails.
    pub(crate) fn open(audio: Arc<AudioBuffer>, now: Instant) -> Result<Self, PlaybackError> {
        Self::on(CpalBackend::new(), audio, now)
    }

    fn on(
        backend: impl Backend + 'static,
        audio: Arc<AudioBuffer>,
        now: Instant,
    ) -> Result<Self, PlaybackError> {
        match engine(backend, &audio) {
            Ok(engine) => Ok(Self {
                engine,
                audio,
                silent: None,
                problem: None,
                started: false,
            }),
            Err(e) => {
                let mut transport = Self::silent(audio, false, now)?;
                transport.problem = Some(no_sound(&e));
                Ok(transport)
            }
        }
    }

    /// Plays silently from `now` on. With `record`, everything is kept.
    pub(crate) fn silent(
        audio: Arc<AudioBuffer>,
        record: bool,
        now: Instant,
    ) -> Result<Self, PlaybackError> {
        let mut output = NullBackend::new();
        if record {
            output = output.with_capture();
        }
        Ok(Self {
            engine: engine(output.clone(), &audio)?,
            audio,
            silent: Some(SilentClock {
                output,
                started: now,
                rendered: 0,
            }),
            problem: None,
            started: false,
        })
    }

    /// Moves the silent clock on, or replaces a device that has failed by it.
    fn tick(&mut self, now: Instant) -> Result<(), PlaybackError> {
        if let Some(clock) = &mut self.silent {
            clock.advance(now);
        } else if let Some(e) = self.engine.take_error() {
            let (position, playing) = (self.position(), self.is_playing());
            *self = Self::silent(self.audio.clone(), false, now)?;
            self.problem = Some(no_sound(&e));
            self.engine.seek(position);
            self.started = playing;
            if playing {
                self.engine.play();
            }
        }
        Ok(())
    }

    /// Plays or pauses. At the end, starts again from the beginning.
    fn toggle(&mut self) {
        if self.is_playing() {
            self.engine.pause();
            self.started = false;
            return;
        }
        if self.started || self.position() >= self.duration() {
            self.engine.seek(0.0);
        }
        self.engine.play();
        self.started = true;
    }

    /// Moves by `delta`, but not beyond either end.
    fn seek_by(&mut self, delta: Seconds) {
        self.engine.seek(self.position() + delta);
        // After the end this leaves the engine paused somewhere else.
        self.started = self.is_playing();
    }

    fn is_playing(&self) -> bool {
        self.engine.is_playing()
    }

    fn position(&self) -> Seconds {
        self.engine.position()
    }

    fn duration(&self) -> Seconds {
        self.engine.duration()
    }
}

fn engine(
    backend: impl Backend + 'static,
    audio: &Arc<AudioBuffer>,
) -> Result<Engine, PlaybackError> {
    let mix = Track {
        id: StemId::Mix,
        audio: audio.clone(),
    };
    Engine::new(backend, None, vec![mix])
}

fn no_sound(e: &PlaybackError) -> String {
    format!("no sound: {e}")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use mg_core::testsignal::{click_track, sine, white_noise};
    use mg_playback::RenderFn;
    use mg_tui::ColorDepth;
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;

    fn mono(samples: Vec<f32>) -> Arc<AudioBuffer> {
        Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, samples))
    }

    /// An app on the silent backend, and the time it was started.
    fn app(audio: &Arc<AudioBuffer>) -> (App, Instant) {
        let now = Instant::now();
        let transport = Transport::silent(audio.clone(), false, now).unwrap();
        (App::new("song.wav".into(), 0.0, audio, transport), now)
    }

    fn ten_seconds() -> Arc<AudioBuffer> {
        mono(click_track(60.0, 10.0))
    }

    fn after(start: Instant, seconds: f64) -> Instant {
        start + Duration::from_secs_f64(seconds)
    }

    fn key(code: KeyCode) -> Event {
        Event::Key(code.into())
    }

    fn press(app: &mut App, code: KeyCode) {
        app.update(&key(code));
    }

    const SPACE: KeyCode = KeyCode::Char(' ');

    fn draw(app: &App, width: u16, height: u16) -> TestBackend {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.render(frame)).unwrap();
        terminal.backend().clone()
    }

    fn row(screen: &TestBackend, y: u16) -> String {
        let buffer = screen.buffer();
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    /// The columns in row `y` that the cursor covers.
    fn cursor_columns(screen: &TestBackend, y: u16) -> Vec<u16> {
        let buffer = screen.buffer();
        (0..buffer.area.width)
            .filter(|&x| buffer[(x, y)].bg != Color::Reset)
            .collect()
    }

    #[test]
    fn after_two_seconds_the_cursor_is_at_two_seconds() {
        let (mut app, start) = app(&ten_seconds());
        press(&mut app, SPACE);
        app.tick(after(start, 2.0)).unwrap();
        assert_eq!(app.transport.position(), 2.0);

        let screen = draw(&app, 100, 30);
        insta::assert_snapshot!("two_seconds_100x30", screen);
        // 99 columns, after the bar on the left, show ten seconds: 2 s falls into
        // the twentieth. Rows 1 and 3 to 28 hold the ruler and the plot.
        for y in [1, 3, 15, 28] {
            assert_eq!(cursor_columns(&screen, y), [20], "row {y}");
        }
        // So does the tick of the ruler.
        assert!(row(&screen, 1).contains("│0:02"), "{}", row(&screen, 1));
        assert_eq!(row(&screen, 1).chars().position(|c| c == '2'), Some(24));
    }

    #[test]
    fn space_plays_and_pauses() {
        let (mut app, start) = app(&ten_seconds());
        app.tick(after(start, 1.0)).unwrap();
        assert_eq!(app.transport.position(), 0.0, "starts paused");
        assert!(row(&draw(&app, 100, 30), 29).contains("paused  0:00.0 / 0:10.0"));

        press(&mut app, SPACE);
        app.tick(after(start, 2.5)).unwrap();
        assert_eq!(app.transport.position(), 1.5);
        assert!(row(&draw(&app, 100, 30), 29).contains("playing  0:01.5 / 0:10.0"));

        press(&mut app, SPACE);
        app.tick(after(start, 4.0)).unwrap();
        assert_eq!(app.transport.position(), 1.5);
        assert!(!app.transport.is_playing());
    }

    #[test]
    fn arrows_seek_five_seconds_within_the_song() {
        let (mut app, start) = app(&mono(vec![0.1; 12 * 44_100]));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.transport.position(), 5.0);
        // Two presses within one frame count twice.
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Right);
        app.tick(after(start, 0.1)).unwrap();
        assert_eq!(app.transport.position(), 10.0);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.transport.position(), 12.0);
        for _ in 0..3 {
            press(&mut app, KeyCode::Left);
        }
        assert_eq!(app.transport.position(), 0.0);

        press(&mut app, SPACE);
        press(&mut app, KeyCode::Right);
        app.tick(after(start, 1.1)).unwrap();
        assert_eq!(app.transport.position(), 6.0, "keeps playing");
    }

    #[test]
    fn playing_stops_at_the_end_and_starts_over() {
        let (mut app, start) = app(&ten_seconds());
        press(&mut app, SPACE);
        app.tick(after(start, 11.0)).unwrap();
        assert_eq!(app.transport.position(), 10.0);
        assert!(!app.transport.is_playing());
        let screen = draw(&app, 100, 30);
        assert_eq!(cursor_columns(&screen, 15), [99]);

        press(&mut app, SPACE);
        app.tick(after(start, 12.0)).unwrap();
        assert_eq!(app.transport.position(), 1.0);
        assert!(app.transport.is_playing());
    }

    #[test]
    fn only_q_and_control_c_quit() {
        let audio = ten_seconds();
        let quits = |event: Event| {
            let (mut app, _) = app(&audio);
            app.update(&event);
            assert!(!app.transport.is_playing());
            assert_eq!(app.transport.position(), 0.0);
            app.should_quit()
        };
        let with = |code, modifiers| Event::Key(KeyEvent::new(code, modifiers));
        assert!(quits(key(KeyCode::Char('q'))));
        assert!(quits(with(KeyCode::Char('c'), KeyModifiers::CONTROL)));
        // What the terminal reports for Escape and then q.
        assert!(quits(with(KeyCode::Char('q'), KeyModifiers::ALT)));

        for code in [
            KeyCode::Char('c'),
            KeyCode::Char('x'),
            KeyCode::Esc,
            KeyCode::Enter,
            KeyCode::Up,
            KeyCode::F(1),
        ] {
            assert!(!quits(key(code)), "{code}");
        }
        for code in [KeyCode::Char('q'), KeyCode::Right, SPACE] {
            assert!(!quits(with(code, KeyModifiers::CONTROL)), "{code}");
            assert!(!quits(Event::Key(KeyEvent::new_with_kind(
                code,
                KeyModifiers::NONE,
                KeyEventKind::Release
            ))));
        }
        assert!(!quits(Event::Resize(1, 1)));
        assert!(!quits(Event::Paste("q".into())));
    }

    #[test]
    fn small_terminals_get_a_message() {
        let (app, _) = app(&ten_seconds());
        for (width, height) in [(99, 30), (100, 29), (80, 20)] {
            let screen = draw(&app, width, height).to_string();
            assert!(screen.contains("terminal too small"), "{screen}");
            assert!(screen.contains(&format!("{width}×{height}, needs 100×30")));
            assert!(!screen.contains("Mix"));
        }
        assert!(draw(&app, 100, 30).to_string().contains("▸Mix"));
        for (width, height) in [(0, 0), (1, 1), (5, 50), (300, 1)] {
            draw(&app, width, height);
        }
    }

    #[test]
    fn the_header_names_the_song_and_its_range() {
        let audio = ten_seconds();
        let now = Instant::now();
        let app = |song: &str, from| {
            let transport = Transport::silent(audio.clone(), false, now).unwrap();
            App::new(song.into(), from, &audio, transport)
        };
        let header = |app: &App| row(&draw(app, 100, 30), 0);
        assert_eq!(header(&app("a b.mp3", 0.0)).trim(), "a b.mp3");
        assert_eq!(header(&app("a.mp3", 462.5)).trim(), "a.mp3  from 7:42.5");

        let mut long = app(&"long name ".repeat(30), 0.0);
        long.transport.problem = Some("no sound: broken".into());
        assert!(header(&long).starts_with(" long name long name"));
        assert!(
            header(&long).ends_with(" no sound: broken "),
            "{}",
            header(&long)
        );
    }

    #[test]
    fn times_are_cut_to_tenths() {
        for (t, text) in [
            (0.0, "0:00.0"),
            (0.3, "0:00.3"),
            (59.99, "0:59.9"),
            (60.0, "1:00.0"),
            (462.3, "7:42.3"),
            (5_400.0, "90:00.0"),
        ] {
            assert_eq!(format_time(t), text);
        }
    }

    /// Rows of the plot in which the envelope draws something.
    fn envelope_rows(audio: &Arc<AudioBuffer>) -> Vec<u16> {
        let (app, _) = app(audio);
        let screen = draw(&app, 100, 30);
        (3..29)
            .filter(|&y| row(&screen, y).chars().skip(1).any(|c| c != ' '))
            .collect()
    }

    #[test]
    fn the_envelope_fills_the_lane_unless_the_song_is_silent() {
        // Rows 3 to 28. Quiet and overloud songs look the same.
        for level in [0.01, 0.5, 1.3] {
            let rows = envelope_rows(&mono(sine(440.0, level, 1.0)));
            assert_eq!(rows, (3..29).collect::<Vec<_>>(), "{level}");
        }
        for samples in [vec![0.0; 44_100], sine(440.0, 0.000_5, 1.0), vec![0.0]] {
            assert_eq!(envelope_rows(&mono(samples)), [15, 16]);
        }
    }

    #[test]
    fn a_dc_offset_is_scaled_by_its_larger_side() {
        let lane = |x: f32| Lane::new(StemId::Mix, "Mix", &mono(vec![x; 1_000]));
        assert!((lane(-0.5).full_scale - 0.5 / HEADROOM).abs() < 1e-6);
        assert!((lane(0.5).full_scale - 0.5 / HEADROOM).abs() < 1e-6);
    }

    /// Stereo audio with these two channels.
    fn stereo(left: &[f32], right: &[f32]) -> AudioBuffer {
        let samples = left.iter().zip(right).flat_map(|(&l, &r)| [l, r]);
        AudioBuffer::new(SAMPLE_RATE, 2, samples.collect())
    }

    #[test]
    fn a_lane_shows_the_lowest_and_highest_sample_of_any_channel() {
        let tone = sine(441.0, 0.5, 1.0);
        let scaled = |gain: f32| tone.iter().map(|x| x * gain).collect::<Vec<_>>();
        let silence = vec![0.0; tone.len()];
        let expected = Lane::new(StemId::Mix, "Mix", &mono(tone.clone()));
        assert!((expected.full_scale - 0.5 / HEADROOM).abs() < 1e-4);
        for (name, audio) in [
            ("equal", stereo(&tone, &tone)),
            ("opposite", stereo(&tone, &scaled(-1.0))),
            ("left only", stereo(&tone, &silence)),
            ("right only", stereo(&silence, &tone)),
        ] {
            let lane = Lane::new(StemId::Mix, "Mix", &audio);
            assert!(
                (lane.full_scale - expected.full_scale).abs() < 1e-6,
                "{name}"
            );
            // Each column spans many periods, so its ends are the peaks.
            let columns = lane.envelope.query(0.0, 1.0, 50);
            for (a, b) in columns.iter().zip(expected.envelope.query(0.0, 1.0, 50)) {
                assert!(
                    (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
                    "{name}"
                );
            }
        }
    }

    /// A pretend sound device.
    struct Device {
        works: bool,
        unplugged: Arc<AtomicBool>,
        output: NullBackend,
    }

    impl Device {
        fn new(works: bool) -> Self {
            Self {
                works,
                unplugged: Arc::default(),
                output: NullBackend::new(),
            }
        }
    }

    impl Backend for Device {
        fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
            if self.works {
                self.output.start(render)
            } else {
                Err(PlaybackError::NoDevice)
            }
        }

        fn take_error(&mut self) -> Option<PlaybackError> {
            let unplugged = self.unplugged.swap(false, Ordering::Relaxed);
            unplugged.then(|| PlaybackError::Device("unplugged".into()))
        }
    }

    #[test]
    fn without_a_device_the_song_plays_silently() {
        let audio = ten_seconds();
        let start = Instant::now();
        let transport = Transport::on(Device::new(false), audio.clone(), start).unwrap();
        let mut app = App::new("song.wav".into(), 0.0, &audio, transport);
        assert_eq!(app.notice(), Some("no sound: no audio output device found"));
        let header = row(&draw(&app, 100, 30), 0);
        assert!(header.contains("no sound: no audio output device found"));

        press(&mut app, SPACE);
        app.tick(after(start, 1.0)).unwrap();
        assert_eq!(app.transport.position(), 1.0);
    }

    #[test]
    fn a_device_that_fails_later_is_replaced_at_the_same_position() {
        for playing in [true, false] {
            let audio = ten_seconds();
            let start = Instant::now();
            let device = Device::new(true);
            let (unplugged, output) = (device.unplugged.clone(), device.output.clone());
            let transport = Transport::on(device, audio.clone(), start).unwrap();
            let mut app = App::new("song.wav".into(), 0.0, &audio, transport);
            press(&mut app, KeyCode::Right);
            if playing {
                press(&mut app, SPACE);
            }
            // The device is the clock; the time that passes is not.
            output.advance(44_100);
            app.tick(after(start, 60.0)).unwrap();
            let position = if playing { 6.0 } else { 5.0 };
            assert_eq!(app.transport.position(), position);
            assert_eq!(app.notice(), None);

            unplugged.store(true, Ordering::Relaxed);
            app.tick(after(start, 61.0)).unwrap();
            assert_eq!(
                app.notice(),
                Some("no sound: audio output failed: unplugged")
            );
            assert_eq!(app.transport.position(), position);
            assert_eq!(app.transport.is_playing(), playing);
            app.tick(after(start, 62.0)).unwrap();
            let moved = if playing { 1.0 } else { 0.0 };
            assert_eq!(app.transport.position(), position + moved);
        }
    }

    /// A pretend device that is always a tenth of a second behind.
    #[derive(Clone, Default)]
    struct SlowDevice(Arc<Mutex<Option<RenderFn>>>);

    const LATENCY: usize = 4_410;

    impl Backend for SlowDevice {
        fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
            *self.0.lock().unwrap() = Some(render());
            Ok(())
        }
    }

    impl SlowDevice {
        fn advance(&self, frames: usize) {
            let mut render = self.0.lock().unwrap();
            render.as_mut().unwrap()(&mut vec![0.0; frames * 2], LATENCY as u64);
        }
    }

    #[test]
    fn space_works_while_the_last_sound_is_still_on_its_way() {
        let audio = mono(vec![0.1; 6 * 44_100]);
        let device = SlowDevice::default();
        let transport = Transport::on(device.clone(), audio.clone(), Instant::now()).unwrap();
        let mut app = App::new("song.wav".into(), 0.0, &audio, transport);
        let ending = |app: &App| {
            assert!(!app.transport.is_playing());
            let position = app.transport.position();
            assert!((5.8..6.0).contains(&position), "{position}");
        };
        press(&mut app, SPACE);
        device.advance(6 * 44_100);
        ending(&app);
        press(&mut app, SPACE);
        device.advance(44_100);
        assert!(app.transport.is_playing());
        assert!((app.transport.position() - 0.9).abs() < 0.01);

        // After a seek back from there, it plays on from the new position.
        device.advance(5 * 44_100);
        ending(&app);
        press(&mut app, KeyCode::Left);
        press(&mut app, SPACE);
        device.advance(44_100);
        assert!(app.transport.is_playing());
        let position = app.transport.position();
        assert!((1.7..1.9).contains(&position), "{position}");

        // A pause is not the end, however late it is.
        press(&mut app, SPACE);
        device.advance(44_100);
        let paused_at = app.transport.position();
        press(&mut app, SPACE);
        device.advance(44_100);
        assert!((app.transport.position() - paused_at - 0.9).abs() < 0.01);
    }

    #[test]
    fn records_what_was_played_and_the_pauses() {
        let audio = mono(sine(440.0, 0.5, 10.0));
        let start = Instant::now();
        let transport = Transport::silent(audio.clone(), true, start).unwrap();
        let mut app = App::new("song.wav".into(), 0.0, &audio, transport);
        app.tick(after(start, 1.0)).unwrap();
        press(&mut app, SPACE);
        app.tick(after(start, 2.0)).unwrap();
        let left = app.take_recording().channel(0);
        assert_eq!(left.len(), 88_200);
        assert!(left[..44_100].iter().all(|&x| x == 0.0));
        // After the fade-in.
        assert_eq!(left[44_100 + 300..], audio.samples[300..44_100]);
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn a_frame_takes_under_5_ms() {
        let (app, _) = app(&mono(white_noise(1, 0.5, 600.0)));
        let mut terminal = Terminal::new(TestBackend::new(200, 50)).unwrap();
        let frames = 200;
        let start = Instant::now();
        for _ in 0..frames {
            terminal
                .draw(|frame| {
                    app.render(frame);
                    ColorDepth::Indexed.quantize(frame.buffer_mut());
                })
                .unwrap();
        }
        let per_frame = start.elapsed() / frames;
        println!("{per_frame:?} per frame");
        assert!(per_frame.as_micros() < 5_000, "{per_frame:?} per frame");
    }

    fn any_key() -> impl Strategy<Value = Event> {
        let code = prop_oneof![
            Just(SPACE),
            Just(KeyCode::Left),
            Just(KeyCode::Right),
            Just(KeyCode::Up),
            Just(KeyCode::Down),
            Just(KeyCode::Tab),
            Just(KeyCode::Esc),
            Just(KeyCode::Enter),
            any::<char>().prop_map(KeyCode::Char),
            any::<u8>().prop_map(KeyCode::F),
        ];
        (code, any::<u8>()).prop_map(|(code, modifiers)| {
            Event::Key(KeyEvent::new(
                code,
                KeyModifiers::from_bits_truncate(modifiers),
            ))
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn random_keys_never_panic(
            frames in 0usize..200_000,
            events in prop::collection::vec((any_key(), 0.0f64..3.0), 0..40),
            width in 0u16..130,
            height in 0u16..40,
        ) {
            let audio = mono(vec![0.25; frames]);
            let (mut app, start) = app(&audio);
            let mut time = 0.0;
            for (event, pause) in events {
                app.update(&event);
                time += pause;
                app.tick(after(start, time)).unwrap();
                let position = app.transport.position();
                prop_assert!((0.0..=audio.duration()).contains(&position));
            }
            draw(&app, width, height);
        }
    }
}
