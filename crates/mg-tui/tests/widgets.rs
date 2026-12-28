//! Every widget: snapshots at two sizes, and no panic for any area or data.
#![allow(clippy::unwrap_used)]

use mg_core::BeatGrid;
use mg_tui::{
    BarsWidget, ColorDepth, CursorOverlay, EnvelopeWidget, EquationLine, EventLaneWidget, EventRow,
    HeatmapWidget, LaneFrame, LineWidget, Marker, Theme, TimeAxis, TimeRuler,
};
use proptest::prelude::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

const RED: Color = Color::Rgb(255, 0, 0);

fn screen(width: u16, height: u16, widgets: impl Fn(Rect, &mut Buffer)) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| widgets(frame.area(), frame.buffer_mut()))
        .unwrap();
    terminal.backend().clone()
}

/// Checks the symbols at both sizes, given as `width x height`.
fn snapshots(name: &str, sizes: [(u16, u16); 2], widgets: impl Fn(Rect, &mut Buffer)) {
    for (width, height) in sizes {
        let backend = screen(width, height, &widgets);
        insta::assert_snapshot!(format!("{name}_{width}x{height}"), backend);
    }
}

/// `count` samples of `periods` of a sine.
fn sine(count: usize, periods: f32) -> Vec<f32> {
    (0..count)
        .map(|i| (std::f32::consts::TAU * periods * i as f32 / count as f32).sin())
        .collect()
}

#[test]
fn envelope() {
    let columns: Vec<_> = sine(200, 1.5)
        .iter()
        .map(|v| (-0.6 * v.abs(), v.abs()))
        .collect();
    snapshots("envelope", [(40, 6), (17, 3)], |area, buf| {
        EnvelopeWidget::new(&columns, RED).render(area, buf);
    });
}

#[test]
fn line() {
    let mut values = sine(200, 2.0);
    values[60..80].fill(f32::NAN);
    let second = vec![0.0; 10];
    snapshots("line", [(40, 6), (17, 3)], |area, buf| {
        LineWidget::new(&values, (-1.0, 1.0), RED)
            .secondary(&second)
            .render(area, buf);
    });
    snapshots("line_half_block", [(40, 6), (17, 3)], |area, buf| {
        LineWidget::new(&values, (-1.0, 1.0), RED)
            .marker(Marker::HalfBlock)
            .render(area, buf);
    });
}

#[test]
fn heatmap() {
    // A ridge rising from the lowest to the highest of eight bins.
    let values: Vec<f32> = (0..16)
        .flat_map(|x| (0..8).map(move |bin| 1.0 - (bin as f32 - x as f32 / 2.0).abs() / 4.0))
        .collect();
    for (width, height) in [(16, 4), (7, 3)] {
        let backend = screen(width, height, |area, buf| {
            HeatmapWidget::new(&values, 8, (0.0, 1.0)).render(area, buf);
        });
        // All symbols are the same, so the snapshot shows the colours: the
        // upper and lower pixel of every cell.
        let rows: Vec<String> = backend
            .buffer()
            .content
            .chunks(usize::from(width))
            .flat_map(|row| {
                assert!(row.iter().all(|cell| cell.symbol() == "▀"));
                let line = |pixel: fn(&Cell) -> Color| {
                    let colours: Vec<_> = row.iter().map(|c| pixel(c).to_string()).collect();
                    colours.join(" ")
                };
                [line(|cell| cell.fg), line(|cell| cell.bg)]
            })
            .collect();
        insta::assert_snapshot!(format!("heatmap_{width}x{height}"), rows.join("\n"));
    }
}

#[test]
fn event_lane() {
    let row = |name, events| EventRow {
        name,
        color: RED,
        events,
    };
    let rows = [
        row("Kick", &[(0.0, 1.0), (1.0, 1.0), (2.0, 0.7)]),
        row("Snare", &[(0.5, 1.0), (1.52, 1.0)]),
        row("Hi-hat", &[(0.25, 0.2), (0.75, 0.2), (3.0, 0.2)]),
    ];
    snapshots("event_lane", [(50, 6), (24, 3)], |area, buf| {
        EventLaneWidget::new(&rows, TimeAxis::new(0.0, 4.0), &Theme::default())
            .grid(&[0.0, 1.0, 2.0, 3.0])
            .render(area, buf);
    });
}

#[test]
fn bars() {
    let bars = [
        ("f₀", -3.0),
        ("2f₀", -12.0),
        ("3f₀", -20.0),
        ("4f₀", -41.0),
        ("5f₀", -70.0),
    ];
    snapshots("bars", [(40, 6), (16, 3)], |area, buf| {
        BarsWidget::new(&bars, (-60.0, 0.0), RED, &Theme::default()).render(area, buf);
    });
}

#[test]
fn ruler() {
    let grid = BeatGrid {
        bpm: 120.0,
        beats: (0..64).map(|i| 0.25 + f64::from(i) * 0.5).collect(),
        downbeats: (0..64).step_by(4).collect(),
        beats_per_bar: 4,
    };
    snapshots("ruler", [(80, 2), (30, 2)], |area, buf| {
        TimeRuler::new(TimeAxis::new(2.0, 12.0), &Theme::default())
            .beats(&grid)
            .render(area, buf);
    });
}

#[test]
fn cursor() {
    let values = sine(100, 1.0);
    for (width, height) in [(20, 3), (9, 2)] {
        let backend = screen(width, height, |area, buf| {
            LineWidget::new(&values, (-1.0, 1.0), RED).render(area, buf);
            CursorOverlay::new(TimeAxis::new(0.0, 4.0), 1.0, &Theme::default()).render(area, buf);
        });
        // The cursor only shows as colour, so mark its cells below the picture.
        let buf = backend.buffer();
        let mark = |x| match buf[(x, 0)].bg {
            Color::Reset => ' ',
            _ => '^',
        };
        let marks: String = (0..width).map(mark).collect();
        insta::assert_snapshot!(
            format!("cursor_{width}x{height}"),
            format!("{backend} {marks}")
        );
    }
}

#[test]
fn equation() {
    let text = "x(t) ≈ 0.31·cos(2π·440.2t + 0.40) + 0.12·cos(2π·880.4t + 1.10) + 0.05·cos(2π·1320.6t + 2.00)";
    snapshots("equation", [(80, 1), (30, 1)], |area, buf| {
        EquationLine::new(text, RED).render(area, buf);
    });
}

#[test]
fn lane_frame() {
    snapshots("lane_frame", [(60, 3), (24, 2)], |area, buf| {
        LaneFrame::new("vocals", RED, &Theme::default())
            .focused(true)
            .muted(true)
            .soloed(true)
            .readout("A4 +12¢ · 443.1 Hz")
            .render(area, buf);
    });
}

/// Any number, with the troublesome ones made likely.
fn number() -> impl Strategy<Value = f32> {
    prop_oneof![
        4 => -2.0f32..2.0,
        1 => any::<f32>(),
        1 => proptest::sample::select(vec![
            f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN, 0.0,
        ]),
    ]
}

fn numbers() -> impl Strategy<Value = Vec<f32>> {
    prop_oneof![
        proptest::collection::vec(number(), 0..80),
        proptest::collection::vec(Just(f32::NAN), 0..20),
    ]
}

fn times() -> impl Strategy<Value = Vec<f64>> {
    proptest::collection::vec(number().prop_map(f64::from), 0..20)
}

/// Areas that may be empty, or stick out of the buffer, or miss it.
fn area() -> impl Strategy<Value = Rect> {
    (0u16..40, 0u16..15, 0u16..60, 0u16..20).prop_map(|(x, y, w, h)| Rect::new(x, y, w, h))
}

proptest! {
    #[test]
    fn nothing_panics_or_draws_outside_its_area(
        area in area(),
        values in numbers(),
        range in (number(), number()),
        (t0, t1) in (number(), number()),
        times in times(),
        downbeats in proptest::collection::vec(0u32..30, 0..20),
        text in "\\PC{0,30}",
        (bins, first, last) in (0usize..12, 0usize..14, 0usize..14),
        on in any::<bool>(),
    ) {
        let theme = Theme::default();
        let axis = TimeAxis::new(f64::from(t0), f64::from(t1));
        let marker = if on { Marker::Braille } else { Marker::HalfBlock };
        let pairs: Vec<_> = values.iter().map(|&v| (v, -v)).collect();
        let bars: Vec<_> = values.iter().map(|&v| (text.as_str(), v)).collect();
        let events: Vec<_> = times.iter().copied().zip(values.iter().copied()).collect();
        let rows = [EventRow { name: &text, color: RED, events: &events }; 3];
        let grid = BeatGrid { beats: times.clone(), downbeats, ..BeatGrid::default() };

        let check = |name: &str, draw: &dyn Fn(&mut Buffer)| {
            let mut buf = Buffer::empty(Rect::new(2, 1, 40, 12));
            draw(&mut buf);
            for position in buf.area.positions().filter(|&p| !area.contains(p)) {
                prop_assert_eq!(&buf[position], &Cell::EMPTY, "{} at {}", name, position);
            }
            ColorDepth::Indexed.quantize(&mut buf);
            Ok(())
        };
        check("envelope", &|buf| EnvelopeWidget::new(&pairs, RED)
            .full_scale(range.0).marker(marker).render(area, buf))?;
        check("line", &|buf| LineWidget::new(&values, range, RED)
            .secondary(&values).marker(marker).render(area, buf))?;
        check("heatmap", &|buf| HeatmapWidget::new(&values, bins, range)
            .visible_bins(first..last).render(area, buf))?;
        check("events", &|buf| EventLaneWidget::new(&rows, axis, &theme)
            .grid(&times).render(area, buf))?;
        check("bars", &|buf| BarsWidget::new(&bars, range, RED, &theme).render(area, buf))?;
        check("ruler", &|buf| TimeRuler::new(axis, &theme).beats(&grid).render(area, buf))?;
        check("cursor", &|buf| CursorOverlay::new(axis, f64::from(range.0), &theme)
            .render(area, buf))?;
        check("equation", &|buf| EquationLine::new(&text, RED).render(area, buf))?;
        check("frame", &|buf| LaneFrame::new(&text, RED, &theme).muted(on).soloed(on)
            .focused(on).badge(&text).readout(&text).render(area, buf))?;
    }
}
