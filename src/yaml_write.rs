//! YAML text as the `yaml` package writes it with its default settings: what
//! `--rename` puts in a SKILL.md, and Eve's cut-down frontmatter. Widths are
//! counted in UTF-16 units, as JavaScript counts them.

use crate::json::{number, Json};
use crate::re;

const WIDTH: usize = 80;
const MIN_CONTENT: usize = 20;

#[derive(Clone, Copy)]
struct Ctx<'a> { indent: &'a str, key: bool, at_start: Option<usize> }

/// `stringify(value)`.
pub fn stringify(v: &Json) -> String {
    node(v, Ctx { indent: "", key: false, at_start: None }) + "\n"
}

fn units(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
fn text(u: &[u16]) -> String { String::from_utf16_lossy(u) }
fn len(s: &str) -> usize { s.encode_utf16().count() }

fn node(v: &Json, ctx: Ctx) -> String {
    match v {
        Json::Null => "null".into(),
        Json::Bool(b) => b.to_string(),
        Json::Num(n) if n.is_nan() => ".nan".into(),
        Json::Num(n) if n.is_infinite() => if *n < 0.0 { "-.inf" } else { ".inf" }.into(),
        Json::Num(n) if *n == 0.0 && n.is_sign_negative() => "-0".into(),
        Json::Num(n) => number(*n),
        Json::Str(s) => scalar(s, ctx),
        Json::Arr(a) if a.is_empty() => "[]".into(),
        Json::Obj(o) if o.is_empty() => "{}".into(),
        Json::Arr(a) => {
            let inner = format!("{}  ", ctx.indent);
            a.iter().map(|x| format!("- {}", node(x, Ctx { indent: &inner, key: false, at_start: ctx.at_start }))).collect::<Vec<_>>().join(&format!("\n{}", ctx.indent))
        }
        Json::Obj(o) => o.iter().map(|(k, x)| pair(k, x, ctx)).collect::<Vec<_>>().join(&format!("\n{}", ctx.indent)),
    }
}

fn pair(k: &str, v: &Json, ctx: Ctx) -> String {
    let indent = format!("{}  ", ctx.indent);
    let mut key = scalar(k, Ctx { indent: &indent, key: true, at_start: ctx.at_start });
    let long = len(&key) > 1024;
    if long { key = format!("? {key}\n{}:", ctx.indent) } else { key.push(':') }
    let nested = matches!(v, Json::Arr(_) | Json::Obj(_));
    let value = node(v, Ctx { indent: &indent, key: false, at_start: if long || nested { ctx.at_start } else { Some(len(&key) + 1) } });
    let block = match v { Json::Arr(a) => !a.is_empty(), Json::Obj(o) => !o.is_empty(), _ => false };
    let gap = if !long && block { format!("\n{indent}") } else if value.starts_with('\n') { String::new() } else { " ".into() };
    format!("{key}{gap}{value}")
}

/// Text that would start a new document.
fn marks_document(s: &str) -> bool { re!(r"(?m)^(?:%|---|\.\.\.)").is_match(s) }

/// `stringifyString`.
fn scalar(s: &str, ctx: Ctx) -> String {
    if re!(r"[\x00-\x08\x0b-\x1f\x7f-\u{9f}]").is_match(s) { return double(s, ctx) }
    if ctx.key && s.contains('\n') { return quoted(s, ctx) }
    if re!(r#"^[\n\t ,\[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$"#).is_match(s) {
        return if ctx.key || !s.contains('\n') { quoted(s, ctx) } else { block(s, ctx, false) };
    }
    if !ctx.key && s.contains('\n') { return block(s, ctx, false) }
    if marks_document(s) {
        if ctx.indent.is_empty() { return block(s, ctx, true) }
        if ctx.key && ctx.indent == "  " { return quoted(s, ctx) }
    }
    if s.is_empty() || re!(r"^(?:~|[Nn]ull|NULL|[Tt]rue|TRUE|[Ff]alse|FALSE|0o[0-7]+|[-+]?[0-9]+|0x[0-9a-fA-F]+|[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN|[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)[eE][-+]?[0-9]+|[-+]?(?:\.[0-9]+|[0-9]+\.[0-9]*))$").is_match(s) { return quoted(s, ctx) }
    if ctx.key { s.into() } else { fold(s, ctx.indent, Fold::Flow, ctx.at_start).0 }
}
fn quoted(s: &str, ctx: Ctx) -> String { if s.contains('"') && !s.contains('\'') { single(s, ctx) } else { double(s, ctx) } }
/// The indent quoted text gets when it is at the top.
fn quoted_indent<'a>(s: &str, ctx: Ctx<'a>) -> &'a str { if ctx.indent.is_empty() && marks_document(s) { "  " } else { ctx.indent } }
fn single(s: &str, ctx: Ctx) -> String {
    if (ctx.key && s.contains('\n')) || re!(r"[ \t]\n|\n[ \t]").is_match(s) { return double(s, ctx) }
    let indent = quoted_indent(s, ctx);
    let inner = re!(r"\n+").replace_all(&s.replace('\'', "''"), |c: &regex::Captures| format!("{}\n{indent}", &c[0])).into_owned();
    let r = format!("'{inner}'");
    if ctx.key { r } else { fold(&r, indent, Fold::Flow, ctx.at_start).0 }
}
fn double(s: &str, ctx: Ctx) -> String {
    let json: Vec<char> = Json::from(s).stringify("").chars().collect();
    let json_len: usize = json.iter().map(|c| c.len_utf16()).sum();
    let indent = quoted_indent(s, ctx);
    let mut out = String::new();
    let mut i = 0;
    let at = |i: usize| json.get(i).copied().unwrap_or('\0');
    while i < json.len() {
        if json[i] == ' ' && at(i + 1) == '\\' && at(i + 2) == 'n' { out.push_str("\\ "); i += 1; continue }
        if json[i] != '\\' { out.push(json[i]); i += 1; continue }
        match at(i + 1) {
            'u' => {
                let code: String = json[i + 2..i + 6].iter().collect();
                out.push_str(&match code.as_str() { "0000" => "\\0".into(), "0007" => "\\a".into(), "000b" => "\\v".into(), "001b" => "\\e".into(), c if c.starts_with("00") => format!("\\x{}", &c[2..]), c => format!("\\u{c}") });
                i += 6;
            }
            'n' if !ctx.key && at(i + 2) != '"' && json_len >= 40 => {
                // Folding eats the first line break.
                out.push_str("\n\n");
                while at(i + 2) == '\\' && at(i + 3) == 'n' && at(i + 4) != '"' { out.push('\n'); i += 2 }
                out.push_str(indent);
                if at(i + 2) == ' ' { out.push('\\') }
                i += 2;
            }
            c => { out.push('\\'); out.push(c); i += 2 }
        }
    }
    if ctx.key { out } else { fold(&out, indent, Fold::Quoted, ctx.at_start).0 }
}

fn over_limit(s: &str, indent: usize) -> bool { let limit = WIDTH - indent.min(WIDTH); len(s) > limit && s.split('\n').any(|l| len(l) > limit) }

/// `blockString`.
fn block(s: &str, ctx: Ctx, force: bool) -> String {
    if re!(r"\n[\t ]+$").is_match(s) { return quoted(s, ctx) }
    let indent = if ctx.indent.is_empty() && (force || marks_document(s)) { "  " } else { ctx.indent };
    let literal = !over_limit(s, indent.len());
    if s.is_empty() { return if literal { "|\n" } else { ">\n" }.into() }
    let indented = |t: &str| re!(r"\n+").replace_all(t, |c: &regex::Captures| format!("{}{indent}", &c[0])).into_owned();
    let mut value = s.trim_end_matches(['\n', '\t', ' ']);
    let end = &s[value.len()..];
    let chomp = match end.find('\n') { None => "-", Some(n) if value.is_empty() || n != end.len() - 1 => "+", _ => "" };
    let mut tail = end.strip_suffix('\n').unwrap_or(end).to_string();
    if !tail.is_empty() {
        // Every run of line breaks but one at the very end.
        let body = tail.trim_end_matches('\n').len();
        tail = format!("{}{}", indented(&tail[..body]), &tail[body..]);
    }
    let lead = value.len() - value.trim_start_matches([' ', '\n']).len();
    let spaced = value[..lead].contains(' ');
    let cut = value[..lead].rfind('\n').map_or(0, |n| n + 1);
    let cut = if cut == 0 && lead > 0 && !value[..lead].contains('\n') { 0 } else { cut };
    let start = indented(&value[..cut]);
    value = &value[cut..];
    let header = format!("{}{chomp}", if spaced { if indent.is_empty() { "1" } else { "2" } } else { "" });
    if !literal {
        let folded = indented(&unfold_indented(&re!(r"\n+").replace_all(value, |c: &regex::Captures| format!("\n{}", &c[0]))));
        let (body, overflow) = fold(&format!("{start}{folded}{tail}"), indent, Fold::Block, Some(indent.len()));
        if !overflow { return format!(">{header}\n{indent}{body}") }
    }
    format!("|{header}\n{indent}{start}{}{tail}", indented(value))
}
/// Lines that start with white space aren't folded, so the line break added before them goes again.
fn unfold_indented(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let blank = |i: usize| matches!(c.get(i), Some('\t' | ' '));
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let from = if i == 0 && blank(0) { 0 } else if c[i] == '\n' && blank(i + 1) { i + 1 } else { out.push(c[i]); i += 1; continue };
        i = from;
        while i < c.len() && !matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}') { out.push(c[i]); i += 1 }
        let mut run = i;
        while matches!(c.get(run), Some('\n' | '\t' | ' ')) { run += 1 }
        if run > i && c[run - 1] == '\n' { out.extend(&c[i..run - 1]); i = run }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Fold { Flow, Block, Quoted }

/// `foldFlowLines`, and whether a line stayed too long.
fn fold(s: &str, indent: &str, mode: Fold, at_start: Option<usize>) -> (String, bool) {
    let t = units(s);
    let n = indent.len();
    let step = (1 + MIN_CONTENT).max((1 + WIDTH).saturating_sub(n));
    if t.len() <= step { return (s.into(), false) }
    let (sp, nl, tab) = (Some(&32u16), Some(&10u16), Some(&9u16));
    let mut folds: Vec<usize> = Vec::new();
    let mut escaped: Vec<usize> = Vec::new();
    let mut end = WIDTH as i64 - n as i64;
    if let Some(a) = at_start { if a > WIDTH - MIN_CONTENT { folds.push(0) } else { end = (WIDTH - a) as i64 } }
    let mut split: Option<usize> = None;
    let mut prev: Option<u16> = None;
    let mut overflow = false;
    let mut i: i64 = -1;
    let (mut esc_start, mut esc_end) = (-1i64, -1i64);
    if mode == Fold::Block { i = more_indented(&t, i, n); if i != -1 { end = i + step as i64 } }
    loop {
        i += 1;
        let Some(&c) = t.get(i as usize) else { break };
        let mut ch = Some(c);
        if mode == Fold::Quoted && c == u16::from(b'\\') {
            esc_start = i;
            i += match t.get(i as usize + 1).map(|c| *c as u8) { Some(b'x') => 3, Some(b'u') => 5, Some(b'U') => 9, _ => 1 };
            esc_end = i;
        }
        if c == 10 {
            if mode == Fold::Block { i = more_indented(&t, i, n) }
            end = i + (n + step) as i64;
            split = None;
        } else {
            if c == 32 && !matches!(prev, None | Some(32 | 10 | 9)) {
                let next = t.get(i as usize + 1);
                if next.is_some() && next != sp && next != nl && next != tab { split = Some(i as usize) }
            }
            if i >= end {
                if let Some(at) = split.filter(|s| *s > 0) { folds.push(at); end = (at + step) as i64; split = None }
                else if mode == Fold::Quoted {
                    while matches!(prev, Some(32 | 9)) { prev = ch; i += 1; ch = t.get(i as usize).copied(); overflow = true }
                    let j = if i > esc_end + 1 { i - 2 } else { esc_start - 1 };
                    let j = j.max(0) as usize;
                    if escaped.contains(&j) { return (s.into(), overflow) }
                    folds.push(j);
                    escaped.push(j);
                    end = (j + step) as i64;
                    split = None;
                } else { overflow = true }
            }
        }
        prev = ch;
    }
    if folds.is_empty() { return (s.into(), overflow) }
    let mut out = text(&t[..folds[0]]);
    for (k, &f) in folds.iter().enumerate() {
        let to = folds.get(k + 1).copied().filter(|e| *e != 0).unwrap_or(t.len());
        if f == 0 { out = format!("\n{indent}{}", text(&t[..to])); continue }
        if mode == Fold::Quoted && escaped.contains(&f) { out.push_str(&text(&t[f..=f])); out.push('\\') }
        out.push_str(&format!("\n{indent}{}", text(&t[f + 1..to])));
    }
    (out, overflow)
}
/// `consumeMoreIndentedLines`.
fn more_indented(t: &[u16], mut i: i64, indent: usize) -> i64 {
    let mut end = i;
    let mut start = i + 1;
    let at = |i: i64| t.get(i as usize).copied();
    let mut ch = at(start);
    while matches!(ch, Some(32 | 9)) {
        if i < start + indent as i64 { i += 1; ch = at(i) } else {
            loop { i += 1; ch = at(i); if ch.is_none() || ch == Some(10) { break } }
            end = i;
            start = i + 1;
            ch = at(start);
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use crate::json::{self, Json};

    /// tests/data/yaml.json: values, and the text the real `yaml` package gives them (tests/golden.e2e.ts).
    #[test]
    fn text_is_what_the_yaml_package_writes() {
        let all = json::parse(include_str!("../tests/data/yaml.json")).unwrap();
        let mut wrong = Vec::new();
        for case in all.as_arr().unwrap() {
            let [ask, want] = case.as_arr().unwrap() else { unreachable!() };
            let got = match ask.as_arr() { Some([Json::Str(kind), a, b]) if kind == "name" => crate::yaml::set_name(a.as_str().unwrap(), b.as_str().unwrap()), _ => super::stringify(ask) };
            if got != want.as_str().unwrap() { wrong.push(format!("{}\n--- ours\n{got}\n--- theirs\n{}", ask.stringify(""), want.as_str().unwrap())) }
        }
        assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n======\n"));
    }
}
