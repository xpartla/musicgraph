# Step 07 — TUI widgets

Status: done
Wave: 1 · Depends on: 01, 23 · Parallel with: 02, 03, 04, 06, 22
Owns: `crates/mg-tui/`

## Goal

A library of stateless ratatui widgets. Each is a pure function of data and a
`Rect`. No audio, no app state, no analysis.

## Tasks

Implement, one file each:

1. `EnvelopeWidget` — min/max columns in Braille, mirrored about the centre.
2. `LineWidget` — Braille polyline over a y-range; `NaN` values break the line
   (used for unvoiced gaps); optional second dimmer series.
3. `HeatmapWidget` — half-block cells (`▀` with separate foreground and
   background) giving two rows per cell; takes a value grid and a colour map.
   Embed one perceptually uniform colour map as a lookup table. Provide a
   256-colour fallback.
4. `EventLaneWidget` — named rows of time-stamped dots with strength as
   brightness, optional grid lines.
5. `BarsWidget` — vertical bars with labels (harmonic amplitudes).
6. `TimeRuler` — time ticks, plus optional beat and bar ticks.
7. `CursorOverlay` — a vertical line at a time position across an area, drawn
   without destroying what is underneath (change style, keep symbols).
8. `EquationLine` — one line of text, truncated with `… +n more` to fit.
9. `LaneFrame` — title, mute/solo badges, focus highlight, a one-line readout.
10. Shared: time-to-column mapping (`TimeAxis { t0, t1 }`), theme struct
    (colours per `StemId`), marker choice (Braille or half-block).
11. Example `widget_gallery` showing every widget with synthetic data, animated.

## Acceptance

- Snapshot tests with `TestBackend` for every widget at two sizes.
- Zero-width or zero-height areas, empty data and all-`NaN` data do not panic.
- `CursorOverlay` over a heatmap leaves the heatmap symbols intact.
- `EquationLine` never exceeds its width, counted in display columns.
- Drawing the gallery on a 200×50 `TestBackend` takes under 5 ms per frame in
  release.

## End-to-end

- tmux run of `widget_gallery` (build the example, then run it as described in
  `CLAUDE.md`, session `mg-07`) at 160×45 and at 100×30. In the captured
  screen, confirm every widget is present and labelled, nothing overlaps, and
  the animation changes between two captures.
- Capture once with colour codes (`-e`) with `COLORTERM=truecolor` and once
  without it: the heatmap uses 24-bit colour in the first and indexed colour
  in the second.
- The gallery exits cleanly on `q` (`exit=0`).
- No harness test file: the harness (step 22) is built in parallel, and the
  widgets are covered by snapshot tests.

## Notes

- Braille gives 2×4 dots per cell; half-blocks give 1×2 pixels with full colour.
  Use Braille for curves and half-blocks for heatmaps.
- Use display width, not byte length, for all text measurement.

## Decisions

- **Drawing.** Every widget is `Copy` or `Clone` and implements `Widget` by
  value, so `frame.render_widget(EnvelopeWidget::new(..), area)` works. All
  types are re-exported at the crate root.
- **Time mapping.** `TimeAxis::column(t, width)` includes the left edge of a
  column; the end of the range belongs to the last column. Use
  `LaneFrame::inner(area)` for every plot, the ruler included, so that all
  lanes share the same columns.
- **`EventLaneWidget`** puts the row names in a column on the left, which moves
  its time axis. Draw the cursor over `plot_area(inner)`, or call
  `label_width(0)` to drop the names and keep the columns of the other lanes.
- **`LineWidget`** puts value `i` of `n` in the middle of the `i`-th of `n`
  equal parts of the width, and its range fills the height exactly. A curve
  therefore lines up with a heatmap of the same time range: for bins `a..b`
  use the range `(a - 0.5, b - 0.5)` in semitones, because a bin's centre is
  its note. Values outside the range are cut off, not pinned to the edge.
- **`HeatmapWidget`** expects values column after column (time frame after
  frame), lowest bin first, which suits `SemitoneGram`. When data is denser
  than pixels the maximum wins.
- **Drawing over a heatmap.** Braille dots replace the `▀` of a cell and keep
  its background, so the lower pixel stays visible. Use `theme.contour` for
  the curve; white disappears on the bright end of the colour map.
- **`CursorOverlay`** blends colours halfway to white and never changes a
  symbol. Draw it last.
- **256 colours.** Widgets always draw 24-bit colour. The application calls
  `ColorDepth::detect()` once and `depth.quantize(frame.buffer_mut())` at the
  end of every frame; this covers all widgets, not only the heatmap. **Step 08
  has to add that call.**
- **Colour map.** "Inferno" from matplotlib 3.9.2 (CC0), because its low end is
  black. A test checks that its lightness rises evenly.
- **`EquationLine`** drops whole terms and adds them to a `… +n more` that the
  text already has. If even the first term is too long, that term is cut.
- **`LaneFrame`** also has a free-text `badge`, which step 18 needs for
  `♪ equation`.
- **Extra file:** `text.rs`, private, measures and shortens text the way ratatui
  draws it.
- **Speed:** a gallery frame at 200×50, 256-colour conversion included, takes
  1.1 to 2.5 ms in release, depending on what else runs. The test is marked
  `#[ignore]` and is run by `scripts/test-ignored.sh`.
- **tmux run** (`mg-07`) at 160×45 and 100×30: every widget is present and
  labelled, nothing overlaps, the picture changes between captures, `q` gives
  `exit=0`. With `COLORTERM=truecolor` the capture has only 24-bit colours
  (about 1750 codes), without it only indexed ones (about 560). At 100×30:

  ```text
  ▌│0:00       │0:01       │0:02        │0:03       │0:04       │0:05        │0:06
  ▌│1    ╵     ╵     ╵     │2    ╵      ╵     ╵     │3    ╵     ╵      ╵     │4
  ▌▸EnvelopeWidget + CursorOverlay [S]                    LaneFrame: focused, solo
  ▌⣾⡆⣀   ⣴⣆⢀⡀  ⢰⣦ ⡀  ⢠⣶⡄⣀  ⢀⣴⡄⢀⡀  ⣰⣦          ⢀⣤⡄   ⢠⣠⣄   ⢰⣀⣤    ⡆⣠⡀   ⣇⢠⡄   ⣷⣀⣄
  ▌⣿⣿⣿⣷⣶⣦⣿⣿⣿⣷⣶⣶⣼⣿⣿⣿⣶⣶⣼⣿⣷⣿⣧⣶⣾⣿⣿⣿⣷⣶⣶⣿⣿⣾⣿⣶⣶⣄⣀⣀⣀⣀⣀⣸⣿⣿⣿⣷⣶⣾⣿⣿⣾⣿⣶⣾⣿⣿⣷⣿⣦⣶⣿⣿⣷⣿⣦⣶⣿⣿⣿⣾⣷
  ```
- **Fix: the tests missed some faults in the widgets.** The full mutation run
  left nine survivors. Three were gaps in the tests, now covered by
  `room_for_bars_is_measured_on_the_longest_number`,
  `a_single_bar_in_view_is_always_shown` and a tie between grey and colour
  cube in `palette_entries_are_the_nearest`. Six were conditions that made no
  difference to the result; they were removed from `TimeAxis::span`,
  `LaneFrame`, `LineWidget`, `TimeRuler::render` and `format_time`.
- **Fix: the frame time was never checked automatically.**
  `a_frame_takes_under_5_ms` was ignored only in debug builds, so
  `scripts/test-ignored.sh`, which runs just the ignored tests of a release
  build, left it out. It now has a plain `#[ignore]`, and the nightly run and
  `scripts/verify-milestone.sh` include it.
