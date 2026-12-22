//! The JavaScript string, number and date rules the command line's text
//! depends on, where Rust's own differ: sorts compare UTF-16 units, and white
//! space is JavaScript's list.

use std::cmp::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

/// JavaScript's `\s`.
pub fn is_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}
pub fn trim(s: &str) -> &str { s.trim_matches(is_space) }
pub fn trim_end(s: &str) -> &str { s.trim_end_matches(is_space) }

/// The order `sort()` gives strings.
pub fn order(a: &str, b: &str) -> Ordering { a.encode_utf16().cmp(b.encode_utf16()) }

pub fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }

/// `new Date(ms).toISOString()`, for years 1970 to 9999.
pub fn iso(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Days since 0000-03-01, in 400-year eras (Howard Hinnant's civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60, rest % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_trims_and_sorts_as_javascript_does() {
        let mut l = vec!["\u{ffff}".to_string(), "😀".into(), "B".into(), "a".into()];
        l.sort_by(|a, b| order(a, b));
        assert_eq!(l, ["B", "a", "😀", "\u{ffff}"], "UTF-16 order, not UTF-8");
        assert_eq!(trim("\u{feff}\u{a0} x\u{85}\n"), "x\u{85}");
    }

    #[test]
    fn dates_read_as_toisostring() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(iso(1_798_761_599_999), "2026-12-31T23:59:59.999Z");
    }
}
