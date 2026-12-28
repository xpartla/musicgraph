//! Half-block heatmap and its colour map.

use std::ops::Range;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use crate::axis::source_range;

/// Colours for values from low to high.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorMap(&'static [u32; 256]);

impl ColorMap {
    /// Black through red and orange to pale yellow, perceptually uniform.
    pub const INFERNO: Self = Self(&INFERNO);

    /// A map from 256 colours written as `0xRRGGBB`.
    pub const fn from_table(table: &'static [u32; 256]) -> Self {
        Self(table)
    }

    /// The colour at a level from 0 to 1. Levels outside are limited to that
    /// range, and NaN counts as 0.
    pub fn color(self, level: f32) -> Color {
        let index = (level.clamp(0.0, 1.0) * 255.0).round() as usize;
        Color::from_u32(self.0[index])
    }
}

impl Default for ColorMap {
    fn default() -> Self {
        Self::INFERNO
    }
}

/// A grid of values as colours, two pixels per cell.
///
/// The grid is stretched to fill the area. Where several values share a pixel
/// the highest wins, so short or narrow peaks stay visible.
#[derive(Debug, Clone)]
pub struct HeatmapWidget<'a> {
    values: &'a [f32],
    bins: usize,
    visible: Range<usize>,
    range: (f32, f32),
    color_map: ColorMap,
}

impl<'a> HeatmapWidget<'a> {
    /// Draws `values`, stored column after column with `bins` values each,
    /// lowest bin first; bin 0 is at the bottom. `range` gives the values that
    /// get the first and the last colour. An incomplete last column is ignored.
    pub fn new(values: &'a [f32], bins: usize, range: (f32, f32)) -> Self {
        Self {
            values,
            bins,
            visible: 0..bins,
            range,
            color_map: ColorMap::default(),
        }
    }

    /// Shows only these bins.
    #[must_use]
    pub fn visible_bins(mut self, bins: Range<usize>) -> Self {
        self.visible = bins.start..bins.end.min(self.bins);
        self
    }

    /// Chooses the colours.
    #[must_use]
    pub fn color_map(mut self, map: ColorMap) -> Self {
        self.color_map = map;
        self
    }
}

impl Widget for HeatmapWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        let columns = self.values.len().checked_div(self.bins).unwrap_or(0);
        if columns == 0 || self.visible.is_empty() {
            return;
        }
        let (low, high) = self.range;
        let pixel_rows = usize::from(area.height) * 2;
        let pixel = |x: u16, row: usize| {
            let bins = source_range(pixel_rows - 1 - row, pixel_rows, self.visible.len());
            let peak = source_range(usize::from(x), usize::from(area.width), columns)
                .flat_map(|column| {
                    let first = column * self.bins + self.visible.start;
                    &self.values[first + bins.start..first + bins.end]
                })
                .fold(f32::NAN, |peak, &value| peak.max(value));
            self.color_map.color((peak - low) / (high - low))
        };
        for y in 0..area.height {
            for x in 0..area.width {
                let row = usize::from(y) * 2;
                buf[(area.x + x, area.y + y)]
                    .set_symbol("▀")
                    .set_fg(pixel(x, row))
                    .set_bg(pixel(x, row + 1));
            }
        }
    }
}

/// The "inferno" map by Nathaniel J. Smith and Stefan van der Walt, released
/// into the public domain (CC0) with matplotlib.
const INFERNO: [u32; 256] = [
    0x000004, 0x010005, 0x010106, 0x010108, 0x02010a, 0x02020c, 0x02020e, 0x030210, 0x040312,
    0x040314, 0x050417, 0x060419, 0x07051b, 0x08051d, 0x09061f, 0x0a0722, 0x0b0724, 0x0c0826,
    0x0d0829, 0x0e092b, 0x10092d, 0x110a30, 0x120a32, 0x140b34, 0x150b37, 0x160b39, 0x180c3c,
    0x190c3e, 0x1b0c41, 0x1c0c43, 0x1e0c45, 0x1f0c48, 0x210c4a, 0x230c4c, 0x240c4f, 0x260c51,
    0x280b53, 0x290b55, 0x2b0b57, 0x2d0b59, 0x2f0a5b, 0x310a5c, 0x320a5e, 0x340a5f, 0x360961,
    0x380962, 0x390963, 0x3b0964, 0x3d0965, 0x3e0966, 0x400a67, 0x420a68, 0x440a68, 0x450a69,
    0x470b6a, 0x490b6a, 0x4a0c6b, 0x4c0c6b, 0x4d0d6c, 0x4f0d6c, 0x510e6c, 0x520e6d, 0x540f6d,
    0x550f6d, 0x57106e, 0x59106e, 0x5a116e, 0x5c126e, 0x5d126e, 0x5f136e, 0x61136e, 0x62146e,
    0x64156e, 0x65156e, 0x67166e, 0x69166e, 0x6a176e, 0x6c186e, 0x6d186e, 0x6f196e, 0x71196e,
    0x721a6e, 0x741a6e, 0x751b6e, 0x771c6d, 0x781c6d, 0x7a1d6d, 0x7c1d6d, 0x7d1e6d, 0x7f1e6c,
    0x801f6c, 0x82206c, 0x84206b, 0x85216b, 0x87216b, 0x88226a, 0x8a226a, 0x8c2369, 0x8d2369,
    0x8f2469, 0x902568, 0x922568, 0x932667, 0x952667, 0x972766, 0x982766, 0x9a2865, 0x9b2964,
    0x9d2964, 0x9f2a63, 0xa02a63, 0xa22b62, 0xa32c61, 0xa52c60, 0xa62d60, 0xa82e5f, 0xa92e5e,
    0xab2f5e, 0xad305d, 0xae305c, 0xb0315b, 0xb1325a, 0xb3325a, 0xb43359, 0xb63458, 0xb73557,
    0xb93556, 0xba3655, 0xbc3754, 0xbd3853, 0xbf3952, 0xc03a51, 0xc13a50, 0xc33b4f, 0xc43c4e,
    0xc63d4d, 0xc73e4c, 0xc83f4b, 0xca404a, 0xcb4149, 0xcc4248, 0xce4347, 0xcf4446, 0xd04545,
    0xd24644, 0xd34743, 0xd44842, 0xd54a41, 0xd74b3f, 0xd84c3e, 0xd94d3d, 0xda4e3c, 0xdb503b,
    0xdd513a, 0xde5238, 0xdf5337, 0xe05536, 0xe15635, 0xe25734, 0xe35933, 0xe45a31, 0xe55c30,
    0xe65d2f, 0xe75e2e, 0xe8602d, 0xe9612b, 0xea632a, 0xeb6429, 0xeb6628, 0xec6726, 0xed6925,
    0xee6a24, 0xef6c23, 0xef6e21, 0xf06f20, 0xf1711f, 0xf1731d, 0xf2741c, 0xf3761b, 0xf37819,
    0xf47918, 0xf57b17, 0xf57d15, 0xf67e14, 0xf68013, 0xf78212, 0xf78410, 0xf8850f, 0xf8870e,
    0xf8890c, 0xf98b0b, 0xf98c0a, 0xf98e09, 0xfa9008, 0xfa9207, 0xfa9407, 0xfb9606, 0xfb9706,
    0xfb9906, 0xfb9b06, 0xfb9d07, 0xfc9f07, 0xfca108, 0xfca309, 0xfca50a, 0xfca60c, 0xfca80d,
    0xfcaa0f, 0xfcac11, 0xfcae12, 0xfcb014, 0xfcb216, 0xfcb418, 0xfbb61a, 0xfbb81d, 0xfbba1f,
    0xfbbc21, 0xfbbe23, 0xfac026, 0xfac228, 0xfac42a, 0xfac62d, 0xf9c72f, 0xf9c932, 0xf9cb35,
    0xf8cd37, 0xf8cf3a, 0xf7d13d, 0xf7d340, 0xf6d543, 0xf6d746, 0xf5d949, 0xf5db4c, 0xf4dd4f,
    0xf4df53, 0xf4e156, 0xf3e35a, 0xf3e55d, 0xf2e661, 0xf2e865, 0xf2ea69, 0xf1ec6d, 0xf1ed71,
    0xf1ef75, 0xf1f179, 0xf2f27d, 0xf2f482, 0xf3f586, 0xf3f68a, 0xf4f88e, 0xf5f992, 0xf6fa96,
    0xf8fb9a, 0xf9fc9d, 0xfafda1, 0xfcffa4,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(widget: HeatmapWidget<'_>, width: u16, height: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area, &mut buf);
        buf
    }

    /// Levels of the pixels, top row first.
    fn pixels(buf: &Buffer) -> Vec<Vec<Color>> {
        buf.content
            .chunks(usize::from(buf.area.width))
            .flat_map(|row| {
                [
                    row.iter().map(|cell| cell.fg).collect(),
                    row.iter().map(|cell| cell.bg).collect(),
                ]
            })
            .collect()
    }

    fn at(level: f32) -> Color {
        ColorMap::INFERNO.color(level)
    }

    /// Perceived brightness (Rec. 709 luma of the linear colour).
    fn luminance(color: Color) -> f64 {
        let Color::Rgb(r, g, b) = color else {
            panic!("not a 24-bit colour: {color:?}")
        };
        let linear = |v: u8| (f64::from(v) / 255.0).powf(2.2);
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    #[test]
    fn colour_map_gets_steadily_brighter() {
        assert_eq!(at(0.0), Color::Rgb(0, 0, 4));
        assert_eq!(at(1.0), Color::Rgb(252, 255, 164));
        let levels: Vec<f64> = (0..=16).map(|i| luminance(at(i as f32 / 16.0))).collect();
        assert!(levels.is_sorted_by(|a, b| a < b), "{levels:?}");
        // Lightness is roughly linear in the level: that is what makes the map
        // perceptually uniform.
        for (i, level) in levels.iter().enumerate() {
            // CIE L*, from 0 to 1.
            let lightness = if *level < 0.008856 {
                9.033 * level
            } else {
                1.16 * level.cbrt() - 0.16
            };
            assert!(
                (lightness - i as f64 / 16.0).abs() < 0.08,
                "{i}: {lightness}"
            );
        }
    }

    #[test]
    fn colour_map_limits_its_input() {
        assert_eq!(at(-3.0), at(0.0));
        assert_eq!(at(f32::INFINITY), at(1.0));
        assert_eq!(at(f32::NAN), at(0.0));
        assert_ne!(at(0.5), at(0.51));
    }

    #[test]
    fn low_bins_are_at_the_bottom_and_time_goes_right() {
        // Two columns of two bins.
        let values = [0.0, 1.0, 2.0, 4.0];
        let buf = draw(HeatmapWidget::new(&values, 2, (0.0, 4.0)), 2, 1);
        assert_eq!(pixels(&buf), [[at(0.25), at(1.0)], [at(0.0), at(0.5)]]);
        assert!(buf.content.iter().all(|cell| cell.symbol() == "▀"));
    }

    #[test]
    fn grids_are_stretched_and_shrunk() {
        let stretched = draw(HeatmapWidget::new(&[0.0, 1.0], 2, (0.0, 1.0)), 2, 2);
        assert_eq!(
            pixels(&stretched),
            [[at(1.0); 2], [at(1.0); 2], [at(0.0); 2], [at(0.0); 2]]
        );
        // Four columns of four bins with one peak in the first quarter.
        let mut values = [0.0; 16];
        values[5] = 1.0;
        let shrunk = draw(HeatmapWidget::new(&values, 4, (0.0, 1.0)), 2, 1);
        assert_eq!(pixels(&shrunk), [[at(0.0), at(0.0)], [at(1.0), at(0.0)]]);
    }

    #[test]
    fn range_has_an_offset() {
        let buf = draw(HeatmapWidget::new(&[-60.0, -30.0], 2, (-60.0, 0.0)), 1, 1);
        assert_eq!(pixels(&buf), [[at(0.5)], [at(0.0)]]);
    }

    #[test]
    fn shows_only_the_visible_bins() {
        let values = [0.0, 0.25, 0.5, 1.0];
        let widget = HeatmapWidget::new(&values, 4, (0.0, 1.0));
        let buf = draw(widget.clone().visible_bins(1..3), 1, 1);
        assert_eq!(pixels(&buf), [[at(0.5)], [at(0.25)]]);
        let buf = draw(widget.clone().visible_bins(2..99), 1, 1);
        assert_eq!(pixels(&buf), [[at(1.0)], [at(0.5)]]);
        let empty = draw(widget.visible_bins(7..9), 1, 1);
        assert_eq!(empty, Buffer::empty(empty.area));
    }

    #[test]
    fn missing_values_are_dark_and_partial_columns_ignored() {
        let nan = f32::NAN;
        let buf = draw(HeatmapWidget::new(&[nan, nan, 1.0], 2, (0.0, 1.0)), 1, 1);
        assert_eq!(pixels(&buf), [[at(0.0)], [at(0.0)]]);
        for bins in [0, 4] {
            let buf = draw(HeatmapWidget::new(&[1.0; 3], bins, (0.0, 1.0)), 1, 1);
            assert_eq!(buf, Buffer::empty(buf.area));
        }
    }

    #[test]
    fn colour_map_can_be_replaced() {
        static GREEN: [u32; 256] = [0x00ff00; 256];
        let widget = HeatmapWidget::new(&[1.0], 1, (0.0, 1.0));
        let buf = draw(widget.color_map(ColorMap::from_table(&GREEN)), 1, 1);
        assert_eq!(pixels(&buf), [[Color::Rgb(0, 255, 0)]; 2]);
    }
}
