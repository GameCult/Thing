//! Format: total and locale-free. Each function takes the value the site read and returns the
//! text, or the reason the value does not fit (a detail that never carries the value).

use thing_contract::{AffixFormat, NumberFormat, is_timestamp_text};

/// Fixed-point text of `n` at `format.precision`, scaled by 100 for a percent, with the percent
/// sign and the unit. Non-finite numbers print as NaN, inf, -inf; negative zero prints as zero.
pub fn number(n: f64, format: &NumberFormat) -> String {
    let scaled = if format.percent { n * 100.0 } else { n };
    let mut text = if scaled.is_nan() {
        "NaN".to_string()
    } else if scaled.is_infinite() {
        if scaled > 0.0 { "inf" } else { "-inf" }.to_string()
    } else {
        format!("{scaled:.*}", format.precision.get() as usize)
    };
    if text.starts_with('-') && text[1..].bytes().all(|byte| byte == b'0' || byte == b'.') {
        text.remove(0);
    }
    if format.percent {
        text.push('%');
    }
    if let Some(unit) = &format.unit {
        text.push(' ');
        text.push_str(unit);
    }
    text
}

/// Seconds rounded half away from zero, printed by the largest unit present with the later
/// units at two digits: `5s`, `1m 05s`, `1h 00m 05s`, `1d 01h 00m 00s`, a leading `-` when negative.
pub fn duration(seconds: f64) -> Result<String, &'static str> {
    if !seconds.is_finite() {
        return Err("a duration is not finite");
    }
    let total = seconds.round() as i128;
    let t = total.unsigned_abs();
    let (days, hours, minutes, secs) = (t / 86_400, t % 86_400 / 3_600, t % 3_600 / 60, t % 60);
    let body = if days > 0 {
        format!("{days}d {hours:02}h {minutes:02}m {secs:02}s")
    } else if hours > 0 {
        format!("{hours}h {minutes:02}m {secs:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {secs:02}s")
    } else {
        format!("{secs}s")
    };
    Ok(if total < 0 { format!("-{body}") } else { body })
}

const FIRST_SECOND: i128 = -62_135_596_800; // 0001-01-01T00:00:00Z
const LAST_SECOND: i128 = 253_402_300_799; // 9999-12-31T23:59:59Z

/// Unix seconds, floored, as `YYYY-MM-DDTHH:MM:SSZ` in UTC, years 0001 to 9999.
pub fn timestamp(seconds: f64) -> Result<String, &'static str> {
    if !seconds.is_finite() {
        return Err("a timestamp is not finite");
    }
    let floored = seconds.floor() as i128;
    if !(FIRST_SECOND..=LAST_SECOND).contains(&floored) {
        return Err("a timestamp is outside years 0001 to 9999");
    }
    let (days, rest) = (floored.div_euclid(86_400), floored.rem_euclid(86_400));
    let (year, month, day) = civil(days as i64);
    Ok(format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3_600, rest % 3_600 / 60, rest % 60))
}

/// Days since 1970-01-01 as a proleptic Gregorian date.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// Text that is already a `stored_at` stamp, as written.
pub fn stamp(text: &str) -> Result<String, &'static str> {
    if is_timestamp_text(text) { Ok(text.to_string()) } else { Err("the text is not a timestamp") }
}

pub fn affix(text: &str, format: &AffixFormat) -> String {
    format!("{}{text}{}", format.prefix, format.suffix)
}

#[cfg(test)]
mod tests {
    use thing_contract::Count;

    use super::*;

    fn fmt(precision: i32, percent: bool, unit: Option<&str>) -> NumberFormat {
        NumberFormat { precision: Count::try_new(precision).unwrap(), percent, unit: unit.map(Into::into) }
    }

    #[test]
    fn number_table() {
        let table = [
            (0.42, fmt(1, true, None), "42.0%"),
            (3.14159, fmt(2, false, None), "3.14"),
            (2.5, fmt(0, false, None), "2"),
            (1234.5, fmt(1, false, Some("MB")), "1234.5 MB"),
            (0.5, fmt(0, true, Some("of cap")), "50% of cap"),
            (-0.0, fmt(1, false, None), "0.0"),
            (-0.04, fmt(1, false, None), "0.0"),
            (-1.25, fmt(1, false, None), "-1.2"),
            (f64::NAN, fmt(2, true, None), "NaN%"),
            (f64::INFINITY, fmt(2, false, Some("x")), "inf x"),
            (f64::NEG_INFINITY, fmt(0, false, None), "-inf"),
        ];
        for (n, format, expected) in table {
            assert_eq!(number(n, &format), expected, "{n} {format:?}");
        }
    }

    #[test]
    fn duration_table() {
        let table = [
            (0.0, "0s"),
            (5.0, "5s"),
            (59.4, "59s"),
            (59.5, "1m 00s"),
            (65.0, "1m 05s"),
            (3605.0, "1h 00m 05s"),
            (90_000.0, "1d 01h 00m 00s"),
            (-65.0, "-1m 05s"),
            (-0.4, "0s"),
            (-0.5, "-1s"),
        ];
        for (seconds, expected) in table {
            assert_eq!(duration(seconds).unwrap(), expected, "{seconds}");
        }
        assert!(duration(f64::NAN).is_err() && duration(f64::INFINITY).is_err());
    }

    #[test]
    fn timestamp_table() {
        let table = [
            (0.0, "1970-01-01T00:00:00Z"),
            (0.9, "1970-01-01T00:00:00Z"),
            (-0.1, "1969-12-31T23:59:59Z"),
            (951_782_400.0, "2000-02-29T00:00:00Z"),
            (1_767_225_600.0, "2026-01-01T00:00:00Z"),
            (-62_135_596_800.0, "0001-01-01T00:00:00Z"),
            (253_402_300_799.0, "9999-12-31T23:59:59Z"),
        ];
        for (seconds, expected) in table {
            assert_eq!(timestamp(seconds).unwrap(), expected, "{seconds}");
        }
        assert!(timestamp(253_402_300_800.0).is_err());
        assert!(timestamp(-62_135_596_801.0).is_err());
        assert!(timestamp(f64::NAN).is_err());
    }

    #[test]
    fn stamp_text_is_printed_as_written() {
        assert_eq!(stamp("2026-01-01T00:00:00Z").unwrap(), "2026-01-01T00:00:00Z");
        assert_eq!(stamp("2026-01-01T02:00:00.5+02:00").unwrap(), "2026-01-01T02:00:00.5+02:00");
        assert!(stamp("yesterday").is_err());
        assert!(stamp("2026-01-01 00:00:00Z").is_err());
    }

    #[test]
    fn affix_wraps_text() {
        let format = AffixFormat { prefix: "[".into(), suffix: "]".into() };
        assert_eq!(affix("ok", &format), "[ok]");
    }
}
