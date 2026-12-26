//! A YAML text as a document that can be changed and written back with its
//! comments: the lexer, parser and composer of the `yaml` package (2.9.1, by
//! Eemeli Aro, ISC: see LICENSE-yaml), so that a file means the same, is wrong
//! for the same reasons and is written back the same. src/yaml_write.rs writes.
//!
//! Left out: the YAML 1.1 schema and its extra tags (`!!timestamp`, `!!set` …).

use crate::json::{number, Json, Obj};

/// How a scalar was written.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Style { #[default] None, Plain, Single, Double, Folded, Literal }
/// How a number was written.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Format { #[default] None, Oct, Hex, Exp }

#[derive(Clone, Debug)]
pub enum Kind {
    Scalar { value: Json, source: Option<String>, style: Style, format: Format, decimals: usize },
    Map { items: Vec<(Node, Option<Node>)>, flow: bool },
    Seq { items: Vec<Node>, flow: bool },
    Alias(String),
}
/// A value with what stands around it.
#[derive(Clone, Debug)]
pub struct Node { pub kind: Kind, pub before: String, pub comment: String, pub space: bool, pub anchor: Option<String>, pub tag: Option<String>, pub range: [usize; 3] }

impl Node {
    fn new(kind: Kind) -> Node { Node { kind, before: String::new(), comment: String::new(), space: false, anchor: None, tag: None, range: [0; 3] } }
    /// `createNode`.
    pub fn of(v: &Json) -> Node {
        Node::new(match v {
            Json::Arr(a) => Kind::Seq { items: a.iter().map(Node::of).collect(), flow: false },
            Json::Obj(o) => Kind::Map { items: o.iter().map(|(k, v)| (Node::of(&k.as_str().into()), Some(Node::of(v)))).collect(), flow: false },
            v => Kind::Scalar { value: v.clone(), source: None, style: Style::None, format: Format::None, decimals: 0 },
        })
    }
    pub fn is_map(&self) -> bool { matches!(self.kind, Kind::Map { .. }) }
    pub fn is_scalar(&self) -> bool { matches!(self.kind, Kind::Scalar { .. }) }
    pub fn is_collection(&self) -> bool { matches!(self.kind, Kind::Map { .. } | Kind::Seq { .. }) }
    pub fn scalar(&self) -> Option<&Json> { if let Kind::Scalar { value, .. } = &self.kind { Some(value) } else { None } }
    pub fn len(&self) -> usize { match &self.kind { Kind::Map { items, .. } => items.len(), Kind::Seq { items, .. } => items.len(), _ => 0 } }
    fn find(&self, key: &str) -> Option<usize> { if let Kind::Map { items, .. } = &self.kind { items.iter().position(|(k, _)| k.scalar().and_then(Json::as_str) == Some(key)) } else { None } }
    pub fn get(&self, key: &str) -> Option<&Node> { let i = self.find(key)?; if let Kind::Map { items, .. } = &self.kind { items[i].1.as_ref() } else { None } }
    fn get_mut(&mut self, key: &str) -> Option<&mut Node> { let i = self.find(key)?; if let Kind::Map { items, .. } = &mut self.kind { items[i].1.as_mut() } else { None } }
    /// `set`: a scalar in place of a scalar keeps what stands around it.
    pub fn set(&mut self, key: &str, new: Node) -> Result<(), String> {
        let at = self.find(key);
        let Kind::Map { items, .. } = &mut self.kind else { return Err(format!("Expected a valid index, not {key}.")) };
        match at {
            None => items.push((Node::of(&key.into()), Some(new))),
            Some(i) => match (items[i].1.as_mut().map(|n| &mut n.kind), &new.kind) {
                (Some(Kind::Scalar { value, .. }), Kind::Scalar { value: v, .. }) => *value = v.clone(),
                _ => items[i].1 = Some(new),
            },
        }
        Ok(())
    }
    pub fn set_in(&mut self, path: &[&str], new: Node) -> Result<(), String> {
        let (key, rest) = path.split_first().expect("a path has a key");
        if rest.is_empty() { return self.set(key, new) }
        let absent = self.find(key).is_none();
        match self.get_mut(key) {
            Some(n) if n.is_collection() => n.set_in(rest, new),
            None if absent => {
                let inner = rest.iter().rev().fold(new, |n, k| Node::new(Kind::Map { items: vec![(Node::of(&(*k).into()), Some(n))], flow: false }));
                self.set(key, inner)
            }
            _ => Err(format!("Expected YAML collection at {key}. Remaining path: {}", rest.join(","))),
        }
    }
    pub fn delete(&mut self, key: &str) -> bool {
        let at = self.find(key);
        match (&mut self.kind, at) { (Kind::Map { items, .. }, Some(i)) => { items.remove(i); true } _ => false }
    }
    pub fn delete_in(&mut self, path: &[&str]) -> Result<bool, String> {
        let (key, rest) = path.split_first().expect("a path has a key");
        if rest.is_empty() { return Ok(self.delete(key)) }
        match self.get_mut(key) { Some(n) if n.is_collection() => n.delete_in(rest), _ => Err(format!("Expected YAML collection at {key}. Remaining path: {}", rest.join(","))) }
    }
}

/// `contents` is None for a text with nothing but comments.
#[derive(Clone, Debug, Default)]
pub struct Doc { pub contents: Option<Node>, pub before: String, pub comment: String, pub start: bool, pub end: bool, pub version: Option<String>, pub tags: Vec<(String, String)>, range: [usize; 3] }

/// The first thing wrong with a text: `at` is where, in characters.
#[derive(Clone, Debug)]
pub struct Wrong { pub why: String, at: [usize; 2] }
/// Where lines start, as far as the parser noticed.
type Starts = Vec<usize>;
impl Wrong {
    /// `prettifyError`: with the line it is on.
    fn pretty(&self, text: &str, starts: &Starts) -> String {
        let src: Vec<u16> = text.encode_utf16().collect();
        let chars: Vec<char> = text.chars().collect();
        let unit = |n: usize| chars[..n.min(chars.len())].iter().map(|c| c.len_utf16()).sum::<usize>() + n.saturating_sub(chars.len());
        let starts: Vec<usize> = starts.iter().map(|n| unit(*n)).collect();
        let place = |at: usize| { let line = starts.partition_point(|s| *s <= at); (line, at - starts[line - 1] + 1) };
        let (at, to) = (unit(self.at[0]), unit(self.at[1]));
        let (line, col) = place(at);
        let s = |v: &[u16]| String::from_utf16_lossy(v);
        let line_text = |n: usize| &src[starts[n - 1]..starts.get(n).copied().unwrap_or(src.len())];
        let mut out = format!("{} at line {line}, column {col}", self.why);
        let mut ci = col - 1;
        let mut text = line_text(line).to_vec();
        while matches!(text.last(), Some(10 | 13)) { text.pop(); }
        let dots = u16::try_from(u32::from('…')).expect("one unit");
        if ci >= 60 && text.len() > 80 {
            let trim = (ci - 39).min(text.len() - 79);
            text = std::iter::once(dots).chain(text[trim..].iter().copied()).collect();
            ci -= trim - 1;
        }
        if text.len() > 80 { text.truncate(79); text.push(dots) }
        if line > 1 && text[..ci.min(text.len())].iter().all(|c| *c == 32) {
            let mut prev = line_text(line - 1).to_vec();
            if prev.len() > 80 { prev.truncate(79); prev.extend([dots, 10]) }
            prev.extend(text);
            text = prev;
        }
        if text.iter().any(|c| *c != 32) {
            let (end_line, end_col) = place(to);
            let count = if end_line == line && end_col > col { (end_col - col).min(80usize.saturating_sub(ci)).max(1) } else { 1 };
            out.push_str(&format!(":\n\n{}\n{}{}\n", s(&text), " ".repeat(ci), "^".repeat(count)));
        }
        out
    }
}

/// `parseDocument`: the document, or the first thing wrong with it.
pub fn parse(text: &str) -> Result<Doc, String> { let (doc, wrong, _) = parse_all(text); wrong.into_iter().next().map_or(Ok(doc), |w| Err(w.why)) }
/// The same, with the line that is wrong.
pub fn parse_pretty(text: &str) -> Result<Doc, String> { let (doc, wrong, starts) = parse_all(text); wrong.first().map_or(Ok(doc), |w| Err(w.pretty(text, &starts))) }

/// Where a key's value is in a text, in bytes, however wrong the rest of it is.
pub fn place_of(text: &str, key: &str) -> Option<(usize, usize)> {
    let (doc, ..) = parse_all(text);
    let [from, to, _] = doc.contents?.get(key)?.range;
    let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    Some((byte(from), byte(to)))
}

impl Doc {
    /// `toJS`: plain data. `most` is how often aliases may repeat what they name.
    pub fn data(&self, most: usize) -> Result<Json, String> { self.contents.as_ref().map_or(Ok(Json::Null), |n| { let mut a = Aliases { seen: Vec::new(), most }; a.data(n) }) }
}

struct Anchored<'a> { name: &'a str, node: &'a Node, data: Option<Json>, count: usize, inner: usize }
struct Aliases<'a> { seen: Vec<Anchored<'a>>, most: usize }
impl<'a> Aliases<'a> {
    fn data(&mut self, n: &'a Node) -> Result<Json, String> {
        let at = n.anchor.as_deref().map(|name| { self.seen.push(Anchored { name, node: n, data: None, count: 1, inner: 0 }); self.seen.len() - 1 });
        let v = match &n.kind {
            Kind::Scalar { value, .. } => value.clone(),
            Kind::Seq { items, .. } => Json::Arr(items.iter().map(|x| self.data(x)).collect::<Result<_, _>>()?),
            Kind::Map { items, .. } => {
                let mut o = Obj::new();
                for (k, v) in items {
                    let key = match self.data(k)? {
                        Json::Null => String::new(),
                        Json::Str(s) => s,
                        Json::Bool(b) => b.to_string(),
                        Json::Num(n) if n.is_nan() => "NaN".into(),
                        Json::Num(n) if n.is_infinite() => if n > 0.0 { "Infinity" } else { "-Infinity" }.into(),
                        Json::Num(n) => number(n),
                        _ => crate::yaml_write::key(k),
                    };
                    let v = match v { Some(v) => self.data(v)?, None => Json::Null };
                    o.set(key, v);
                }
                Json::Obj(o)
            }
            Kind::Alias(name) => {
                let i = self.seen.iter().rposition(|a| a.name == name).ok_or_else(|| format!("Unresolved alias (the anchor must be set before the alias): {name}"))?;
                let data = self.seen[i].data.clone().ok_or("This should not happen: Alias anchor was not resolved?")?;
                self.seen[i].count += 1;
                if self.seen[i].inner == 0 { self.seen[i].inner = self.weight(self.seen[i].node) }
                if self.seen[i].count * self.seen[i].inner > self.most { return Err("Excessive alias count indicates a resource exhaustion attack".into()) }
                data
            }
        };
        if let Some(i) = at { self.seen[i].data = Some(v.clone()) }
        Ok(v)
    }
    /// `getAliasCount`.
    fn weight(&self, n: &Node) -> usize {
        match &n.kind {
            Kind::Alias(name) => self.seen.iter().rfind(|a| a.name == name).map_or(0, |a| a.count * a.inner),
            Kind::Seq { items, .. } => items.iter().map(|x| self.weight(x)).max().unwrap_or(0),
            Kind::Map { items, .. } => items.iter().map(|(k, v)| self.weight(k).max(v.as_ref().map_or(1, |v| self.weight(v)))).max().unwrap_or(0),
            Kind::Scalar { .. } => 1,
        }
    }
}

// ── lexer.js ────────────────────────────────────────────────────────────────

const DOC: &str = "\u{2}";
const FLOW_END: &str = "\u{18}";
const SCALAR: &str = "\u{1f}";
#[derive(Clone, Copy)]
enum State { Stream, Block, Doc, Flow }
struct Lexer { b: Vec<char>, pos: usize, flow_key: bool, level: usize, next: usize, indent: usize, block_indent: Option<usize>, keep: bool, out: Vec<String> }

fn empty(c: Option<char>) -> bool { matches!(c, None | Some(' ' | '\n' | '\r' | '\t')) }
fn flow_char(c: Option<char>) -> bool { matches!(c, Some(',' | '[' | ']' | '{' | '}')) }
fn not_anchor(c: Option<char>) -> bool { empty(c) || flow_char(c) }

impl Lexer {
    fn lex(text: &str) -> Vec<String> {
        let mut l = Lexer { b: text.chars().collect(), pos: 0, flow_key: false, level: 0, next: 0, indent: 0, block_indent: None, keep: false, out: Vec::new() };
        let mut state = State::Stream;
        while l.pos < l.b.len() {
            state = match state { State::Stream => l.stream(), State::Block => l.block_start(), State::Doc => l.document(), State::Flow => l.flow() }
        }
        l.out
    }
    fn at(&self, i: usize) -> Option<char> { self.b.get(i).copied() }
    fn ch(&self, n: usize) -> Option<char> { self.at(self.pos + n) }
    fn find(&self, c: char, from: usize) -> Option<usize> { self.b.get(from..)?.iter().position(|x| *x == c).map(|i| i + from) }
    fn line(&self) -> Vec<char> {
        let end = match self.find('\n', self.pos) { None => self.b.len(), Some(e) if e > self.pos && self.b[e - 1] == '\r' => e - 1, Some(e) => e };
        self.b[self.pos.min(end)..end].to_vec()
    }
    fn starts(&self, from: usize, mark: &str) -> bool { mark.chars().enumerate().all(|(i, c)| self.at(from + i) == Some(c)) }
    fn marker(&self, from: usize) -> bool { (self.starts(from, "---") || self.starts(from, "...")) && empty(self.at(from + 3)) }
    /// Where the line at `from` goes on with the scalar, if it does.
    fn goes_on(&self, from: usize) -> Option<usize> {
        if self.next > 0 {
            let mut n = 0;
            while self.at(from + n) == Some(' ') { n += 1 }
            let c = self.at(from + n);
            if c == Some('\r') && self.at(from + n + 1) == Some('\n') { return Some(from + n + 1) }
            return if c == Some('\n') || n >= self.next { Some(from + n) } else { None };
        }
        if self.marker(from) { None } else { Some(from) }
    }
    fn count(&mut self, n: usize) -> usize {
        if n > 0 { let to = (self.pos + n).min(self.b.len()); self.out.push(self.b[self.pos.min(to)..to].iter().collect()); self.pos += n }
        n
    }
    fn to(&mut self, i: usize, allow_empty: bool) -> usize {
        let i = i.min(self.b.len());
        if i > self.pos { return self.count(i - self.pos) }
        if allow_empty { self.out.push(String::new()) }
        0
    }
    fn until(&mut self, end: impl Fn(Option<char>) -> bool) -> usize { let mut i = self.pos; while !end(self.at(i)) { i += 1 } self.to(i, false) }
    fn newline(&mut self) -> usize { match (self.ch(0), self.ch(1)) { (Some('\n'), _) => self.count(1), (Some('\r'), Some('\n')) => self.count(2), _ => 0 } }
    fn spaces(&mut self, tabs: bool) -> usize { let mut n = 0; while self.ch(n) == Some(' ') || (tabs && self.ch(n) == Some('\t')) { n += 1 } self.count(n) }
    fn stream(&mut self) -> State {
        let mut line = self.line();
        if line.first() == Some(&'\u{feff}') { self.count(1); line.remove(0); }
        if line.first() == Some(&'%') {
            let blank = |c: Option<&char>| matches!(c, Some(' ' | '\t'));
            let mut end = (1..line.len()).find(|&i| line[i] == '#' && blank(line.get(i - 1))).map_or(line.len(), |i| i - 1);
            while end > 0 && blank(line.get(end - 1)) { end -= 1 }
            let n = self.count(end) + self.spaces(true);
            self.count(line.len().saturating_sub(n));
            // The package forgets to emit this line break here; the next round does.
            return State::Stream;
        }
        let first = line.iter().find(|c| !matches!(c, ' ' | '\t'));
        if matches!(first, None | Some('#')) {
            let n = self.spaces(true);
            self.count(line.len().saturating_sub(n));
            self.newline();
            return State::Stream;
        }
        self.out.push(DOC.into());
        self.line_start()
    }
    fn line_start(&mut self) -> State {
        if self.marker(self.pos) {
            let start = self.ch(0) == Some('-');
            self.count(3);
            self.indent = 0;
            self.next = 0;
            return if start { State::Doc } else { State::Stream };
        }
        self.indent = self.spaces(false);
        if self.next > self.indent && !empty(self.ch(1)) { self.next = self.indent }
        self.block_start()
    }
    fn block_start(&mut self) -> State {
        if matches!(self.ch(0), Some('-' | '?' | ':')) && empty(self.ch(1)) {
            let n = self.count(1) + self.spaces(true);
            self.next = self.indent + 1;
            self.indent += n;
            return State::Block;
        }
        State::Doc
    }
    fn document(&mut self) -> State {
        self.spaces(true);
        let line = self.line();
        let mut n = self.indicators();
        match line.get(n) {
            c @ (Some('#') | None) => { if c.is_some() { self.count(line.len() - n); } self.newline(); self.line_start() }
            Some('{' | '[') => { self.count(1); self.flow_key = false; self.level = 1; State::Flow }
            Some('}' | ']') => { self.count(1); State::Doc }
            Some('*') => { self.until(not_anchor); State::Doc }
            Some('"' | '\'') => self.quoted(),
            Some('|' | '>') => {
                n += self.block_header();
                n += self.spaces(true);
                self.count(line.len().saturating_sub(n));
                self.newline();
                self.block_scalar()
            }
            _ => self.plain(),
        }
    }
    fn flow(&mut self) -> State {
        let mut indent: Option<usize> = None;
        loop {
            let nl = self.newline();
            let mut sp = 0;
            if nl > 0 { sp = self.spaces(false); self.indent = sp; indent = Some(sp) }
            sp += self.spaces(true);
            if nl + sp == 0 { break }
        }
        let line = self.line();
        let first = line.first().copied();
        if indent.is_some_and(|i| (i < self.next && first != Some('#')) || (i == 0 && self.marker(self.pos))) {
            let closes = indent.map(|i| i + 1) == Some(self.next) && self.level == 1 && matches!(first, Some(']' | '}'));
            if !closes { self.level = 0; self.out.push(FLOW_END.into()); return self.line_start() }
        }
        let mut n = 0;
        while line.get(n) == Some(&',') { n += self.count(1); n += self.spaces(true); self.flow_key = false }
        n += self.indicators();
        match line.get(n) {
            None => State::Flow,
            Some('#') => { self.count(line.len() - n); State::Flow }
            Some('{' | '[') => { self.count(1); self.flow_key = false; self.level += 1; State::Flow }
            Some('}' | ']') => { self.count(1); self.flow_key = true; self.level -= 1; if self.level > 0 { State::Flow } else { State::Doc } }
            Some('*') => { self.until(not_anchor); State::Flow }
            Some('"' | '\'') => { self.flow_key = true; self.quoted() }
            Some(':') if self.flow_key || empty(self.ch(1)) || self.ch(1) == Some(',') => { self.flow_key = false; self.count(1); self.spaces(true); State::Flow }
            _ => { self.flow_key = false; self.plain() }
        }
    }
    fn after(&self) -> State { if self.level > 0 { State::Flow } else { State::Doc } }
    fn quoted(&mut self) -> State {
        let quote = self.b[self.pos];
        let mut end = self.find(quote, self.pos + 1);
        while let Some(e) = end {
            if quote == '\'' { if self.at(e + 1) != Some('\'') { break } end = self.find('\'', e + 2) }
            else { if self.b[..e].iter().rev().take_while(|c| **c == '\\').count() % 2 == 0 { break } end = self.find('"', e + 1) }
        }
        // `substring(0, -1)` is empty: with no end, no line break is looked at.
        let stop = end.unwrap_or(0);
        let nl_before = |from: usize| self.find('\n', from).filter(|n| *n < stop);
        let mut nl = nl_before(self.pos);
        while let Some(n) = nl { match self.goes_on(n + 1) { None => break, Some(c) => nl = nl_before(c) } }
        if let Some(n) = nl { end = Some(n - if self.at(n - 1) == Some('\r') { 2 } else { 1 }) }
        self.to(end.unwrap_or(self.b.len()) + 1, false);
        self.after()
    }
    fn block_header(&mut self) -> usize {
        self.block_indent = None;
        self.keep = false;
        let mut i = self.pos + 1;
        loop {
            match self.at(i) { Some('+') => self.keep = true, Some(c @ '1'..='9') => self.block_indent = Some(c as usize - '1' as usize), Some('-') => {} _ => break }
            i += 1;
        }
        self.until(|c| empty(c) || c == Some('#'))
    }
    fn block_scalar(&mut self) -> State {
        // One past the last line break taken.
        let mut nl = self.pos;
        let mut indent = 0;
        let mut i = self.pos;
        loop {
            match self.at(i) { Some(' ') => indent += 1, Some('\n') => { nl = i + 1; indent = 0 } Some('\r') if self.at(i + 1) == Some('\n') => {} _ => break }
            i += 1;
        }
        if indent >= self.next {
            self.next = match self.block_indent { None => indent, Some(b) => b + self.next.max(1) };
            while let Some(c) = self.goes_on(nl) { match self.find('\n', c) { Some(n) => nl = n + 1, None => { nl = self.b.len() + 1; break } } }
        }
        let mut i = nl;
        while self.at(i) == Some(' ') { i += 1 }
        if self.at(i) == Some('\t') {
            while matches!(self.at(i), Some('\t' | ' ' | '\r' | '\n')) { i += 1 }
            nl = i;
        } else if !self.keep {
            let b = |i: i64| usize::try_from(i).ok().and_then(|i| self.at(i));
            loop {
                let mut i = nl as i64 - 2;
                if b(i) == Some('\r') { i -= 1 }
                let last = i;
                while b(i) == Some(' ') { i -= 1 }
                if b(i) == Some('\n') && i >= self.pos as i64 && i + 1 + indent as i64 > last { nl = i as usize + 1 } else { break }
            }
        }
        self.out.push(SCALAR.into());
        self.to(nl, true);
        self.line_start()
    }
    fn plain(&mut self) -> State {
        let flow = self.level > 0;
        let mut end = self.pos;
        let mut i = self.pos;
        while let Some(c) = self.at(i) {
            if c == ':' {
                let next = self.at(i + 1);
                if empty(next) || (flow && flow_char(next)) { break }
                end = i + 1;
            } else if empty(Some(c)) {
                let mut nl = c == '\n';
                if c == '\r' { if self.at(i + 1) == Some('\n') { i += 1; nl = true } else { end = i + 1 } }
                let next = self.at(i + 1);
                if next == Some('#') || (flow && flow_char(next)) { break }
                if nl { match self.goes_on(i + 1) { None => break, Some(cs) => i = i.max(cs.saturating_sub(2)) } }
            } else { if flow && flow_char(Some(c)) { break } end = i + 1 }
            i += 1;
        }
        self.out.push(SCALAR.into());
        self.to(end, true);
        if flow { State::Flow } else { State::Doc }
    }
    fn indicators(&mut self) -> usize {
        let mut n = 0;
        loop {
            match self.ch(0) {
                Some('!') => { n += self.tag(); n += self.spaces(true) }
                Some('&') => { n += self.until(not_anchor); n += self.spaces(true) }
                Some('-' | '?' | ':') if empty(self.ch(1)) || (self.level > 0 && flow_char(self.ch(1))) => {
                    if self.level == 0 { self.next = self.indent + 1 } else { self.flow_key = false }
                    n += self.count(1);
                    n += self.spaces(true);
                }
                _ => return n,
            }
        }
    }
    fn tag(&mut self) -> usize {
        if self.ch(1) == Some('<') {
            let mut i = self.pos + 2;
            while !empty(self.at(i)) && self.at(i) != Some('>') { i += 1 }
            return self.to(if self.at(i) == Some('>') { i + 1 } else { i }, false);
        }
        let mut i = self.pos + 1;
        let hex = |c: Option<char>| c.is_some_and(|c| c.is_ascii_hexdigit());
        loop {
            match self.at(i) {
                Some(c) if c.is_ascii_alphanumeric() || "-#;/?:@&=+$_.!~*'()".contains(c) => i += 1,
                Some('%') if hex(self.at(i + 1)) && hex(self.at(i + 2)) => i += 3,
                _ => return self.to(i, false),
            }
        }
    }
}

// ── parser.js ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
enum T { Bom, DocMode, FlowError, ScalarNext, DocStart, DocEnd, Newline, SeqInd, KeyInd, ValInd, MapStart, MapEnd, SeqStart, SeqEnd, Comma, Space, Comment, Directive, Alias, Anchor, Tag, Single, Double, Header, Scalar, Error }
impl T {
    fn of(s: &str) -> Option<T> {
        Some(match s {
            "\u{feff}" => T::Bom, DOC => T::DocMode, FLOW_END => T::FlowError, SCALAR => T::ScalarNext, "---" => T::DocStart, "..." => T::DocEnd, "" | "\n" | "\r\n" => T::Newline,
            "-" => T::SeqInd, "?" => T::KeyInd, ":" => T::ValInd, "{" => T::MapStart, "}" => T::MapEnd, "[" => T::SeqStart, "]" => T::SeqEnd, "," => T::Comma,
            _ => match s.as_bytes()[0] { b' ' | b'\t' => T::Space, b'#' => T::Comment, b'%' => T::Directive, b'*' => T::Alias, b'&' => T::Anchor, b'!' => T::Tag, b'\'' => T::Single, b'"' => T::Double, b'|' | b'>' => T::Header, _ => return None },
        })
    }
    fn name(self) -> &'static str {
        match self {
            T::Bom => "byte-order-mark", T::DocMode => "doc-mode", T::FlowError => "flow-error-end", T::ScalarNext | T::Scalar => "scalar", T::DocStart => "doc-start", T::DocEnd => "doc-end", T::Newline => "newline",
            T::SeqInd => "seq-item-ind", T::KeyInd => "explicit-key-ind", T::ValInd => "map-value-ind", T::MapStart => "flow-map-start", T::MapEnd => "flow-map-end", T::SeqStart => "flow-seq-start", T::SeqEnd => "flow-seq-end",
            T::Comma => "comma", T::Space => "space", T::Comment => "comment", T::Directive => "directive-line", T::Alias => "alias", T::Anchor => "anchor", T::Tag => "tag", T::Single => "single-quoted-scalar",
            T::Double => "double-quoted-scalar", T::Header => "block-scalar-header", T::Error => "error",
        }
    }
    fn flow_scalar(self) -> bool { matches!(self, T::Alias | T::Scalar | T::Single | T::Double) }
    fn blank(self) -> bool { matches!(self, T::Space | T::Comment | T::Newline) }
}
#[derive(Clone, Debug)]
struct Tok { t: T, off: usize, indent: usize, src: String }
impl Tok { fn len(&self) -> usize { self.src.chars().count() } }

#[derive(Clone, Copy, PartialEq, Debug)]
enum C { Doc, DocEnd, Flat(T), Block, Map, Seq, Flow, Loose(T), Error }
#[derive(Clone, Debug, Default)]
struct Item { start: Vec<Tok>, key: Option<Box<Cst>>, sep: Option<Vec<Tok>>, value: Option<Box<Cst>>, explicit: bool }
/// A node of the syntax tree. `toks`: a document's start, a block scalar's header, or a flow collection's opening.
#[derive(Clone, Debug)]
struct Cst { c: C, off: usize, indent: usize, src: String, why: String, toks: Vec<Tok>, items: Vec<Item>, value: Option<Box<Cst>>, end: Option<Vec<Tok>> }
impl Cst {
    fn new(c: C, off: usize, indent: usize) -> Cst { Cst { c, off, indent, src: String::new(), why: String::new(), toks: vec![], items: vec![], value: None, end: None } }
    fn len(&self) -> usize { self.src.chars().count() }
    fn flow_token(&self) -> bool { self.c == C::Flow || matches!(self.c, C::Flat(_)) }
    fn block(&self) -> bool { matches!(self.c, C::Map | C::Seq) }
    fn has_newline(&self) -> bool {
        match self.c {
            C::Flat(_) => self.src.contains('\n') || self.end.iter().flatten().any(|t| t.t == T::Newline),
            C::Flow => self.items.iter().any(|i| i.start.iter().chain(i.sep.iter().flatten()).any(|t| t.t == T::Newline) || i.key.as_ref().is_some_and(|k| k.has_newline()) || i.value.as_ref().is_some_and(|k| k.has_newline())),
            _ => true,
        }
    }
    fn prev_props(&mut self) -> Option<&mut Vec<Tok>> {
        match self.c { C::Doc => Some(&mut self.toks), C::Map => { let i = self.items.last_mut()?; Some(match i.sep.as_mut() { Some(s) => s, None => &mut i.start }) } C::Seq => Some(&mut self.items.last_mut()?.start), _ => None }
    }
    fn fix_flow_seq(&mut self) {
        if self.toks[0].t != T::SeqStart { return }
        for it in &mut self.items {
            if it.value.is_some() || has(&it.start, T::KeyInd) || !it.sep.as_ref().is_some_and(|s| !has(s, T::ValInd)) { continue }
            let sep = it.sep.take().unwrap_or_default();
            if it.key.is_some() { it.value = it.key.take() }
            match &mut it.value { Some(v) if v.flow_token() => v.end.get_or_insert_default().extend(sep), _ => it.start.extend(sep) }
        }
    }
}
fn has(l: &[Tok], t: T) -> bool { l.iter().any(|x| x.t == t) }
/// `getFirstKeyStartProps`: what stands before a key on its line, taken off.
fn key_start(prev: Option<&mut Vec<Tok>>) -> Vec<Tok> {
    let Some(prev) = prev else { return vec![] };
    let mut i = prev.iter().rposition(|t| matches!(t.t, T::DocStart | T::KeyInd | T::ValInd | T::SeqInd | T::Newline)).map_or(0, |i| i + 1);
    while prev.get(i).is_some_and(|t| t.t == T::Space) { i += 1 }
    prev.split_off(i.min(prev.len()))
}

struct Parser { new_line: bool, at_scalar: bool, indent: usize, off: usize, key_line: bool, stack: Vec<Cst>, src: String, t: T, out: Vec<Cst>, starts: Starts }
impl Parser {
    fn parse(text: &str) -> (Vec<Cst>, Starts) {
        let mut p = Parser { new_line: true, at_scalar: false, indent: 0, off: 0, key_line: false, stack: vec![], src: String::new(), t: T::Space, out: vec![], starts: vec![0] };
        for l in Lexer::lex(text) { p.next(l) }
        while !p.stack.is_empty() { p.pop(None) }
        (p.out, p.starts)
    }
    /// The line breaks inside the text at hand.
    fn lines(&mut self) { let off = self.off; self.starts.extend(self.src.chars().enumerate().filter(|(_, c)| *c == '\n').map(|(i, _)| off + i + 1)) }
    fn next(&mut self, source: String) {
        let n = source.chars().count();
        self.src = source;
        if self.at_scalar { self.at_scalar = false; self.step(); self.off += n; return }
        match T::of(&self.src) {
            None => { let e = self.error(format!("Not a YAML token: {}", self.src)); self.pop(Some(e)); self.off += n }
            Some(T::ScalarNext) => { self.new_line = false; self.at_scalar = true; self.t = T::Scalar }
            Some(t) => {
                self.t = t;
                self.step();
                match t {
                    T::Newline => { self.new_line = true; self.indent = 0; self.starts.push(self.off + n) }
                    T::Space => if self.new_line && self.src.starts_with(' ') { self.indent += n },
                    T::KeyInd | T::ValInd | T::SeqInd => if self.new_line { self.indent += n },
                    T::DocMode | T::FlowError => return,
                    _ => self.new_line = false,
                }
                self.off += n;
            }
        }
    }
    fn error(&self, why: String) -> Cst { Cst { src: self.src.clone(), why, ..Cst::new(C::Error, self.off, 0) } }
    fn tok(&self) -> Tok { Tok { t: self.t, off: self.off, indent: self.indent, src: self.src.clone() } }
    fn top(&mut self) -> &mut Cst { self.stack.last_mut().expect("something is open") }
    fn again(&mut self) { self.pop(None); self.step() }
    fn step(&mut self) {
        let top = self.stack.last().map(|t| t.c);
        if self.t == T::DocEnd && top != Some(C::DocEnd) {
            while !self.stack.is_empty() { self.pop(None) }
            self.stack.push(Cst { src: self.src.clone(), ..Cst::new(C::DocEnd, self.off, 0) });
            return;
        }
        match top {
            None => self.stream(),
            Some(C::Doc) => self.document(),
            Some(C::Flat(_)) => self.scalar(),
            Some(C::Block) => self.block_scalar(),
            Some(C::Map) => self.map(),
            Some(C::Seq) => self.seq(),
            Some(C::Flow) => self.flow(),
            Some(C::DocEnd) => if self.t != T::DocMode { let t = self.tok(); self.top().end.get_or_insert_default().push(t); if self.t == T::Newline { self.pop(None) } },
            Some(_) => self.pop(None),
        }
    }
    fn pop(&mut self, error: Option<Cst>) {
        let Some(mut token) = error.or_else(|| self.stack.pop()) else { return };
        let Some(top) = self.stack.last_mut() else { self.out.push(token); return };
        if token.c == C::Block { token.indent = if top.c == C::Doc { 0 } else { top.indent } }
        else if token.c == C::Flow && top.c == C::Doc { token.indent = 0 }
        if token.c == C::Flow { token.fix_flow_seq() }
        // Spare lines at the end of a block belong to what it is in.
        let mut spare = None;
        if token.block() && matches!(top.c, C::Doc | C::Map | C::Seq) {
            let indent = token.indent;
            if token.items.last().is_some_and(|l| l.sep.is_none() && l.value.is_none() && !l.start.is_empty() && l.start.iter().all(|t| t.t.blank()) && (indent == 0 || l.start.iter().all(|t| t.t != T::Comment || t.indent < indent))) { spare = token.items.pop().map(|i| i.start) }
        }
        let put_back = |token: &mut Cst, spare: &mut Option<Vec<Tok>>| if let Some(s) = spare.take() { token.items.push(Item { start: s, ..Item::default() }) };
        match top.c {
            C::Doc => { top.value = Some(token.into()); if spare.is_some() { top.end = spare } }
            C::Block => top.toks.push(Tok { t: T::Error, off: token.off, indent: 0, src: token.src }),
            C::Map => {
                let it = top.items.last_mut().expect("a map has an item");
                if it.value.is_some() { put_back(&mut token, &mut spare); top.items.push(Item { key: Some(token.into()), sep: Some(vec![]), ..Item::default() }); self.key_line = true }
                else if it.sep.is_some() { it.value = Some(token.into()); if let Some(start) = spare { top.items.push(Item { start, ..Item::default() }) } }
                else { put_back(&mut token, &mut spare); it.key = Some(token.into()); it.sep = Some(vec![]); self.key_line = !it.explicit }
            }
            C::Seq => {
                let it = top.items.last_mut().expect("a list has an item");
                if it.value.is_some() { top.items.push(Item { value: Some(token.into()), ..Item::default() }) } else { it.value = Some(token.into()) }
                if let Some(start) = spare { top.items.push(Item { start, ..Item::default() }) }
            }
            C::Flow => match top.items.last_mut() {
                Some(it) if it.value.is_none() => if it.sep.is_some() { it.value = Some(token.into()) } else { it.key = Some(token.into()); it.sep = Some(vec![]) },
                _ => top.items.push(Item { key: Some(token.into()), sep: Some(vec![]), ..Item::default() }),
            },
            _ => { self.pop(None); self.pop(Some(token)) }
        }
    }
    fn stream(&mut self) {
        match self.t {
            T::Directive | T::Bom | T::Space | T::Comment | T::Newline => { let c = Cst { src: self.src.clone(), ..Cst::new(C::Loose(self.t), self.off, self.indent) }; self.out.push(c) }
            T::DocMode | T::DocStart => { let mut d = Cst::new(C::Doc, self.off, 0); if self.t == T::DocStart { d.toks.push(self.tok()) } self.stack.push(d) }
            _ => { let e = self.error(format!("Unexpected {} token in YAML stream", self.t.name())); self.out.push(e) }
        }
    }
    fn document(&mut self) {
        if self.top().value.is_some() { return self.line_end() }
        let t = self.tok();
        match self.t {
            T::DocStart => { if self.top().toks.iter().any(|t| !t.t.blank()) { self.again() } else { self.top().toks.push(t) } return }
            T::Anchor | T::Tag | T::Space | T::Comment | T::Newline => { self.top().toks.push(t); return }
            _ => {}
        }
        match self.block_value() { Some(v) => self.stack.push(v), None => { let e = self.error(format!("Unexpected {} token in YAML document", self.t.name())); self.out.push(e) } }
    }
    /// A map that begins with the key on top of the stack, now that its `:` is here.
    fn key_was(&mut self, sep: Vec<Tok>) {
        let n = self.stack.len();
        let start = if n > 1 { key_start(self.stack[n - 2].prev_props()) } else { vec![] };
        let key = self.stack.pop().expect("a key");
        let mut m = Cst::new(C::Map, key.off, key.indent);
        m.items.push(Item { start, key: Some(key.into()), sep: Some(sep), ..Item::default() });
        self.key_line = true;
        self.stack.push(m);
    }
    fn scalar(&mut self) {
        if self.t != T::ValInd { return self.line_end() }
        let mut sep = self.top().end.take().unwrap_or_default();
        sep.push(self.tok());
        self.key_was(sep);
    }
    fn block_scalar(&mut self) {
        match self.t {
            T::Space | T::Comment | T::Newline => { let t = self.tok(); self.top().toks.push(t) }
            T::Scalar => { self.top().src = self.src.clone(); self.lines(); self.new_line = true; self.indent = 0; self.pop(None) }
            _ => self.again(),
        }
    }
    /// A map or list item's `newline`, `space` and `comment`; false when it is something else.
    fn between(&mut self) -> bool {
        let t = self.tok();
        let deeper = self.t == T::Comment && self.indent > self.stack.last().map_or(0, |m| m.indent);
        let top = self.stack.last_mut().expect("something is open");
        let map = top.c == C::Map;
        let n = top.items.len();
        let it = top.items.last_mut().expect("an item");
        match self.t {
            T::Newline => {
                if map { self.key_line = false }
                if let Some(v) = &mut it.value {
                    match &mut v.end { Some(e) if e.last().is_some_and(|l| l.t == T::Comment) => e.push(t), _ => top.items.push(Item { start: vec![t], ..Item::default() }) }
                } else if let Some(s) = &mut it.sep { s.push(t) } else { it.start.push(t) }
            }
            T::Space | T::Comment => {
                if it.value.is_some() { top.items.push(Item { start: vec![t], ..Item::default() }) }
                else if let Some(s) = &mut it.sep { s.push(t) }
                else {
                    if deeper && n > 1 && it.start.iter().all(|s| matches!(s.t, T::Newline | T::Space)) && top.items[n - 2].value.as_ref().is_some_and(|v| v.end.is_some()) {
                        let mut start = top.items.pop().expect("an item").start;
                        start.push(t);
                        if let Some(e) = top.items[n - 2].value.as_mut().and_then(|v| v.end.as_mut()) { e.extend(start) }
                        return true;
                    }
                    top.items[n - 1].start.push(t);
                }
            }
            _ => return false,
        }
        true
    }
    fn map(&mut self) {
        if self.between() { return }
        let t = self.tok();
        if self.t.flow_scalar() && self.indent >= self.top().indent { self.lines() }
        let new_map = |start: Vec<Tok>, key: Option<Box<Cst>>, sep: Vec<Tok>| { let mut m = Cst::new(C::Map, t.off, t.indent); m.items.push(Item { start, key, sep: Some(sep), ..Item::default() }); m };
        let map = self.stack.last_mut().expect("a map");
        let at = map.indent;
        if self.indent >= at {
            let at_indent = !self.key_line && self.indent == at;
            let it = map.items.last_mut().expect("an item");
            let next = at_indent && (it.sep.is_some() || it.explicit) && self.t != T::SeqInd;
            let mut start: Vec<Tok> = vec![];
            if let (true, None, Some(sep)) = (next, &it.value, &mut it.sep) {
                let mut nl: Vec<usize> = vec![];
                for (i, s) in sep.iter().enumerate() { match s.t { T::Newline => nl.push(i), T::Space => {} T::Comment if s.indent <= at => {} _ => nl.clear() } }
                if nl.len() >= 2 { start = sep.split_off(nl[1]) }
            }
            match self.t {
                T::Anchor | T::Tag => {
                    if next || it.value.is_some() { start.push(t); map.items.push(Item { start, ..Item::default() }); self.key_line = true }
                    else if let Some(s) = &mut it.sep { s.push(t) } else { it.start.push(t) }
                    return;
                }
                T::KeyInd => {
                    if it.sep.is_none() && !it.explicit { it.start.push(t); it.explicit = true }
                    else if next || it.value.is_some() { start.push(t); map.items.push(Item { start, explicit: true, ..Item::default() }) }
                    else { let mut m = Cst::new(C::Map, t.off, t.indent); m.items.push(Item { start: vec![t], explicit: true, ..Item::default() }); self.stack.push(m) }
                    self.key_line = true;
                    return;
                }
                T::ValInd => {
                    self.key_line = true;
                    if it.sep.is_none() {
                        if !it.explicit || has(&it.start, T::Newline) { it.key = None; it.sep = Some(vec![t]) }
                        else { let start = key_start(Some(&mut it.start)); let m = new_map(start, None, vec![t.clone()]); self.stack.push(m) }
                        return;
                    }
                    let sep = it.sep.as_mut().expect("just checked");
                    if it.explicit {
                        if it.value.is_some() { map.items.push(Item { sep: Some(vec![t]), ..Item::default() }) }
                        else if has(sep, T::ValInd) { let m = new_map(start, None, vec![t.clone()]); self.stack.push(m) }
                        else if it.key.as_ref().is_some_and(|k| k.flow_token()) && !has(sep, T::Newline) {
                            let start = key_start(Some(&mut it.start));
                            let mut sep = it.sep.take().unwrap_or_default();
                            sep.push(t.clone());
                            let m = new_map(start, it.key.take(), sep);
                            self.stack.push(m);
                        } else { sep.extend(start); sep.push(t) }
                    }
                    else if it.value.is_some() || next { map.items.push(Item { start, sep: Some(vec![t]), ..Item::default() }) }
                    else if has(sep, T::ValInd) { let m = new_map(vec![], None, vec![t.clone()]); self.stack.push(m) }
                    else { sep.push(t) }
                    return;
                }
                _ if self.t.flow_scalar() => {
                    let flat = Cst { src: t.src, ..Cst::new(C::Flat(t.t), t.off, t.indent) };
                    if next || it.value.is_some() { map.items.push(Item { start, key: Some(flat.into()), sep: Some(vec![]), ..Item::default() }); self.key_line = true }
                    else if it.sep.is_some() { self.stack.push(flat) }
                    else { it.key = Some(flat.into()); it.sep = Some(vec![]); self.key_line = true }
                    return;
                }
                _ => {
                    let same_line = !it.explicit && it.sep.as_ref().is_some_and(|s| !has(s, T::Newline));
                    if let Some(v) = self.block_value() {
                        if v.c == C::Seq { if same_line { let e = self.error("Unexpected block-seq-ind on same line with key".into()); self.pop(Some(e)); return } }
                        else if at_indent { self.top().items.push(Item { start, ..Item::default() }) }
                        self.stack.push(v);
                        return;
                    }
                }
            }
        }
        self.again();
    }
    fn seq(&mut self) {
        if self.between() { return }
        let t = self.tok();
        let seq = self.stack.last_mut().expect("a list");
        let at = seq.indent;
        let it = seq.items.last_mut().expect("an item");
        match self.t {
            T::Anchor | T::Tag if it.value.is_none() && self.indent > at => { it.start.push(t); return }
            T::SeqInd if self.indent == at => {
                if it.value.is_some() || has(&it.start, T::SeqInd) { seq.items.push(Item { start: vec![t], ..Item::default() }) } else { it.start.push(t) }
                return;
            }
            T::Anchor | T::Tag => return self.again(),
            _ => {}
        }
        if self.indent > at { if let Some(v) = self.block_value() { self.stack.push(v); return } }
        self.again();
    }
    fn flow(&mut self) {
        let t = self.tok();
        let fc = self.stack.last_mut().expect("a flow collection");
        if self.t == T::FlowError { loop { self.pop(None); if self.stack.last().is_none_or(|t| t.c != C::Flow) { return } } }
        if fc.end.as_ref().is_none_or(Vec::is_empty) {
            let open = fc.items.last_mut();
            match self.t {
                T::Comma | T::KeyInd => match open { Some(it) if it.sep.is_none() => it.start.push(t), _ => fc.items.push(Item { start: vec![t], ..Item::default() }) },
                T::ValInd => match open {
                    Some(it) if it.value.is_none() => match &mut it.sep { Some(s) => s.push(t), None => { it.key = None; it.sep = Some(vec![t]) } },
                    _ => fc.items.push(Item { sep: Some(vec![t]), ..Item::default() }),
                },
                T::Space | T::Comment | T::Newline | T::Anchor | T::Tag => match open {
                    Some(it) if it.value.is_none() => match &mut it.sep { Some(s) => s.push(t), None => it.start.push(t) },
                    _ => fc.items.push(Item { start: vec![t], ..Item::default() }),
                },
                T::MapEnd | T::SeqEnd => fc.end = Some(vec![t]),
                _ if self.t.flow_scalar() => {
                    let flat = Cst { src: t.src, ..Cst::new(C::Flat(t.t), t.off, t.indent) };
                    let off = self.off;
                    self.starts.extend(self.src.chars().enumerate().filter(|(_, c)| *c == '\n').map(|(i, _)| off + i + 1));
                    match open {
                        Some(it) if it.value.is_none() => if it.sep.is_some() { self.stack.push(flat) } else { it.key = Some(flat.into()); it.sep = Some(vec![]) },
                        _ => fc.items.push(Item { key: Some(flat.into()), sep: Some(vec![]), ..Item::default() }),
                    }
                }
                _ => match self.block_value() { Some(v) => self.stack.push(v), None => self.again() },
            }
            return;
        }
        let indent = fc.indent;
        let n = self.stack.len();
        let parent = &self.stack[n - 2];
        if parent.c == C::Map && ((self.t == T::ValInd && parent.indent == indent) || (self.t == T::Newline && parent.items.last().is_none_or(|i| i.sep.is_none()))) { self.again() }
        else if self.t == T::ValInd && parent.c != C::Flow {
            let fc = self.top();
            fc.fix_flow_seq();
            let mut sep = fc.end.as_mut().map(|e| e.split_off(1)).unwrap_or_default();
            sep.push(t);
            self.key_was(sep);
        } else { self.line_end() }
    }
    fn block_value(&mut self) -> Option<Cst> {
        let t = self.tok();
        if self.t.flow_scalar() { self.lines() }
        let new = |c: C| Cst::new(c, t.off, t.indent);
        Some(match self.t {
            _ if self.t.flow_scalar() => Cst { src: t.src.clone(), ..new(C::Flat(t.t)) },
            T::Header => Cst { toks: vec![t.clone()], ..new(C::Block) },
            T::MapStart | T::SeqStart => Cst { toks: vec![t.clone()], end: Some(vec![]), ..new(C::Flow) },
            T::SeqInd => Cst { items: vec![Item { start: vec![t.clone()], ..Item::default() }], ..new(C::Seq) },
            T::KeyInd | T::ValInd => {
                self.key_line = true;
                let mut start = key_start(self.top().prev_props());
                let key = self.t == T::KeyInd;
                if key { start.push(t.clone()) }
                Cst { items: vec![Item { start, explicit: key, sep: if key { None } else { Some(vec![t.clone()]) }, ..Item::default() }], ..new(C::Map) }
            }
            _ => return None,
        })
    }
    fn line_end(&mut self) {
        if matches!(self.t, T::Comma | T::DocStart | T::DocEnd | T::SeqEnd | T::MapEnd | T::ValInd) { return self.again() }
        let t = self.tok();
        if self.t == T::Newline { self.key_line = false }
        self.top().end.get_or_insert_default().push(t);
        if self.t == T::Newline { self.pop(None) }
    }
}

// ── composer.js and resolve-*.js ────────────────────────────────────────────

#[derive(Default)]
struct Props { comma: Option<Tok>, found: Option<Tok>, space: bool, comment: String, newline: bool, anchor: Option<Tok>, tag: Option<Tok>, prop_newline: Option<usize>, end: usize, start: usize }
/// What comes after the props, as far as they care.
#[derive(Clone, Copy, PartialEq)]
enum Next { Nothing, Fine, Flow, Block, Other(usize) }
fn next_of(key: Option<&Cst>, sep: Option<&Tok>) -> Next {
    match (key, sep) {
        (Some(k), _) => match k.c { C::Flow => Next::Flow, C::Map | C::Seq => Next::Block, C::Flat(T::Scalar) if k.src.is_empty() => Next::Fine, _ => Next::Other(k.off) },
        (None, Some(t)) => if matches!(t.t, T::Space | T::Newline | T::Comma) { Next::Fine } else { Next::Other(t.off) },
        _ => Next::Nothing,
    }
}
const APART: &str = "Comments must be separated from other tokens by white space characters";
fn comment_of(t: &Tok) -> String { if t.src.len() == 1 { " ".into() } else { t.src[1..].into() } }

struct Composer { wrong: Vec<Wrong>, at_key: bool, at_root: bool, tags: Vec<(String, String)> }
fn parse_all(text: &str) -> (Doc, Vec<Wrong>, Starts) {
    let tags = || vec![("!!".to_string(), "tag:yaml.org,2002:".to_string())];
    let mut c = Composer { wrong: vec![], at_key: false, at_root: true, tags: tags() };
    let mut version: Option<String> = None;
    let mut done: Option<(Doc, Vec<Wrong>)> = None;
    let mut prelude: Vec<String> = vec![];
    let mut directives = false;
    let len = text.chars().count();
    let (all, starts) = Parser::parse(text);
    for t in all {
        match t.c {
            C::Loose(T::Directive) => {
                let parts: Vec<&str> = t.src.split([' ', '\t']).filter(|p| !p.is_empty()).collect();
                let mut bad = |from: usize, why: &str| c.wrong.push(Wrong { why: why.into(), at: [t.off + from, t.off + t.len()] });
                match parts[..] {
                    ["%TAG", handle, prefix, ref rest @ ..] => { if !rest.is_empty() { bad(0, "%TAG directive should contain exactly two parts") } c.tags.retain(|(h, _)| h != handle); c.tags.push((handle.into(), prefix.into())) }
                    ["%TAG", ..] => bad(0, "%TAG directive should contain exactly two parts"),
                    ["%YAML", v @ ("1.1" | "1.2")] => version = Some(v.into()),
                    ["%YAML", v] => { version = Some("1.2".into()); if !crate::re!(r"^\d+\.\d+$").is_match(v) { bad(6, &format!("Unsupported YAML version {v}")) } }
                    ["%YAML", ..] => bad(0, "%YAML directive should contain exactly one part"),
                    _ => {}
                }
                prelude.push(t.src);
                directives = true;
            }
            C::Doc => {
                let mut doc = c.document(&t);
                if directives && !doc.start { c.wrong.push(Wrong { why: "Missing directives-end/doc-start indicator line".into(), at: [t.off, t.off + 1] }) }
                doc.version = version.take();
                doc.tags = std::mem::replace(&mut c.tags, tags());
                decorate(&mut doc, &mut prelude, false);
                if let Some((first, mut wrong)) = done {
                    wrong.push(Wrong { why: "Source contains multiple documents; please use YAML.parseAllDocuments()".into(), at: [doc.range[0], doc.range[1]] });
                    return (first, wrong, starts);
                }
                done = Some((doc, std::mem::take(&mut c.wrong)));
                directives = false;
            }
            C::Loose(T::Comment | T::Newline) => prelude.push(t.src),
            C::Error => {
                let w = Wrong { why: if t.src.is_empty() { t.why } else { format!("{}: {}", t.why, Json::from(t.src.as_str()).stringify("")) }, at: [t.off, t.off + t.src.chars().count()] };
                match &mut done { Some((_, wrong)) if !directives => wrong.push(w), _ => c.wrong.push(w) }
            }
            C::DocEnd => match &mut done {
                None => c.wrong.push(Wrong { why: "Unexpected doc-end without preceding document".into(), at: [t.off, t.off + t.len()] }),
                Some((doc, wrong)) => {
                    doc.end = true;
                    let (comment, _) = c.end(t.end.as_deref().unwrap_or_default(), t.off + t.len(), true);
                    decorate(doc, &mut prelude, true);
                    wrong.append(&mut c.wrong);
                    if !comment.is_empty() { doc.comment = if doc.comment.is_empty() { comment } else { format!("{}\n{comment}", doc.comment) } }
                }
            },
            _ => {}
        }
    }
    match done {
        Some((mut doc, mut wrong)) => { decorate(&mut doc, &mut prelude, true); wrong.append(&mut c.wrong); (doc, wrong, starts) }
        None => {
            let mut doc = Doc { version, tags: c.tags, ..Doc::default() };
            if directives { c.wrong.push(Wrong { why: "Missing directives-end indicator line".into(), at: [len, len + 1] }) }
            decorate(&mut doc, &mut prelude, false);
            (doc, c.wrong, starts)
        }
    }
}

/// `decorate` and `parsePrelude`: comments outside a document, put where they belong.
fn decorate(doc: &mut Doc, prelude: &mut Vec<String>, after: bool) {
    let (mut comment, mut at_comment, mut gap) = (String::new(), false, false);
    let mut i = 0;
    while i < prelude.len() {
        match prelude[i].as_bytes().first() {
            Some(b'#') => {
                comment.push_str(if comment.is_empty() { "" } else if gap { "\n\n" } else { "\n" });
                comment.push_str(if prelude[i].len() == 1 { " " } else { &prelude[i][1..] });
                at_comment = true;
                gap = false;
            }
            Some(b'%') => { if !prelude.get(i + 1).is_some_and(|p| p.starts_with('#')) { i += 1 } at_comment = false }
            _ => { if !at_comment { gap = true } at_comment = false }
        }
        i += 1;
    }
    prelude.clear();
    if comment.is_empty() { return }
    let add = |to: &mut String| *to = if to.is_empty() { comment.clone() } else { format!("{comment}\n{to}") };
    if after { doc.comment = if doc.comment.is_empty() { comment } else { format!("{}\n{comment}", doc.comment) }; return }
    let Some(dc) = doc.contents.as_mut().filter(|_| !gap && !doc.start) else { doc.before = comment; return };
    match &mut dc.kind {
        Kind::Map { items, flow: false } if !items.is_empty() => add(&mut items[0].0.before),
        Kind::Seq { items, flow: false } if !items.is_empty() => add(&mut items[0].before),
        _ => add(&mut dc.before),
    }
}

impl Composer {
    fn say(&mut self, from: usize, to: usize, why: impl Into<String>) { self.wrong.push(Wrong { why: why.into(), at: [from, to] }) }
    fn at(&mut self, off: usize, why: impl Into<String>) { self.say(off, off + 1, why) }
    fn tok(&mut self, t: &Tok, why: impl Into<String>) { self.say(t.off, t.off + t.len(), why) }
    fn cst(&mut self, t: &Cst, why: impl Into<String>) { self.say(t.off, t.off + if matches!(t.c, C::Flat(_) | C::Block | C::Error) { t.len() } else { 1 }, why) }

    fn document(&mut self, t: &Cst) -> Doc {
        self.at_key = false;
        self.at_root = true;
        let end = t.end.as_deref().unwrap_or_default();
        let props = self.props(&t.toks, None, T::DocStart, next_of(t.value.as_deref(), end.first()), t.off, 0, true);
        let mut doc = Doc { start: props.found.is_some(), ..Doc::default() };
        if doc.start && t.value.as_ref().is_some_and(|v| v.block()) && !props.newline { self.at(props.end, "Block collection cannot start on same line with directives-end marker") }
        let n = match &t.value { Some(v) => self.node(v, &props), None => self.nothing(props.end, &t.toks, &props) };
        let stop = n.range[2];
        doc.contents = Some(n);
        let (comment, to) = self.end(end, stop, false);
        doc.comment = comment;
        doc.range = [t.off, stop, to];
        doc
    }

    /// `resolveProps`. `flow`: the collection they are in, by name.
    #[allow(clippy::too_many_arguments)]
    fn props(&mut self, toks: &[Tok], flow: Option<&str>, ind: T, next: Next, off: usize, parent: usize, on_newline: bool) -> Props {
        let mut p = Props::default();
        let (mut at_nl, mut space, mut sep, mut need, mut tab) = (on_newline, on_newline, String::new(), false, None::<Tok>);
        let mut start = None;
        const PROPS_APART: &str = "Tags and anchors must be separated from the next token by white space";
        for t in toks {
            if need { if !matches!(t.t, T::Space | T::Newline | T::Comma) { self.at(t.off, PROPS_APART) } need = false }
            if let Some(tab) = tab.take() { if at_nl && !matches!(t.t, T::Comment | T::Newline) { self.tok(&tab, "Tabs are not allowed as indentation") } }
            match t.t {
                T::Space => { if flow.is_none() && (ind != T::DocStart || next != Next::Flow) && t.src.contains('\t') { tab = Some(t.clone()) } space = true }
                T::Comment => {
                    if !space { self.tok(t, APART) }
                    if !p.comment.is_empty() { p.comment.push_str(&sep) }
                    p.comment.push_str(&comment_of(t));
                    sep.clear();
                    at_nl = false;
                }
                T::Newline => {
                    if !at_nl { sep.push_str(&t.src) } else if !p.comment.is_empty() { p.comment.push_str(&t.src) } else if p.found.is_none() || ind != T::SeqInd { p.space = true }
                    at_nl = true;
                    p.newline = true;
                    if p.anchor.is_some() || p.tag.is_some() { p.prop_newline = Some(t.off) }
                    space = true;
                }
                T::Anchor | T::Tag => {
                    let old = if t.t == T::Anchor { &mut p.anchor } else { &mut p.tag };
                    let twice = old.replace(t.clone()).is_some();
                    if twice { self.tok(t, if t.t == T::Anchor { "A node can have at most one anchor" } else { "A node can have at most one tag" }) }
                    start.get_or_insert(t.off);
                    at_nl = false;
                    space = false;
                    need = true;
                }
                k if k == ind => {
                    if p.anchor.is_some() || p.tag.is_some() { self.tok(t, format!("Anchors and tags must be after the {} indicator", t.src)) }
                    if p.found.is_some() { self.tok(t, format!("Unexpected {} in {}", t.src, flow.unwrap_or("collection"))) }
                    p.found = Some(t.clone());
                    at_nl = matches!(ind, T::SeqInd | T::KeyInd);
                    space = false;
                }
                T::Comma if flow.is_some() => {
                    if p.comma.is_some() { self.tok(t, format!("Unexpected , in {}", flow.unwrap_or_default())) }
                    p.comma = Some(t.clone());
                    at_nl = false;
                    space = false;
                }
                k => { self.tok(t, format!("Unexpected {} token", k.name())); at_nl = false; space = false }
            }
        }
        p.end = toks.last().map_or(off, |t| t.off + t.len());
        if let (true, Next::Other(o)) = (need, next) { self.at(o, PROPS_APART) }
        if let Some(tab) = tab { if (at_nl && tab.indent <= parent) || next == Next::Block { self.tok(&tab, "Tabs are not allowed as indentation") } }
        p.start = start.unwrap_or(p.end);
        p
    }
    /// `resolveEnd`: the comment after a value, and where it ends.
    fn end(&mut self, end: &[Tok], mut off: usize, strict: bool) -> (String, usize) {
        let (mut comment, mut space, mut sep) = (String::new(), false, String::new());
        for t in end {
            match t.t {
                T::Space => space = true,
                T::Comment => {
                    if strict && !space { self.tok(t, APART) }
                    if !comment.is_empty() { comment.push_str(&sep) }
                    comment.push_str(&comment_of(t));
                    sep.clear();
                }
                T::Newline => { if !comment.is_empty() { sep.push_str(&t.src) } space = true }
                k => self.tok(t, format!("Unexpected {} at node end", k.name())),
            }
            off += t.len();
        }
        (comment, off)
    }

    fn node(&mut self, t: &Cst, p: &Props) -> Node {
        let mut n = match t.c {
            C::Flat(T::Alias) => {
                let name = t.src[1..].to_string();
                if name.is_empty() { self.at(t.off, "Alias cannot be an empty string") }
                let stop = t.off + t.len();
                let (comment, to) = self.end(t.end.as_deref().unwrap_or_default(), stop, true);
                if p.anchor.is_some() || p.tag.is_some() { self.cst(t, "An alias node must not specify any properties") }
                Node { comment, range: [t.off, stop, to], ..Node::new(Kind::Alias(name)) }
            }
            C::Flat(_) | C::Block => self.scalar(t, p.tag.as_ref()),
            C::Map | C::Seq | C::Flow => self.collection(t, p),
            _ => {
                let why = if t.c == C::Error { t.why.clone() } else { "Unsupported token".into() };
                self.cst(t, why);
                return self.nothing(t.off, &[], p);
            }
        };
        if !matches!(n.kind, Kind::Alias(_)) { self.anchor(&mut n, p) }
        if p.space { n.space = true }
        if !p.comment.is_empty() { if t.c == C::Flat(T::Scalar) && t.src.is_empty() { n.comment = p.comment.clone() } else { n.before = p.comment.clone() } }
        n
    }
    fn anchor(&mut self, n: &mut Node, p: &Props) {
        let Some(a) = &p.anchor else { return };
        if a.src.len() == 1 { self.tok(a, "Anchor cannot be an empty string") } else { n.anchor = Some(a.src[1..].into()) }
    }
    /// `composeEmptyNode`.
    fn nothing(&mut self, off: usize, before: &[Tok], p: &Props) -> Node {
        let mut at = off;
        for (i, t) in before.iter().enumerate().rev() {
            if t.t.blank() { at -= t.len().min(at); continue }
            at += before[i + 1..].iter().take_while(|t| t.t == T::Space).map(Tok::len).sum::<usize>();
            break;
        }
        let mut n = self.scalar(&Cst::new(C::Flat(T::Scalar), at, 0), p.tag.as_ref());
        self.anchor(&mut n, p);
        if p.space { n.space = true }
        if !p.comment.is_empty() { n.comment = p.comment.clone(); n.range[2] = p.end }
        n
    }

    fn tag_name(&mut self, t: &Tok) -> Option<String> {
        let s = t.src.as_str();
        if s == "!" { return Some(s.into()) }
        if let Some(v) = s.strip_prefix("!<") {
            let v = v.strip_suffix('>').unwrap_or_else(|| { let mut c = v.chars(); c.next_back(); c.as_str() });
            if matches!(v, "!" | "!!") { self.tok(t, format!("Verbatim tags aren't resolved, so {s} is invalid.")); return None }
            if !s.ends_with('>') { self.tok(t, "Verbatim tags must end with a >") }
            return Some(v.into());
        }
        let (handle, suffix) = s.split_at(s.rfind('!').map_or(0, |i| i + 1));
        if suffix.is_empty() { self.tok(t, format!("The {s} tag has no suffix")) }
        if let Some((_, prefix)) = self.tags.iter().find(|(h, _)| h == handle) {
            return match crate::js::decode_uri_strict(suffix) { Some(d) => Some(format!("{prefix}{d}")), None => { self.tok(t, "URIError: URI malformed"); None } };
        }
        if handle == "!" { return Some(s.into()) }
        self.tok(t, format!("Could not resolve tag: {s}"));
        None
    }

    fn scalar(&mut self, t: &Cst, tag: Option<&Tok>) -> Node {
        let (value, style, comment, range) = if t.c == C::Block { self.block_text(t) } else {
            let C::Flat(kind) = t.c else { unreachable!("only text gets here") };
            let s: Vec<char> = t.src.chars().collect();
            let (v, style) = match kind {
                T::Single => { if s.len() == 1 || s.last() != Some(&'\'') { self.at(t.off + s.len(), "Missing closing 'quote") } (unfold(&s[1..s.len().max(2) - 1]).replace("''", "'"), Style::Single) }
                T::Double => (self.double(&s, t.off), Style::Double),
                _ => {
                    let bad = match s.first() { Some('\t') => "a tab character".into(), Some(',') => "flow indicator character ,".into(), Some('%') => "directive indicator character %".into(), Some(c @ ('|' | '>')) => format!("block scalar indicator {c}"), Some(c @ ('@' | '`')) => format!("reserved character {c}"), _ => String::new() };
                    if !bad.is_empty() { self.at(t.off, format!("Plain value cannot start with {bad}")) }
                    (unfold(&s), Style::Plain)
                }
            };
            let stop = t.off + s.len();
            let (comment, to) = self.end(t.end.as_deref().unwrap_or_default(), stop, true);
            (v, style, comment, [t.off, stop, to])
        };
        let name = tag.and_then(|t| self.tag_name(t));
        let core = name.as_ref().and_then(|n| n.strip_prefix("tag:yaml.org,2002:"));
        let (v, format, decimals) = match core {
            Some(kind @ ("null" | "bool" | "int" | "float")) => Some(plain(&value)).filter(|(v, ..)| match (kind, v) {
                ("null", Json::Null) | ("bool", Json::Bool(_)) => true,
                ("int", Json::Num(_)) => crate::re!(r"^(?:0o[0-7]+|[-+]?[0-9]+|0x[0-9a-fA-F]+)$").is_match(&value),
                ("float", Json::Num(_)) => !crate::re!(r"^(?:0o[0-7]+|[-+]?[0-9]+|0x[0-9a-fA-F]+)$").is_match(&value),
                _ => false,
            }).unwrap_or_else(|| (value.as_str().into(), Format::None, 0)),
            _ if name.is_none() && t.c == C::Flat(T::Scalar) => plain(&value),
            _ => (value.as_str().into(), Format::None, 0),
        };
        Node { comment, range, tag: name, ..Node::new(Kind::Scalar { value: v, source: Some(value), style, format, decimals }) }
    }
    fn double(&mut self, s: &[char], off: usize) -> String {
        let mut out = String::new();
        let last = s.len().max(1) - 1;
        let at = |i: usize| s.get(i).copied();
        let blank = |i: usize| matches!(at(i), Some(' ' | '\t'));
        let mut i = 1;
        while i < last {
            match s[i] {
                '\r' if at(i + 1) == Some('\n') => {}
                '\n' => {
                    let mut fold = 0;
                    while matches!(at(i + 1), Some(' ' | '\t' | '\n' | '\r')) {
                        if at(i + 1) == Some('\r') && at(i + 2) != Some('\n') { break }
                        if at(i + 1) == Some('\n') { fold += 1 }
                        i += 1;
                    }
                    if fold == 0 { out.push(' ') } else { out.push_str(&"\n".repeat(fold)) }
                }
                '\\' => {
                    i += 1;
                    let c = at(i);
                    match c {
                        Some('0') => out.push('\0'), Some('a') => out.push('\x07'), Some('b') => out.push('\x08'), Some('e') => out.push('\x1b'), Some('f') => out.push('\x0c'), Some('n') => out.push('\n'), Some('r') => out.push('\r'), Some('t' | '\t') => out.push('\t'), Some('v') => out.push('\x0b'),
                        Some('N') => out.push('\u{85}'), Some('_') => out.push('\u{a0}'), Some('L') => out.push('\u{2028}'), Some('P') => out.push('\u{2029}'), Some(c @ (' ' | '"' | '/' | '\\')) => out.push(c),
                        Some('\n') => while blank(i + 1) { i += 1 },
                        Some('\r') if at(i + 1) == Some('\n') => { i += 1; while blank(i + 1) { i += 1 } }
                        Some(k @ ('x' | 'u' | 'U')) => {
                            let n = match k { 'x' => 2, 'u' => 4, _ => 8 };
                            let hex: String = s[(i + 1).min(s.len())..(i + 1 + n).min(s.len())].iter().collect();
                            let code = if hex.chars().count() == n && hex.chars().all(|c| c.is_ascii_hexdigit()) { u32::from_str_radix(&hex, 16).ok() } else { None };
                            // Two halves of one character, as JavaScript joins them.
                            let low = |c: u32| if k == 'u' && at(i + 5) == Some('\\') && at(i + 6) == Some('u') { u32::from_str_radix(&s[(i + 7).min(s.len())..(i + 11).min(s.len())].iter().collect::<String>(), 16).ok().filter(|l| (0xdc00..0xe000).contains(l)).map(|l| 0x10000 + ((c - 0xd800) << 10) + (l - 0xdc00)) } else { None };
                            match code {
                                Some(c) if (0xd800..0xdc00).contains(&c) => match low(c).and_then(char::from_u32) { Some(c) => { out.push(c); i += 6 } None => out.push('\u{fffd}') },
                                Some(c) if c <= 0x10ffff => out.push(char::from_u32(c).unwrap_or('\u{fffd}')),
                                _ => { let raw: String = s[i - 1..(i + 1 + n).min(s.len())].iter().collect(); self.at(off + i - 1, format!("Invalid escape sequence {raw}")); out.push_str(&raw) }
                            }
                            i += n;
                        }
                        _ => { let raw: String = s[i - 1..(i + 1).min(s.len())].iter().collect(); self.at(off + i - 1, format!("Invalid escape sequence {raw}")); out.push_str(&raw) }
                    }
                }
                ' ' | '\t' => {
                    let from = i;
                    while blank(i + 1) { i += 1 }
                    if !(at(i + 1) == Some('\n') || (at(i + 1) == Some('\r') && at(i + 2) == Some('\n'))) { out.extend(&s[from..=i]) }
                }
                c => out.push(c),
            }
            i += 1;
        }
        if s.len() == 1 || s.last() != Some(&'"') { self.at(off + s.len(), "Missing closing \"quote") }
        out
    }
    fn block_text(&mut self, t: &Cst) -> (String, Style, String, [usize; 3]) {
        let head: Vec<char> = t.toks[0].src.chars().collect();
        let style = if head[0] == '>' { Style::Folded } else { Style::Literal };
        let (mut indent, mut chomp, mut wrong) = (0usize, ' ', None);
        for (i, &c) in head.iter().enumerate().skip(1) {
            if chomp == ' ' && matches!(c, '-' | '+') { chomp = c } else if let (0, Some(n @ 1..)) = (indent, c.to_digit(10)) { indent = n as usize } else if wrong.is_none() { wrong = Some(t.off + i) }
        }
        if let Some(at) = wrong { self.at(at, format!("Block scalar header includes extra characters: {}", t.toks[0].src)) }
        let (mut space, mut comment, mut length) = (false, String::new(), head.len());
        for x in &t.toks[1..] {
            match x.t { T::Space => space = true, T::Comment => { if !space { self.tok(x, APART) } comment = x.src[1..].into() } T::Error => self.tok(x, "Not a YAML token"), _ => {} }
            length += x.len();
        }
        let range = { let end = t.off + length + t.len(); [t.off, end, end] };
        let mut lines: Vec<(usize, String)> = if t.src.is_empty() { vec![] } else { t.src.split('\n').map(|l| { let c = l.trim_start_matches(' '); (l.len() - c.len(), c.to_string()) }).collect() };
        let nothing = |c: &str| c.is_empty() || c == "\r";
        let mut stop = lines.iter().rposition(|(_, c)| !nothing(c)).map_or(0, |i| i + 1);
        if stop == 0 { return (if chomp == '+' && !lines.is_empty() { "\n".repeat((lines.len() - 1).max(1)) } else { String::new() }, style, comment, range) }
        let mut trim = t.indent + indent;
        let mut off = t.off + length;
        let mut first = 0;
        for (i, (n, c)) in lines[..stop].iter().enumerate() {
            if nothing(c) { if indent == 0 && *n > trim { trim = *n } } else {
                if *n < trim { self.at(off + n, "Block scalars with more-indented leading empty lines must use an explicit indentation indicator") }
                if indent == 0 { trim = *n }
                first = i;
                if trim == 0 && !self.at_root { self.at(off, "Block scalar values in collections must be indented") }
                break;
            }
            off += n + c.chars().count() + 1;
        }
        if let Some(i) = (stop..lines.len()).rev().find(|&i| lines[i].0 > trim) { stop = i + 1 }
        let pad = |n: usize| " ".repeat(n.saturating_sub(trim));
        let mut v = String::new();
        for (n, _) in &lines[..first] { v.push_str(&pad(*n)); v.push('\n') }
        let (mut sep, mut deeper) = ("", false);
        for (n, c) in &mut lines[first..stop] {
            off += *n + c.chars().count() + 1;
            let crlf = c.ends_with('\r');
            if crlf { c.pop(); }
            if !c.is_empty() && *n < trim {
                self.at(off - c.chars().count() - if crlf { 2 } else { 1 }, format!("Block scalar lines must not be less indented than their {}", if indent > 0 { "explicit indentation indicator" } else { "first line" }));
                *n = 0;
            }
            if style == Style::Literal { v.push_str(sep); v.push_str(&pad(*n)); v.push_str(c); sep = "\n" }
            else if *n > trim || c.starts_with('\t') {
                if sep == " " { sep = "\n" } else if !deeper && sep == "\n" { sep = "\n\n" }
                v.push_str(sep); v.push_str(&pad(*n)); v.push_str(c);
                sep = "\n";
                deeper = true;
            }
            else if c.is_empty() { if sep == "\n" { v.push('\n') } else { sep = "\n" } }
            else { v.push_str(sep); v.push_str(c); sep = " "; deeper = false }
        }
        match chomp {
            '-' => {}
            '+' => { for (n, _) in &lines[stop..] { v.push('\n'); v.push_str(&pad(*n)) } if !v.ends_with('\n') { v.push('\n') } }
            _ => v.push('\n'),
        }
        (v, style, comment, range)
    }

    fn collection(&mut self, t: &Cst, p: &Props) -> Node {
        let name = p.tag.as_ref().and_then(|t| self.tag_name(t));
        if t.c == C::Seq {
            let last = match (&p.anchor, &p.tag) { (Some(a), Some(b)) => Some(if a.off > b.off { a } else { b }), (a, b) => a.as_ref().or(b.as_ref()) };
            if let Some(l) = last { if p.prop_newline.is_none_or(|n| n < l.off) { self.tok(l, "Missing newline after block sequence props") } }
        }
        let map = t.c == C::Map || (t.c == C::Flow && t.toks[0].src == "{");
        let mut n = match t.c { C::Map => self.map(t), C::Seq => self.seq(t), _ => self.flow(t) };
        n.tag = name.map(|n| if n == "!" { format!("tag:yaml.org,2002:{}", if map { "map" } else { "seq" }) } else { n });
        n
    }
    /// Whether a map has this key.
    fn twice(items: &[(Node, Option<Node>)], key: &Node) -> bool { key.scalar().is_some_and(|k| items.iter().any(|(o, _)| o.scalar() == Some(k))) }
    fn map(&mut self, t: &Cst) -> Node {
        self.at_root = false;
        let mut items: Vec<(Node, Option<Node>)> = vec![];
        let mut comment = String::new();
        let (mut off, mut comment_end) = (t.off, None);
        const SAME: &str = "All mapping items must start at the same column";
        for it in &t.items {
            let p = self.props(&it.start, None, T::KeyInd, next_of(it.key.as_deref(), it.sep.as_ref().and_then(|s| s.first())), off, t.indent, true);
            let implicit = p.found.is_none();
            if let Some(f) = &p.found { if f.indent != t.indent { self.at(off, SAME) } } else {
                if let Some(k) = &it.key { if k.c == C::Seq { self.at(off, "A block sequence may not be used as an implicit map key") } else if k.indent != t.indent { self.at(off, SAME) } }
                if p.anchor.is_none() && p.tag.is_none() && it.sep.is_none() {
                    comment_end = Some(p.end);
                    if !p.comment.is_empty() { if !comment.is_empty() { comment.push('\n') } comment.push_str(&p.comment) }
                    continue;
                }
                if p.prop_newline.is_some() || it.key.as_ref().is_some_and(|k| k.has_newline()) {
                    let why = "Implicit keys need to be on a single line";
                    match (&it.key, it.start.last()) { (Some(k), _) => self.cst(k, why), (None, Some(s)) => self.tok(s, why), _ => {} }
                }
            }
            self.at_key = true;
            let mut key = match &it.key { Some(k) => self.node(k, &p), None => self.nothing(p.end, &it.start, &p) };
            self.at_key = false;
            if Self::twice(&items, &key) { self.at(p.end, "Map keys must be unique") }
            let sep = it.sep.as_deref().unwrap_or_default();
            let v = self.props(sep, None, T::ValInd, next_of(it.value.as_deref(), None), key.range[2], t.indent, it.key.as_ref().is_none_or(|k| k.c == C::Block));
            off = v.end;
            if let Some(f) = &v.found {
                if implicit {
                    if it.value.as_ref().is_some_and(|v| v.c == C::Map) && !v.newline { self.at(off, "Nested mappings are not allowed in compact mappings") }
                    if p.start + 1024 < f.off { self.say(key.range[0], key.range[1], "The : indicator must be at most 1024 chars after the start of an implicit block mapping key") }
                }
                let value = match &it.value { Some(x) => self.node(x, &v), None => self.nothing(off, sep, &v) };
                off = value.range[2];
                items.push((key, Some(value)));
            } else {
                if implicit { self.say(key.range[0], key.range[1], "Implicit map keys need to be followed by map values") }
                if !v.comment.is_empty() { if !key.comment.is_empty() { key.comment.push('\n') } key.comment.push_str(&v.comment) }
                items.push((key, None));
            }
        }
        if let Some(e) = comment_end.filter(|e| *e < off) { self.at(e, "Map comment with trailing content") }
        Node { comment, range: [t.off, off, comment_end.unwrap_or(off)], ..Node::new(Kind::Map { items, flow: false }) }
    }
    fn seq(&mut self, t: &Cst) -> Node {
        self.at_root = false;
        self.at_key = false;
        let (mut items, mut comment, mut off, mut comment_end) = (vec![], String::new(), t.off, None);
        for it in &t.items {
            let p = self.props(&it.start, None, T::SeqInd, next_of(it.value.as_deref(), None), off, t.indent, true);
            if p.found.is_none() {
                if p.anchor.is_none() && p.tag.is_none() && it.value.is_none() { comment_end = Some(p.end); if !p.comment.is_empty() { comment = p.comment } continue }
                if it.value.as_ref().is_some_and(|v| v.c == C::Seq) { self.at(p.end, "All sequence items must start at the same column") } else { self.at(off, "Sequence item without - indicator") }
            }
            let n = match &it.value { Some(v) => self.node(v, &p), None => self.nothing(p.end, &it.start, &p) };
            off = n.range[2];
            items.push(n);
        }
        Node { comment, range: [t.off, off, comment_end.unwrap_or(off)], ..Node::new(Kind::Seq { items, flow: false }) }
    }
    fn flow(&mut self, t: &Cst) -> Node {
        let map = t.toks[0].src == "{";
        let name = if map { "flow map" } else { "flow sequence" };
        const BLOCK: &str = "Block collections are not allowed within flow collections";
        let root = std::mem::take(&mut self.at_root);
        self.at_key = false;
        let mut comment = String::new();
        let join = |to: &mut String, c: &str| if !c.is_empty() { if !to.is_empty() { to.push('\n') } to.push_str(c) };
        let (mut pairs, mut nodes): (Vec<(Node, Option<Node>)>, Vec<Node>) = (vec![], vec![]);
        let mut off = t.off + 1;
        for (i, it) in t.items.iter().enumerate() {
            let sep = it.sep.as_deref();
            let mut p = self.props(&it.start, Some(name), T::KeyInd, next_of(it.key.as_deref(), sep.and_then(<[Tok]>::first)), off, t.indent, false);
            if p.found.is_none() {
                if p.anchor.is_none() && p.tag.is_none() && sep.is_none() && it.value.is_none() {
                    if let (0, Some(c)) = (i, &p.comma) { self.tok(c, format!("Unexpected , in {name}")) } else if i + 1 < t.items.len() { self.at(p.start, format!("Unexpected empty item in {name}")) }
                    join(&mut comment, &p.comment);
                    off = p.end;
                    continue;
                }
                if let Some(k) = it.key.as_ref().filter(|k| !map && k.has_newline()) { self.cst(k, "Implicit keys of flow sequence pairs need to be on a single line") }
            }
            if i == 0 { if let Some(c) = &p.comma { self.tok(c, format!("Unexpected , in {name}")) } } else {
                if p.comma.is_none() { self.at(p.start, format!("Missing , between {name} items")) }
                // A comment on the line of the item before is about that one.
                let about = it.start.iter().find(|t| !matches!(t.t, T::Comma | T::Space)).filter(|t| t.t == T::Comment).map_or("", |t| &t.src[1..]);
                if !p.comment.is_empty() && !about.is_empty() {
                    let prev = if map { pairs.last_mut().map(|(k, v)| v.as_mut().unwrap_or(k)) } else { nodes.last_mut() };
                    // An item of a list that is a pair is a map here.
                    if let Some(prev) = prev { join(&mut prev.comment, about) }
                    p.comment = p.comment.get(about.len() + 1..).unwrap_or("").to_string();
                }
            }
            if !map && sep.is_none() && p.found.is_none() {
                let n = match &it.value { Some(v) => self.node(v, &p), None => self.nothing(p.end, &[], &p) };
                off = n.range[2];
                if it.value.as_ref().is_some_and(|v| v.block()) { self.say(n.range[0], n.range[1], BLOCK) }
                nodes.push(n);
                continue;
            }
            self.at_key = true;
            let mut key = match &it.key { Some(k) => self.node(k, &p), None => self.nothing(p.end, &it.start, &p) };
            if it.key.as_ref().is_some_and(|k| k.block()) { self.say(key.range[0], key.range[1], BLOCK) }
            self.at_key = false;
            let sep = sep.unwrap_or_default();
            let v = self.props(sep, Some(name), T::ValInd, next_of(it.value.as_deref(), None), key.range[2], t.indent, false);
            if let Some(f) = &v.found {
                if !map && p.found.is_none() {
                    if let Some(nl) = sep.iter().take_while(|s| s.off != f.off).find(|s| s.t == T::Newline) { self.tok(nl, "Implicit keys of flow sequence pairs need to be on a single line") }
                    if p.start + 1024 < f.off { self.tok(f, "The : indicator must be at most 1024 chars after the start of an implicit flow sequence key") }
                }
            } else if let Some(x) = &it.value {
                if x.src.starts_with(':') { self.cst(x, format!("Missing space after : in {name}")) } else { self.at(v.start, format!("Missing , or : between {name} items")) }
            }
            let value = match &it.value { Some(x) => Some(self.node(x, &v)), None if v.found.is_some() => Some(self.nothing(v.end, sep, &v)), None => None };
            match &value { Some(n) => if it.value.as_ref().is_some_and(|v| v.block()) { self.say(n.range[0], n.range[1], BLOCK) }, None => join(&mut key.comment, &v.comment) }
            off = value.as_ref().map_or(v.end, |n| n.range[2]);
            if map { if Self::twice(&pairs, &key) { self.at(p.end, "Map keys must be unique") } pairs.push((key, value)) }
            else { let r = value.as_ref().unwrap_or(&key).range; nodes.push(Node { range: [key.range[0], r[1], r[2]], ..Node::new(Kind::Map { items: vec![(key, value)], flow: true }) }) }
        }
        let want = if map { "}" } else { "]" };
        let end = t.end.as_deref().unwrap_or_default();
        let (mut stop, mut rest) = (off, end.get(1..).unwrap_or_default());
        match end.first() {
            Some(e) if e.src == want => stop = e.off + 1,
            e => {
                let name = format!("F{}", &name[1..]);
                self.at(off, if root { format!("{name} must end with a {want}") } else { format!("{name} in block collection must be sufficiently indented and end with a {want}") });
                if e.is_some_and(|e| e.len() != 1) { rest = end }
            }
        }
        let mut to = stop;
        if !rest.is_empty() { let (c, e) = self.end(rest, stop, true); join(&mut comment, &c); to = e }
        Node { comment, range: [t.off, stop, to], ..Node::new(if map { Kind::Map { items: pairs, flow: true } } else { Kind::Seq { items: nodes, flow: true } }) }
    }
}

/// `unfoldLines`.
fn unfold(s: &[char]) -> String {
    let text: String = s.iter().collect();
    let mut lines: Vec<&str> = text.split('\n').collect();
    let last = lines.pop().expect("split gives one");
    if lines.is_empty() { return text }
    let blank = [' ', '\t'];
    let mut out = String::new();
    let mut sep = ' ';
    for (i, l) in lines.iter().enumerate() {
        let l = l.strip_suffix('\r').unwrap_or(l);
        if i == 0 { out.push_str(l.trim_end_matches(blank)); continue }
        let l = l.trim_matches(blank);
        if l.is_empty() { if sep == '\n' { out.push(sep) } else { sep = '\n' } } else { out.push(sep); out.push_str(l); sep = ' ' }
    }
    out.push(sep);
    out.push_str(last.trim_start_matches(blank));
    out
}

/// What text without quotes stands for (the YAML 1.2 core schema).
fn plain(s: &str) -> (Json, Format, usize) {
    let num = |s: &str| Json::Num(s.trim_start_matches('+').parse().unwrap_or(f64::NAN));
    let radix = |s: &str, r: u32| Json::Num(s.chars().fold(0.0, |n, c| n * f64::from(r) + f64::from(c.to_digit(r).unwrap_or(0))));
    match s {
        "" | "~" | "null" | "Null" | "NULL" => (Json::Null, Format::None, 0),
        "true" | "True" | "TRUE" => (true.into(), Format::None, 0),
        "false" | "False" | "FALSE" => (false.into(), Format::None, 0),
        ".nan" | ".NaN" | ".NAN" => (Json::Num(f64::NAN), Format::None, 0),
        _ if crate::re!(r"^[-+]?\.(?:inf|Inf|INF)$").is_match(s) => (Json::Num(if s.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY }), Format::None, 0),
        _ if crate::re!(r"^0o[0-7]+$").is_match(s) => (radix(&s[2..], 8), Format::Oct, 0),
        _ if crate::re!(r"^0x[0-9a-fA-F]+$").is_match(s) => (radix(&s[2..], 16), Format::Hex, 0),
        _ if crate::re!(r"^[-+]?[0-9]+$").is_match(s) => (num(s), Format::None, 0),
        _ if crate::re!(r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)[eE][-+]?[0-9]+$").is_match(s) => (num(s), Format::Exp, 0),
        _ if crate::re!(r"^[-+]?(?:\.[0-9]+|[0-9]+\.[0-9]*)$").is_match(s) => (num(s), Format::None, if s.ends_with('0') { s.len() - s.find('.').unwrap_or(0) - 1 } else { 0 }),
        _ => (s.into(), Format::None, 0),
    }
}

#[cfg(test)]
mod tests {
    use crate::json::{self, Json};
    use super::*;

    fn answer(case: &[Json]) -> Json {
        let text = case[0].as_str().unwrap();
        let mut doc = match parse(text) { Ok(d) => d, Err(e) => return vec![e, parse_pretty(text).unwrap_err()].into() };
        let data = doc.data(100).map_or_else(|e| e, |d| d.stringify(""));
        for op in case.get(1).and_then(Json::as_arr).unwrap_or_default() {
            let [Json::Str(what), path, rest @ ..] = op.as_arr().unwrap() else { unreachable!() };
            let path: Vec<&str> = path.as_arr().unwrap().iter().filter_map(Json::as_str).collect();
            let Some(root) = &mut doc.contents else { return vec![data, "nothing".into()].into() };
            let done = if !root.is_collection() { Err("Expected a YAML collection as document contents".into()) } else if what == "set" { root.set_in(&path, Node::of(&rest[0])) } else { root.delete_in(&path).map(|_| ()) };
            if let Err(e) = done { return vec![data, e].into() }
        }
        vec![data, crate::yaml_write::document(&doc).unwrap_or_else(|e| e)].into()
    }
    /// tests/data/yaml-docs.json: texts, some with changes to make, and what the real `yaml` package
    /// says is wrong, or the data in them and the text it writes back (tests/golden.e2e.ts).
    #[test]
    fn texts_mean_and_become_what_the_yaml_package_makes_of_them() {
        let all = match std::env::var("SKILLS_INSTALLER_YAML_DOCS") { Ok(p) => crate::disk::read_to_string(p).unwrap(), _ => include_str!("../tests/data/yaml-docs.json").into() };
        let all = json::parse(&all).unwrap();
        let mut wrong = Vec::new();
        for case in all.as_arr().unwrap() {
            let [ask, want] = case.as_arr().unwrap() else { unreachable!() };
            let got = answer(ask.as_arr().unwrap());
            if got != *want { wrong.push(format!("{}\n--- ours\n{}\n--- theirs\n{}", ask.stringify(""), got.stringify(""), want.stringify(""))) }
        }
        wrong.sort_by_key(String::len);
        assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong[..wrong.len().min(8)].join("\n======\n"));
    }
}
