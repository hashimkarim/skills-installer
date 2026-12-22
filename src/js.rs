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
pub fn trim_start(s: &str) -> &str { s.trim_start_matches(is_space) }
pub fn trim_end(s: &str) -> &str { s.trim_end_matches(is_space) }

/// `[...new Set(list)]`.
pub fn unique<T: PartialEq + Clone>(list: &mut Vec<T>) { let mut out: Vec<T> = Vec::new(); for x in list.drain(..) { if !out.contains(&x) { out.push(x) } } *list = out }

/// The order `sort()` gives strings.
pub fn order(a: &str, b: &str) -> Ordering { a.encode_utf16().cmp(b.encode_utf16()) }

/// `a.localeCompare(b)`: the Unicode order for Latin text: punctuation, digits, letters; then accents; then small before
/// capital. Other scripts follow by code point.
pub fn locale_order(a: &str, b: &str) -> Ordering {
    use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};
    const MARKS: &str = "\t\n\u{b}\u{c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    fn primary(c: char) -> u32 {
        if let Some(i) = MARKS.chars().position(|m| m == c) { return 1 + i as u32 }
        if c.is_ascii_digit() { return 100 + c as u32 - '0' as u32 }
        let l = c.to_lowercase().next().unwrap_or(c);
        if l.is_ascii_lowercase() { 200 + l as u32 } else { 1000 + l as u32 }
    }
    let split = |s: &str| -> Vec<(char, String)> {
        let mut out: Vec<(char, String)> = Vec::new();
        // Letters the Unicode order takes apart, though normalizing doesn't.
        let s: String = s.chars().flat_map(|c| match c { 'ß' => ['s', 's'], 'æ' => ['a', 'e'], 'Æ' => ['A', 'E'], 'œ' => ['o', 'e'], 'Œ' => ['O', 'E'], 'ø' => ['o', '\u{338}'], 'Ø' => ['O', '\u{338}'], 'đ' => ['d', '\u{335}'], 'Đ' => ['D', '\u{335}'], 'ł' => ['l', '\u{335}'], 'Ł' => ['L', '\u{335}'], c => [c, '\0'] }).filter(|c| *c != '\0').collect();
        for c in s.nfd().filter(|c| !c.is_control() || MARKS.contains(*c)) { if is_combining_mark(c) && let Some(l) = out.last_mut() { l.1.push(c) } else { out.push((c, String::new())) } }
        out
    };
    let (x, y) = (split(a), split(b));
    x.iter().map(|c| primary(c.0)).cmp(y.iter().map(|c| primary(c.0)))
        .then_with(|| x.iter().map(|c| &c.1).cmp(y.iter().map(|c| &c.1)))
        .then_with(|| x.iter().map(|c| c.0.is_uppercase()).cmp(y.iter().map(|c| c.0.is_uppercase())))
        .then_with(|| a.contains(['ß', 'æ', 'œ', 'Æ', 'Œ']).cmp(&b.contains(['ß', 'æ', 'œ', 'Æ', 'Œ'])))
}

/// `decodeURIComponent`, or the text itself where that would throw.
pub fn decode_uri(s: &str) -> String { decode_uri_strict(s).unwrap_or_else(|| s.into()) }
/// `decodeURIComponent`; None where it would throw.
pub fn decode_uri_strict(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' { out.push(b[i]); i += 1; continue }
        let Some(n) = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) else { return None };
        out.push(n);
        i += 3;
    }
    String::from_utf8(out).ok()
}
/// `encodeURIComponent`.
pub fn encode_uri(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `parseInt(s, 10)`: the whole number a text starts with.
pub fn parse_int(s: &str) -> Option<i64> {
    let t = trim(s);
    let (minus, t) = match t.strip_prefix('-') { Some(r) => (true, r), None => (false, t.strip_prefix('+').unwrap_or(t)) };
    let n = t.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<i64>().ok()?;
    Some(if minus { -n } else { n })
}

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

    /// tests/data/sorted.json: lists, and the order `localeCompare` puts each in (tests/golden.e2e.ts).
    #[test]
    fn people_order_is_the_tools() {
        let file = crate::json::parse(include_str!("../tests/data/sorted.json")).unwrap();
        for c in file.as_arr().unwrap() {
            let read = |i: usize| c.as_arr().unwrap()[i].as_arr().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect::<Vec<_>>();
            let mut l = read(0);
            l.sort_by(|a, b| locale_order(a, b));
            assert_eq!(l, read(1));
        }
    }

    #[test]
    fn uri_parts_decode_whole_or_not_at_all() {
        assert_eq!([decode_uri("a%2Fb%C3%A9"), decode_uri("100%"), decode_uri("%ff"), encode_uri("a/b é(1)")], ["a/bé", "100%", "%ff", "a%2Fb%20%C3%A9(1)"]);
    }

    #[test]
    fn dates_read_as_toisostring() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(iso(1_798_761_599_999), "2026-12-31T23:59:59.999Z");
    }
}
