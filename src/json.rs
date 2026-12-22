//! JSON as JavaScript reads and writes it: `JSON.parse`'s grammar, an
//! object's key order (whole numbers first, then as added), numbers as
//! doubles, and `JSON.stringify`'s text. Files people and agents own are
//! written back through this, so it has to match byte for byte.

/// `{…}` in JavaScript's order, holding any one kind of value.
#[derive(Clone, Debug, PartialEq)]
pub struct Map<V>(Vec<(String, V)>);
pub type Obj = Map<Json>;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Obj),
}

/// A key JavaScript treats as an index: it sorts before the others, by number.
fn index_of(key: &str) -> Option<u32> {
    let b = key.as_bytes();
    let plain = !b.is_empty() && b.iter().all(u8::is_ascii_digit) && (b.len() == 1 || b[0] != b'0');
    if !plain { return None }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

impl<V> Default for Map<V> { fn default() -> Self { Map(Vec::new()) } }
impl<V> Map<V> {
    pub fn new() -> Self { Self::default() }
    pub fn get(&self, key: &str) -> Option<&V> { self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v) }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> { self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v) }
    pub fn has(&self, key: &str) -> bool { self.get(key).is_some() }
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<V>) {
        let (key, value) = (key.into(), value.into());
        if let Some(at) = self.get_mut(&key) { *at = value; return }
        match index_of(&key) {
            None => self.0.push((key, value)),
            Some(n) => {
                let at = self.0.iter().position(|(k, _)| index_of(k).is_none_or(|m| m > n)).unwrap_or(self.0.len());
                self.0.insert(at, (key, value));
            }
        }
    }
    pub fn with(mut self, key: &str, value: impl Into<V>) -> Self { self.set(key, value); self }
    /// Sets the key only when there is a value (`...(x ? { key: x } : {})`).
    pub fn maybe(mut self, key: &str, value: Option<impl Into<V>>) -> Self {
        if let Some(v) = value { self.set(key, v) }
        self
    }
    pub fn remove(&mut self, key: &str) -> Option<V> {
        let at = self.0.iter().position(|(k, _)| k == key)?;
        Some(self.0.remove(at).1)
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&String, &V)> { self.0.iter().map(|(k, v)| (k, v)) }
    pub fn keys(&self) -> impl Iterator<Item = &String> { self.0.iter().map(|(k, _)| k) }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
}
impl<V: Default> Map<V> {
}
impl<V: Clone> Map<V> {
}
impl Obj {
    pub fn str(&self, key: &str) -> Option<&str> { self.get(key).and_then(Json::as_str) }
}
impl<V> FromIterator<(String, V)> for Map<V> {
    fn from_iter<T: IntoIterator<Item = (String, V)>>(iter: T) -> Self {
        let mut o = Map::new();
        for (k, v) in iter { o.set(k, v) }
        o
    }
}

impl Json {
    /// `JSON.parse`; None when it isn't JSON.
    pub fn parse(text: &str) -> Option<Json> { parse(text) }
    pub fn as_str(&self) -> Option<&str> { if let Json::Str(s) = self { Some(s) } else { None } }
    pub fn as_obj(&self) -> Option<&Obj> { if let Json::Obj(o) = self { Some(o) } else { None } }
    pub fn as_obj_mut(&mut self) -> Option<&mut Obj> { if let Json::Obj(o) = self { Some(o) } else { None } }
    pub fn as_arr(&self) -> Option<&[Json]> { if let Json::Arr(a) = self { Some(a) } else { None } }
    pub fn as_num(&self) -> Option<f64> { if let Json::Num(n) = self { Some(*n) } else { None } }
    pub fn get(&self, key: &str) -> Option<&Json> { self.as_obj()?.get(key) }
    /// Whether JavaScript takes it for true.
    pub fn truthy(&self) -> bool { match self { Json::Null => false, Json::Bool(b) => *b, Json::Num(n) => *n != 0.0 && !n.is_nan(), Json::Str(s) => !s.is_empty(), _ => true } }
    /// `JSON.stringify(v, null, 2)`.
    pub fn pretty(&self) -> String { self.stringify("  ") }
    /// `JSON.stringify(v, null, indent)`: at most ten characters of indent count.
    pub fn stringify(&self, indent: &str) -> String {
        let indent: String = indent.chars().take(10).collect();
        let mut out = String::new();
        write(self, &indent, 0, &mut out);
        out
    }
}

impl From<&str> for Json { fn from(s: &str) -> Self { Json::Str(s.into()) } }
impl From<String> for Json { fn from(s: String) -> Self { Json::Str(s) } }
impl From<&String> for Json { fn from(s: &String) -> Self { Json::Str(s.clone()) } }
impl From<bool> for Json { fn from(b: bool) -> Self { Json::Bool(b) } }
impl From<f64> for Json { fn from(n: f64) -> Self { Json::Num(n) } }
impl From<u64> for Json { fn from(n: u64) -> Self { Json::Num(n as f64) } }
impl From<usize> for Json { fn from(n: usize) -> Self { Json::Num(n as f64) } }
impl From<i32> for Json { fn from(n: i32) -> Self { Json::Num(n.into()) } }
impl From<Obj> for Json { fn from(o: Obj) -> Self { Json::Obj(o) } }
impl From<&Obj> for Json { fn from(o: &Obj) -> Self { Json::Obj(o.clone()) } }
impl From<&Json> for Json { fn from(v: &Json) -> Self { v.clone() } }
impl<T: Into<Json>> From<Vec<T>> for Json { fn from(v: Vec<T>) -> Self { Json::Arr(v.into_iter().map(Into::into).collect()) } }
impl From<&[String]> for Json { fn from(v: &[String]) -> Self { Json::Arr(v.iter().map(Into::into).collect()) } }
impl From<&Vec<String>> for Json { fn from(v: &Vec<String>) -> Self { v.as_slice().into() } }
/// `x ?? null`.
impl<T: Into<Json>> From<Option<T>> for Json { fn from(v: Option<T>) -> Self { v.map_or(Json::Null, Into::into) } }

/// An object literal: `obj! { "a" => 1u64, "b" => "x" }`.
#[macro_export]
macro_rules! obj {
    () => { $crate::json::Obj::new() };
    ($($k:expr => $v:expr),+ $(,)?) => {{ let mut o = $crate::json::Obj::new(); $(o.set($k, $v);)+ o }};
}

/// A number as JavaScript prints it.
pub fn number(n: f64) -> String {
    if !n.is_finite() { return "null".into() }
    if n == 0.0 { return "0".into() }
    let abs = n.abs();
    if (1e-6..1e21).contains(&abs) { return format!("{n}") }
    let s = format!("{n:e}");
    let (digits, exp) = s.split_once('e').expect("an exponent");
    format!("{digits}e{}{exp}", if exp.starts_with('-') { "" } else { "+" })
}

fn quote_into(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write(v: &Json, indent: &str, depth: usize, out: &mut String) {
    let line = |out: &mut String, depth: usize| {
        if !indent.is_empty() {
            out.push('\n');
            for _ in 0..depth { out.push_str(indent) }
        }
    };
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => out.push_str(&number(*n)),
        Json::Str(s) => quote_into(s, out),
        Json::Arr(a) if a.is_empty() => out.push_str("[]"),
        Json::Arr(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 { out.push(',') }
                line(out, depth + 1);
                write(x, indent, depth + 1, out);
            }
            line(out, depth);
            out.push(']');
        }
        Json::Obj(o) if o.is_empty() => out.push_str("{}"),
        Json::Obj(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 { out.push(',') }
                line(out, depth + 1);
                quote_into(k, out);
                out.push_str(if indent.is_empty() { ":" } else { ": " });
                write(x, indent, depth + 1, out);
            }
            line(out, depth);
            out.push('}');
        }
    }
}

/// Deeper than any lock or package.json; a deeper one is refused rather than overflowing the stack.
const DEEPEST: usize = 2000;

/// `JSON.parse`. None for anything it would throw on.
pub fn parse(text: &str) -> Option<Json> { read(text).ok() }
/// `JSON.parse`, or what V8 says is wrong.
pub fn read(text: &str) -> Result<Json, String> {
    let mut p = Parser { b: text.as_bytes(), text, at: 0, said: None };
    let v = p.value(0).and_then(|v| { p.space(); if p.at == p.b.len() { Some(v) } else { p.bad("Unexpected non-whitespace character after JSON") } });
    v.ok_or_else(|| p.said.take().unwrap_or_else(|| "Maximum call stack size exceeded".into()))
}

struct Parser<'a> { b: &'a [u8], text: &'a str, at: usize, said: Option<String> }

impl Parser<'_> {
    fn space(&mut self) { while matches!(self.b.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) { self.at += 1 } }
    fn next_is(&mut self, c: u8) -> bool { let yes = self.b.get(self.at) == Some(&c); if yes { self.at += 1 } yes }
    /// Fails with V8's words and the place.
    fn bad<T>(&mut self, why: &str) -> Option<T> {
        let before = String::from_utf8_lossy(&self.b[..self.at]).into_owned();
        let col = before.rsplit(['\n', '\r']).next().unwrap_or("").encode_utf16().count() + 1;
        let line = before.replace("\r\n", "\n").matches(['\n', '\r']).count() + 1;
        self.said = Some(format!("{why} in JSON at position {} (line {line} column {col})", before.encode_utf16().count()).replace(" after JSON in JSON", " after JSON"));
        None
    }
    /// Fails on whatever is here (`LookUpErrorMessageForJsonToken`).
    fn unexpected<T>(&mut self) -> Option<T> {
        let Some(c) = self.text[self.at..].chars().next() else { self.said = Some("Unexpected end of JSON input".into()); return None };
        if c == '"' { return self.bad("Unexpected string") }
        if c.is_ascii_digit() || c == '-' { return self.bad("Unexpected number") }
        if matches!(self.text, "undefined" | "NaN" | "Infinity" | "[object Object]") { self.said = Some(format!("\"{}\" is not valid JSON", self.text)); return None }
        let all: Vec<u16> = self.text.encode_utf16().collect();
        let (n, pos) = (all.len(), self.text[..self.at].encode_utf16().count());
        let cut = |from: usize, to: usize| String::from_utf16_lossy(&all[from..to]);
        let near = if n < 21 { format!("\"{}\"", self.text) } else if pos < 10 { format!("\"{}\"...", cut(0, pos + 10)) } else if pos < n - 10 { format!("...\"{}\"...", cut(pos - 10, pos + 10)) } else { format!("...\"{}\"", cut(pos - 10, n)) };
        self.said = Some(format!("Unexpected token '{}', {near} is not valid JSON", String::from_utf16_lossy(&all[pos..=pos])));
        None
    }
    fn word(&mut self, w: &str, v: Json) -> Option<Json> {
        for c in w.bytes() { if !self.next_is(c) { return self.unexpected() } }
        Some(v)
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > DEEPEST { return None }
        self.space();
        match self.b.get(self.at) {
            Some(b'n') => self.word("null", Json::Null),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'"') => self.string().map(Json::Str),
            Some(b'[') => {
                self.at += 1;
                let mut out = Vec::new();
                self.space();
                if self.next_is(b']') { return Some(Json::Arr(out)) }
                loop {
                    out.push(self.value(depth + 1)?);
                    self.space();
                    if self.next_is(b',') { continue }
                    if self.next_is(b']') { return Some(Json::Arr(out)) }
                    return self.bad("Expected ',' or ']' after array element");
                }
            }
            Some(b'{') => {
                self.at += 1;
                let mut out = Obj::new();
                self.space();
                if self.next_is(b'}') { return Some(Json::Obj(out)) }
                loop {
                    self.space();
                    if self.b.get(self.at) != Some(&b'"') { return self.bad(if out.is_empty() { "Expected property name or '}'" } else { "Expected double-quoted property name" }) }
                    let key = self.string()?;
                    self.space();
                    if !self.next_is(b':') { return self.bad("Expected ':' after property name") }
                    let v = self.value(depth + 1)?;
                    out.set(key, v);
                    self.space();
                    if self.next_is(b',') { continue }
                    if self.next_is(b'}') { return Some(Json::Obj(out)) }
                    return self.bad("Expected ',' or '}' after property value");
                }
            }
            Some(b'-' | b'0'..=b'9') => self.num(),
            _ => self.unexpected(),
        }
    }

    fn digits(&mut self, why: &str) -> Option<()> {
        let from = self.at;
        while self.b.get(self.at).is_some_and(u8::is_ascii_digit) { self.at += 1 }
        if self.at > from { Some(()) } else { self.bad(why) }
    }

    fn num(&mut self) -> Option<Json> {
        let from = self.at;
        self.next_is(b'-');
        if self.next_is(b'0') { if self.b.get(self.at).is_some_and(u8::is_ascii_digit) { return self.bad("Unexpected number") } } else { self.digits("No number after minus sign")? }
        if self.next_is(b'.') { self.digits("Unterminated fractional number")? }
        if self.next_is(b'e') || self.next_is(b'E') {
            if !self.next_is(b'+') { self.next_is(b'-'); }
            self.digits("Exponent part is missing a number")?;
        }
        self.text[from..self.at].parse().ok().map(Json::Num)
    }

    fn hex(&mut self) -> Option<u32> {
        let mut n = 0;
        for _ in 0..4 {
            match self.b.get(self.at).and_then(|b| (*b as char).to_digit(16)) { Some(d) => { n = n * 16 + d; self.at += 1 } None => return self.bad("Bad Unicode escape") }
        }
        Some(n)
    }

    fn string(&mut self) -> Option<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let from = self.at;
            while self.b.get(self.at).is_some_and(|b| !matches!(b, b'"' | b'\\' | 0..=0x1f)) { self.at += 1 }
            out.push_str(&self.text[from..self.at]);
            match self.b.get(self.at) {
                None => return self.bad("Unterminated string"),
                Some(b'"') => { self.at += 1; return Some(out) }
                Some(b'\\') => {
                    self.at += 1;
                    let Some(&c) = self.b.get(self.at) else { return self.unexpected() };
                    let plain = match c { b'"' => '"', b'\\' => '\\', b'/' => '/', b'b' => '\u{8}', b'f' => '\u{c}', b'n' => '\n', b'r' => '\r', b't' => '\t', b'u' => '\0', _ => return self.bad("Bad escaped character") };
                    self.at += 1;
                    if c != b'u' { out.push(plain); continue }
                    let hi = self.hex()?;
                    if (0xd800..0xdc00).contains(&hi) && self.b[self.at..].starts_with(b"\\u") {
                        let back = self.at;
                        self.at += 2;
                        let lo = self.hex()?;
                        if (0xdc00..0xe000).contains(&lo) { out.extend(char::from_u32(0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00))); continue }
                        self.at = back;
                    }
                    // Half a character can't be held here; it reads as the replacement character.
                    out.push(char::from_u32(hi).unwrap_or('\u{fffd}'));
                }
                Some(_) => return self.bad("Bad control character in string literal"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(s: &str) -> String { parse(s).unwrap().stringify("") }

    #[test]
    fn reads_and_writes_as_javascript_does() {
        // Each right side is what `JSON.stringify(JSON.parse(left))` prints in Node.
        for (from, to) in [
            (r#"{"b":1,"a":2}"#, r#"{"b":1,"a":2}"#),
            (r#"{"b":1,"10":2,"2":3,"01":4}"#, r#"{"2":3,"10":2,"b":1,"01":4}"#),
            (r#"{"4294967295":1,"4294967294":2,"a":3}"#, r#"{"4294967294":2,"4294967295":1,"a":3}"#),
            (r#"{"a":1,"b":2,"a":3}"#, r#"{"a":3,"b":2}"#),
            ("[1.0,-0,1e3,1e21,1e-7,0.1,123456789012345678901,1e999,5e-324,1.5e300]", "[1,0,1000,1e+21,1e-7,0.1,123456789012345680000,null,5e-324,1.5e+300]"),
            (r#""\u00e9\ud83d\ude00\/\u2028\u001f\b""#, "\"é😀/\u{2028}\\u001f\\b\""),
            (" [ ] ", "[]"),
        ] {
            assert_eq!(round(from), to, "{from}");
        }
    }

    #[test]
    fn refuses_what_json_parse_refuses() {
        for bad in ["", "{", "[1,]", "{\"a\":1,}", "01", "1.", ".5", "+1", "'a'", "\"\n\"", "\"\\x\"", "\"\\u12g4\"", "nul", "1 2", "\u{feff}{}", "{a:1}", "NaN"] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
        assert!(parse(&"[".repeat(1_000_000)).is_none());
    }

    /// tests/data/json-errors.json: broken texts, and what Node says of each (tests/golden.e2e.ts).
    #[test]
    fn says_what_is_wrong_as_v8_does() {
        let file = parse(include_str!("../tests/data/json-errors.json")).unwrap();
        let wrong: Vec<String> = file.as_arr().unwrap().iter().filter_map(|c| { let (ask, want) = (c.as_arr()?[0].as_str()?, c.as_arr()?[1].as_str()?); let got = read(ask).err().unwrap_or_default(); (got != want).then(|| format!("{ask:?}\n  ours   {got}\n  theirs {want}")) }).collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn indents_as_asked() {
        let v = parse(r#"{"a":[1,{}],"b":{"c":[]}}"#).unwrap();
        assert_eq!(v.pretty(), "{\n  \"a\": [\n    1,\n    {}\n  ],\n  \"b\": {\n    \"c\": []\n  }\n}");
        assert_eq!(parse("[1]").unwrap().stringify("\t"), "[\n\t1\n]");
        assert_eq!(parse("[1]").unwrap().stringify(&" ".repeat(12)), format!("[\n{}1\n]", " ".repeat(10)));
    }
}
