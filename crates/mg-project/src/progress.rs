use std::io::{IsTerminal, Stderr, Write, stderr};

use crate::StageId;

/// Longest line on a terminal. A line that wraps could not be updated in place.
const MAX_WIDTH: usize = 79;

/// How far a stage has come.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressEvent {
    /// The stage.
    pub stage: StageId,
    /// Completed part, from 0 to 1. Exactly 1 once the stage has ended, whether
    /// it succeeded or not, and never before.
    pub fraction: f32,
    /// What it is working on, or how it ended. Can be empty.
    pub message: String,
}

/// Shows progress as plain text, with one line per stage.
///
/// On a terminal the lines are updated in place. Elsewhere, such as in a log
/// file, each stage gets its line when it has ended.
#[derive(Debug)]
pub struct ProgressPrinter<W = Stderr> {
    out: W,
    is_terminal: bool,
    /// The lines written so far. The last one is just above the cursor.
    lines: Vec<(StageId, String)>,
}

impl ProgressPrinter {
    /// Writes to the standard error stream.
    pub fn stderr() -> Self {
        Self::new(stderr(), stderr().is_terminal())
    }
}

impl<W: Write> ProgressPrinter<W> {
    /// Writes to `out`. Lines are updated in place when `is_terminal` is set.
    pub fn new(out: W, is_terminal: bool) -> Self {
        Self {
            out,
            is_terminal,
            lines: Vec::new(),
        }
    }

    /// Shows one event. Problems with the output are ignored, because the work
    /// itself is not affected.
    pub fn show(&mut self, event: &ProgressEvent) {
        let text = line(event);
        let _ = if self.is_terminal {
            self.update(event.stage, text.chars().take(MAX_WIDTH).collect())
        } else if event.fraction >= 1.0 {
            writeln!(self.out, "{text}")
        } else {
            Ok(())
        };
    }

    fn update(&mut self, stage: StageId, text: String) -> std::io::Result<()> {
        let Some(index) = self.lines.iter().position(|(id, _)| *id == stage) else {
            writeln!(self.out, "{text}")?;
            self.lines.push((stage, text));
            return self.out.flush();
        };
        if self.lines[index].1 == text {
            return Ok(());
        }
        let up = self.lines.len() - index;
        write!(self.out, "\x1b[{up}A\r{text}\x1b[K\x1b[{up}B\r")?;
        self.lines[index].1 = text;
        self.out.flush()
    }
}

/// Control characters, for example from a file name, would garble the terminal.
fn line(event: &ProgressEvent) -> String {
    let percent = if event.fraction < 1.0 {
        format!("{:3.0} %  ", (event.fraction * 100.0).floor())
    } else {
        String::new()
    };
    format!("{:<10}{percent}{}", event.stage, event.message)
        .replace(char::is_control, " ")
        .trim_end()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(is_terminal: bool, events: &[(StageId, f32, &str)]) -> String {
        let mut printer = ProgressPrinter::new(Vec::new(), is_terminal);
        for &(stage, fraction, message) in events {
            printer.show(&ProgressEvent {
                stage,
                fraction,
                message: message.to_owned(),
            });
        }
        String::from_utf8(printer.out).unwrap()
    }

    #[test]
    fn a_log_gets_one_line_per_finished_stage() {
        let log = print(
            false,
            &[
                (StageId::Decode, 0.0, ""),
                (StageId::Decode, 1.0, "done"),
                (StageId::Separate, 0.999, ""),
                (StageId::Separate, 1.0, "failed: no\n\x1bmodel"),
            ],
        );
        assert_eq!(log, "decode    done\nseparate  failed: no  model\n");
    }

    #[test]
    fn a_terminal_updates_the_line_of_each_stage() {
        let screen = print(
            true,
            &[
                (StageId::Pitch, 0.0, "vocals"),
                (StageId::Beats, 0.0, ""),
                (StageId::Pitch, 0.336, "bass"),
                (StageId::Pitch, 0.339, "bass"),
                (StageId::Beats, 1.0, "done"),
            ],
        );
        let expected = [
            "pitch       0 %  vocals\n",
            "beats       0 %\n",
            "\x1b[2A\rpitch      33 %  bass\x1b[K\x1b[2B\r",
            "\x1b[1A\rbeats     done\x1b[K\x1b[1B\r",
        ];
        assert_eq!(screen, expected.concat());
    }

    #[test]
    fn a_long_message_is_cut_only_on_a_terminal() {
        let message = "é".repeat(200);
        let events = [(StageId::Drums, 1.0, message.as_str())];
        assert_eq!(print(true, &events).trim_end().chars().count(), MAX_WIDTH);
        assert!(print(false, &events).contains(&message));
    }
}
