//! A program running in a pseudo-terminal.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use tempfile::TempDir;

use crate::{Cell, Error, Result, Screen};

/// How often a wait for the program's exit looks at the process.
const EXIT_POLL: Duration = Duration::from_millis(5);
/// How long to wait for the last output of a program that has exited.
const DRAIN: Duration = Duration::from_secs(2);

/// How to run a program. Change single fields with struct update syntax:
///
/// ```
/// use mg_e2e::SessionConfig;
///
/// let small = SessionConfig { cols: 100, rows: 30, ..SessionConfig::default() };
/// assert_eq!(small.rows, 30);
/// assert_eq!(SessionConfig::default().cols, 160);
/// ```
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Terminal width; 160 by default.
    pub cols: u16,
    /// Terminal height; 45 by default.
    pub rows: u16,
    /// Extra environment variables. They win over the ones the harness sets.
    pub env: Vec<(OsString, OsString)>,
    /// Working directory; the test's own by default.
    pub cwd: Option<PathBuf>,
    /// Directory that holds the program's `cache` and `config` directories. By
    /// default every session gets a new one, deleted with the session. Give two
    /// sessions the same one to test a warm cache or saved settings.
    pub home: Option<PathBuf>,
    /// How long sending keys or text may take before it fails because the
    /// program does not read its input; 10 seconds by default.
    pub send_timeout: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            cols: 160,
            rows: 45,
            env: Vec::new(),
            cwd: None,
            home: None,
            send_timeout: Duration::from_secs(10),
        }
    }
}

/// A named key. Use [`Session::send_text`] for letters, digits and signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(missing_docs, reason = "the names say it all")]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Space,
    Tab,
    Escape,
    Enter,
}

impl Key {
    /// What a terminal sends for the key.
    fn bytes(self, application_cursor: bool) -> &'static [u8] {
        match (self, application_cursor) {
            (Self::Up, false) => b"\x1b[A",
            (Self::Down, false) => b"\x1b[B",
            (Self::Right, false) => b"\x1b[C",
            (Self::Left, false) => b"\x1b[D",
            (Self::Up, true) => b"\x1bOA",
            (Self::Down, true) => b"\x1bOB",
            (Self::Right, true) => b"\x1bOC",
            (Self::Left, true) => b"\x1bOD",
            (Self::Space, _) => b" ",
            (Self::Tab, _) => b"\t",
            (Self::Escape, _) => b"\x1b",
            (Self::Enter, _) => b"\r",
        }
    }
}

/// Bytes on their way to the program.
struct Input {
    bytes: Vec<u8>,
    /// Gets the result once the terminal has taken all bytes.
    done: Option<Sender<std::io::Result<()>>>,
}

/// Writes to the terminal, in order. Such a write blocks while the program does
/// not read its input, so it has a thread of its own; it ends when the program
/// is killed.
fn write_input(mut terminal: impl Write, inputs: &Receiver<Input>) {
    for input in inputs {
        let result = match terminal
            .write_all(&input.bytes)
            .and_then(|()| terminal.flush())
        {
            // The terminal has no program left.
            Err(e) if e.raw_os_error() == Some(Errno::IO.raw_os_error()) => Ok(()),
            result => result,
        };
        if let Some(done) = input.done {
            // Nobody listens any more after a timeout.
            let _ = done.send(result);
        }
    }
}

/// Terminal state shared with the thread that reads the program's output.
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    parser: vt100::Parser<Replies>,
    /// Counts changes, so that a waiter only looks at a screen once.
    version: u64,
    /// The program closed its terminal; the screen will not change again.
    ended: bool,
}

/// Answers to questions the program asks its terminal. Without them, reading
/// the cursor position (as ratatui does when it clears the screen) would fail.
#[derive(Default)]
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        match (i1, params, c) {
            // Cursor position.
            (None, [[6]], 'n') => {
                let (row, col) = screen.cursor_position();
                let reply = format!("\x1b[{};{}R", row + 1, col + 1);
                self.0.extend_from_slice(reply.as_bytes());
            }
            // Device attributes: a plain VT102.
            (None, [] | [[0]], 'c') => self.0.extend_from_slice(b"\x1b[?6c"),
            _ => {}
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for `ready`, called with the state after each change.
    /// Returns whether it became true.
    fn wait(&self, deadline: Option<Instant>, mut ready: impl FnMut(&State) -> bool) -> bool {
        let mut state = self.lock();
        while !ready(&state) {
            state = match deadline {
                None => self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return false;
                    }
                    let (state, _) = self
                        .changed
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner);
                    state
                }
            };
        }
        true
    }

    /// Feeds the program's output to the screen until the terminal closes.
    fn read_output(&self, mut output: impl Read, input: &Sender<Input>) {
        /// Reports the end even if the screen model panics.
        struct End<'a>(&'a Shared);
        impl Drop for End<'_> {
            fn drop(&mut self) {
                self.0.lock().ended = true;
                self.0.changed.notify_all();
            }
        }
        let _end = End(self);

        let mut buffer = vec![0; 64 * 1024];
        loop {
            let n = match output.read(&mut buffer) {
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let replies = {
                let mut state = self.lock();
                state.parser.process(&buffer[..n]);
                state.version += 1;
                std::mem::take(&mut state.parser.callbacks_mut().0)
            };
            self.changed.notify_all();
            if !replies.is_empty() {
                // The writer only stops after every sender has.
                let _ = input.send(Input {
                    bytes: replies,
                    done: None,
                });
            }
        }
    }
}

/// A program running in its own pseudo-terminal.
///
/// Keys sent before the program has set up its terminal may be lost, so wait
/// for its first screen before sending any.
///
/// Dropping the session kills the program if it is still running, together with
/// its process group. Once [`wait_for_exit`](Self::wait_for_exit) has returned
/// the program's status nothing is killed any more: background processes
/// that the program left behind when it exited keep running.
pub struct Session {
    shared: Arc<Shared>,
    input: Sender<Input>,
    send_timeout: Duration,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    status: Option<ExitStatus>,
    home: PathBuf,
    /// Deleted after the program has been killed.
    _temp_home: Option<TempDir>,
}

impl Session {
    /// Starts `program` with `args`. Get the path of the program under test
    /// from [`bin!`](crate::bin).
    ///
    /// The program inherits the test's environment, except for the variables
    /// that describe the terminal, and `XDG_CACHE_HOME` and `XDG_CONFIG_HOME`.
    pub fn spawn<P, I, A>(program: P, args: I, config: SessionConfig) -> Result<Self>
    where
        P: AsRef<OsStr>,
        I: IntoIterator<Item = A>,
        A: AsRef<OsStr>,
    {
        let (rows, cols) = terminal_size(config.cols, config.rows)?;
        let program = program.as_ref();
        let spawn_error = |reason: String| Error::Spawn {
            program: program.to_string_lossy().into_owned(),
            reason,
        };

        let (home, temp_home) = match config.home {
            Some(home) => (std::path::absolute(home)?, None),
            None => {
                let temp = TempDir::with_prefix("mg-e2e-")?;
                (temp.path().to_owned(), Some(temp))
            }
        };
        let (cache, settings) = (home.join("cache"), home.join("config"));
        std::fs::create_dir_all(&cache)?;
        std::fs::create_dir_all(&settings)?;

        // portable-pty would silently use the user's home directory instead.
        let cwd = match config.cwd {
            Some(cwd) if cwd.is_dir() => cwd,
            Some(cwd) => {
                return Err(spawn_error(format!(
                    "the working directory {} does not exist",
                    cwd.display()
                )));
            }
            None => std::env::current_dir()?,
        };

        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd(cwd);
        // These would override the terminal's real size or switch colours off.
        for name in ["COLUMNS", "LINES", "NO_COLOR"] {
            command.env_remove(name);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("XDG_CACHE_HOME", cache);
        command.env("XDG_CONFIG_HOME", settings);
        for (name, value) in config.env {
            command.env(name, value);
        }

        let terminal = |e: anyhow::Error| Error::Terminal(format!("{e:#}"));
        let pty = native_pty_system()
            .openpty(pty_size(cols, rows))
            .map_err(terminal)?;
        let output = pty.master.try_clone_reader().map_err(terminal)?;
        let writer = pty.master.take_writer().map_err(terminal)?;
        let child = pty
            .slave
            .spawn_command(command)
            .map_err(|e| spawn_error(format!("{e:#}")))?;
        // While the harness holds this end, the output never ends.
        drop(pty.slave);

        let (input, inputs) = channel();
        let session = Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    parser: vt100::Parser::new_with_callbacks(rows, cols, 0, Replies::default()),
                    version: 0,
                    ended: false,
                }),
                changed: Condvar::new(),
            }),
            input,
            send_timeout: config.send_timeout,
            master: pty.master,
            child,
            status: None,
            home,
            _temp_home: temp_home,
        };
        thread::Builder::new()
            .name("mg-e2e input".into())
            .spawn(move || write_input(writer, &inputs))?;
        let (shared, input) = (Arc::clone(&session.shared), session.input.clone());
        thread::Builder::new()
            .name("mg-e2e output".into())
            .spawn(move || shared.read_output(output, &input))?;
        Ok(session)
    }

    /// Presses a named key. Fails like [`send_text`](Self::send_text).
    ///
    /// Programs read an escape followed at once by another key as one key with
    /// Alt held. After [`Key::Escape`], wait for its effect first.
    pub fn send_key(&mut self, key: Key) -> Result<()> {
        let application_cursor = self.screen().application_cursor();
        self.send(key.bytes(application_cursor))
    }

    /// Types text. Control characters work too: `"\x03"` is Ctrl-C.
    ///
    /// Sending to a program that has exited is not an error, because a test
    /// cannot know the moment it does. Sending to one that runs but does not
    /// read its input is: the terminal holds a few thousand characters for it,
    /// and when it takes no more within [`SessionConfig::send_timeout`], this
    /// fails with the screen in the message.
    pub fn send_text(&mut self, text: &str) -> Result<()> {
        self.send(text.as_bytes())
    }

    fn send(&self, bytes: &[u8]) -> Result<()> {
        let failed = |reason: String| Error::Terminal(format!("could not send input: {reason}"));
        let (done, result) = channel();
        self.input
            .send(Input {
                bytes: bytes.to_vec(),
                done: Some(done),
            })
            .map_err(|e| failed(e.to_string()))?;
        match result.recv_timeout(self.send_timeout) {
            Ok(result) => result.map_err(|e| failed(e.to_string())),
            Err(RecvTimeoutError::Timeout) => Err(Error::Timeout {
                awaited: "the program to read its input".into(),
                timeout: self.send_timeout,
                screen: self.screen_text(),
            }),
            Err(e @ RecvTimeoutError::Disconnected) => Err(failed(e.to_string())),
        }
    }

    /// Changes the size of the terminal and tells the program.
    ///
    /// A program that does not listen for resizes yet misses it, as it would in
    /// a real terminal. With crossterm that is until it first asks for events.
    ///
    /// When the terminal gets fewer rows and the cursor is below the last one,
    /// the screen scrolls up, as in xterm.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        let (new_rows, new_cols) = terminal_size(cols, rows)?;
        {
            // The screen changes first, so the redraw meets the new size.
            let mut state = self.shared.lock();
            state.parser.set_size(new_rows, new_cols);
            state.version += 1;
            self.master
                .resize(pty_size(new_cols, new_rows))
                .map_err(|e| Error::Terminal(format!("{e:#}")))?;
        }
        self.shared.changed.notify_all();
        Ok(())
    }

    /// The screen as it is now. Use this to look at several things in the same
    /// state; the other reading methods each look anew.
    pub fn screen(&self) -> Screen {
        Screen::new(self.shared.lock().parser.screen().clone())
    }

    /// See [`Screen::text`].
    pub fn screen_text(&self) -> String {
        self.screen().text()
    }

    /// See [`Screen::row_text`].
    ///
    /// # Panics
    ///
    /// When the row is outside the screen.
    pub fn row_text(&self, row: u16) -> String {
        self.screen().row_text(row)
    }

    /// See [`Screen::cell`].
    ///
    /// # Panics
    ///
    /// When the position is outside the screen.
    pub fn cell(&self, row: u16, col: u16) -> Cell {
        self.screen().cell(row, col)
    }

    /// See [`Screen::find_text`].
    pub fn find_text(&self, text: &str) -> Option<(u16, u16)> {
        self.screen().find_text(text)
    }

    /// Waits until `text` is on the screen, within one row, and returns where.
    pub fn wait_for_text(&self, text: &str, timeout: Duration) -> Result<(u16, u16)> {
        let mut found = None;
        self.wait_for(&format!("the text {text:?}"), timeout, |screen| {
            found = screen.find_text(text);
            found.is_some()
        })?;
        found.ok_or_else(|| Error::Terminal("text found but not located".into()))
    }

    /// Waits until `condition` holds, checking whenever the screen changes.
    ///
    /// A program's redraw can arrive in pieces. Put everything that must be
    /// true at the same time into one condition.
    pub fn wait_until(
        &self,
        condition: impl FnMut(&Screen) -> bool,
        timeout: Duration,
    ) -> Result<()> {
        self.wait_for("a condition", timeout, condition)
    }

    fn wait_for(
        &self,
        awaited: &str,
        timeout: Duration,
        mut condition: impl FnMut(&Screen) -> bool,
    ) -> Result<()> {
        let deadline = Instant::now().checked_add(timeout);
        loop {
            // The condition runs without the lock: it may be slow, or panic.
            let (screen, version, ended) = {
                let state = self.shared.lock();
                let screen = Screen::new(state.parser.screen().clone());
                (screen, state.version, state.ended)
            };
            if condition(&screen) {
                return Ok(());
            }
            if ended {
                return Err(Error::Ended {
                    awaited: awaited.into(),
                    screen: screen.text(),
                });
            }
            // Without the first test, a program that never stops drawing would
            // keep the loop going past its deadline.
            let expired = deadline.is_some_and(|d| Instant::now() >= d);
            if expired
                || !self
                    .shared
                    .wait(deadline, |s| s.version != version || s.ended)
            {
                return Err(Error::Timeout {
                    awaited: awaited.into(),
                    timeout,
                    screen: screen.text(),
                });
            }
        }
    }

    /// Waits until the program has exited and returns its status. Afterwards
    /// the screen shows everything the program wrote.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> Result<ExitStatus> {
        if let Some(status) = &self.status {
            return Ok(status.clone());
        }
        let deadline = Instant::now().checked_add(timeout);
        loop {
            let status = self
                .child
                .try_wait()
                .map_err(|e| Error::Terminal(format!("could not wait for the program: {e}")))?;
            if let Some(status) = status {
                self.status = Some(status.clone());
                // Something the program started may keep the terminal open.
                self.shared
                    .wait(Instant::now().checked_add(DRAIN), |s| s.ended);
                return Ok(status);
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(Error::Timeout {
                    awaited: "the program to exit".into(),
                    timeout,
                    screen: self.screen_text(),
                });
            }
            thread::sleep(EXIT_POLL);
        }
    }

    /// The program's process id, while it runs.
    pub fn process_id(&self) -> Option<u32> {
        match self.status {
            None => self.child.process_id(),
            Some(_) => None,
        }
    }

    /// The program's `XDG_CACHE_HOME`, unless the config's `env` changed it.
    pub fn cache_dir(&self) -> PathBuf {
        self.home.join("cache")
    }

    /// The program's `XDG_CONFIG_HOME`, unless the config's `env` changed it.
    pub fn config_dir(&self) -> PathBuf {
        self.home.join("config")
    }

    /// The directory that holds both.
    pub fn home(&self) -> &Path {
        &self.home
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Once the exit status was collected, the id may belong to another
        // process.
        if self.status.is_some() {
            return;
        }
        // The program leads its own process group, so this also reaches what it
        // started, and unlike a hang-up it cannot be ignored.
        let group = self
            .child
            .process_id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        let killed = group.is_some_and(|id| kill_process_group(id, Signal::KILL).is_ok());
        if killed || self.child.kill().is_ok() {
            let _ = self.child.wait();
        }
    }
}

fn terminal_size(cols: u16, rows: u16) -> Result<(NonZeroU16, NonZeroU16)> {
    match (NonZeroU16::new(rows), NonZeroU16::new(cols)) {
        (Some(rows), Some(cols)) => Ok((rows, cols)),
        _ => Err(Error::InvalidSize { cols, rows }),
    }
}

fn pty_size(cols: NonZeroU16, rows: NonZeroU16) -> PtySize {
    PtySize {
        rows: rows.get(),
        cols: cols.get(),
        pixel_width: 0,
        pixel_height: 0,
    }
}
