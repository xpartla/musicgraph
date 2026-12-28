//! Colours per stem, and the fallback for terminals with 256 colours.

use mg_core::StemId;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

/// Colours shared by all widgets, for a dark background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Full-mix lane.
    pub mix: Color,
    /// Vocals lane.
    pub vocals: Color,
    /// Drums lane.
    pub drums: Color,
    /// Bass lane.
    pub bass: Color,
    /// Guitar lane.
    pub guitar: Color,
    /// Piano lane.
    pub piano: Color,
    /// Lane of everything else.
    pub other: Color,
    /// Ordinary text.
    pub text: Color,
    /// Secondary text and minor ticks.
    pub dim: Color,
    /// Grid lines behind data.
    pub grid: Color,
    /// Bar ticks and bar numbers.
    pub bar: Color,
    /// Background of the focused lane's title.
    pub focus: Color,
    /// A curve on top of a heatmap; stands out from every colour of the map.
    pub contour: Color,
    /// The playback cursor.
    pub cursor: Color,
    /// Mute badge.
    pub muted: Color,
    /// Solo badge.
    pub soloed: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mix: Color::Rgb(200, 205, 215),
            vocals: Color::Rgb(255, 140, 120),
            drums: Color::Rgb(250, 200, 90),
            bass: Color::Rgb(110, 160, 255),
            guitar: Color::Rgb(120, 215, 140),
            piano: Color::Rgb(205, 145, 255),
            other: Color::Rgb(110, 210, 215),
            text: Color::Rgb(220, 223, 228),
            dim: Color::Rgb(125, 130, 140),
            grid: Color::Rgb(60, 64, 72),
            bar: Color::Rgb(235, 215, 150),
            focus: Color::Rgb(50, 56, 72),
            contour: Color::Rgb(0, 150, 255),
            cursor: Color::Rgb(255, 255, 255),
            muted: Color::Rgb(235, 95, 95),
            soloed: Color::Rgb(240, 210, 80),
        }
    }
}

impl Theme {
    /// The colour of a stem's lane.
    pub fn stem(&self, id: StemId) -> Color {
        match id {
            StemId::Mix => self.mix,
            StemId::Vocals => self.vocals,
            StemId::Drums => self.drums,
            StemId::Bass => self.bass,
            StemId::Guitar => self.guitar,
            StemId::Piano => self.piano,
            StemId::Other => self.other,
        }
    }
}

/// Mixes two colours: 0 gives `from`, 1 gives `to`.
///
/// The terminal's default colour counts as black. Named and indexed colours
/// have no known value; mixing with one gives `to`.
pub fn blend(from: Color, to: Color, amount: f32) -> Color {
    let rgb = |color| match color {
        Color::Rgb(r, g, b) => Some([r, g, b]),
        Color::Reset => Some([0; 3]),
        _ => None,
    };
    let (Some(a), Some(b)) = (rgb(from), rgb(to)) else {
        return to;
    };
    let mix = |i: usize| {
        let (a, b) = (f32::from(a[i]), f32::from(b[i]));
        (a + (b - a) * amount.clamp(0.0, 1.0)).round() as u8
    };
    Color::Rgb(mix(0), mix(1), mix(2))
}

/// How many colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorDepth {
    /// 24-bit colour.
    #[default]
    TrueColor,
    /// The 256-colour palette.
    Indexed,
}

impl ColorDepth {
    /// Reads the `COLORTERM` environment variable.
    pub fn detect() -> Self {
        Self::from_colorterm(std::env::var("COLORTERM").ok().as_deref())
    }

    /// Interprets a value of `COLORTERM`: `truecolor` and `24bit` promise
    /// 24-bit colour, anything else does not.
    pub fn from_colorterm(value: Option<&str>) -> Self {
        match value {
            Some("truecolor" | "24bit") => Self::TrueColor,
            _ => Self::Indexed,
        }
    }

    /// Replaces 24-bit colours by the nearest palette entry when the terminal
    /// needs it. Call this once per frame, after drawing all widgets.
    pub fn quantize(self, buf: &mut Buffer) {
        if self == Self::TrueColor {
            return;
        }
        for cell in &mut buf.content {
            cell.fg = to_indexed(cell.fg);
            cell.bg = to_indexed(cell.bg);
        }
    }
}

/// The nearest entry of the 256-colour palette. The first sixteen entries are
/// not used, because users change them. When a grey and an entry of the colour
/// cube are equally near, the cube wins, so that almost black stays black.
fn to_indexed(color: Color) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest = |v: u8| (0..6u8).min_by_key(|&i| LEVELS[usize::from(i)].abs_diff(v));
    let [ri, gi, bi] = [r, g, b].map(|v| nearest(v).unwrap_or(0));
    let cube = [ri, gi, bi].map(|i| LEVELS[usize::from(i)]);
    let mean = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    // The grey ramp is 8, 18, ... 238.
    let step = (mean.saturating_sub(3) / 10).min(23) as u8;
    let grey = [8 + 10 * step; 3];
    let distance = |candidate: [u8; 3]| -> u32 {
        [r, g, b]
            .iter()
            .zip(candidate)
            .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
            .sum()
    };
    Color::Indexed(if distance(grey) < distance(cube) {
        232 + step
    } else {
        16 + 36 * ri + 6 * gi + bi
    })
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;

    #[test]
    fn every_stem_has_its_own_colour() {
        let theme = Theme::default();
        let colours = [
            (StemId::Mix, theme.mix),
            (StemId::Vocals, theme.vocals),
            (StemId::Drums, theme.drums),
            (StemId::Bass, theme.bass),
            (StemId::Guitar, theme.guitar),
            (StemId::Piano, theme.piano),
            (StemId::Other, theme.other),
        ];
        for (i, (id, colour)) in colours.iter().enumerate() {
            assert_eq!(theme.stem(*id), *colour);
            assert!(colours[..i].iter().all(|(_, other)| other != colour));
        }
    }

    #[test]
    fn blends_channels() {
        let (a, b) = (Color::Rgb(0, 100, 200), Color::Rgb(100, 0, 200));
        assert_eq!(blend(a, b, 0.0), a);
        assert_eq!(blend(a, b, 1.0), b);
        assert_eq!(blend(a, b, 0.25), Color::Rgb(25, 75, 200));
        assert_eq!(blend(a, b, 7.0), b);
        assert_eq!(blend(Color::Reset, b, 0.5), Color::Rgb(50, 0, 100));
        assert_eq!(blend(Color::Red, b, 0.5), b);
    }

    #[test]
    fn colorterm_decides_the_depth() {
        for value in ["truecolor", "24bit"] {
            assert_eq!(
                ColorDepth::from_colorterm(Some(value)),
                ColorDepth::TrueColor
            );
        }
        for value in [None, Some(""), Some("yes")] {
            assert_eq!(ColorDepth::from_colorterm(value), ColorDepth::Indexed);
        }
        let expected = ColorDepth::from_colorterm(std::env::var("COLORTERM").ok().as_deref());
        assert_eq!(ColorDepth::detect(), expected);
    }

    #[test]
    fn palette_entries_are_the_nearest() {
        for (rgb, index) in [
            ((0, 0, 0), 16),
            ((255, 255, 255), 231),
            ((255, 0, 0), 196),
            ((95, 135, 175), 67),
            ((8, 8, 8), 232),
            ((129, 127, 128), 244),
            ((238, 238, 238), 255),
            ((90, 140, 170), 67),
            // As far from black as from the darkest grey: stays black.
            ((4, 4, 4), 16),
        ] {
            let colour = Color::Rgb(rgb.0, rgb.1, rgb.2);
            assert_eq!(to_indexed(colour), Color::Indexed(index), "{rgb:?}");
        }
        assert_eq!(to_indexed(Color::Reset), Color::Reset);
    }

    #[test]
    fn quantize_changes_only_limited_terminals() {
        let mut original = Buffer::empty(Rect::new(0, 0, 2, 1));
        original[(1, 0)]
            .set_fg(Color::Rgb(255, 0, 0))
            .set_bg(Color::Rgb(0, 0, 0));
        let mut buf = original.clone();
        ColorDepth::TrueColor.quantize(&mut buf);
        assert_eq!(buf, original);
        ColorDepth::Indexed.quantize(&mut buf);
        assert_eq!(buf[(1, 0)].fg, Color::Indexed(196));
        assert_eq!(buf[(1, 0)].bg, Color::Indexed(16));
        assert_eq!(buf[(0, 0)], original[(0, 0)]);
    }
}
