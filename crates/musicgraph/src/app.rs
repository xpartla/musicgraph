//! Application state: what keys do and what the screen shows.

use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mg_core::{AudioBuffer, BeatGrid, SAMPLE_RATE, Seconds, StemId};
use mg_dsp::envelope::EnvelopePyramid;
use mg_playback::{Backend, CpalBackend, Engine, NullBackend, PlaybackError, Track};
use mg_project::ProjectData;
use mg_tui::Theme;
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::clock::Clock;
use crate::lanes;
use crate::resynth::Equation;
use crate::views::{self, Lane, Scale, Scene, Strip, ViewCtx, Window, Zoom, overview};

/// The smallest terminal the program can use.
const MIN_COLS: u16 = 100;
const MIN_ROWS: u16 = 30;

/// The same at every zoom level. At the smallest width this leaves room for the
/// state, the times of a song of 99 minutes and the zoom level.
const HINTS: &str = "space play  ←/→ seek  ↑/↓ m s lane  123 +/- zoom  q quit ";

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
    /// The original recording, for the overview.
    mix: EnvelopePyramid,
    lanes: Vec<Lane>,
    beats: Option<BeatGrid>,
    /// Amplitude at the top and bottom edge of every lane.
    full_scale: f32,
    /// Index of the lane that lane keys act on. It is a shown one, if any is.
    focus: usize,
    /// Lanes that are far quieter than the mix are shown too.
    show_quiet: bool,
    scale: Scale,
    /// Heard in place of the focused lane, if the user asked for it.
    equation: Equation,
    theme: Theme,
    quit: bool,
}

impl App {
    /// Shows the stems of `project` and the loudness of `mix`, the recording they
    /// were made from. `transport` plays them.
    pub(crate) fn new(
        song: String,
        from: Seconds,
        mix: &AudioBuffer,
        mut project: ProjectData,
        transport: Transport,
    ) -> Self {
        let lanes = lanes::lanes(&mut project, mix);
        let mut app = Self {
            song,
            from,
            transport,
            mix: EnvelopePyramid::from_interleaved(&mix.samples, mix.channels, mix.sample_rate),
            full_scale: lanes::full_scale(&lanes),
            lanes: lanes.into_iter().map(Lane::new).collect(),
            beats: project.beats,
            focus: 0,
            show_quiet: false,
            scale: Scale::default(),
            equation: Equation::default(),
            theme: Theme::default(),
            quit: false,
        };
        app.keep_focus_visible();
        app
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
        let window = self.cycle_window(self.transport.position());
        let step = window.map_or(self.scale.seek_step(), |window| window.length());
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char(' ') => self.transport.toggle(),
            KeyCode::Left => self.transport.seek_by(-step),
            KeyCode::Right => self.transport.seek_by(step),
            KeyCode::Up => self.move_focus(false),
            KeyCode::Down => self.move_focus(true),
            KeyCode::Char('m') => self.with_focused(Transport::toggle_mute),
            KeyCode::Char('s') => self.with_focused(Transport::toggle_solo),
            KeyCode::Char('h') => {
                self.show_quiet = !self.show_quiet;
                self.keep_focus_visible();
            }
            KeyCode::Char('1') => self.scale.zoom = Zoom::Song,
            KeyCode::Char('2') => self.scale.zoom = Zoom::Phrase,
            KeyCode::Char('3') => self.scale.zoom = Zoom::Cycle,
            // The same key without Shift on many keyboards.
            KeyCode::Char('+' | '=') => self.scale.resize(true),
            KeyCode::Char('-') => self.scale.resize(false),
            KeyCode::Char('e') => self.toggle_equation(),
            KeyCode::Char('k') => self.change_terms(false),
            KeyCode::Char('K') => self.change_terms(true),
            _ => {}
        }
        // Another focus or zoom level ends it.
        if self.equation.stem() != self.equation_stem() {
            self.stop_equation();
        }
    }

    /// The part of the focused lane that Cycle zoom shows at `position`. `None` at
    /// the other zoom levels.
    fn cycle_window(&self, position: Seconds) -> Option<Window> {
        self.equation_stem()?;
        let lane = &self.lanes[self.focus].data;
        Some(Window::new(lane, self.scale.size(), position))
    }

    /// The stem whose equation is on the screen.
    fn equation_stem(&self) -> Option<StemId> {
        self.focused().filter(|_| self.scale.zoom == Zoom::Cycle)
    }

    fn toggle_equation(&mut self) {
        if self.equation.stem().is_some() {
            self.stop_equation();
        } else {
            self.start_equation();
        }
    }

    fn start_equation(&mut self) {
        if let Some(stem) = self.equation_stem() {
            let audio = Arc::clone(&self.lanes[self.focus].data.audio);
            self.equation.start(stem, audio, self.scale.terms());
        }
    }

    fn stop_equation(&mut self) {
        self.equation.stop();
        self.transport.restore();
    }

    fn change_terms(&mut self, more: bool) {
        let before = self.scale.terms();
        if self.equation_stem().is_some() {
            self.scale.change_terms(more);
        }
        if self.scale.terms() != before && self.equation.stem().is_some() {
            self.start_equation();
        }
    }

    fn is_shown(&self, index: usize) -> bool {
        let lane = self.lanes.get(index);
        lane.is_some_and(|lane| self.show_quiet || !lane.data.quiet)
    }

    /// The lane that lane keys act on, if any is shown.
    fn focused(&self) -> Option<StemId> {
        self.is_shown(self.focus)
            .then(|| self.lanes[self.focus].data.id)
    }

    fn with_focused(&mut self, change: fn(&mut Transport, StemId)) {
        if let Some(id) = self.focused() {
            change(&mut self.transport, id);
        }
    }

    /// Moves the focus to the next shown lane, if there is one in that direction.
    fn move_focus(&mut self, down: bool) {
        let next = if down {
            (self.focus + 1..self.lanes.len()).find(|&i| self.is_shown(i))
        } else {
            (0..self.focus).rev().find(|&i| self.is_shown(i))
        };
        self.focus = next.unwrap_or(self.focus);
    }

    /// Moves the focus away from a lane that is hidden: down, or else up.
    fn keep_focus_visible(&mut self) {
        if !self.is_shown(self.focus) {
            let before = self.focus;
            self.move_focus(true);
            if self.focus == before {
                self.move_focus(false);
            }
        }
    }

    /// Lets time pass; call once per frame, before drawing. Playback itself
    /// follows the audio clock and not the calls to this.
    pub(crate) fn tick(&mut self, now: Instant) -> Result<()> {
        match self.equation.poll() {
            Some((stem, Some(sound))) => self.transport.replace(stem, sound)?,
            Some((_, None)) => self.transport.restore(),
            None => {}
        }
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

    /// Draws one frame, at any size.
    pub(crate) fn render(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.width < MIN_COLS || area.height < MIN_ROWS {
            self.render_too_small(frame);
            return;
        }
        let [header, overview, lanes, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);

        // The columns that every plot, the ruler and the overview use.
        let overview = views::plot_columns(overview);
        let scene = Scene {
            scale: self.scale,
            cursor: self.transport.shown(),
            duration: self.transport.duration(),
            focus: self.focused(),
            full_scale: self.full_scale,
            theme: &self.theme,
            beats: self.beats.as_ref(),
        };
        let mut ctx = ViewCtx::new(&scene, overview.width);
        let window = self.cycle_window(scene.cursor);
        if let Some(window) = window {
            ctx.show_cycle(window, self.transport.is_playing(), self.equation.badge());
        }
        overview::render(frame, overview, &ctx, &self.mix);
        let shown: Vec<_> = (0..self.lanes.len())
            .filter(|&index| self.is_shown(index))
            .map(|index| {
                let lane = &self.lanes[index];
                Strip {
                    lane,
                    muted: self.transport.engine.is_muted(lane.data.id),
                    soloed: self.transport.engine.is_soloed(lane.data.id),
                }
            })
            .collect();
        views::render(frame, lanes, &ctx, &shown);
        let tempo = views::tempo(self.beats.as_ref(), self.transport.shown());
        let tempo = self.render_status(frame, status, window, tempo.unwrap_or_default());
        self.render_header(frame, header, &tempo);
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

    /// `tempo` goes to the right, if the song and a notice leave room for it.
    fn render_header(&self, frame: &mut Frame<'_>, area: Rect, tempo: &str) {
        let notice = self.notice().map(|text| format!(" {text} "));
        let notice = Line::from(notice.unwrap_or_default()).fg(self.theme.muted);
        // The song keeps at least half of the row.
        let room = (notice.width() as u16).min(area.width / 2);
        let tempo = if tempo.is_empty() {
            Line::default()
        } else {
            Line::from(format!("  {tempo} ")).fg(self.theme.text)
        };
        let free = area.width / 2 - room;
        let tempo_room = (tempo.width() as u16) * u16::from(tempo.width() <= usize::from(free));
        let [left, middle, right] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(tempo_room),
            Constraint::Length(room),
        ])
        .areas(area);
        let mut song = vec![" ".into(), self.song.as_str().fg(self.theme.text).bold()];
        if self.from > 0.0 {
            let from = format!("  from {}", format_time(self.from));
            song.push(from.fg(self.theme.dim));
        }
        let hidden = self.lanes.len() - (0..self.lanes.len()).filter(|&i| self.is_shown(i)).count();
        if hidden > 0 {
            let lanes = if hidden == 1 { "lane" } else { "lanes" };
            let hidden = format!("  {hidden} quiet {lanes} hidden, h shows");
            song.push(hidden.fg(self.theme.dim));
        }
        frame.render_widget(Line::from(song), left);
        frame.render_widget(tempo, middle);
        frame.render_widget(notice, right);
    }

    /// `tempo` comes after the zoom level, with the formula if there is room. It is
    /// returned if it does not fit at all. `cycle` is what Cycle zoom shows.
    fn render_status(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        cycle: Option<Window>,
        tempo: String,
    ) -> String {
        let state: Span<'_> = if self.transport.is_playing() {
            " ▶ playing ".fg(self.theme.guitar).bold()
        } else {
            " ❚❚ paused ".fg(self.theme.soloed).bold()
        };
        let time = format!(
            " {} / {}",
            format_time(self.transport.shown()),
            format_time(self.transport.duration())
        );
        let zoom = match cycle {
            Some(window) => format!("  Cycle {:.0} ms", window.length() * 1_000.0),
            None => format!("  {}", self.scale.label()),
        };
        let [left, right] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(Line::from(HINTS).width() as u16),
        ])
        .areas(area);
        let mut line = Line::from(vec![
            state,
            time.fg(self.theme.text),
            zoom.fg(self.theme.bar),
        ]);
        let mut rest = tempo;
        for text in [
            format!("  {rest} · {}", views::FORMULA),
            format!("  {rest}"),
        ] {
            // Two blanks stay free before the keys.
            let width = line.width() + Line::from(text.as_str()).width() + 2;
            if !rest.is_empty() && width <= usize::from(left.width) {
                line.push_span(text.fg(self.theme.text));
                rest.clear();
            }
        }
        frame.render_widget(line, left);
        frame.render_widget(HINTS.fg(self.theme.dim), right);
        rest
    }
}

/// Minutes, seconds and tenths, cut off and not rounded, like a clock.
fn format_time(t: Seconds) -> String {
    // Through milliseconds, because 0.3 s is slightly less than three tenths.
    let tenths = (t * 1_000.0).round() as u64 / 100;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// The recording and its stems, which the engine plays in its place as soon as
/// one of them is muted or soloed.
#[derive(Clone)]
pub(crate) struct Audio {
    mix: Arc<AudioBuffer>,
    stems: Vec<Track>,
}

impl Audio {
    pub(crate) fn new(mix: Arc<AudioBuffer>, project: &ProjectData) -> Self {
        let track = |(&id, audio): (_, &Arc<_>)| Track {
            id,
            audio: Arc::clone(audio),
        };
        Self {
            mix,
            stems: project.stems.iter().map(track).collect(),
        }
    }
}

/// Plays the song, on a sound device or silently in real time.
pub(crate) struct Transport {
    engine: Engine,
    /// Kept to go on without a device if it fails.
    audio: Audio,
    /// What is played in place of a stem, kept for the same reason.
    replaced: Option<(StemId, Arc<AudioBuffer>)>,
    /// Smooths the clock of a device.
    clock: Clock,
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
    pub(crate) fn open(audio: Audio, now: Instant) -> Result<Self, PlaybackError> {
        Self::on(CpalBackend::new(), audio, now)
    }

    fn on(
        backend: impl Backend + 'static,
        audio: Audio,
        now: Instant,
    ) -> Result<Self, PlaybackError> {
        match engine(backend, &audio) {
            Ok(engine) => Ok(Self {
                engine,
                audio,
                replaced: None,
                clock: Clock::new(0.0, now),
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
    pub(crate) fn silent(audio: Audio, record: bool, now: Instant) -> Result<Self, PlaybackError> {
        let mut output = NullBackend::new();
        if record {
            output = output.with_capture();
        }
        Ok(Self {
            engine: engine(output.clone(), &audio)?,
            audio,
            replaced: None,
            clock: Clock::new(0.0, now),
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
            let old = std::mem::replace(self, Self::silent(self.audio.clone(), false, now)?);
            self.problem = Some(no_sound(&e));
            for Track { id, .. } in &old.audio.stems {
                self.engine.set_mute(*id, old.engine.is_muted(*id));
                self.engine.set_solo(*id, old.engine.is_soloed(*id));
            }
            if let Some((stem, sound)) = old.replaced {
                self.replace(stem, sound)?;
            }
            self.engine.seek(position);
            self.started = playing;
            if playing {
                self.engine.play();
            }
        }
        self.clock.tick(now, self.position(), self.is_playing());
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
            self.seek(0.0);
        }
        self.engine.play();
        self.started = true;
    }

    /// Moves by `delta`, but not beyond either end.
    fn seek_by(&mut self, delta: Seconds) {
        self.seek(self.position() + delta);
        // After the end this leaves the engine paused somewhere else.
        self.started = self.is_playing();
    }

    fn seek(&mut self, t: Seconds) {
        self.engine.seek(t);
        self.clock.jump(self.position());
    }

    /// Plays `sound` in place of a stem.
    fn replace(&mut self, stem: StemId, sound: Arc<AudioBuffer>) -> Result<(), PlaybackError> {
        self.engine.replace_audio(stem, Arc::clone(&sound))?;
        self.replaced = Some((stem, sound));
        Ok(())
    }

    /// Plays every stem itself again.
    fn restore(&mut self) {
        if let Some((stem, _)) = self.replaced.take() {
            // Fails only for a stem that the engine does not have.
            let _ = self.engine.restore_audio(stem);
        }
    }

    fn toggle_mute(&mut self, stem: StemId) {
        self.engine.set_mute(stem, !self.engine.is_muted(stem));
    }

    fn toggle_solo(&mut self, stem: StemId) {
        self.engine.set_solo(stem, !self.engine.is_soloed(stem));
    }

    fn is_playing(&self) -> bool {
        self.engine.is_playing()
    }

    /// The audio clock. Seeks start from here.
    fn position(&self) -> Seconds {
        self.engine.position()
    }

    /// The position to show. The silent clock moves evenly by itself.
    fn shown(&self) -> Seconds {
        if self.silent.is_some() {
            self.position()
        } else {
            self.clock.position().clamp(0.0, self.duration())
        }
    }

    fn duration(&self) -> Seconds {
        self.engine.duration()
    }
}

fn engine(backend: impl Backend + 'static, audio: &Audio) -> Result<Engine, PlaybackError> {
    Engine::new(backend, Some(audio.mix.clone()), audio.stems.clone())
}

fn no_sound(e: &PlaybackError) -> String {
    format!("no sound: {e}")
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use mg_core::testsignal::{HarmonicTone, click_track, kick, sine, white_noise};
    use mg_core::{PitchFrame, PitchTrack};
    use mg_playback::RenderFn;
    use mg_project::{Cache, FakeSeparator, Request, StemSource};
    use mg_tui::{ColorDepth, EnvelopeWidget};
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;
    use crate::lanes::HEADROOM;

    fn mono(samples: Vec<f32>) -> Arc<AudioBuffer> {
        Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, samples))
    }

    fn project(stems: &[(StemId, &Arc<AudioBuffer>)]) -> ProjectData {
        ProjectData {
            source: "song.wav".into(),
            range: (0.0, f64::INFINITY),
            model: "test".into(),
            stems: stems.iter().map(|&(id, a)| (id, a.clone())).collect(),
            pitch: BTreeMap::new(),
            beats: None,
            drums: None,
            chords: None,
        }
    }

    /// A project whose only stem is the whole song.
    fn one_stem(audio: &Arc<AudioBuffer>) -> ProjectData {
        project(&[(StemId::Other, audio)])
    }

    /// What plays a song that is its own only stem.
    fn sound(audio: &Arc<AudioBuffer>) -> Audio {
        Audio::new(audio.clone(), &one_stem(audio))
    }

    fn app_on(audio: &Arc<AudioBuffer>, transport: Transport) -> App {
        App::new("song.wav".into(), 0.0, audio, one_stem(audio), transport)
    }

    /// An app on the silent backend, and the time it was started.
    fn app(audio: &Arc<AudioBuffer>) -> (App, Instant) {
        let now = Instant::now();
        let transport = Transport::silent(sound(audio), false, now).unwrap();
        (app_on(audio, transport), now)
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

    /// [`draw`], once the views have computed everything they show.
    fn draw_finished(app: &App, width: u16, height: u16) -> TestBackend {
        let start = Instant::now();
        loop {
            let screen = draw(app, width, height);
            if app.lanes.iter().all(Lane::is_idle) {
                return screen;
            }
            assert!(start.elapsed().as_secs() < 60, "still computing");
            std::thread::sleep(Duration::from_millis(1));
        }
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
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, SPACE);
        app.tick(after(start, 2.0)).unwrap();
        assert_eq!(app.transport.position(), 2.0);

        let screen = draw(&app, 100, 30);
        insta::assert_snapshot!("two_seconds_100x30", screen);
        // 99 columns, after the bar on the left, show ten seconds: 2 s falls into
        // the twentieth. Rows 2 and 4 to 28 hold the ruler and the plot.
        for y in [2, 4, 16, 28] {
            assert_eq!(cursor_columns(&screen, y), [20], "row {y}");
        }
        // So does the tick of the ruler.
        assert!(row(&screen, 2).contains("│0:02"), "{}", row(&screen, 2));
        assert_eq!(row(&screen, 2).chars().position(|c| c == '2'), Some(24));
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
        press(&mut app, KeyCode::Char('1'));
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
        press(&mut app, KeyCode::Char('1'));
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
            assert!(!screen.contains("Other"));
        }
        assert!(draw(&app, 100, 30).to_string().contains("▸Other"));
        for (width, height) in [(0, 0), (1, 1), (5, 50), (300, 1)] {
            draw(&app, width, height);
        }
    }

    #[test]
    fn the_header_names_the_song_and_its_range() {
        let audio = ten_seconds();
        let now = Instant::now();
        let app = |song: &str, from| {
            let transport = Transport::silent(sound(&audio), false, now).unwrap();
            App::new(song.into(), from, &audio, one_stem(&audio), transport)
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
        let (mut app, _) = app(audio);
        press(&mut app, KeyCode::Char('1'));
        let screen = draw(&app, 100, 30);
        (4..29)
            .filter(|&y| row(&screen, y).chars().skip(1).any(|c| c != ' '))
            .collect()
    }

    #[test]
    fn the_envelope_fills_the_lane_unless_the_song_is_silent() {
        // Rows 4 to 28. Quiet and overloud songs look the same.
        for level in [0.01, 0.5, 1.3] {
            let rows = envelope_rows(&mono(sine(440.0, level, 1.0)));
            assert_eq!(rows, (4..29).collect::<Vec<_>>(), "{level}");
        }
        for samples in [vec![0.0; 44_100], sine(440.0, 0.000_5, 1.0), vec![0.0]] {
            assert_eq!(envelope_rows(&mono(samples)), [16]);
        }
    }

    #[test]
    fn a_dc_offset_is_scaled_by_its_larger_side() {
        let app = |x: f32| app(&mono(vec![x; 1_000])).0;
        assert!((app(-0.5).full_scale - 0.5 / HEADROOM).abs() < 1e-6);
        assert!((app(0.5).full_scale - 0.5 / HEADROOM).abs() < 1e-6);
    }

    /// Stereo audio with these two channels.
    fn stereo(left: &[f32], right: &[f32]) -> Arc<AudioBuffer> {
        let samples = left.iter().zip(right).flat_map(|(&l, &r)| [l, r]);
        Arc::new(AudioBuffer::new(SAMPLE_RATE, 2, samples.collect()))
    }

    #[test]
    fn a_lane_shows_the_lowest_and_highest_sample_of_any_channel() {
        let tone = sine(441.0, 0.5, 1.0);
        let scaled = |gain: f32| tone.iter().map(|x| x * gain).collect::<Vec<_>>();
        let silence = vec![0.0; tone.len()];
        let (expected, _) = app(&mono(tone.clone()));
        assert!((expected.full_scale - 0.5 / HEADROOM).abs() < 1e-4);
        for (name, audio) in [
            ("equal", stereo(&tone, &tone)),
            ("opposite", stereo(&tone, &scaled(-1.0))),
            ("left only", stereo(&tone, &silence)),
            ("right only", stereo(&silence, &tone)),
        ] {
            let (app, _) = app(&audio);
            assert!(
                (app.full_scale - expected.full_scale).abs() < 1e-6,
                "{name}"
            );
            // Each column spans many periods, so its ends are the peaks.
            let columns = |app: &App| app.lanes[0].data.envelope.query(0.0, 1.0, 50);
            for (a, b) in columns(&app).iter().zip(columns(&expected)) {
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
        let transport = Transport::on(Device::new(false), sound(&audio), start).unwrap();
        let mut app = app_on(&audio, transport);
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
            let transport = Transport::on(device, sound(&audio), start).unwrap();
            let mut app = app_on(&audio, transport);
            press(&mut app, KeyCode::Char('1'));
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
        let transport = Transport::on(device.clone(), sound(&audio), Instant::now()).unwrap();
        let mut app = app_on(&audio, transport);
        press(&mut app, KeyCode::Char('1'));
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
        let transport = Transport::silent(sound(&audio), true, start).unwrap();
        let mut app = app_on(&audio, transport);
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

    // The width of the plot is 99 columns at 100, and 159 at 160.
    const MINIMUM: (u16, u16) = (100, 30);
    const USUAL: (u16, u16) = (160, 45);

    /// The first row of the first lane's plot, and the overview's row.
    const PLOT: u16 = 4;
    const OVERVIEW: u16 = 1;

    fn app_with(mix: &Arc<AudioBuffer>, stems: &[(StemId, &Arc<AudioBuffer>)]) -> (App, Instant) {
        let now = Instant::now();
        let project = project(stems);
        let transport = Transport::silent(Audio::new(mix.clone(), &project), false, now).unwrap();
        (
            App::new("song.wav".into(), 0.0, mix, project, transport),
            now,
        )
    }

    /// A stereo song whose vocals, drums and bass differ, and its app.
    fn trio(seconds: f64) -> (App, Instant) {
        let vocals = mono(sine(440.0, 0.4, seconds));
        let drums = mono(click_track(120.0, seconds));
        let bass = mono(sine(110.0, 0.2, seconds));
        let mix = mono(
            (0..vocals.samples.len())
                .map(|i| vocals.samples[i] + drums.samples[i] + bass.samples[i])
                .collect(),
        );
        app_with(
            &mix,
            &[
                (StemId::Drums, &drums),
                (StemId::Bass, &bass),
                (StemId::Vocals, &vocals),
            ],
        )
    }

    fn titles(screen: &TestBackend) -> Vec<String> {
        let rows = (3..screen.buffer().area.height - 1).map(|y| row(screen, y));
        rows.filter(|row| row.starts_with("▌ ") || row.starts_with("▌▸"))
            .map(|row| row[3..].trim_start_matches('▸').trim_start().to_owned())
            .filter_map(|row| row.split("  ").next().map(str::to_owned))
            .filter(|title| title.starts_with(char::is_alphabetic))
            .collect()
    }

    /// The plot of a single lane as text, without the cursor.
    fn picture(screen: &TestBackend) -> Vec<String> {
        let rows = screen.buffer().area.height;
        (PLOT..rows - 1).map(|y| row(screen, y)).collect()
    }

    /// For each column of dots in the plot of a single lane, the number of dots
    /// from the centre line upwards.
    fn heights(screen: &TestBackend) -> Vec<usize> {
        let rows = picture(screen);
        let dots = rows.len() * 4;
        let width = usize::from(screen.buffer().area.width);
        let is_set = |x: usize, y: usize| {
            let symbol = rows[y / 4].chars().nth(x / 2 + 1).unwrap();
            let bits = (symbol as u32).saturating_sub(0x2800);
            let places = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
            bits & places[y % 4][x % 2] != 0
        };
        (0..(width - 1) * 2)
            .map(|x| (0..dots / 2).filter(|&y| is_set(x, y)).count())
            .collect()
    }

    /// A kick every half second.
    fn kicks(seconds: usize) -> Arc<AudioBuffer> {
        let mut samples = vec![0.0; seconds * 44_100];
        for hit in samples.chunks_mut(22_050) {
            for (sample, kick) in hit.iter_mut().zip(kick()) {
                *sample = kick;
            }
        }
        mono(samples)
    }

    /// An app with this as its drums, the lane that is an envelope at Phrase zoom
    /// as long as there is no analysis.
    fn drums(audio: &Arc<AudioBuffer>) -> (App, Instant) {
        app_with(audio, &[(StemId::Drums, audio)])
    }

    /// Two seconds of samples that all have the same size.
    fn square(level: f32) -> Vec<f32> {
        (0..88_200)
            .map(|i| if i % 2 == 0 { level } else { -level })
            .collect()
    }

    /// Two seconds with the same peaks as `square(0.8)` and a quarter of its RMS:
    /// two of 64 samples are as large.
    fn sparse() -> Vec<f32> {
        let small = ((0.04 * 64.0 - 2.0 * 0.64) / 62.0_f32).sqrt();
        let level = |i: usize| if i % 64 < 2 { 0.8 } else { small };
        (0..88_200)
            .map(|i| if i % 2 == 0 { level(i) } else { -level(i) })
            .collect()
    }

    #[test]
    fn each_zoom_level_has_its_picture() {
        for (key, name) in [('1', "song"), ('2', "phrase"), ('3', "cycle")] {
            let (mut app, start) = trio(20.0);
            press(&mut app, KeyCode::Char(key));
            press(&mut app, KeyCode::Down);
            press(&mut app, SPACE);
            app.tick(after(start, 8.02)).unwrap();
            let screen = draw_finished(&app, 100, 30);
            insta::assert_snapshot!(format!("{name}_100x30"), screen);
        }
    }

    #[test]
    fn phrase_zoom_shows_nothing_outside_the_song() {
        for (seconds, position, name) in [
            (20.0, 0.0, "start"),
            (20.0, 9.7, "middle"),
            (20.0, 20.0, "end"),
            (1.0, 0.4, "short"),
        ] {
            let (mut app, _) = trio(seconds);
            app.transport.seek(position);
            let screen = draw_finished(&app, 100, 30);
            insta::assert_snapshot!(format!("phrase_{name}_100x30"), screen);

            // 6 s in 99 columns, of which 33 are before the position.
            let start = 34.0 - (position / 6.0 * 99.0 + 1e-6_f64).floor();
            let song = start..start + (seconds / 6.0 * 99.0 - 1e-6_f64).ceil();
            for y in 2..29 {
                let is_title = row(&screen, y)
                    .chars()
                    .nth(2)
                    .is_some_and(char::is_alphabetic);
                if y != 2 && is_title {
                    continue;
                }
                // The ruler and the drums, which are the last lane, have only the
                // cursor. The spectrogram of the others fills the song.
                let is_pitched = (4..20).contains(&y);
                let colored: Vec<u16> = (1..100)
                    .filter(|&x| x == 34 || is_pitched && song.contains(&f64::from(x)))
                    .collect();
                assert_eq!(cursor_columns(&screen, y), colored, "{name} {y}");
                let shown = row(&screen, y);
                // The name of a note stands at the left edge, whatever the time is.
                let names = ["C2", "C3", "C4", "C5", "C6"];
                let has_name = is_pitched && names.iter().any(|name| shown[3..].starts_with(name));
                for (x, c) in shown.chars().enumerate().skip(if has_name { 3 } else { 1 }) {
                    if !song.contains(&(x as f64)) {
                        assert_eq!(c, ' ', "{name} {x} {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_tempo_is_in_the_status_row_or_else_at_the_top() {
        let (mut app, _) = trio(20.0);
        let rows = |app: &App, width: u16| {
            let screen = draw(app, width, 30);
            [row(&screen, 0), row(&screen, 29)].map(|row| row.trim_end().to_owned())
        };
        assert!(!rows(&app, 160).concat().contains("BPM"));
        app.beats = Some(BeatGrid {
            bpm: 120.0,
            beats: (0..40).map(|i| f64::from(i) * 0.5).collect(),
            downbeats: (0..40).step_by(4).collect(),
            beats_per_bar: 4,
        });
        app.transport.seek(3.2);
        let short = "120.0 BPM · bar 2 beat 3";
        let full = format!("  Phrase 6 s  {short} · tₙ = t₀ + 60n/BPM  ");
        // The keys, the state with the times, and the rest.
        let needed = (HINTS.chars().count() + 27 + full.chars().count()) as u16;
        for (width, status, top) in [
            (needed, full.as_str(), ""),
            (needed - 1, &format!("  Phrase 6 s  {short}  "), ""),
            (needed - 20, &format!("  Phrase 6 s  {short}  "), ""),
            (needed - 21, "  Phrase 6 s  ", short),
            (100, "  Phrase 6 s  ", short),
        ] {
            let [header, bottom] = rows(&app, width);
            assert!(bottom.contains(status), "{width}: {bottom}");
            assert!(bottom.ends_with(HINTS.trim_end()), "{width}: {bottom}");
            assert_eq!(bottom.contains("BPM"), top.is_empty(), "{width}");
            assert_eq!(
                header.trim_start_matches(" song.wav").trim(),
                top,
                "{width}"
            );
        }
        // A notice is more important, and the song keeps half of the row.
        app.transport.problem = Some("no sound".into());
        assert!(rows(&app, 100)[0].ends_with(&format!("  {short}  no sound")));
        app.transport.problem = Some("no sound: it is broken".into());
        assert!(!rows(&app, 100)[0].contains("BPM"));
        assert!(rows(&app, 100)[0].ends_with("no sound: it is broken"));
    }

    #[test]
    fn lanes_are_in_order_and_the_focus_moves_through_them() {
        let (mut app, _) = trio(1.0);
        let focus = |app: &App| {
            let screen = draw(app, 100, 30);
            assert_eq!(titles(&screen), ["Vocals", "Bass", "Drums"]);
            let marked = (3..29).find_map(|y| {
                let row = row(&screen, y);
                Some(row.strip_prefix("▌▸")?.split(' ').next()?.to_owned())
            });
            marked.unwrap()
        };
        assert_eq!(focus(&app), "Vocals");
        for (code, title) in [
            (KeyCode::Up, "Vocals"),
            (KeyCode::Down, "Bass"),
            (KeyCode::Down, "Drums"),
            (KeyCode::Down, "Drums"),
            (KeyCode::Up, "Bass"),
        ] {
            press(&mut app, code);
            assert_eq!(focus(&app), title);
        }
    }

    #[test]
    fn mute_and_solo_reach_the_engine_and_the_badges() {
        let (mut app, _) = trio(1.0);
        press(&mut app, KeyCode::Down);
        let state = |app: &App| {
            let ids = [StemId::Vocals, StemId::Bass, StemId::Drums];
            let engine = &app.transport.engine;
            let set = ids.map(|id| (engine.is_muted(id), engine.is_soloed(id)));
            // Titles without the readouts.
            let titles = titles(&draw(app, 100, 30));
            (set, titles)
        };
        let off = (false, false);
        for (key, bass, title) in [
            ('m', (true, false), "Bass [M]"),
            ('s', (true, true), "Bass [M] [S]"),
            ('m', (false, true), "Bass [S]"),
            ('s', off, "Bass"),
        ] {
            press(&mut app, KeyCode::Char(key));
            let expected = [off, bass, off];
            assert_eq!(state(&app).0, expected);
            assert_eq!(state(&app).1, ["Vocals", title, "Drums"]);
        }
    }

    #[test]
    fn quiet_lanes_are_hidden_until_asked_for() {
        let loud = mono(sine(440.0, 0.5, 1.0));
        let quiet = mono(sine(440.0, 0.001, 1.0));
        let stems = [
            (StemId::Vocals, &quiet),
            (StemId::Bass, &loud),
            (StemId::Drums, &loud),
            (StemId::Other, &quiet),
        ];
        let (mut app, _) = app_with(&loud, &stems);
        let header = |app: &App| row(&draw(app, 100, 30), 0).trim().to_owned();
        assert_eq!(titles(&draw(&app, 100, 30)), ["Bass", "Drums"]);
        assert_eq!(app.focused(), Some(StemId::Bass));
        assert_eq!(header(&app), "song.wav  2 quiet lanes hidden, h shows");
        // The focus skips hidden lanes and never leaves the shown ones.
        press(&mut app, KeyCode::Up);
        assert_eq!(app.focused(), Some(StemId::Bass));

        press(&mut app, KeyCode::Char('h'));
        assert_eq!(
            titles(&draw(&app, 100, 30)),
            ["Vocals", "Bass", "Drums", "Other"]
        );
        assert_eq!(header(&app), "song.wav");
        assert_eq!(app.focused(), Some(StemId::Bass));
        for _ in 0..3 {
            press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.focused(), Some(StemId::Other));
        // Its lane goes, and nothing is below it.
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.focused(), Some(StemId::Drums));

        let (app, _) = app_with(&loud, &[(StemId::Bass, &loud), (StemId::Other, &quiet)]);
        assert_eq!(header(&app), "song.wav  1 quiet lane hidden, h shows");
    }

    #[test]
    fn with_every_lane_hidden_lane_keys_do_nothing() {
        let loud = mono(sine(440.0, 0.5, 1.0));
        let quiet = mono(sine(440.0, 0.001, 1.0));
        let (mut app, _) = app_with(&loud, &[(StemId::Bass, &quiet), (StemId::Other, &quiet)]);
        assert_eq!(app.focused(), None);
        for code in ['m', 's', '3'].map(KeyCode::Char) {
            press(&mut app, code);
            draw(&app, 100, 30);
        }
        assert!(!app.transport.engine.is_muted(StemId::Bass));
        assert!(!app.transport.engine.is_soloed(StemId::Bass));
        press(&mut app, KeyCode::Char('h'));
        assert_eq!(app.focused(), Some(StemId::Bass));
    }

    #[test]
    fn another_window_length_keeps_the_cursor_in_place() {
        let (mut app, _) = trio(30.0);
        app.transport.seek(12.3);
        let mut seen = Vec::new();
        for key in ['+', '=', '+', '-', '-', '-', '-'] {
            press(&mut app, KeyCode::Char(key));
            let screen = draw(&app, 100, 30);
            assert_eq!(cursor_columns(&screen, 28), [34]);
            let status = row(&screen, 29);
            assert!(status.contains("0:12.3 / 0:30.0  Phrase"), "{status}");
            let length = status.split("Phrase ").nth(1).unwrap();
            seen.push(length.split(" s").next().unwrap().to_owned());
        }
        assert_eq!(seen, ["10", "15", "20", "15", "10", "6", "4"]);
    }

    #[test]
    fn arrows_follow_the_zoom_level() {
        let (mut app, _) = trio(30.0);
        for (key, step) in [('1', 5.0), ('2', 3.0), ('3', 0.02)] {
            app.transport.seek(10.0);
            press(&mut app, KeyCode::Char(key));
            press(&mut app, KeyCode::Right);
            let moved = app.transport.position() - 10.0;
            assert!((moved - step).abs() < 1e-4, "{key}: {moved}");
            press(&mut app, KeyCode::Left);
            assert!((app.transport.position() - 10.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_kick_track_scrolls_smoothly_past_the_cursor() {
        for (width, height) in [MINIMUM, USUAL] {
            let (mut app, start) = drums(&kicks(10));
            press(&mut app, SPACE);
            let mut pictures = HashSet::new();
            let cursor = (width - 1) / 3 + 1;
            for frame in 0..=30 {
                app.tick(after(start, f64::from(frame) / 30.0)).unwrap();
                let screen = draw(&app, width, height);
                assert_eq!(cursor_columns(&screen, PLOT + 5), [cursor]);
                pictures.insert(picture(&screen));
            }
            assert!(pictures.len() >= 15, "{} at {width}", pictures.len());
        }
    }

    #[test]
    fn neighbouring_kicks_are_apart() {
        let (mut app, start) = drums(&kicks(10));
        press(&mut app, SPACE);
        for frame in 0..=30 {
            app.tick(after(start, 3.0 + f64::from(frame) / 30.0))
                .unwrap();
            // The taller of the two dots in a cell.
            let heights = heights(&draw(&app, 100, 30));
            let cells: Vec<_> = heights.chunks(2).map(|c| c[0].max(c[1])).collect();
            let hit = *cells.iter().max().unwrap();
            assert!(hit > 40);
            // Runs of low columns between hits, without those at the edges.
            let shown: String = cells
                .iter()
                .map(|&h| if h * 4 < hit { '.' } else { '#' })
                .collect();
            let gaps: Vec<_> = shown
                .trim_matches('.')
                .split('#')
                .filter(|gap| !gap.is_empty())
                .collect();
            assert!((10..=12).contains(&gaps.len()), "{shown}");
            assert!(gaps.iter().all(|gap| gap.len() >= 3), "{shown}");
        }
    }

    #[test]
    fn the_body_shows_average_loudness_and_the_peaks_stay() {
        let (mut app, _) = app(&mono([square(0.8), sparse()].concat()));
        press(&mut app, KeyCode::Char('1'));
        let screen = draw(&app, 100, 30);
        // Away from the seam: 198 columns of dots show 4 s.
        let peaks = heights(&screen);
        assert!(
            peaks[..97]
                .iter()
                .chain(&peaks[101..])
                .all(|&h| h.abs_diff(peaks[0]) <= 1)
        );
        assert!((46..=49).contains(&peaks[0]), "{}", peaks[0]);

        // The peaks fill the cell in which the body ends, so its height is
        // measured on a drawing without them.
        let lane = &app.lanes[0].data;
        let rms = lane.envelope.query_rms(0.0, 4.0, 198);
        let nothing = [(f32::NAN, f32::NAN)];
        let body = EnvelopeWidget::new(&nothing, Color::White)
            .full_scale(app.full_scale)
            .body(&rms);
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(body, Rect::new(1, PLOT, 99, 25)))
            .unwrap();
        let body = heights(terminal.backend());
        let (loud, quiet) = (body[20], body[180]);
        assert!(loud >= 46, "{loud}");
        assert!(
            (quiet as f64 - loud as f64 / 4.0).abs() <= 1.0,
            "{quiet} {loud}"
        );

        // On the screen the cells up to that height have the full colour.
        let solid = app.theme.stem(StemId::Other);
        let rows = |x: u16| {
            (PLOT..29)
                .filter(|&y| screen.buffer()[(x, y)].fg == solid)
                .count()
        };
        // Up and down, and the centre is in the middle of a cell.
        assert_eq!(rows(10), ((loud - 2).div_ceil(4)) * 2 + 1);
        assert_eq!(rows(90), ((quiet - 2).div_ceil(4)) * 2 + 1);
        assert!(screen.buffer()[(90, PLOT + 3)].symbol() != " ");
    }

    fn level(symbol: &str) -> usize {
        " ▁▂▃▄▅▆▇"
            .chars()
            .position(|c| symbol.starts_with(c))
            .unwrap()
    }

    #[test]
    fn the_overview_shows_loud_and_quiet_parts() {
        let (app, _) = app(&mono([square(0.8), sparse()].concat()));
        let screen = draw(&app, 100, 30);
        let levels: Vec<_> = (1..100)
            .map(|x| level(screen.buffer()[(x, OVERVIEW)].symbol()))
            .collect();
        assert!(levels[..49].iter().all(|&l| l == 7), "{levels:?}");
        assert!(
            levels[51..].iter().all(|&l| l > 0 && l + 4 <= 7),
            "{levels:?}"
        );
        assert_eq!(screen.buffer()[(0, OVERVIEW)].symbol(), " ");
    }

    #[test]
    fn the_overview_ignores_mute_and_shows_digital_silence_as_empty() {
        let song = mono([vec![0.0; 88_200], sine(440.0, 0.5, 2.0)].concat());
        let (mut app, _) = app(&song);
        let before = row(&draw(&app, 100, 30), OVERVIEW);
        assert_eq!(
            before[1..].chars().take(48).filter(|&c| c == ' ').count(),
            48
        );
        assert!(before.ends_with("▇▇▇"));
        press(&mut app, KeyCode::Char('m'));
        assert_eq!(row(&draw(&app, 100, 30), OVERVIEW), before);
    }

    #[test]
    fn opposite_channels_look_like_equal_ones() {
        let tone = square(0.4);
        let opposite: Vec<f32> = tone.iter().map(|x| -x).collect();
        // The envelope and the spectrogram.
        for key in ['1', '2'] {
            let screens = [&tone, &opposite].map(|right| {
                let (mut app, _) = app(&stereo(&tone, right));
                assert!(!app.lanes[0].data.quiet);
                press(&mut app, KeyCode::Char(key));
                draw_finished(&app, 100, 30)
            });
            assert_eq!(titles(&screens[1]), ["Other"]);
            assert_eq!(level(screens[1].buffer()[(50, OVERVIEW)].symbol()), 7);
            // Symbols and colours of the plot and of the strip.
            assert_eq!(screens[0].buffer(), screens[1].buffer());
        }
    }

    /// The cells of the overview by their colours: `.` outside the window, `w`
    /// inside and `p` for the position.
    fn overview(screen: &TestBackend, theme: &Theme) -> String {
        let buffer = screen.buffer();
        let kind = |x| {
            let cell = &buffer[(x, OVERVIEW)];
            match cell.bg {
                Color::Reset => '.',
                color if color == theme.cursor => 'p',
                _ => 'w',
            }
        };
        (1..buffer.area.width).map(kind).collect()
    }

    #[test]
    fn window_and_position_stand_out_in_loud_and_silent_songs() {
        for samples in [square(0.5).repeat(10), vec![0.0; 882_000]] {
            let (mut app, _) = app(&mono(samples));
            app.transport.seek(10.0);
            let screen = draw(&app, 100, 30);
            let kinds = overview(&screen, &app.theme);
            let colors = |kind| {
                let x = kinds.find(kind).unwrap() as u16 + 1;
                let cell = &screen.buffer()[(x, OVERVIEW)];
                (cell.fg, cell.bg)
            };
            let (outside, window, position) = (colors('.'), colors('w'), colors('p'));
            // Symbol and background both, and so they do with 256 colours.
            for (a, b) in [(outside, window), (window, position), (outside, position)] {
                assert_ne!(a.0, b.0);
                assert_ne!(a.1, b.1);
            }
            let mut buffer = screen.buffer().clone();
            ColorDepth::Indexed.quantize(&mut buffer);
            let quantized = ['.', 'w', 'p'].map(|kind| {
                let cell = &buffer[(kinds.find(kind).unwrap() as u16 + 1, OVERVIEW)];
                (cell.fg, cell.bg)
            });
            assert_eq!(HashSet::from(quantized.map(|c| c.0)).len(), 3);
            assert_eq!(HashSet::from(quantized.map(|c| c.1)).len(), 3);
        }
    }

    #[test]
    fn the_overview_marks_position_and_window() {
        let (mut app, _) = trio(99.0);
        // One column for each second. The window of 6 s reaches from 2 s before the
        // position to 4 s after it, less up to 0.06 s for whole columns.
        for (key, position, first, cell, end) in [
            ('1', 0.0, 0, 0, 99),
            ('1', 50.5, 0, 50, 99),
            ('1', 99.0, 0, 98, 99),
            ('2', 0.0, 0, 0, 4),
            ('2', 50.5, 48, 50, 55),
            ('2', 99.0, 96, 98, 99),
            ('3', 0.0, 0, 0, 1),
            ('3', 50.5, 50, 50, 51),
            ('3', 50.99, 50, 50, 52),
            ('3', 99.0, 98, 98, 99),
        ] {
            press(&mut app, KeyCode::Char(key));
            app.transport.seek(position);
            let expected: String = (0..99)
                .map(|x| match x {
                    _ if x == cell => 'p',
                    _ if (first..end).contains(&x) => 'w',
                    _ => '.',
                })
                .collect();
            let shown = overview(&draw(&app, 100, 30), &app.theme);
            assert_eq!(shown, expected, "{key} at {position}");
        }
    }

    #[test]
    fn a_seek_shows_at_once_and_a_paused_song_stands_still() {
        for key in ['1', '2', '3'] {
            let (mut app, start) = trio(30.0);
            press(&mut app, KeyCode::Char(key));
            // The picture moves, or the cursor in it.
            let plots = |screen: &TestBackend| screen.buffer().content[400..2_900].to_vec();
            let before = draw(&app, 100, 30);
            app.transport.seek(20.25);
            // No tick in between: the very next frame.
            let after_seek = draw(&app, 100, 30);
            assert!(row(&after_seek, 29).contains("0:20.2 / 0:30.0"));
            assert!(plots(&after_seek) != plots(&before), "{key}");
            app.tick(after(start, 0.5)).unwrap();
            let one = draw_finished(&app, 100, 30);
            app.tick(after(start, 5.0)).unwrap();
            assert_eq!(one.buffer(), draw(&app, 100, 30).buffer());
            // The drums need nothing from the background.
            let drums = |screen: &TestBackend| screen.buffer().content[2_100..].to_vec();
            assert_eq!(drums(&one), drums(&after_seek), "{key}");
        }
    }

    #[test]
    fn a_device_that_moves_in_blocks_scrolls_evenly() {
        const BLOCK: usize = 2_048;
        let audio = mono(white_noise(1, 0.5, 30.0));
        let start = Instant::now();
        let device = Device::new(true);
        let output = device.output.clone();
        let transport = Transport::on(device, sound(&audio), start).unwrap();
        let mut app = app_on(&audio, transport);
        press(&mut app, SPACE);
        let mut sent = 0;
        let mut frame = |app: &mut App, frame: u32| {
            let t = f64::from(frame) / 30.0;
            while (sent * BLOCK) as f64 / 44_100.0 <= t {
                output.advance(BLOCK);
                sent += 1;
            }
            app.tick(after(start, t)).unwrap();
        };
        frame(&mut app, 0);
        let mut last = app.transport.shown();
        for i in 1..90 {
            frame(&mut app, i);
            let step = (app.transport.shown() - last) * 30.0;
            assert!(i < 3 || (0.5..=1.5).contains(&step), "{step} in frame {i}");
            last = app.transport.shown();
        }
        assert_ne!(last, app.transport.position());

        // A seek starts from the clock, not from what is shown, and shows at once.
        let clock = app.transport.position();
        press(&mut app, KeyCode::Right);
        assert!((app.transport.position() - clock - 3.0).abs() < 1e-4);
        assert_eq!(app.transport.shown(), app.transport.position());
        let status = row(&draw(&app, 100, 30), 29);
        assert!(status.contains(&format_time(clock + 3.0)), "{status}");

        // Paused, it settles on the clock.
        press(&mut app, SPACE);
        for i in 90..100 {
            frame(&mut app, i);
        }
        assert_eq!(app.transport.shown(), app.transport.position());
    }

    #[test]
    fn another_output_keeps_mute_and_solo() {
        let audio = ten_seconds();
        let start = Instant::now();
        let device = Device::new(true);
        let unplugged = device.unplugged.clone();
        let project = || project(&[(StemId::Bass, &audio), (StemId::Drums, &audio)]);
        let sound = Audio::new(audio.clone(), &project());
        let transport = Transport::on(device, sound, start).unwrap();
        let mut app = App::new("song.wav".into(), 0.0, &audio, project(), transport);
        press(&mut app, KeyCode::Char('m'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('s'));
        unplugged.store(true, Ordering::Relaxed);
        app.tick(after(start, 1.0)).unwrap();
        assert!(app.notice().is_some());
        let engine = &app.transport.engine;
        let state =
            [StemId::Bass, StemId::Drums].map(|id| (engine.is_muted(id), engine.is_soloed(id)));
        assert_eq!(state, [(true, false), (false, true)]);
    }

    #[test]
    fn the_original_plays_until_a_lane_is_muted() {
        let mix = mono(vec![0.5; 44_100 * 4]);
        let stem = mono(vec![0.1; 44_100 * 4]);
        let start = Instant::now();
        let project = || project(&[(StemId::Bass, &stem), (StemId::Drums, &stem)]);
        let transport =
            Transport::silent(Audio::new(mix.clone(), &project()), true, start).unwrap();
        let mut app = App::new("song.wav".into(), 0.0, &mix, project(), transport);
        press(&mut app, SPACE);
        app.tick(after(start, 1.0)).unwrap();
        press(&mut app, KeyCode::Char('m'));
        app.tick(after(start, 2.0)).unwrap();
        let heard = app.take_recording().channel(0);
        assert_eq!((heard[40_000], heard[80_000]), (0.5, 0.1));
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn a_scrolling_frame_with_six_lanes_takes_under_8_ms() {
        let audio = mono(white_noise(1, 0.5, 600.0));
        let ids = [
            StemId::Vocals,
            StemId::Drums,
            StemId::Bass,
            StemId::Guitar,
            StemId::Piano,
            StemId::Other,
        ];
        let (mut app, _) = app_with(&audio, &ids.map(|id| (id, &audio)));
        let mut terminal = Terminal::new(TestBackend::new(200, 50)).unwrap();
        let frames = 200;
        let start = Instant::now();
        for frame in 0..frames {
            app.transport.seek(100.0 + f64::from(frame) / 30.0);
            terminal
                .draw(|frame| {
                    app.render(frame);
                    ColorDepth::Indexed.quantize(frame.buffer_mut());
                })
                .unwrap();
        }
        let per_frame = start.elapsed() / frames;
        println!("{per_frame:?} per frame");
        assert!(per_frame.as_micros() < 8_000, "{per_frame:?} per frame");
    }

    /// The whole of each recording, with the band filters in place of the model.
    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_recordings_scroll_in_the_middle() {
        let recordings = mg_core::testing::real_recordings();
        assert!(!recordings.is_empty());
        for path in recordings {
            let mix = Arc::new(mg_io::decode::load(&path, None).unwrap());
            let dir = tempfile::tempdir().unwrap();
            let request = Request {
                source: &path,
                range: None,
                stems: StemSource::Model {
                    separator: &FakeSeparator,
                    id: FakeSeparator::MODEL_ID,
                },
                mix: Some(mix.clone()),
            };
            let outcome = Cache::at(dir.path()).run(&request, &mut |_| {}).unwrap();
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
            let project = mg_project::load(&outcome.dir).unwrap();

            let start = Instant::now();
            let sound = Audio::new(mix.clone(), &project);
            let transport = Transport::silent(sound, false, start).unwrap();
            let mut app = App::new("song".into(), 0.0, &mix, project, transport);
            assert_eq!(app.lanes.len(), 6);
            app.transport.seek(mix.duration() / 2.0);
            press(&mut app, SPACE);
            let mut pictures = HashSet::new();
            for frame in 0..=30 {
                app.tick(after(start, f64::from(frame) / 30.0)).unwrap();
                pictures.insert(picture(&draw(&app, 160, 45)));
            }
            println!("{}: {} pictures", path.display(), pictures.len());
            assert!(pictures.len() > 10, "{}", path.display());
        }
    }

    /// A bass of 110 Hz with harmonics, a vocal of 440 Hz and drums without a pitch,
    /// at Cycle zoom with the bass in focus. Everything played is recorded.
    fn cycle_app() -> (App, Instant) {
        let bass = mono(HarmonicTone::new(110.0, &[0.3, 0.2, 0.1]).render(2.0));
        let vocals = mono(sine(440.0, 0.2, 2.0));
        let drums = mono(click_track(120.0, 2.0));
        let mut project = project(&[
            (StemId::Bass, &bass),
            (StemId::Vocals, &vocals),
            (StemId::Drums, &drums),
        ]);
        for (id, f0_hz) in [(StemId::Bass, 110.0), (StemId::Vocals, 440.0)] {
            let frame = PitchFrame {
                f0_hz,
                confidence: 0.9,
            };
            let track = PitchTrack {
                hop_s: 0.01,
                frames: vec![frame; 200],
            };
            project.pitch.insert(id, track);
        }
        let now = Instant::now();
        let transport = Transport::silent(Audio::new(bass.clone(), &project), true, now).unwrap();
        let mut app = App::new("song.wav".into(), 0.0, &bass, project, transport);
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Down);
        assert_eq!(app.focused(), Some(StemId::Bass));
        (app, now)
    }

    /// Lets no time pass until the equation is computed.
    fn wait_for_equation(app: &mut App, now: Instant) {
        let start = Instant::now();
        while app.equation.badge() != "♪ equation" {
            app.tick(now).unwrap();
            assert!(start.elapsed().as_secs() < 60, "still computing");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The buffer that is played in place of the bass, and that it must be.
    fn is_equation(app: &App, terms: usize) -> bool {
        let bass = &app.lanes[1].data.audio;
        let (stem, sound) = app.transport.replaced.as_ref().unwrap();
        assert_eq!((*stem, sound.frames()), (StemId::Bass, bass.frames()));
        sound.samples == mg_analysis::sinusoid::resynthesize(&bass.samples, SAMPLE_RATE, terms)
    }

    #[test]
    fn e_plays_the_equation_until_it_is_pressed_again() {
        let (mut app, start) = cycle_app();
        let title = |app: &App| row(&draw(app, 100, 30), 4);
        assert!(!title(&app).contains(['♪', '…']), "{}", title(&app));
        for _ in 0..3 {
            press(&mut app, KeyCode::Char('k'));
        }
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Char('e'));
        assert!(title(&app).starts_with("▌▸Bass [S] […]"), "{}", title(&app));
        wait_for_equation(&mut app, start);
        assert!(title(&app).starts_with("▌▸Bass [S] [♪ equation] "));
        assert!(is_equation(&app, 1));

        press(&mut app, SPACE);
        app.tick(after(start, 0.5)).unwrap();
        press(&mut app, KeyCode::Char('e'));
        assert!(app.transport.replaced.is_none());
        assert!(!title(&app).contains(['♪', '…']));
        app.tick(after(start, 1.0)).unwrap();
        // What was heard: one sinusoid, and then the bass itself.
        let heard = app.take_recording().channel(0);
        let bass = &app.lanes[1].data.audio.samples;
        let differs = |range: std::ops::Range<usize>| {
            range
                .into_iter()
                .map(|i| (heard[i] - bass[i]).abs())
                .fold(0.0, f32::max)
        };
        assert!(differs(1_000..22_000) > 0.1);
        assert!(differs(22_400..44_000) < 1e-6);
    }

    #[test]
    fn after_many_changes_the_last_number_of_terms_is_heard() {
        let (mut app, start) = cycle_app();
        press(&mut app, KeyCode::Char('e'));
        for key in "KKKkkkkkkKk".chars() {
            press(&mut app, KeyCode::Char(key));
        }
        assert_eq!(app.scale.terms(), 1);
        wait_for_equation(&mut app, start);
        assert!(is_equation(&app, 1));
        // Nothing else arrives later.
        std::thread::sleep(Duration::from_millis(50));
        app.tick(start).unwrap();
        assert!(is_equation(&app, 1) && app.equation.badge() == "♪ equation");

        // While the next one is computed, the last one goes on.
        press(&mut app, KeyCode::Char('K'));
        assert!(is_equation(&app, 1) && app.equation.badge() == "♪ equation …");
        wait_for_equation(&mut app, start);
        assert!(is_equation(&app, 2));
        // No change, so nothing to compute.
        press(&mut app, KeyCode::Char('k'));
        wait_for_equation(&mut app, start);
        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.equation.badge(), "♪ equation");
    }

    #[test]
    fn another_lane_or_zoom_level_ends_the_equation() {
        for key in [
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Char('1'),
            KeyCode::Char('2'),
        ] {
            for finished in [true, false] {
                let (mut app, start) = cycle_app();
                press(&mut app, KeyCode::Char('e'));
                if finished {
                    wait_for_equation(&mut app, start);
                }
                // These keep it.
                for other in ['3', '+', 'm', 'x'] {
                    press(&mut app, KeyCode::Char(other));
                }
                assert_eq!(app.equation.stem(), Some(StemId::Bass));
                assert_eq!(app.transport.replaced.is_some(), finished);
                press(&mut app, key);
                assert_eq!(app.equation.stem(), None, "{key}");
                std::thread::sleep(Duration::from_millis(if finished { 0 } else { 50 }));
                app.tick(start).unwrap();
                assert!(app.transport.replaced.is_none(), "{key}");
            }
        }
        // At the other levels the keys do nothing.
        let (mut app, _) = cycle_app();
        press(&mut app, KeyCode::Char('2'));
        for key in ['e', 'k', 'K', 'K'] {
            press(&mut app, KeyCode::Char(key));
        }
        assert_eq!((app.equation.stem(), app.scale.terms()), (None, 8));
    }

    #[test]
    fn a_device_that_fails_takes_the_equation_along() {
        let (app, start) = cycle_app();
        let device = Device::new(true);
        let unplugged = device.unplugged.clone();
        let audio = app.transport.audio.clone();
        let mut app = App {
            transport: Transport::on(device, audio, start).unwrap(),
            ..app
        };
        press(&mut app, KeyCode::Char('e'));
        wait_for_equation(&mut app, start);
        unplugged.store(true, Ordering::Relaxed);
        app.tick(after(start, 0.1)).unwrap();
        assert!(app.notice().is_some() && is_equation(&app, 8));
    }

    #[test]
    fn the_equation_changes_ten_times_a_second_while_playing() {
        let (mut app, start) = cycle_app();
        let texts = |app: &mut App, from: f64| {
            let texts: HashSet<_> = (0..30)
                .map(|frame| {
                    app.tick(after(start, from + f64::from(frame) / 30.0))
                        .unwrap();
                    let screen = draw(app, 100, 30);
                    (4..29)
                        .map(|y| row(&screen, y))
                        .find(|row| row.contains("x(t) ≈"))
                        .unwrap()
                })
                .collect();
            texts.len()
        };
        assert_eq!(texts(&mut app, 0.0), 1);
        press(&mut app, SPACE);
        let changes = texts(&mut app, 1.0);
        assert!((7..=11).contains(&changes), "{changes}");
    }

    #[test]
    fn a_sound_with_a_pitch_has_a_window_of_whole_periods() {
        let (mut app, _) = cycle_app();
        app.transport.seek(0.5);
        for (key, ms, periods) in [('+', 45, 5), ('-', 36, 4), ('-', 27, 3), ('-', 27, 3)] {
            press(&mut app, KeyCode::Char(key));
            let status = row(&draw(&app, 100, 30), 29);
            assert!(status.contains(&format!("  Cycle {ms} ms  ")), "{status}");
            app.transport.seek(0.5);
            // The arrows move by one window, so the wave looks the same.
            for (code, sign) in [(KeyCode::Right, 1.0), (KeyCode::Left, 0.0)] {
                press(&mut app, code);
                let moved = app.transport.position() - 0.5;
                let expected = sign * f64::from(periods) / 110.0;
                assert!((moved - expected).abs() < 3e-5, "{key} {moved}");
            }
        }
        // The drums have none.
        press(&mut app, KeyCode::Down);
        let status = row(&draw(&app, 100, 30), 29);
        assert!(status.contains("  Cycle 10 ms  "), "{status}");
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
            prop::sample::select("mshs1233+-=ekK".chars().collect::<Vec<_>>())
                .prop_map(KeyCode::Char),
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
            lanes in 0usize..=6,
            hidden in any::<u8>(),
            events in prop::collection::vec((any_key(), 0.0f64..3.0), 0..40),
            width in 0u16..130,
            height in 0u16..40,
        ) {
            let audio = mono(vec![0.25; frames]);
            let quiet = mono(vec![0.001; frames]);
            let ids = [
                StemId::Drums,
                StemId::Other,
                StemId::Vocals,
                StemId::Piano,
                StemId::Bass,
                StemId::Guitar,
            ];
            let stems: Vec<_> = (0..lanes)
                .map(|i| (ids[i], if hidden & (1 << i) == 0 { &audio } else { &quiet }))
                .collect();
            let (mut app, start) = app_with(&audio, &stems);
            let mut time = 0.0;
            for (event, pause) in events {
                app.update(&event);
                time += pause;
                app.tick(after(start, time)).unwrap();
                let position = app.transport.position();
                prop_assert!((0.0..=audio.duration()).contains(&position));
                prop_assert!(app.focused().is_some() || (0..lanes).all(|i| !app.is_shown(i)));
                draw(&app, width, height);
            }
            draw(&app, 100, 30);
        }
    }
}
