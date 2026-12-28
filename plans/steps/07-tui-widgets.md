# Step 07 — TUI widgets

Status: todo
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

(fill in)
