//! Taking over the terminal, and giving it back whatever happens.

use std::io::{Stdout, stdout};
use std::panic::{self, PanicHookInfo};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use anyhow::Result;
use crossterm::cursor::Show;
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;

pub(crate) type Terminal = ratatui::Terminal<CrosstermBackend<Stdout>>;
type PanicHook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync>;

/// Whether the terminal is ours, so that it is given back only once: a second
/// time would move the cursor back over what was printed since.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// Runs `app` on the alternate screen in raw mode. The terminal is as before
/// when this returns or panics, and before a panic message is printed.
pub(crate) fn run<T>(app: impl FnOnce(&mut Terminal) -> Result<T>) -> Result<T> {
    panic::set_hook(restoring_hook(panic::take_hook()));
    let _restore = Restore;
    TAKEN.store(true, Ordering::Relaxed);
    enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen)?;
    app(&mut Terminal::new(CrosstermBackend::new(stdout()))?)
}

/// Restores the terminal when dropped.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    if !TAKEN.swap(false, Ordering::Relaxed) {
        return;
    }
    // Nothing useful can be done when either fails, and the other should still
    // be tried.
    let _ = disable_raw_mode();
    let _ = execute!(stdout(), LeaveAlternateScreen, Show);
}

/// A panic hook that calls [`restore`] and then `previous`.
///
/// Only a panic on this thread, the one that draws, ends the program. After one
/// on another thread drawing goes on, so the terminal must stay as it is.
fn restoring_hook(previous: PanicHook) -> PanicHook {
    let ui = thread::current().id();
    Box::new(move |info| {
        if thread::current().id() == ui {
            restore();
        }
        previous(info);
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use mg_e2e::{Screen, Session, SessionConfig};

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(20);
    const CHILD: &str = "MG_TEST_CHILD";

    /// Runs one of these tests again in a terminal, with `CHILD` set. Returns
    /// whether it passed, and what was on the screen at the end.
    fn run_again(test: &str) -> (bool, Screen) {
        let config = SessionConfig {
            env: vec![(CHILD.into(), "1".into())],
            ..SessionConfig::default()
        };
        let name = format!("terminal::tests::{test}");
        let args = ["--exact", &name, "--nocapture"];
        let mut child = Session::spawn(std::env::current_exe().unwrap(), args, config).unwrap();
        let status = child.wait_for_exit(TIMEOUT).unwrap();
        (status.success(), child.screen())
    }

    fn is_child() -> bool {
        std::env::var_os(CHILD).is_some()
    }

    /// The last line of a message, `text`, must start its row: in raw mode a new
    /// line would continue below the end of the line before.
    fn assert_restored(screen: &Screen, text: &str) {
        let shown = screen.text();
        assert!(!screen.is_alternate(), "{shown}");
        assert!(!screen.is_cursor_hidden(), "{shown}");
        let column = screen.find_text(text).map(|(_, col)| col);
        assert_eq!(column, Some(0), "{shown}");
        assert!(!shown.contains("first frame"), "{shown}");
    }

    #[test]
    fn a_panic_while_drawing_restores_the_terminal() {
        if is_child() {
            let result = panic::catch_unwind(|| {
                run(|terminal| {
                    terminal.draw(|frame| frame.render_widget("first frame", frame.area()))?;
                    terminal.draw(|_| panic!("line one\nline two"))?;
                    Ok(())
                })
            });
            println!("the next prompt");
            assert!(result.is_err());
            return;
        }
        let (passed, screen) = run_again("a_panic_while_drawing_restores_the_terminal");
        assert!(passed, "{}", screen.text());
        assert_restored(&screen, "line two");
        // Leaving the alternate screen a second time would move the cursor back
        // up, and the shell would write over the message.
        let row = |text| screen.find_text(text).unwrap().0;
        assert!(
            row("the next prompt") > row("line two"),
            "{}",
            screen.text()
        );
    }

    #[test]
    fn an_error_restores_the_terminal() {
        if is_child() {
            let result: Result<()> = run(|terminal| {
                terminal.draw(|frame| frame.render_widget("first frame", frame.area()))?;
                anyhow::bail!("broken")
            });
            print!("\nline one\nresult: {}\n", result.unwrap_err());
            return;
        }
        let (passed, screen) = run_again("an_error_restores_the_terminal");
        assert!(passed, "{}", screen.text());
        assert_restored(&screen, "result: broken");
    }

    #[test]
    fn a_panic_on_another_thread_leaves_the_screen_alone() {
        if is_child() {
            run(|terminal| {
                terminal.draw(|frame| frame.render_widget("first frame", frame.area()))?;
                let other = thread::spawn(|| panic!("other thread")).join();
                assert!(other.is_err());
                assert!(crossterm::terminal::is_raw_mode_enabled()?);
                Ok(())
            })
            .unwrap();
            return;
        }
        let (passed, screen) = run_again("a_panic_on_another_thread_leaves_the_screen_alone");
        assert!(passed, "{}", screen.text());
        // Its message went to the alternate screen, which is gone.
        assert!(screen.find_text("other thread").is_none());
    }
}
