//! YAML text as the `yaml` package writes it with its default settings: what
//! `--rename` puts in a SKILL.md, and Eve's cut-down frontmatter. Widths are
//! counted in UTF-16 units, as JavaScript counts them.

use crate::json::{number, Json};
use crate::yaml_doc::{Doc, Format, Kind, Node, Style};

const WIDTH: usize = 80;
const MIN_CONTENT: usize = 20;

/// `flow`: inside `{}` or `[]`. `bare`: every value here is left out. `force`: indent a block at the top.
/// `flat`: all on one line (`blockQuote: false, lineWidth: 0`).
#[derive(Clone, Default)]
struct Ctx { indent: String, key: bool, at_start: Option<usize>, flow: bool, bare: bool, force: bool, flat: bool }
impl Ctx { fn fold(&self, s: &str, indent: &str, mode: Fold) -> String { if self.flat { s.into() } else { fold(s, indent, mode, self.at_start).0 } } }
/// Text, whether its comment is in it, and whether it ends in line breaks that are kept.
#[derive(Default)]
struct Out { text: String, commented: bool, kept: bool }
impl From<String> for Out { fn from(text: String) -> Self { Out { text, ..Out::default() } } }

/// `stringify(value)`.
pub fn stringify(v: &Json) -> String { Writer::default().node(&Node::of(v), &mut Ctx::default()).text + "\n" }
/// A string on one line.
pub fn one_line(s: &str) -> String { Writer::default().node(&Node::of(&s.into()), &mut Ctx { flat: true, ..Ctx::default() }).text }
/// A map or list that is a key, as the text JavaScript makes of it.
pub fn key(n: &Node) -> String {
    let bare = Node { anchor: None, tag: None, ..n.clone() };
    Writer { tags: vec![("!!".into(), CORE.into())], ..Writer::default() }.node(&bare, &mut Ctx { flow: true, ..Ctx::default() }).text
}

/// `Document.toString`.
pub fn document(doc: &Doc) -> Result<String, String> {
    let mut w = Writer { tags: doc.tags.clone(), ..Writer::default() };
    let mut lines: Vec<String> = vec![];
    if let Some(v) = &doc.version { lines.push(format!("%YAML {v}")) }
    let mut used = vec![];
    if let Some(n) = &doc.contents { tags_of(n, &mut used) }
    for (h, p) in &doc.tags { if (h != "!!" || p != CORE) && used.iter().any(|t| t.starts_with(p)) { lines.push(format!("%TAG {h} {p}")) } }
    if !lines.is_empty() { lines = vec![lines.join("\n")] }
    let directives = !lines.is_empty() || doc.start;
    if directives { lines.push("---".into()) }
    if !doc.before.is_empty() { if lines.len() != 1 { lines.insert(0, String::new()) } lines.insert(0, indented(&hashed(&doc.before), "")) }
    let (mut kept, mut inline) = (false, false);
    match &doc.contents {
        None => lines.push("null".into()),
        Some(n) => {
            if n.space && directives { lines.push(String::new()) }
            if !n.before.is_empty() { lines.push(indented(&hashed(&n.before), "")) }
            let mut o = w.node(n, &mut Ctx { force: !doc.comment.is_empty(), ..Ctx::default() });
            inline = !n.comment.is_empty() && !o.commented;
            if inline { let c = line_comment(&o.text, "", &hashed(&n.comment)); o.text.push_str(&c) }
            kept = n.comment.is_empty() && o.kept;
            if o.text.starts_with(['|', '>']) && lines.last().is_some_and(|l| l == "---") { lines.pop(); lines.push(format!("--- {}", o.text)) } else { lines.push(o.text) }
        }
    }
    let after = hashed(if kept { doc.comment.trim_start_matches('\n') } else { &doc.comment });
    if doc.end {
        let c = hashed(&doc.comment);
        if c.is_empty() { lines.push("...".into()) } else if c.contains('\n') { lines.push("...".into()); lines.push(indented(&c, "")) } else { lines.push(format!("... {c}")) }
    } else if !after.is_empty() {
        if (!kept || inline) && lines.last().is_some_and(|l| !l.is_empty()) { lines.push(String::new()) }
        lines.push(indented(&after, ""));
    }
    match w.wrong { Some(e) => Err(e), None => Ok(lines.join("\n") + "\n") }
}
fn tags_of<'a>(n: &'a Node, out: &mut Vec<&'a str>) {
    out.extend(n.tag.as_deref());
    match &n.kind { Kind::Map { items, .. } => for (k, v) in items { tags_of(k, out); if let Some(v) = v { tags_of(v, out) } }, Kind::Seq { items, .. } => for x in items { tags_of(x, out) }, _ => {} }
}

const CORE: &str = "tag:yaml.org,2002:";
/// `stringifyComment`.
fn hashed(c: &str) -> String { re!(r"[^\n\r\u{2028}\u{2029}]+").replace_all(c, |l: &regex::Captures| if &l[0] == " " { "#".into() } else { format!("#{}", &l[0]) }).into_owned() }
fn indented(c: &str, indent: &str) -> String {
    if !c.is_empty() && c.chars().all(|c| c == '\n') { return c[1..].into() }
    re!(r"[^\n\r\u{2028}\u{2029}]+").replace_all(c, |l: &regex::Captures| if l[0].trim_matches(' ').is_empty() { l[0].to_string() } else { format!("{indent}{}", &l[0]) }).into_owned()
}
fn line_comment(s: &str, indent: &str, c: &str) -> String { if s.ends_with('\n') { indented(c, indent) } else if c.contains('\n') { format!("\n{}", indented(c, indent)) } else { format!("{}{c}", if s.ends_with(' ') { "" } else { " " }) } }
fn before(lines: &mut Vec<String>, n: &Node, indent: &str, kept: bool) {
    if !kept && n.space { lines.push(String::new()) }
    let c = if kept { n.before.trim_start_matches('\n') } else { &n.before };
    if !c.is_empty() { lines.push(crate::js::trim_start(&indented(&hashed(c), indent)).into()) }
}

#[derive(Default)]
struct Writer { anchors: Vec<String>, tags: Vec<(String, String)>, wrong: Option<String> }
impl Writer {
    /// `stringify`.
    fn node(&mut self, n: &Node, ctx: &mut Ctx) -> Out {
        if let Kind::Alias(name) = &n.kind {
            if !self.anchors.contains(name) { self.wrong.get_or_insert(format!("Unresolved alias (the anchor must be set before the alias): {name}")); }
            return format!("*{name}{}", if ctx.key { " " } else { "" }).into();
        }
        let mut props: Vec<String> = vec![];
        if let Some(a) = &n.anchor { self.anchors.push(a.clone()); props.push(format!("&{a}")) }
        if let Some(t) = &n.tag {
            let short = self.tags.iter().find_map(|(h, p)| Some(format!("{h}{}", crate::re!(r"[!,\[\]{}]").replace_all(t.strip_prefix(p.as_str())?, |c: &regex::Captures| format!("%{:02X}", c[0].as_bytes()[0])))));
            props.push(short.unwrap_or_else(|| if t.starts_with('!') { t.clone() } else { format!("!<{t}>") }));
        }
        let props = props.join(" ");
        if !props.is_empty() { ctx.at_start = Some(ctx.at_start.unwrap_or(0) + len(&props) + 1) }
        let mut o = match &n.kind {
            Kind::Scalar { value, source, style, format, decimals } => text_of(value, source.as_deref(), *style, *format, *decimals, &n.comment, n.tag.as_deref(), ctx),
            Kind::Map { items, flow } => { let mut c = ctx.clone(); c.bare = c.bare || items.iter().all(|(_, v)| v.is_none()); if c.flow || *flow { self.flow(items.len(), |i| (Some(&items[i].0), items[i].1.as_ref()), ['{', '}'], &c, "") } else { self.block(n, items.len(), |i| (Some(&items[i].0), items[i].1.as_ref()), "", &c) } }
            Kind::Seq { items, flow } => if ctx.flow || *flow { self.flow(items.len(), |i| (None, Some(&items[i])), ['[', ']'], ctx, "  ") } else { self.block(n, items.len(), |i| (None, Some(&items[i])), "- ", ctx) },
            Kind::Alias(_) => unreachable!("done above"),
        };
        if !props.is_empty() { o.text = if n.is_scalar() || o.text.starts_with(['{', '[']) { format!("{props} {}", o.text) } else { format!("{props}\n{}{}", ctx.indent, o.text) } }
        o
    }
    /// `stringifyBlockCollection`. `at` gives an item's key, if it is a pair, and its value.
    fn block<'a>(&mut self, n: &Node, count: usize, at: impl Fn(usize) -> (Option<&'a Node>, Option<&'a Node>), dash: &str, ctx: &Ctx) -> Out {
        let inner = format!("{}{}", ctx.indent, if dash.is_empty() { "" } else { "  " });
        let mut ic = Ctx { indent: inner.clone(), ..ctx.clone() };
        let (mut kept, mut lines) = (false, vec![]);
        for i in 0..count {
            let (key, value) = at(i);
            let lead = key.or(value).expect("an item is something");
            before(&mut lines, lead, &ctx.indent, kept);
            let mut o = match key { Some(k) => self.pair(k, value, &ic), None => self.node(lead, &mut ic) };
            kept = o.kept;
            if key.is_none() && !lead.comment.is_empty() && !o.commented { let c = line_comment(&o.text, &inner, &hashed(&lead.comment)); o.text.push_str(&c); kept = false }
            lines.push(format!("{dash}{}", o.text));
        }
        let mut s = String::new();
        if lines.is_empty() { s = if dash.is_empty() { "{}" } else { "[]" }.into() }
        for (i, l) in lines.iter().enumerate() { if i > 0 { s.push('\n'); if !l.is_empty() { s.push_str(&ctx.indent) } } s.push_str(l) }
        if n.comment.is_empty() { return Out { text: s, commented: false, kept } }
        s.push('\n');
        s.push_str(&indented(&hashed(&n.comment), &ctx.indent));
        Out { text: s, commented: true, kept: false }
    }
    /// `stringifyFlowCollection`.
    fn flow<'a>(&mut self, count: usize, at: impl Fn(usize) -> (Option<&'a Node>, Option<&'a Node>), ends: [char; 2], ctx: &Ctx, more: &str) -> Out {
        let inner = format!("{}{more}  ", ctx.indent);
        let mut ic = Ctx { indent: inner.clone(), flow: true, ..ctx.clone() };
        let (mut split, mut lines) = (false, vec![]);
        let mut seen = 0;
        for i in 0..count {
            let (key, value) = at(i);
            before(&mut lines, key.or(value).expect("an item is something"), &ctx.indent, false);
            let mut comment = value.map_or("", |v| v.comment.as_str());
            if let Some(k) = key { split |= !k.comment.is_empty() || value.is_some_and(|v| !v.before.is_empty()); if value.is_none() { comment = &k.comment } }
            split |= !comment.is_empty();
            let mut o = match (key, value) { (Some(k), v) => self.pair(k, v, &ic), (None, v) => self.node(v.expect("a value"), &mut ic) };
            if o.commented { comment = "" }
            split |= lines.len() > seen || o.text.contains('\n');
            if i + 1 < count { o.text.push(',') }
            if !comment.is_empty() { let c = line_comment(&o.text, &inner, &hashed(comment)); o.text.push_str(&c) }
            lines.push(o.text);
            seen = lines.len();
        }
        let [open, close] = ends;
        if lines.is_empty() { return format!("{open}{close}").into() }
        if split || lines.iter().map(|l| len(l) + 2).sum::<usize>() + 2 > WIDTH {
            let body: String = lines.iter().map(|l| if l.is_empty() { "\n".into() } else { format!("\n  {}{l}", ctx.indent) }).collect();
            return format!("{open}{body}\n{}{close}", ctx.indent).into();
        }
        format!("{open} {} {close}", lines.join(" ")).into()
    }
    /// `stringifyPair`.
    fn pair(&mut self, k: &Node, v: Option<&Node>, outer: &Ctx) -> Out {
        let block_key = matches!(&k.kind, Kind::Scalar { style: Style::Folded | Style::Literal, .. });
        let mut explicit = (!k.comment.is_empty() && v.is_none() && !outer.flow) || !k.is_scalar() || block_key;
        let mut ctx = Ctx { bare: false, key: !explicit && !outer.bare, indent: format!("{}  ", outer.indent), ..outer.clone() };
        let mut o = self.node(k, &mut ctx);
        if !explicit && !ctx.flow && len(&o.text) > 1024 { explicit = true }
        let said = o.commented;
        if ctx.flow {
            if outer.bare || v.is_none() { let text = if o.text.is_empty() { "?".into() } else if explicit { format!("? {}", o.text) } else { o.text }; return Out { text, commented: said, kept: false } }
        } else if outer.bare || (v.is_none() && explicit) {
            let mut text = format!("? {}", o.text);
            let own = !k.comment.is_empty() && !said;
            if own { let c = line_comment(&text, &ctx.indent, &hashed(&k.comment)); text.push_str(&c) }
            return Out { text, commented: false, kept: !own && o.kept };
        }
        let own = !k.comment.is_empty() && !said;
        let note = |s: &mut String, c: &str, indent: &str| { let c = line_comment(s, indent, &hashed(c)); s.push_str(&c) };
        if explicit { if own { note(&mut o.text, &k.comment, &ctx.indent) } o.text = format!("? {}\n{}:", o.text, outer.indent) }
        else { o.text.push(':'); if own { note(&mut o.text, &k.comment, &ctx.indent) } }
        let mut s = o.text;
        ctx.key = false;
        let null = Node::of(&Json::Null);
        let value = v.unwrap_or(&null);
        if !explicit && !own && value.is_scalar() && v.is_some() { ctx.at_start = Some(len(&s) + 1) }
        let vo = self.node(value, &mut ctx);
        let gap = if own || value.space || !value.before.is_empty() {
            let mut g = String::from(if value.space { "\n" } else { "" });
            if !value.before.is_empty() { g.push('\n'); g.push_str(&indented(&hashed(&value.before), &ctx.indent)) }
            if vo.text.is_empty() && !ctx.flow { if g == "\n" && !value.comment.is_empty() { g.push('\n') } } else { g.push('\n'); g.push_str(&ctx.indent) }
            g
        } else if !explicit && value.is_collection() {
            let flow = ctx.flow || value.len() == 0 || matches!(value.kind, Kind::Map { flow: true, .. } | Kind::Seq { flow: true, .. });
            let nl = vo.text.find('\n');
            // Tags and anchors on a line of their own stay by the key.
            let props = nl.is_some_and(|nl| vo.text.starts_with(['&', '!']) && {
                let mut sp = vo.text.find(' ');
                if let Some(a) = sp.filter(|a| vo.text.starts_with('&') && *a < nl && vo.text[a + 1..].starts_with('!')) { sp = vo.text[a + 1..].find(' ').map(|i| i + a + 1) }
                sp.is_none_or(|sp| nl < sp)
            });
            if (nl.is_some() || !flow) && !props { format!("\n{}", ctx.indent) } else { " ".into() }
        } else if vo.text.is_empty() || vo.text.starts_with('\n') { String::new() } else { " ".into() };
        s.push_str(&gap);
        s.push_str(&vo.text);
        if ctx.flow { return Out { text: s, commented: vo.commented, kept: false } }
        if !value.comment.is_empty() && !vo.commented { note(&mut s, &value.comment, &ctx.indent); return s.into() }
        Out { text: s, commented: false, kept: vo.kept }
    }
}

/// A scalar as its tag writes it.
#[allow(clippy::too_many_arguments)]
fn text_of(v: &Json, source: Option<&str>, style: Style, format: Format, decimals: usize, comment: &str, tag: Option<&str>, ctx: &Ctx) -> Out {
    match v {
        Json::Null => source.filter(|s| matches!(*s, "" | "~" | "null" | "Null" | "NULL")).unwrap_or("null").to_string().into(),
        Json::Bool(b) => source.filter(|s| matches!((*s, b), ("true" | "True" | "TRUE", true) | ("false" | "False" | "FALSE", false))).map_or_else(|| b.to_string(), String::from).into(),
        Json::Num(n) if n.is_nan() => ".nan".to_string().into(),
        Json::Num(n) if n.is_infinite() => if *n < 0.0 { "-.inf" } else { ".inf" }.to_string().into(),
        Json::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n < 1e21 && matches!(format, Format::Oct | Format::Hex) => { let i = *n as u128; if format == Format::Oct { format!("0o{i:o}") } else { format!("0x{i:x}") }.into() }
        Json::Num(n) if format == Format::Exp => { let s = format!("{n:e}"); if s.contains("e-") { s } else { s.replace('e', "e+") }.into() }
        Json::Num(n) => {
            let mut s = if *n == 0.0 && n.is_sign_negative() { "-0".into() } else { number(*n) };
            if decimals > 0 && format == Format::None && tag.is_none_or(|t| t == "tag:yaml.org,2002:float") && !s.contains('e') {
                let dot = s.find('.').unwrap_or_else(|| { s.push('.'); s.len() - 1 });
                while s.len() - dot - 1 < decimals { s.push('0') }
            }
            s.into()
        }
        Json::Str(s) => scalar(s, style, comment, ctx),
        // A node holds these as items.
        Json::Arr(_) | Json::Obj(_) => String::new().into(),
    }
}

fn units(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
fn text(u: &[u16]) -> String { String::from_utf16_lossy(u) }
fn len(s: &str) -> usize { s.encode_utf16().count() }

/// Text that would start a new document.
fn marks_document(s: &str) -> bool { re!(r"(?m)^(?:%|---|\.\.\.)").is_match(s) }

/// `stringifyString`.
fn scalar(s: &str, style: Style, comment: &str, ctx: &Ctx) -> Out {
    if style == Style::Double || re!(r"[\x00-\x08\x0b-\x1f\x7f-\u{9f}]").is_match(s) { return double(s, ctx).into() }
    let block = |force: bool| block(s, &if force { Ctx { force: true, ..ctx.clone() } } else { ctx.clone() }, style, comment);
    match style {
        Style::Folded | Style::Literal => return if ctx.key || ctx.flow { quoted(s, ctx).into() } else { block(false) },
        Style::Single => return single(s, ctx).into(),
        _ => {}
    }
    if (ctx.key && s.contains('\n')) || (ctx.flow && s.contains(['[', ']', '{', '}', ','])) { return quoted(s, ctx).into() }
    if re!(r#"^[\n\t ,\[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$"#).is_match(s) {
        return if ctx.key || ctx.flow || !s.contains('\n') { quoted(s, ctx).into() } else { block(false) };
    }
    if !ctx.key && !ctx.flow && style != Style::Plain && s.contains('\n') { return block(false) }
    if marks_document(s) {
        if ctx.indent.is_empty() { return block(true) }
        if ctx.key && ctx.indent == "  " { return quoted(s, ctx).into() }
    }
    let text = spread(s, &ctx.indent);
    if s.is_empty() || re!(r"^(?:~|[Nn]ull|NULL|[Tt]rue|TRUE|[Ff]alse|FALSE|0o[0-7]+|[-+]?[0-9]+|0x[0-9a-fA-F]+|[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN|[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)[eE][-+]?[0-9]+|[-+]?(?:\.[0-9]+|[0-9]+\.[0-9]*))$").is_match(&text) { return quoted(s, ctx).into() }
    if ctx.key { text } else { ctx.fold(&text, &ctx.indent, Fold::Flow) }.into()
}
/// Each run of line breaks with one more, and the indent.
fn spread(s: &str, indent: &str) -> String { re!(r"\n+").replace_all(s, |c: &regex::Captures| format!("{}\n{indent}", &c[0])).into_owned() }
fn quoted(s: &str, ctx: &Ctx) -> String { if s.contains('"') && !s.contains('\'') { single(s, ctx) } else { double(s, ctx) } }
/// The indent quoted text gets when it is at the top.
fn quoted_indent<'a>(s: &str, ctx: &'a Ctx) -> &'a str { if ctx.indent.is_empty() && marks_document(s) { "  " } else { &ctx.indent } }
fn single(s: &str, ctx: &Ctx) -> String {
    if (ctx.key && s.contains('\n')) || re!(r"[ \t]\n|\n[ \t]").is_match(s) { return double(s, ctx) }
    let indent = quoted_indent(s, ctx);
    let inner = spread(&s.replace('\'', "''"), indent);
    let r = format!("'{inner}'");
    if ctx.key { r } else { ctx.fold(&r, indent, Fold::Flow) }
}
fn double(s: &str, ctx: &Ctx) -> String {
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
    if ctx.key { out } else { ctx.fold(&out, indent, Fold::Quoted) }
}

fn over_limit(s: &str, indent: usize) -> bool { let limit = WIDTH - indent.min(WIDTH); len(s) > limit && s.split('\n').any(|l| len(l) > limit) }

/// `blockString`.
fn block(s: &str, ctx: &Ctx, style: Style, comment: &str) -> Out {
    if ctx.flat || re!(r"\n[\t ]+$").is_match(s) { return quoted(s, ctx).into() }
    let indent = if ctx.indent.is_empty() && (ctx.force || marks_document(s)) { "  " } else { &ctx.indent };
    let literal = style != Style::Folded && (style == Style::Literal || !over_limit(s, indent.len()));
    if s.is_empty() { return if literal { "|\n" } else { ">\n" }.to_string().into() }
    let more = |t: &str| re!(r"\n+").replace_all(t, |c: &regex::Captures| format!("{}{indent}", &c[0])).into_owned();
    let mut value = s.trim_end_matches(['\n', '\t', ' ']);
    let end = &s[value.len()..];
    let chomp = match end.find('\n') { None => "-", Some(n) if value.is_empty() || n != end.len() - 1 => "+", _ => "" };
    let mut tail = end.strip_suffix('\n').unwrap_or(end).to_string();
    if !tail.is_empty() {
        // Every run of line breaks but one at the very end.
        let body = tail.trim_end_matches('\n').len();
        tail = format!("{}{}", more(&tail[..body]), &tail[body..]);
    }
    let lead = value.len() - value.trim_start_matches([' ', '\n']).len();
    let spaced = value[..lead].contains(' ');
    let cut = value[..lead].rfind('\n').map_or(0, |n| n + 1);
    let cut = if cut == 0 && lead > 0 && !value[..lead].contains('\n') { 0 } else { cut };
    let start = more(&value[..cut]);
    value = &value[cut..];
    let mut header = format!("{}{chomp}", if spaced { if indent.is_empty() { "1" } else { "2" } } else { "" });
    if !comment.is_empty() { header.push_str(&format!(" {}", hashed(&re!(r" ?[\r\n]+").replace_all(comment, " ")))) }
    let out = |text: String| Out { text, commented: !comment.is_empty(), kept: chomp == "+" };
    if !literal {
        let folded = more(&unfold_indented(&re!(r"\n+").replace_all(value, |c: &regex::Captures| format!("\n{}", &c[0]))));
        let (body, overflow) = fold(&format!("{start}{folded}{tail}"), indent, Fold::Block, Some(indent.len()));
        if !overflow || style == Style::Folded { return out(format!(">{header}\n{indent}{body}")) }
    }
    out(format!("|{header}\n{indent}{start}{}{tail}", more(value)))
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
