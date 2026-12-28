//! A tiny full-screen program for the harness's own tests.
//!
//! `space` and up count up, down counts down, `c` asks the terminal where the
//! cursor is, `x` exits with status 3 and `q` with status 0.
//!
//! With the argument `slow` it pauses after every frame, before it looks for
//! keys and resizes.

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Duration;

use crossterm::cursor::{self, Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode};
use crossterm::style::{Color, Print, ResetColor, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{
    self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
    enable_raw_mode,
};
use crossterm::{execute, queue};

fn main() -> io::Result<ExitCode> {
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, Hide)?;
    let result = run();
    execute!(io::stdout(), Show, LeaveAlternateScreen)?;
    disable_raw_mode()?;
    println!("goodbye");
    result
}

fn run() -> io::Result<ExitCode> {
    let slow = std::env::args().any(|arg| arg == "slow");
    // crossterm starts to notice resizes when it is first asked for events. Ask
    // before drawing, or a resize just after the first frame is lost.
    event::poll(Duration::ZERO)?;
    let mut count = 0;
    let mut last_key = String::from("none");
    loop {
        draw(count, &last_key)?;
        if slow {
            std::thread::sleep(Duration::from_millis(300));
        }
        if let Event::Key(key) = event::read()? {
            last_key = format!("{:?}", key.code);
            match key.code {
                KeyCode::Char(' ') | KeyCode::Up => count += 1,
                KeyCode::Down => count -= 1,
                KeyCode::Char('c') => {
                    execute!(io::stdout(), MoveTo(7, 3))?;
                    last_key = format!("cursor at {:?}", cursor::position()?);
                }
                KeyCode::Char('x') => return Ok(ExitCode::from(3)),
                KeyCode::Char('q') => return Ok(ExitCode::SUCCESS),
                _ => {}
            }
        }
    }
}

fn draw(count: i32, last_key: &str) -> io::Result<()> {
    let (cols, rows) = terminal::size()?;
    let cache = std::env::var("XDG_CACHE_HOME").unwrap_or_default();
    let mut out = io::stdout().lock();
    queue!(
        out,
        Clear(ClearType::All),
        MoveTo(2, 0),
        SetForegroundColor(Color::Rgb {
            r: 255,
            g: 128,
            b: 0
        }),
        SetBackgroundColor(Color::Rgb { r: 0, g: 0, b: 64 }),
        Print("fixture"),
        ResetColor,
        MoveTo(0, 1),
        Print(format!("count: {count}.")),
        MoveTo(0, 2),
        Print(format!("last key: {last_key}.")),
        MoveTo(0, 3),
        Print(format!("size: {cols}x{rows}.")),
        MoveTo(0, 4),
        Print(format!("cache: {cache}.")),
        // Drawn last: once it shows, the rest of the frame does too.
        MoveTo(cols.saturating_sub(1), rows.saturating_sub(1)),
        Print("#"),
    )?;
    out.flush()
}
