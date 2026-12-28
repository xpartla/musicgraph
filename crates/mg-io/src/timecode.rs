//! Reading times typed by a person.

use mg_core::Seconds;

use crate::{Error, Result};

/// Reads a time written as `ss`, `mm:ss` or `hh:mm:ss`. The seconds may have a
/// fraction.
///
/// The leading part may be any size (`90:00` is an hour and a half); the parts
/// after it must be below 60.
///
/// ```
/// assert_eq!(mg_io::parse_timecode("7:42").unwrap(), 462.0);
/// assert_eq!(mg_io::parse_timecode("1:00:01.5").unwrap(), 3601.5);
/// ```
pub fn parse_timecode(text: &str) -> Result<Seconds> {
    parse(text.trim()).ok_or_else(|| Error::InvalidTime(text.to_owned()))
}

fn parse(text: &str) -> Option<Seconds> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let is_last = index + 1 == parts.len();
        let (whole, fraction) = match part.split_once('.') {
            Some((whole, fraction)) if is_last => (whole, fraction),
            Some(_) => return None,
            None => (*part, "0"),
        };
        // Checked by hand because `f64` also parses "-1", "1e3" and "inf".
        let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !is_digits(whole) || !is_digits(fraction) {
            return None;
        }
        let value: f64 = part.parse().ok()?;
        if index > 0 && value >= 60.0 {
            return None;
        }
        total = total * 60.0 + value;
    }
    // A very long row of digits parses as infinity.
    total.is_finite().then_some(total)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn accepts_the_three_forms() {
        for (text, seconds) in [
            ("0", 0.0),
            ("42", 42.0),
            ("90", 90.0),
            ("12.25", 12.25),
            ("7:42", 462.0),
            ("07:02.5", 422.5),
            ("90:00", 5_400.0),
            ("1:02:03", 3_723.0),
            ("01:00:00.125", 3_600.125),
            (" 7:42 ", 462.0),
        ] {
            assert_eq!(parse_timecode(text).unwrap(), seconds, "{text}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        let long = "9".repeat(400);
        for text in [
            "", ":", "1:", ":30", "1:2:3:4", "-5", "+5", "1:-5", "1e3", "inf", "nan", "7:60",
            "1:60:00", "1.5:00", "5.", ".5", "1.2.3", "7m42s", "7 :42", &long,
        ] {
            let error = parse_timecode(text).unwrap_err();
            assert!(
                matches!(&error, Error::InvalidTime(t) if t == text),
                "{text}"
            );
        }
    }

    proptest! {
        #[test]
        fn any_text_gives_a_usable_time_or_an_error(text in "[0-9:. a-z-]{0,12}|.*") {
            if let Ok(seconds) = parse_timecode(&text) {
                prop_assert!(seconds.is_finite() && seconds >= 0.0);
            }
        }

        #[test]
        fn undoes_formatting(h in 0u32..100, m in 0u32..60, s in 0u32..60, ms in 0u32..1000) {
            let seconds = parse_timecode(&format!("{h}:{m:02}:{s:02}.{ms:03}")).unwrap();
            let expected = f64::from(h * 3600 + m * 60 + s) + f64::from(ms) / 1000.0;
            prop_assert!((seconds - expected).abs() < 1e-9);
        }
    }
}
