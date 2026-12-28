//! The gallery example draws every widget, quickly.
#![allow(clippy::unwrap_used)]

#[path = "../examples/widget_gallery/gallery.rs"]
mod gallery;

use std::time::Instant;

use mg_tui::ColorDepth;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;

fn terminal(width: u16, height: u16) -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(width, height)).unwrap()
}

#[test]
fn gallery_at_two_sizes() {
    for (width, height) in [(100, 30), (160, 45)] {
        let mut terminal = terminal(width, height);
        terminal.draw(|frame| gallery::draw(frame, 2.5)).unwrap();
        insta::assert_snapshot!(format!("gallery_{width}x{height}"), terminal.backend());
    }
}

#[test]
fn gallery_survives_tiny_terminals() {
    for (width, height) in [(0, 0), (1, 1), (5, 40), (200, 3)] {
        let mut terminal = terminal(width, height);
        terminal.draw(|frame| gallery::draw(frame, 2.5)).unwrap();
        let cells = &terminal.backend().buffer().content;
        let top: String = cells.iter().take(6).map(|cell| cell.symbol()).collect();
        let expected = &"widget"[..usize::from(width).min(cells.len()).min(6)];
        assert!(top.starts_with(expected), "{width}x{height}: {top:?}");
    }
}

#[test]
fn limited_terminals_get_no_24_bit_colour() {
    let mut terminal = terminal(100, 30);
    let is_rgb = |color| matches!(color, Color::Rgb(..));
    for (depth, expected) in [(ColorDepth::TrueColor, true), (ColorDepth::Indexed, false)] {
        terminal
            .draw(|frame| {
                gallery::draw(frame, 2.5);
                depth.quantize(frame.buffer_mut());
            })
            .unwrap();
        let mut cells = terminal.backend().buffer().content.iter();
        assert_eq!(cells.any(|c| is_rgb(c.fg) || is_rgb(c.bg)), expected);
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "timing is checked in release builds")]
fn a_frame_takes_under_5_ms() {
    let mut terminal = terminal(200, 50);
    let frames = 200;
    let start = Instant::now();
    for i in 0..frames {
        terminal
            .draw(|frame| {
                gallery::draw(frame, f64::from(i) / 30.0);
                ColorDepth::Indexed.quantize(frame.buffer_mut());
            })
            .unwrap();
    }
    let per_frame = start.elapsed() / frames;
    println!("{per_frame:?} per frame");
    assert!(per_frame.as_micros() < 5_000, "{per_frame:?} per frame");
}
