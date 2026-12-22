//! SKILL.md frontmatter as skills@1.11.0 reads it: its own fast parser for
//! simple `key: value` lines, else a full YAML parse (the tool uses the `yaml`
//! package; YAML 1.2 here too). Only what the installer needs comes out:
//! strings, booleans and one level of maps.

use std::sync::LazyLock;
use regex::Regex;

use crate::json::{Json, Obj};

/// `frontmatterOffset`: skip a BOM, blank space and `<!-- -->` comments, but
/// only when that ends at a line start.
pub fn offset(raw: &str) -> usize {
    let b = raw.as_bytes();
    let mut i = if raw.starts_with('\u{feff}') { 3 } else { 0 };
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            _ if raw[i..].starts_with("<!--") => match raw[i + 4..].find("-->") { Some(e) => i = i + 4 + e + 3, None => return 0 },
            _ => break,
        }
    }
    if i == 0 || b[i - 1] == b'\n' || raw[..i].ends_with('\u{feff}') { i } else { 0 }
}

static FRONTMATTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---\r?\n((?s:.*?))\r?\n---\r?\n?((?s:.*))$").expect("fixed pattern"));

/// The YAML between the fences, if there are fences.
pub fn body(raw: &str) -> Option<String> {
    let at = offset(raw);
    FRONTMATTER.captures(&raw[at..]).map(|c| c[1].to_string())
}

/// `parseFrontmatter(raw).content`: what follows the frontmatter, or all of it.
pub fn content(raw: &str) -> &str { FRONTMATTER.captures(&raw[offset(raw)..]).map_or(raw, |c| c.get(2).map_or("", |m| m.as_str())) }

/// `setFrontmatterName`: `name` and the lines that continue it replaced, or added first; the rest untouched.
pub fn set_name(raw: &str, name: &str) -> String {
    let at = offset(raw);
    let tail = &raw[at..];
    let Some(c) = crate::re!(r"^(---(\r?\n))((?s:.*?))(\r?\n---(?:\r?\n|$))").captures(tail) else { return raw.into() };
    let line = crate::yaml_write::stringify(&Json::Obj(crate::obj! { "name" => name })).trim_end().to_string();
    let mut lines: Vec<String> = split_lines(&c[3]).into_iter().map(String::from).collect();
    match lines.iter().position(|l| crate::re!(r"^name\s*:").is_match(l)) {
        None => lines.insert(0, line),
        Some(i) => { let end = (i + 1..lines.len()).find(|&k| !lines[k].starts_with([' ', '\t'])).unwrap_or(lines.len()); lines.splice(i..end, [line]); }
    }
    format!("{}{}{}{}{}", &raw[..at], &c[1], lines.join(&c[2]), &c[4], &tail[c[0].len()..])
}

/// The frontmatter as data; `Err` is a YAML error the tool would report.
pub fn parse(raw: &str) -> Result<Obj, String> {
    let Some(body) = body(raw) else { return Ok(Obj::new()) };
    if let Some(fast) = fast(&body) { return Ok(fast) }
    full(&body)
}

static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_.-]*$").expect("fixed pattern"));
static LEADING_INDICATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^[-?:,\[\]{}#&*!|>'"%@`]"#).expect("fixed pattern"));
static KEYWORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:true|false|null|~|yes|no|on|off)$").expect("fixed pattern"));
static NUMBER_LIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[+-]?(?:\d|\.\d|0x|0o|\.inf|\.nan)").expect("fixed pattern"));
const UNSAFE_KEYS: [&str; 3] = ["__proto__", "constructor", "prototype"];
const MAX_LINE: usize = 8192;

/// `parseSimpleKeyValue`: (key, value after the space), or the key alone.
fn key_value(content: &str) -> Option<(&str, Option<&str>)> {
    let colon = content.find(':').filter(|&c| c > 0)?;
    let key = &content[..colon];
    if !KEY.is_match(key) { return None }
    let after = &content[colon + 1..];
    if after.is_empty() { return Some((key, None)) }
    let rest = after.strip_prefix(' ')?;
    Some((key, Some(rest.trim_start_matches(' '))))
}

/// `parseSimpleScalar`; None where the tool bails to full YAML.
fn scalar(raw: &str) -> Option<Json> {
    let v = crate::js::trim_end(raw);
    let first = v.chars().next()?;
    if first == '"' || first == '\'' {
        if v.len() < 2 || !v.ends_with(first) { return None }
        let inner = &v[1..v.len() - 1];
        if inner.contains(first) || (first == '"' && inner.contains('\\')) { return None }
        return Some(inner.into());
    }
    if LEADING_INDICATOR.is_match(v) || v.contains(": ") || v.contains(" #") || v.ends_with(':') || v == "---" || v == "..." { return None }
    if v == "true" { return Some(true.into()) }
    if v == "false" { return Some(false.into()) }
    if KEYWORD.is_match(v) || NUMBER_LIKE.is_match(v) { return None }
    Some(v.into())
}

/// `tryFastParseSimpleYaml`.
fn fast(body: &str) -> Option<Obj> {
    if body.contains('\t') { return None }
    let mut out = Obj::new();
    let mut map: Option<(String, Obj, Option<usize>)> = None;
    let close = |out: &mut Obj, map: &mut Option<(String, Obj, Option<usize>)>| -> bool {
        match map.take() { Some((_, m, _)) if m.is_empty() => false, Some((k, m, _)) => { out.set(k, m); true } None => true }
    };
    for line in split_lines(body) {
        if line.chars().count() > MAX_LINE || line.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}']) { return None }
        if crate::js::trim(line).is_empty() { continue }
        let indent = line.len() - line.trim_start_matches(' ').len();
        let content = &line[indent..];
        if content.starts_with('#') { return None }
        if indent == 0 {
            if !close(&mut out, &mut map) { return None }
            let (key, val) = key_value(content)?;
            if UNSAFE_KEYS.contains(&key) || out.has(key) { return None }
            match val {
                None => map = Some((key.into(), Obj::new(), None)),
                Some(v) if crate::js::trim(v).is_empty() => map = Some((key.into(), Obj::new(), None)),
                Some(v) => out.set(key, scalar(v)?),
            }
        } else {
            let (_, m, want) = map.as_mut()?;
            match want { None => *want = Some(indent), Some(w) if *w != indent => return None, _ => {} }
            let (key, val) = key_value(content)?;
            let v = val?;
            if UNSAFE_KEYS.contains(&key) || m.has(key) { return None }
            m.set(key, scalar(v)?);
        }
    }
    if !close(&mut out, &mut map) { return None }
    // A key with an empty value and no children was a map with no keys: the tool bails then too.
    Some(out)
}
/// `split(/\r?\n/)`.
fn split_lines(s: &str) -> Vec<&str> { s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect() }

fn full(body: &str) -> Result<Obj, String> { document(body).map_err(|e| e.why).map(|v| if let Json::Obj(o) = v { o } else { Obj::new() }) }

/// What isn't YAML in a text, and where.
#[derive(Debug, PartialEq)]
pub struct Wrong { pub why: String, pub line: usize, pub col: usize }
impl Wrong { pub fn at(&self) -> String { format!(":{}:{}", self.line, self.col) } }

/// The first document in a YAML text.
pub fn document(text: &str) -> Result<Json, Wrong> {
    use yaml_rust2::{Yaml, YamlLoader};
    fn conv(y: &Yaml) -> Json {
        match y {
            Yaml::String(s) => s.as_str().into(),
            Yaml::Boolean(b) => (*b).into(),
            Yaml::Integer(n) => (*n as f64).into(),
            Yaml::Real(r) => r.parse::<f64>().map_or(Json::Null, Json::from),
            Yaml::Hash(h) => Json::Obj(h.iter().filter_map(|(k, v)| key_text(k).map(|k| (k, conv(v)))).collect()),
            Yaml::Array(a) => Json::Arr(a.iter().map(conv).collect()),
            _ => Json::Null,
        }
    }
    fn key_text(k: &Yaml) -> Option<String> {
        match k { Yaml::String(s) => Some(s.clone()), Yaml::Integer(n) => Some(n.to_string()), Yaml::Boolean(b) => Some(b.to_string()), Yaml::Real(r) => Some(r.clone()), _ => None }
    }
    let docs = YamlLoader::load_from_str(text).map_err(|e| Wrong { why: e.info().into(), line: e.marker().line(), col: e.marker().col() + 1 })?;
    Ok(docs.first().map_or(Json::Null, conv))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_path_reads_simple_lines_and_bails_on_the_rest() {
        let o = parse("---\nname: pdf\ndescription: 'Reads PDFs'\nmetadata:\n  internal: true\n---\n# x").unwrap();
        assert_eq!(o.str("name"), Some("pdf"));
        assert_eq!(o.str("description"), Some("Reads PDFs"));
        assert_eq!(o.get("metadata").and_then(|m| m.get("internal")), Some(&Json::Bool(true)));
        // ": " in a value goes to the full parser, which still reads it.
        let o = parse("---\nname: x\ndescription: >\n  Use when: you need it\n---\n").unwrap();
        assert_eq!(o.str("description"), Some("Use when: you need it\n"));
        assert!(fast("name: yes").is_none() && fast("name: 1.5").is_none());
    }
    #[test]
    fn comments_and_a_bom_before_the_fence_are_skipped() {
        assert_eq!(parse("\u{feff}<!-- hi -->\n---\nname: a\ndescription: b\n---\n").unwrap().str("name"), Some("a"));
        assert!(parse("text\n---\nname: a\n---\n").unwrap().is_empty());
    }
}
