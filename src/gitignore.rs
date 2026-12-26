//! The block of `.gitignore` the tool keeps, and what the rest of the file
//! already covers (the gitignore chunk).

use crate::disk as fs;

use regex::Regex;

use crate::fs::{exists, read_text, said, R};
use crate::path::{dirname, is_absolute, relative, resolve, SEP};
use crate::ui::{self, pc};
use crate::{join, js};

const START: &str = "# skills:start";
const END: &str = "# skills:end";

#[derive(PartialEq, Clone, Copy)]
pub enum Status { Created, Updated, Unchanged, Skipped, Malformed, Unsafe }
pub struct Outcome { pub status: Status, pub added: Vec<String>, pub removed: Vec<String> }
fn nothing(status: Status) -> Outcome { Outcome { status, added: vec![], removed: vec![] } }

fn posix(p: &str) -> String { p.replace(SEP, "/") }
fn inside(rel: &str) -> bool { !rel.is_empty() && rel != "." && !rel.starts_with("..") && !is_absolute(rel) }
fn git_root(cwd: &str) -> Option<String> {
    let mut d = resolve(&[cwd]);
    loop {
        if exists(&join!(d, ".git")) { return Some(d) }
        let up = dirname(&d);
        if up == d { return None }
        d = up;
    }
}
fn split(content: &str) -> (Vec<String>, &'static str) {
    let eol = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let text = content.replace("\r\n", "\n");
    let mut l: Vec<String> = text.split('\n').map(String::from).collect();
    if text.ends_with('\n') { l.pop(); }
    (l, eol)
}
/// The tool's block: its first and last line and its entries. `Err`: it doesn't end.
struct Block { from: usize, to: usize, entries: Vec<String> }
fn block(lines: &[String]) -> Result<Option<Block>, ()> {
    let Some(from) = lines.iter().position(|l| js::trim(l) == START) else { return Ok(None) };
    let to = (from + 1..lines.len()).find(|i| js::trim(&lines[*i]) == END).ok_or(())?;
    Ok(Some(Block { from, to, entries: lines[from + 1..to].iter().map(|l| js::trim(l).to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect() }))
}
/// `updateManagedBlock`: None when there is nothing to write.
fn updated(old: Option<&str>, entries: &[String]) -> Option<String> {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| js::order(a, b));
    sorted.dedup();
    let ours: Vec<String> = std::iter::once(START.to_string()).chain(sorted.iter().cloned()).chain([END.to_string()]).collect();
    let Some(old) = old else { return (!sorted.is_empty()).then(|| ours.join("\n") + "\n") };
    let (lines, eol) = split(old);
    let text = |l: &[String]| l.join(eol) + eol;
    let blank = |l: &String| js::trim(l).is_empty();
    let trimmed = |l: &[String]| { let mut l = l.to_vec(); while l.last().is_some_and(blank) { l.pop(); } l };
    match block(&lines).ok()? {
        Some(b) => {
            let (before, mut after) = (lines[..b.from].to_vec(), lines[b.to + 1..].to_vec());
            if !sorted.is_empty() { return Some(text(&[before, ours, after].concat())) }
            match (before.iter().any(|l| !blank(l)), after.iter().any(|l| !blank(l))) {
                (false, false) => Some(String::new()),
                (true, false) => Some(text(&trimmed(&before))),
                (false, true) => { while after.first().is_some_and(blank) { after.remove(0); } Some(text(&after)) }
                (true, true) => { if before.last().is_some_and(blank) && blank(&after[0]) { after.remove(0); } Some(text(&[before, after].concat())) }
            }
        }
        None if sorted.is_empty() => Some(old.into()),
        None if lines.iter().any(|l| !blank(l)) => Some(text(&[trimmed(&lines), vec![String::new()], ours].concat())),
        None => Some(text(&ours)),
    }
}

/// A line of a `.gitignore`, read.
struct Rule { negated: bool, dir_only: bool, re: Regex }
fn escaped(c: char) -> String { regex::escape(&c.to_string()) }
/// `bracketToRegex`, from the `[`: the class and where it ends.
fn class(p: &[char], start: usize) -> Option<(String, usize)> {
    let negated = matches!(p.get(start + 1), Some('!' | '^'));
    let mut i = start + 1 + usize::from(negated);
    let mut body = String::new();
    let mut first = true;
    let one = |c: char| if c.is_ascii_punctuation() { format!("\\{c}") } else { c.to_string() };
    while first || p.get(i) != Some(&']') {
        first = false;
        if i >= p.len() { return None }
        if p[i] == '[' && p.get(i + 1) == Some(&':') {
            let close = (i + 2..p.len()).find(|k| p[*k] == ']')?;
            if close > i + 2 && p[close - 1] == ':' {
                let name: String = p[i + 2..close - 1].iter().collect();
                if !["alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "punct", "space", "upper", "xdigit"].contains(&name.as_str()) { return None }
                body.push_str(if name == "space" { r" \t\n\r" } else { "" });
                if name != "space" { body.push_str(&format!("[:{name}:]")) }
                i = close + 1;
                continue;
            }
        }
        if p[i] == '\\' { i += 1; if i >= p.len() { return None } }
        let low = p[i];
        i += 1;
        body.push_str(&one(low));
        if p.get(i) == Some(&'-') && p.get(i + 1).is_some_and(|c| *c != ']') {
            i += 1;
            if p[i] == '\\' { i += 1; if i >= p.len() { return None } }
            let high = p[i];
            i += 1;
            if low <= high { body.push('-'); body.push_str(&one(high)) }
        }
    }
    Some((format!("[[{}{body}]&&[^/]]", if negated { "^" } else { "" }), i + 1))
}
fn to_regex(p: &str) -> Option<String> {
    let c: Vec<char> = p.chars().collect();
    let rest_is = |i: usize, s: &str| c[i..].iter().collect::<String>() == s;
    let starts = |i: usize, s: &str| c[i..].iter().take(s.len()).collect::<String>() == s;
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let at_start = i == 0 || c[i - 1] == '/';
        if at_start && rest_is(i, "**") { out.push_str(".*"); i += 2 }
        else if at_start && starts(i, "**/") { out.push_str("(?:.+/)?"); i += 3 }
        else if rest_is(i, "/**") { out.push_str("/.+"); i += 3 }
        else if starts(i, "/**/") { out.push_str("(?:/|/.+/)"); i += 4 }
        else if c[i] == '\\' { i += 1; if i < c.len() { out.push_str(&escaped(c[i])); i += 1 } else { out.push_str(r"\\") } }
        else if c[i] == '*' { out.push_str("[^/]*"); i += 1 }
        else if c[i] == '?' { out.push_str("[^/]"); i += 1 }
        else if c[i] == '[' { let (r, end) = class(&c, i)?; out.push_str(&r); i = end }
        else { out.push_str(&escaped(c[i])); i += 1 }
    }
    Some(out)
}
/// `compileGitignoreRule`.
fn rule(line: &str) -> Option<Rule> {
    let mut l = line.strip_suffix('\r').unwrap_or(line);
    if l.is_empty() || l.starts_with('#') { return None }
    let bare = |s: &str| s.len().is_multiple_of(2) == s.trim_end_matches('\\').len().is_multiple_of(2);
    while let Some(s) = l.strip_suffix(' ') { if !bare(s) { break } l = s }
    let negated = l.starts_with('!');
    if negated { l = &l[1..] }
    let dir_only = l.strip_suffix('/').is_some_and(bare);
    if dir_only { l = &l[..l.len() - 1] }
    let anchored = l.contains('/');
    l = l.strip_prefix('/').unwrap_or(l);
    if l.is_empty() { return None }
    let body = to_regex(l)?;
    Some(Rule { negated, dir_only, re: Regex::new(&if anchored { format!("^{body}$") } else { format!("(?:^|/){body}$") }).ok()? })
}

#[derive(PartialEq, Clone, Copy)]
enum Seen { No, Ignored, Negated }
/// `UserGitignoreChecker`: what the project's own rules say of a path.
struct Rules { top: String, cwd: String, /** The project's file without the tool's block. */ own: Option<String> }
impl Rules {
    fn of(&self, dir: &str) -> Vec<Rule> {
        let text = if dir == self.cwd { self.own.clone() } else { regular(&join!(dir, ".gitignore")).ok().flatten() };
        text.map(|t| t.split('\n').filter_map(rule).collect()).unwrap_or_default()
    }
    fn at(&self, target: &str, is_dir: bool, up_to: &str) -> Seen {
        let rel = posix(&relative(&self.top, up_to));
        let mut dirs = vec![self.top.clone()];
        if inside(&rel) { let mut d = self.top.clone(); for s in rel.split('/') { d = join!(d, s); dirs.push(d.clone()) } }
        let mut seen = Seen::No;
        for d in dirs {
            let rel = posix(&relative(&d, target));
            if rel.is_empty() || rel.starts_with("..") { continue }
            for r in self.of(&d) { if (!r.dir_only || is_dir) && r.re.is_match(&rel) { seen = if r.negated { Seen::Negated } else { Seen::Ignored } } }
        }
        seen
    }
    fn path(&self, rel: &str, is_dir: bool) -> Seen {
        let target = resolve(&[&self.cwd, rel]);
        let from_top = posix(&relative(&self.top, &target));
        if from_top.is_empty() || from_top.starts_with("..") { return Seen::No }
        let parts: Vec<&str> = from_top.split('/').collect();
        let mut d = self.top.clone();
        for s in &parts[..parts.len() - 1] { let parent = d.clone(); d = join!(d, s); if self.at(&d, true, &parent) == Seen::Ignored { return Seen::Ignored } }
        self.at(&target, is_dir, &dirname(&target))
    }
    /// `isCoveredByUserRules`: ignored, or let back in on purpose.
    fn covers(&self, rel: &str, is_dir: bool) -> bool {
        match self.path(rel, is_dir) {
            Seen::Ignored => true,
            Seen::No => false,
            Seen::Negated => rel.rsplit_once('/').is_some_and(|(parent, _)| self.path(&format!("{parent}/x7f3a9c2e"), is_dir) == Seen::Ignored),
        }
    }
}

/// A path to ignore, from the project, and whether it is a folder.
pub type Path = (String, bool);
/// `addCandidate`: a path named twice is a folder when both say so.
pub fn candidate(list: &mut Vec<Path>, rel: String, is_dir: bool) { match list.iter_mut().find(|(r, _)| *r == rel) { Some(c) => c.1 = c.1 && is_dir, None => list.push((rel, is_dir)) } }

/// `hasSymlinkParentDir`.
pub fn behind_link(dest: &str, cwd: &str) -> bool {
    let rel = relative(cwd, &dirname(dest));
    if !inside(&rel) { return false }
    let mut d = resolve(&[cwd]);
    rel.split(SEP).any(|s| { d = join!(d, s); fs::symlink_metadata(&d).is_ok_and(|m| m.is_symlink()) })
}
/// `collectInstalledPathsForGitignore`.
pub fn collect(cwd: &str, paths: &[String]) -> Vec<Path> {
    let mut out = Vec::new();
    for p in paths {
        let rel = relative(cwd, p);
        if let Ok(m) = fs::symlink_metadata(p) && inside(&rel) && !behind_link(p, cwd) { candidate(&mut out, posix(&rel), m.is_dir()) }
    }
    out
}

/// `readRegularFileIfExists`: the text of a file that is there and is no link.
fn regular(path: &str) -> R<Option<String>> {
    match fs::symlink_metadata(path) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None), Ok(m) if !m.is_file() => return Ok(None), _ => {} }
    match read_text(path) { Ok(t) => Ok(Some(t)), Err(e) if e.is("ENOENT") => Ok(None), Err(e) => Err(e) }
}

pub struct Change<'a> {
    pub cwd: &'a str,
    pub paths: &'a [Path],
    /// What to do with an entry already there that isn't in `paths`: None drops it, else whether it is a folder.
    pub keep: &'a dyn Fn(&str, Option<&fs::Metadata>) -> Option<bool>,
    pub dry: bool,
    /// Leaves a project alone that has neither git nor the file.
    pub only_git: bool,
}
/// `reconcileManagedGitignore`.
pub fn reconcile(c: &Change) -> R<Outcome> {
    let file = join!(c.cwd, ".gitignore");
    let root = git_root(c.cwd);
    if fs::symlink_metadata(&file).is_ok_and(|m| !m.is_file()) { return Ok(nothing(Status::Unsafe)) }
    let old = regular(&file)?;
    if c.only_git && root.is_none() && old.is_none() { return Ok(nothing(Status::Skipped)) }
    let Ok(found) = old.as_ref().map_or(Ok(None), |t| block(&split(t).0)) else { return Ok(nothing(Status::Malformed)) };
    let before = found.map(|b| b.entries).unwrap_or_default();
    let clean = |s: &str| js::trim(s).trim_matches('/').to_string();
    let mut all: Vec<Path> = Vec::new();
    for (rel, is_dir) in c.paths { let r = clean(rel); if !r.is_empty() { candidate(&mut all, r, *is_dir) } }
    for e in &before {
        let r = clean(e);
        if r.is_empty() || all.iter().any(|(x, _)| *x == r) { continue }
        if let Some(is_dir) = (c.keep)(&r, fs::symlink_metadata(resolve(&[c.cwd, &r])).ok().as_ref()) { all.push((r, is_dir)) }
    }
    let cwd = resolve(&[c.cwd]);
    let own = old.as_ref().map(|t| { let (l, eol) = split(t); match block(&l) { Ok(Some(b)) => [&l[..b.from], &l[b.to + 1..]].concat().join(eol), _ => t.clone() } });
    let rules = Rules { top: root.unwrap_or_else(|| cwd.clone()), cwd, own };
    let mut want: Vec<String> = all.iter().filter(|(r, d)| !rules.covers(r, *d)).map(|(r, _)| format!("/{r}")).collect();
    want.sort_by(|a, b| js::order(a, b));
    let Some(next) = updated(old.as_deref(), &want).filter(|n| Some(n) != old.as_ref()) else { return Ok(nothing(Status::Unchanged)) };
    if !c.dry { fs::write(&file, &next).map_err(|e| said(&e, "open", &file))? }
    Ok(Outcome { status: if old.is_none() { Status::Created } else { Status::Updated }, added: want.iter().filter(|e| !before.contains(e)).cloned().collect(), removed: before.into_iter().filter(|e| !want.contains(e)).collect() })
}

/// `logGitignoreResult`.
pub fn say(o: &Outcome, dry: bool) {
    let name = pc::cyan(".gitignore");
    let verb = match (o.status, dry) {
        (Status::Malformed, _) => return ui::warning(format!("Skipped updating {name}: found {START} without matching {END}")),
        (Status::Unsafe, _) => return ui::warning(format!("Skipped updating {name}: target is a symlink or not a regular file")),
        (Status::Created, false) => "Created", (Status::Created, true) => "Would create",
        (Status::Updated, false) => "Updated", (Status::Updated, true) => "Would update",
        _ => return,
    };
    let parts: Vec<String> = [("+", o.added.len()), ("-", o.removed.len())].iter().filter(|(_, n)| *n > 0).map(|(s, n)| format!("{s}{n}")).collect();
    ui::info(format!("{verb} {name}{}", if parts.is_empty() { String::new() } else { format!(" {}", pc::dim(format!("({})", parts.join(", ")))) }));
}
/// `applyAddGitignore`: what an install wrote, added to the block.
pub fn add(cwd: &str, written: &[String]) {
    let paths = collect(cwd, written);
    if paths.is_empty() { return }
    match reconcile(&Change { cwd, paths: &paths, keep: &|_, m| Some(m.is_some_and(fs::Metadata::is_dir)), dry: false, only_git: false }) {
        Ok(o) => say(&o, false),
        Err(e) => ui::warning(format!("Could not update .gitignore: {}", e.msg)),
    }
}
