//! `update --prune`: whether a skill that is gone upstream may be removed
//! here. Only a copy proved to be exactly what was installed is.

use crate::disk as fs;

use crate::cx::Cx;
use crate::discover::entries;
use crate::fs::{real, R};
use crate::installed::{dirs, subagent_dirs};
use crate::json::Json;
use crate::lineage::{self, text};
use crate::path::{dirname, is_absolute, SEP};
use crate::place::{canonical, excluded, folder_name, Target};
use crate::{git, join, locks, source};

fn within(root: &str, p: &str) -> bool { p == root || p.starts_with(&format!("{root}{SEP}")) }
/// `tryLstat`: `Err` when it can't be told.
fn look(p: &str) -> Result<Option<fs::Metadata>, ()> { match fs::symlink_metadata(p) { Ok(m) => Ok(Some(m)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(_) => Err(()) } }
#[cfg(unix)]
fn mode(m: &fs::Metadata) -> u32 { std::os::unix::fs::MetadataExt::mode(m) & 0o7777 }
#[cfg(not(unix))]
fn mode(m: &fs::Metadata) -> u32 { m.permissions().readonly().into() }

/// `matchesInstalledCopy`.
fn same(from: &str, here: &str) -> Option<bool> {
    let meta = |p: &str| fs::symlink_metadata(p).ok();
    if mode(&meta(from)?) != mode(&meta(here)?) { return Some(false) }
    let theirs: Vec<_> = entries(from)?.into_iter().filter(|e| !excluded(&e.name, e.is_dir)).collect();
    let ours = entries(here)?;
    if theirs.len() != ours.len() { return Some(false) }
    for e in theirs {
        let Some(o) = ours.iter().find(|o| o.name == e.name) else { return Some(false) };
        let (a, b) = (join!(from, e.name), join!(here, e.name));
        let ok = if e.is_dir && o.is_dir { same(&a, &b)? } else { e.is_file && o.is_file && mode(&meta(&a)?) == mode(&meta(&b)?) && fs::read(&a).ok()? == fs::read(&b).ok()? };
        if !ok { return Some(false) }
    }
    Some(true)
}
/// `upstreamPathIsMissing`.
fn gone(cx: &Cx, checkout: &str, path: &str) -> bool {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    if is_absolute(path) || parts.iter().any(|p| *p == "." || *p == "..") { return false }
    let mut at = checkout.to_string();
    for p in &parts {
        at = join!(at, p);
        match look(&at) { Ok(None) => return git::path_missing(checkout, &parts.join("/"), &cx.env), Ok(Some(m)) if !m.is_symlink() => {} _ => return false }
    }
    false
}
struct Seen { meta: fs::Metadata, path: String, target: Option<String> }
/// `inspectInstallPath`.
fn inspect(p: &str, folder: &str) -> R<Result<Option<Seen>, ()>> {
    let Ok(m) = look(p) else { return Ok(Err(())) };
    let Some(meta) = m else { return Ok(Ok(None)) };
    let parent = real(&dirname(p)).ok_or("the parent folder went")?;
    Ok(Ok(Some(Seen { meta, path: join!(parent, folder), target: real(p) })))
}

const FIELDS: [&str; 8] = ["source", "sourceUrl", "sourceType", "ref", "skillPath", "skillName", "computedHash", "commit"];
/// `pruneSkipReason`: why the skill stays; None when it may go.
pub fn kept_because(cx: &Cx, name: &str, global: bool, entry: Option<&Json>, checkout: Option<&str>) -> Option<&'static str> {
    if global { return Some("the global lock does not contain a portable installed-content hash") }
    let Some(checkout) = checkout else { return Some("this source has no Git checkout to verify") };
    if name == "*" { return Some("the installed name is reserved by the remove command") }
    let Some(e) = entry.filter(|e| text(e, "computedHash").is_some()) else { return Some("no trusted installed-content hash is available") };
    if matches!(text(e, "sourceType"), Some("local" | "node_modules")) { return Some("the skill comes from a local source") }
    let (Some(path), Some(commit)) = (text(e, "skillPath").filter(|_| text(e, "source").is_some()), text(e, "commit").filter(|c| crate::pat::sha(c))) else { return Some("the original source, path, or commit is unavailable") };
    if text(e, "skillName").is_some_and(|n| n != name) { return Some("the installed skill was renamed") }
    let Some(url) = lineage::clone_url(e).filter(|_| gone(cx, checkout, path)) else { return Some("the current source path cannot be verified as deleted") };
    let from = crate::parse::Source { git_ref: Some(commit.into()), ..lineage::repo(e, &url) };
    let Ok(first) = source::checkout(&cx.f, &from, cx.submodules, &cx.env).map(source::Checkout::with_submodules) else { return Some("the original installed commit cannot be retrieved") };
    if first.commit != Some(commit.to_lowercase()) { return Some("the original installed commit cannot be verified") }
    verify(cx, name, e, path, &first.root).unwrap_or(Some("the installed or original contents cannot be inspected"))
}
fn verify(cx: &Cx, name: &str, e: &Json, path: &str, first: &str) -> R<Option<&'static str>> {
    let reference = join!(first, dirname(path));
    let (root, at) = (real(first).ok_or("gone")?, real(&reference).ok_or("gone")?);
    if !(within(&root, &at) && fs::symlink_metadata(&reference).is_ok_and(|m| m.is_dir()) && Some(locks::folder_hash(&reference, Some(&root))?.as_str()) == text(e, "computedHash")) { return Ok(Some("the original installed contents cannot be verified")) }
    let cwd = real(&cx.cwd).ok_or("gone")?;
    let lock = locks::read_local(&cwd)?;
    let now = locks::skills(&lock);
    let folder = folder_name(name);
    if now.get(name).is_none_or(|n| FIELDS.iter().any(|f| n.get(f) != e.get(f))) { return Ok(Some("the lock entry changed during update")) }
    if now.keys().any(|k| k != name && folder_name(k) == folder) { return Ok(Some("another lock entry uses the same install name")) }
    let own = canonical(cx, false, name)?;
    let (mut project, mut global) = (vec![own.clone()], vec![canonical(cx, true, name)?]);
    let globals = dirs(cx, true);
    for (a, d) in dirs(cx, false) {
        project.push(Target::from(a).path(cx, false, name)?);
        project.push(join!(d, folder));
        if let Some((_, g)) = globals.iter().find(|(x, _)| *x == a) { global.push(Target::from(a).path(cx, true, name)?); global.push(join!(g, folder)) }
    }
    project.extend(subagent_dirs(cx).iter().map(|d| join!(d, folder)));
    crate::js::unique(&mut project);
    crate::js::unique(&mut global);
    let (mut paths, mut targets) = (Vec::new(), Vec::new());
    for g in global {
        let Ok(seen) = inspect(&g, &folder)? else { return Ok(Some("a global install path cannot be inspected")) };
        let Some(s) = seen else { continue };
        let Some(t) = s.target else { return Ok(Some("a global install path cannot be resolved")) };
        paths.push(s.path);
        targets.push(t);
    }
    for p in project {
        let Ok(seen) = inspect(&p, &folder)? else { return Ok(Some("an install path cannot be inspected")) };
        let Some(s) = seen else { continue };
        if paths.contains(&s.path) || s.target.as_ref().is_some_and(|t| targets.contains(t)) { return Ok(Some("an install path is shared with global skills")) }
        if !within(&cwd, &s.path) { return Ok(Some("an install path resolves outside the project")) }
        if s.meta.is_symlink() {
            if p == own { return Ok(Some("the canonical skill is a symlink")) }
            if s.target.is_none() || s.target != real(&own) { return Ok(Some("an agent link does not point to the canonical skill")) }
            continue;
        }
        if !s.meta.is_dir() { return Ok(Some("an install path is not a directory")) }
        if !same(&reference, &p).ok_or("unreadable")? { return Ok(Some("it has local changes or cannot be verified")) }
    }
    Ok(None)
}
