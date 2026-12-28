//! Mapping between time and screen columns.

use std::ops::Range;

use mg_core::Seconds;

/// Rounding errors in a time may move it by this much of a column.
const TOLERANCE: f64 = 1e-6;

/// The time range that a plot covers from its left edge to its right edge.
///
/// Column `c` of `width` covers `width`-ths of the range, including its left
/// edge and excluding its right edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeAxis {
    /// Time at the left edge.
    pub t0: Seconds,
    /// Time at the right edge.
    pub t1: Seconds,
}

impl TimeAxis {
    /// An axis from `t0` to `t1`.
    pub fn new(t0: Seconds, t1: Seconds) -> Self {
        Self { t0, t1 }
    }

    /// Length of the range. Zero when the range is empty, reversed or not
    /// finite; such an axis has no columns.
    pub fn span(&self) -> Seconds {
        let span = self.t1 - self.t0;
        if span.is_finite() && span > 0.0 {
            span
        } else {
            0.0
        }
    }

    /// The column that shows time `t`, or `None` when it is out of view.
    ///
    /// The end of the range belongs to the last column, so a cursor at the end
    /// of a file stays visible.
    pub fn column(&self, t: Seconds, width: u16) -> Option<u16> {
        let span = self.span();
        if width == 0 || span == 0.0 || !(self.t0..=self.t1).contains(&t) {
            return None;
        }
        let position = (t - self.t0) / span * f64::from(width) + TOLERANCE;
        Some((position as u16).min(width - 1))
    }

    /// Time at the left edge of a column.
    pub fn time_at(&self, column: u16, width: u16) -> Seconds {
        self.t0 + self.span() * f64::from(column) / f64::from(width.max(1))
    }
}

/// The part of `len` data items that output position `index` of `count` shows.
///
/// With fewer positions than items the parts follow each other without a gap;
/// with more, neighbouring positions repeat an item.
pub(crate) fn source_range(index: usize, count: usize, len: usize) -> Range<usize> {
    if count == 0 || len == 0 {
        return 0..0;
    }
    let start = (index * len / count).min(len - 1);
    let end = ((index + 1) * len / count).clamp(start + 1, len);
    start..end
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn columns_cover_equal_parts_of_the_range() {
        let axis = TimeAxis::new(10.0, 20.0);
        assert_eq!(axis.span(), 10.0);
        assert_eq!(axis.column(10.0, 100), Some(0));
        assert_eq!(axis.column(10.09, 100), Some(0));
        assert_eq!(axis.column(10.1, 100), Some(1));
        assert_eq!(axis.column(15.0, 100), Some(50));
        assert_eq!(axis.column(20.0, 100), Some(99));
        assert_eq!(axis.time_at(0, 100), 10.0);
        assert_eq!(axis.time_at(25, 100), 12.5);
    }

    #[test]
    fn times_out_of_view_have_no_column() {
        let axis = TimeAxis::new(10.0, 20.0);
        for t in [9.999, 20.001, f64::NAN, f64::INFINITY] {
            assert_eq!(axis.column(t, 100), None, "{t}");
        }
        assert_eq!(axis.column(15.0, 0), None);
    }

    #[test]
    fn unusable_ranges_have_no_columns() {
        for (t0, t1) in [
            (1.0, 1.0),
            (2.0, 1.0),
            (f64::NAN, 1.0),
            (0.0, f64::INFINITY),
        ] {
            let axis = TimeAxis::new(t0, t1);
            assert_eq!(axis.span(), 0.0);
            assert_eq!(axis.column(1.0, 10), None);
        }
        assert_eq!(TimeAxis::new(3.0, 3.0).time_at(5, 0), 3.0);
    }

    #[test]
    fn source_ranges_shrink_and_stretch() {
        let ranges =
            |count, len| -> Vec<_> { (0..count).map(|i| source_range(i, count, len)).collect() };
        assert_eq!(ranges(2, 5), [0..2, 2..5]);
        assert_eq!(ranges(4, 2), [0..1, 0..1, 1..2, 1..2]);
        assert_eq!(ranges(2, 0), [0..0, 0..0]);
        assert_eq!(source_range(0, 0, 3), 0..0);
        assert_eq!(source_range(9, 2, 3), 2..3);
    }

    proptest! {
        #[test]
        fn a_column_contains_its_own_left_edge(
            t0 in 0.0f64..36_000.0, span in 0.01f64..36_000.0, width in 1u16..500, c in 0u16..500,
        ) {
            let c = c % width;
            let axis = TimeAxis::new(t0, t0 + span);
            prop_assert_eq!(axis.column(axis.time_at(c, width), width), Some(c));
        }

        #[test]
        fn source_ranges_use_every_item(count in 1usize..300, len in 1usize..300) {
            let mut next = 0;
            for i in 0..count {
                let range = source_range(i, count, len);
                prop_assert!(!range.is_empty() && range.start <= next);
                next = range.end;
            }
            prop_assert_eq!(next, len);
        }
    }
}
