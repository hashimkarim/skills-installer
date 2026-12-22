//! `path.posix.matchesGlob` (minimatch), for skill names: braces, extglobs,
//! character classes, `*`, `?` and `**`. A backslash is a separator, as Node
//! asks minimatch to read it, so nothing can be escaped.

enum Part {
    Char(char),
    Any,
    Star,
    Class(bool, Vec<Item>),
    /// `?(…)`, `*(…)`, `+(…)`, `@(…)` or `!(…)`, and its alternatives.
    Group(char, Vec<Vec<Part>>),
}
enum Item { Range(char, char), Posix(fn(char) -> bool) }

pub fn matches(name: &str, pattern: &str) -> bool {
    let pattern = pattern.replace('\\', "/");
    let name: Vec<Vec<char>> = name.split('/').map(|s| s.chars().collect()).collect();
    braces(&pattern).iter().any(|p| {
        let segs: Vec<&str> = p.split('/').collect();
        let segs: Vec<&str> = segs.iter().enumerate().filter(|(i, s)| *i == 0 || !matches!(**s, "." | "") || (s.is_empty() && *i == segs.len() - 1)).map(|(_, s)| *s).collect();
        path(&name, &segs)
    })
}
fn path(name: &[Vec<char>], segs: &[&str]) -> bool {
    let Some((first, rest)) = segs.split_first() else { return name.is_empty() };
    if *first == "**" {
        let shown = |n: &Vec<char>| n.first() != Some(&'.');
        if rest.is_empty() { return !name.is_empty() && name.iter().all(shown) }
        return (0..=name.len()).take_while(|i| name[..*i].iter().all(shown)).any(|i| path(&name[i..], rest));
    }
    let Some((n, others)) = name.split_first() else { return false };
    segment(n, first) && path(others, rest)
}
fn segment(name: &[char], pattern: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let parts = parse(&p);
    if parts.is_empty() { return false }
    if let Some(text) = parts.iter().map(|p| if let Part::Char(c) = p { Some(*c) } else { None }).collect::<Option<Vec<char>>>() { return text == name }
    // A leading dot is matched only by a dot.
    if name.first() == Some(&'.') && !leads_with_dot(&parts) { return false }
    if matches!(name, ['.'] | ['.', '.']) { return false }
    if name.is_empty() && (matches!(parts[..], [Part::Star]) || matches!(&parts[..], [Part::Group(_, a)] if a.iter().all(Vec::is_empty))) { return false }
    run(&parts, name, 0, &|at| at == name.len())
}
fn leads_with_dot(parts: &[Part]) -> bool {
    match parts.first() { Some(Part::Char('.')) => true, Some(Part::Group(k, alts)) if *k != '!' => alts.iter().any(|a| leads_with_dot(a)), _ => false }
}
fn run(parts: &[Part], s: &[char], at: usize, then: &dyn Fn(usize) -> bool) -> bool {
    let Some((p, rest)) = parts.split_first() else { return then(at) };
    match p {
        Part::Char(c) => s.get(at) == Some(c) && run(rest, s, at + 1, then),
        Part::Any => at < s.len() && run(rest, s, at + 1, then),
        Part::Star => (at..=s.len()).any(|i| run(rest, s, i, then)),
        Part::Class(not, items) => s.get(at).is_some_and(|c| items.iter().any(|i| match i { Item::Range(a, b) => (a..=b).contains(&c), Item::Posix(f) => f(*c) }) != *not) && run(rest, s, at + 1, then),
        Part::Group('!', alts) => {
            if alts.iter().all(Vec::is_empty) { return (at + 1..=s.len()).any(|i| run(rest, s, i, then)) }
            // What it may not be is read with a lone `*` that takes something, at the start and with no other group about.
            let plain = |p: &[Part]| !p.iter().any(|p| matches!(p, Part::Group(..)));
            let strict = |a: &[Part]| at == 0 && plain(a) && plain(rest);
            let takes = |p: &[Part], a: &[Part], from: usize, to: usize| !(strict(a) && matches!(p, [Part::Star]) && from == to);
            !alts.iter().any(|a| run(a, s, at, &|i| takes(a, a, at, i) && takes(rest, a, i, s.len()) && run(rest, s, i, then))) && (at..=s.len()).any(|i| run(rest, s, i, then))
        }
        Part::Group(kind, alts) => {
            if matches!(kind, '?' | '*') && run(rest, s, at, then) { return true }
            let more = matches!(kind, '*' | '+');
            alts.iter().any(|a| run(a, s, at, &|i| run(rest, s, i, then) || (more && i > at && again(p, rest, s, i, then))))
        }
    }
}
/// Another turn of `*(…)` or `+(…)`.
fn again(group: &Part, rest: &[Part], s: &[char], at: usize, then: &dyn Fn(usize) -> bool) -> bool {
    let Part::Group(_, alts) = group else { return false };
    alts.iter().any(|a| run(a, s, at, &|i| run(rest, s, i, then) || (i > at && again(group, rest, s, i, then))))
}

fn parse(p: &[char]) -> Vec<Part> { let mut at = 0; sequence(p, &mut at, false).unwrap_or_default() }
/// Parts up to the end, or inside a group to its `|` or `)`. None when a group never closes.
fn sequence(p: &[char], at: &mut usize, inside: bool) -> Option<Vec<Part>> {
    let mut out = Vec::new();
    while *at < p.len() {
        let c = p[*at];
        if inside && (c == '|' || c == ')') { return Some(out) }
        if "?*+@!".contains(c) && p.get(*at + 1) == Some(&'(') {
            let mut i = *at + 2;
            let mut alts = Vec::new();
            let closed = loop {
                let Some(a) = sequence(p, &mut i, true) else { break false };
                alts.push(a);
                i += 1;
                if p[i - 1] == ')' { break true }
            };
            if closed { out.push(Part::Group(c, alts)); *at = i; continue }
        }
        if c == '[' && let Some((class, next)) = class(p, *at) { out.push(class); *at = next; continue }
        *at += 1;
        match c { '*' => if !matches!(out.last(), Some(Part::Star)) { out.push(Part::Star) }, '?' => out.push(Part::Any), c => out.push(Part::Char(c)) }
    }
    (!inside).then_some(out)
}
fn class(p: &[char], start: usize) -> Option<(Part, usize)> {
    let mut i = start + 1;
    let not = matches!(p.get(i), Some('!' | '^'));
    if not { i += 1 }
    let mut items = Vec::new();
    let mut first = true;
    let mut from: Option<char> = None;
    loop {
        let c = *p.get(i)?;
        if c == ']' && !first { if let Some(f) = from { items.push(Item::Range(f, f)); items.push(Item::Range('-', '-')) } break }
        first = false;
        if c == '[' && let Some((f, len)) = posix(&p[i..]) {
            if from.is_some() { return Some((Part::Class(false, vec![]), p.len())) }
            items.push(Item::Posix(f));
            i += len;
            continue;
        }
        if let Some(f) = from.take() { if f <= c { items.push(Item::Range(f, c)) } i += 1; continue }
        if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|n| *n != ']') { from = Some(c); i += 2; continue }
        items.push(Item::Range(c, c));
        i += 1;
    }
    if !not && let [Item::Range(a, b)] = items[..] && a == b { return Some((Part::Char(a), i + 1)) }
    Some((Part::Class(not && !items.is_empty(), items), i + 1))
}
fn posix(p: &[char]) -> Option<(fn(char) -> bool, usize)> {
    let s: String = p.iter().take(12).collect();
    const NAMES: [(&str, fn(char) -> bool); 14] = [
        ("[:alnum:]", char::is_alphanumeric), ("[:alpha:]", char::is_alphabetic), ("[:ascii:]", |c| c.is_ascii()), ("[:blank:]", |c| c == '\t' || (c.is_whitespace() && !c.is_control())), ("[:cntrl:]", char::is_control),
        ("[:digit:]", char::is_numeric), ("[:graph:]", |c| !c.is_whitespace() && !c.is_control()), ("[:lower:]", char::is_lowercase), ("[:print:]", |c| !c.is_control()),
        ("[:punct:]", |c| c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c)), ("[:space:]", char::is_whitespace), ("[:upper:]", char::is_uppercase), ("[:word:]", |c| c.is_alphanumeric() || c == '_'), ("[:xdigit:]", |c| c.is_ascii_hexdigit()),
    ];
    NAMES.iter().find(|(n, _)| s.starts_with(n)).map(|(n, f)| (*f, n.len()))
}

/// Brace expansion: `{a,b}` and `{1..3}`; anything else in braces is itself.
pub fn braces(p: &str) -> Vec<String> {
    let c: Vec<char> = p.chars().collect();
    let text = |s: &[char]| s.iter().collect::<String>();
    for start in (0..c.len()).filter(|i| c[*i] == '{' && (*i == 0 || c[*i - 1] != '$')) {
        let mut depth = 0;
        let mut cuts = vec![start];
        let mut end = None;
        for (i, ch) in c.iter().enumerate().skip(start) {
            match ch { '{' => depth += 1, '}' => { depth -= 1; if depth == 0 { end = Some(i); break } } ',' if depth == 1 => cuts.push(i), _ => {} }
        }
        let Some(end) = end else { continue };
        cuts.push(end);
        let mid = text(&c[start + 1..end]);
        let options: Vec<String> = if cuts.len() > 2 { cuts.windows(2).flat_map(|w| braces(&text(&c[w[0] + 1..w[1]]))).collect() } else if let Some(r) = range(&mid) { r } else {
            // `{a{b,c}}`: only what is inside expands.
            let inner = braces(&mid);
            if inner.len() == 1 && inner[0] == mid { continue }
            inner.into_iter().map(|m| format!("{{{m}}}")).collect()
        };
        let (pre, posts) = (text(&c[..start]), braces(&text(&c[end + 1..])));
        return options.iter().flat_map(|o| posts.iter().map(move |t| (o, t))).map(|(o, t)| format!("{pre}{o}{t}")).collect();
    }
    vec![p.into()]
}
fn range(s: &str) -> Option<Vec<String>> {
    let m = crate::re!(r"^(?:(-?\d+)\.\.(-?\d+)|([a-zA-Z])\.\.([a-zA-Z]))(?:\.\.(-?\d+))?$").captures(s)?;
    let step = m.get(5).and_then(|s| s.as_str().parse::<i64>().ok()).map_or(1, |s| s.abs().max(1));
    let num = |i: usize| m.get(i).map(|x| x.as_str());
    let (a, b, wide, letter) = if let (Some(a), Some(b)) = (num(1), num(2)) {
        let padded = [a, b].iter().any(|x| x.trim_start_matches('-').len() > 1 && x.trim_start_matches('-').starts_with('0'));
        (a.parse::<i64>().ok()?, b.parse::<i64>().ok()?, if padded { a.len().max(b.len()) } else { 0 }, false)
    } else { (i64::from(num(3)?.as_bytes()[0]), i64::from(num(4)?.as_bytes()[0]), 0, true) };
    let count = ((b - a).abs() / step + 1).min(100_000);
    Some((0..count).map(|i| if b >= a { a + i * step } else { a - i * step }).map(|n| if letter { (n as u8 as char).to_string() } else if wide > 0 { if n < 0 { format!("-{:0>w$}", -n, w = wide - 1) } else { format!("{n:0>wide$}") } } else { n.to_string() }).collect())
}

/// `isSkillGlob`.
pub fn is_pattern(s: &str) -> bool { s.contains(['*', '?', '[', ']', '{', '}']) || ["!(", "+(", "@("].iter().any(|p| s.contains(p)) }

/// `splitExcludePatterns`: at commas that aren't inside a pattern.
pub fn split(value: &str) -> Vec<String> {
    let c: Vec<char> = value.chars().collect();
    let class_end = |start: usize| {
        let first = start + if matches!(c.get(start + 1), Some('!' | '^')) { 2 } else { 1 };
        let mut i = first;
        while i < c.len() {
            if c[i] == '\\' { i += 1 }
            else if c[i] == '[' && c.get(i + 1) == Some(&':') {
                if let Some(close) = (i + 2..c.len().saturating_sub(1)).find(|k| c[*k] == ':' && c[*k + 1] == ']') && close > i + 2 && c[i + 2..close].iter().all(char::is_ascii_alphabetic) { i = close + 1 }
            } else if c[i] == ']' && i > first { return Some(i) }
            i += 1;
        }
        None
    };
    let (mut braces, mut groups, mut commas) = (Vec::new(), Vec::new(), Vec::new());
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '\\' => i += 1,
            '[' => if let Some(e) = class_end(i) { i = e },
            ',' => commas.push(i),
            '{' => braces.push(i),
            ch if "?*+@!".contains(ch) && c.get(i + 1) == Some(&'(') => { groups.push(i); i += 1 }
            ch @ ('}' | ')') => if let Some(s) = if ch == '}' { braces.pop() } else { groups.pop() } { while commas.last().is_some_and(|x| *x > s) { commas.pop(); } },
            _ => {}
        }
        i += 1;
    }
    commas.push(c.len());
    let mut start = 0;
    commas.iter().map(|&end| { let p: String = c[start..end].iter().collect(); start = end + 1; crate::js::trim(&p).to_string() }).filter(|p| !p.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use crate::json::{self, Json};

    /// What Node and the tool say, kept by tests/golden.e2e.ts.
    #[test]
    fn patterns_match_as_nodes_do() {
        let all = json::parse(include_str!("../tests/data/globs.json")).unwrap();
        let text = |v: &Json| v.as_arr().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect::<Vec<_>>();
        let (mut names, mut wrong) = (Vec::new(), Vec::new());
        for case in all.as_arr().unwrap() {
            let [ask, want] = case.as_arr().unwrap() else { unreachable!() };
            let (kind, want) = (ask.as_arr().unwrap()[0].as_str().unwrap(), text(want));
            if kind == "names" { names = want; continue }
            let given = ask.as_arr().unwrap()[1].as_str().unwrap();
            let got = if kind == "split" { super::split(given) } else { names.iter().filter(|n| super::matches(n, given)).cloned().collect() };
            if got != want { wrong.push(format!("{kind} {given}: {got:?}, not {want:?}")) }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
