//! `skills migrate`: skills in the folders agents used to read, copied to
//! `.agents/skills` (the migrate chunk). An old folder is never deleted; only
//! links there to a skill that is already in the new place are.

use crate::disk::{self as fs, Metadata};

use crate::args::{flag, flag_s, Opt};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::{entries, find_skill_md, sanitize_metadata};
use crate::fs::{real, said, R};
use crate::json::{Json, Obj};
use crate::output::{plural, short};
use crate::path::{dirname, resolve, SEP};
use crate::place::{canonical_root, folder_name, nested_skills};
use crate::ui::{self, pc, sgr};
use crate::{agents, join, js, locks, obj, prompt};

const SPEC: [Opt; 5] = [flag_s("global", 'g'), flag("dry-run"), flag_s("yes", 'y'), flag("all"), flag("json")];

/// `isPathSafe`: `p` is `base` or in it.
fn within(base: &str, p: &str) -> bool { let (b, p) = (resolve(&[base]), resolve(&[p])); p == b || p.starts_with(&format!("{b}{SEP}")) }
fn look(p: &str) -> Option<Metadata> { fs::symlink_metadata(p).ok() }
fn is_real_dir(p: &str) -> bool { look(p).is_some_and(|m| m.is_dir()) }
#[cfg(unix)]
fn identity(m: &Metadata) -> (u64, u64) { use std::os::unix::fs::MetadataExt; (m.dev(), m.ino()) }
#[cfg(not(unix))]
fn identity(m: &Metadata) -> (u64, u64) { use std::os::windows::fs::MetadataExt; (m.creation_time(), 0) }

/// What `validateCanonicalDestination` and `validateNoSymlinkAncestors` find: where the boundary really is, and the folder if it is there.
struct Checked { boundary: String, dir: Option<String> }
/// The folders from `root` down to `p`.
fn down(root: &str, p: &str) -> Vec<String> {
    let mut at = root.to_string();
    p[root.len()..].split(SEP).filter(|s| !s.is_empty()).map(|s| { at = join!(at, s); at.clone() }).collect()
}
fn destination(dir: &str, root: &str) -> Result<Checked, String> {
    let (root, dir) = (resolve(&[root]), resolve(&[dir]));
    if !within(&root, &dir) { return Err("canonical destination is outside the boundary root".into()) }
    let Some(boundary) = real(&root) else { return Err("boundary root does not exist".into()) };
    let mut nearest = root.clone();
    for at in down(&root, &dir) {
        let Some(m) = look(&at) else { break };
        if !m.is_dir() { return Err(format!("canonical path segment is a symlink or non-directory: {at}")) }
        nearest = at;
    }
    let there = real(&nearest).filter(|r| within(&boundary, r)).ok_or("canonical destination resolves outside the boundary root")?;
    Ok(Checked { boundary, dir: (nearest == dir).then_some(there) })
}
fn origin(dir: &str, root: &str, inside: bool) -> Result<Checked, String> {
    let (root, dir) = (resolve(&[root]), resolve(&[dir]));
    let Some(boundary) = real(&root) else { return Err("boundary root does not exist".into()) };
    let outside = !within(&root, &dir);
    if outside && inside { return Err(format!("source path is outside boundary root: {dir}")) }
    let above = if outside { vec![dirname(&dir), dir.clone()] } else { down(&root, &dir) };
    if let Some(bad) = above.iter().find(|p| !is_real_dir(p)) { return Err(format!("source ancestor is a symlink or non-directory: {bad}")) }
    let at = real(&dir);
    if outside { return at.map(|d| Checked { boundary, dir: Some(d) }).ok_or(format!("source directory does not exist: {dir}")) }
    let at = at.filter(|d| within(&boundary, d)).ok_or(format!("source path resolves outside boundary root: {dir}"))?;
    if inside && at == boundary { return Err("source directory cannot be the boundary root itself".into()) }
    Ok(Checked { boundary, dir: Some(at) })
}
/// `directoriesMatchExact`.
fn same(a: &str, b: &str) -> bool {
    if !is_real_dir(a) || !is_real_dir(b) { return false }
    let names = |d: &str| entries(d).map(|l| { let mut l: Vec<String> = l.into_iter().map(|e| e.name).collect(); l.sort(); l });
    let (Some(l), Some(r)) = (names(a), names(b)) else { return false };
    l == r && l.iter().all(|n| {
        let (a, b) = (join!(a, n), join!(b, n));
        let (Some(x), Some(y)) = (look(&a), look(&b)) else { return false };
        if x.is_symlink() || y.is_symlink() { return x.is_symlink() && y.is_symlink() && fs::read_link(&a).ok().is_some_and(|t| fs::read_link(&b).ok() == Some(t)) }
        if x.is_dir() || y.is_dir() { return same(&a, &b) }
        x.is_file() && y.is_file() && x.len() == y.len() && fs::read(&a).ok().is_some_and(|t| fs::read(&b).ok() == Some(t))
    })
}

struct Action { copy: bool, skill: String, from: String, to: String, was: (u64, u64) }
impl Action { fn json(&self) -> Json { obj! { "kind" => if self.copy { "copy" } else { "unlink-symlink" }, "skill" => self.skill.as_str(), "from" => self.from.as_str(), "to" => self.to.as_str() }.into() } }
struct Skipped { why: &'static str, skill: String, from: String, to: Option<String> }
struct Plan { global: bool, root: String, dir: String, actions: Vec<Action>, skipped: Vec<Skipped> }
/// What was done and what couldn't be, by its place in the plan.
#[derive(Default)]
struct Done { applied: Vec<usize>, failed: Vec<(usize, String)> }

fn folders(names: &[String]) -> Vec<String> { names.iter().flat_map(|n| [n.clone(), folder_name(n)]).collect() }

/// `planLegacyMigration`. `only`: just the links to these skills.
fn plan(cx: &Cx, global: bool, all: bool, locked: &[String], only: Option<&[String]>) -> Plan {
    let mut p = Plan { global, root: cx.base(global).into(), dir: canonical_root(cx.base(global)), actions: vec![], skipped: vec![] };
    let Ok(dest) = destination(&p.dir, &p.root) else { p.skipped.push(Skipped { why: "unsafe-destination", skill: String::new(), from: p.dir.clone(), to: None }); return p };
    let (locked, only) = (folders(locked), only.map(folders));
    for old in agents::legacy_dirs(cx, global) {
        let Ok(there) = origin(&old, &p.root, !global) else { continue };
        if dest.dir.is_some() && there.dir == dest.dir { continue }
        let mut names: Vec<String> = entries(&old).unwrap_or_default().into_iter().map(|e| e.name).collect();
        names.sort_by(|a, b| js::order(a, b));
        for skill in names {
            if only.as_ref().is_some_and(|l| !l.contains(&skill)) { continue }
            let (from, to) = (join!(old, skill), join!(p.dir, skill));
            let Some(m) = look(&from) else { continue };
            if m.is_symlink() {
                let at = real(&from);
                if at.is_some() && at == real(&to) { p.actions.push(Action { copy: false, skill, from, to, was: identity(&m) }) } else { p.skipped.push(Skipped { why: "external-symlink", skill, from, to: None }) }
                continue;
            }
            if only.is_some() || !m.is_dir() { continue }
            let Some(at) = real(&from) else { continue };
            if !global && !within(&dest.boundary, &at) { continue }
            if !nested_skills(&from).is_empty() { p.skipped.push(Skipped { why: "category-dir", skill, from, to: None }); continue }
            let Some(md) = find_skill_md(&from) else { continue };
            if !look(&md).is_some_and(|m| m.is_file()) || !real(&md).is_some_and(|r| within(&at, &r)) { continue }
            if !all && !locked.contains(&skill) { p.skipped.push(Skipped { why: "untracked", skill, from, to: None }); continue }
            let first = p.actions.iter().find(|a| a.copy && a.skill == skill).map(|a| a.from.clone());
            let other = match look(&to) { None => first, Some(_) => Some(to.clone()) };
            match other {
                None => p.actions.push(Action { copy: true, skill, from, to, was: identity(&m) }),
                Some(o) => p.skipped.push(Skipped { why: if same(&from, &o) { "duplicate" } else { "conflict" }, skill, from, to: Some(to) }),
            }
        }
    }
    p
}

/// `executeMigrationPlan`: everything is looked at again just before it is touched.
fn execute(p: &Plan) -> Done {
    let mut d = Done::default();
    for (i, a) in p.actions.iter().enumerate() { match apply(p, a) { Ok(()) => d.applied.push(i), Err(e) => d.failed.push((i, e.msg)) } }
    d
}
fn apply(p: &Plan, a: &Action) -> R<()> {
    let inside = !p.global;
    let dest = destination(&p.dir, &p.root)?;
    let parent = origin(&dirname(&a.from), &p.root, inside)?;
    if dest.dir.is_some() && parent.dir == dest.dir { return Err("migration source parent resolves to the canonical directory".into()) }
    let m = fs::symlink_metadata(&a.from).map_err(|e| said(&e, "lstat", &a.from))?;
    if identity(&m) != a.was { return Err("migration source identity changed after planning".into()) }
    let escapes = !within(&p.dir, &a.to) || a.to == p.dir;
    if a.copy {
        if !m.is_dir() { return Err("migration source is no longer a real directory".into()) }
        let at = real(&a.from).ok_or("migration source is gone")?;
        if inside && !within(&parent.boundary, &at) { return Err("migration source resolves outside the boundary root".into()) }
        if dest.dir.as_ref() == Some(&at) { return Err("migration source resolves to the canonical directory".into()) }
        if escapes { return Err("canonical target escapes canonical skills directory".into()) }
        crate::fs::mkdirs(&p.dir)?;
        if !real(&dirname(&a.to)).is_some_and(|r| within(&dest.boundary, &r)) { return Err("canonical destination parent resolves outside the boundary root".into()) }
        if look(&a.to).is_some() { return Err("canonical target already exists".into()) }
        return crate::fs::copy_all(&a.from, &a.to);
    }
    if !m.is_symlink() { return Err("migration symlink source is no longer a symlink".into()) }
    if escapes { return Err("canonical target escapes canonical skills directory".into()) }
    match (real(&p.dir), real(&a.to), real(&a.from)) { (Some(d), Some(to), Some(from)) if within(&d, &to) && from == to => {} _ => return Err("symlink no longer points to the canonical skill".into()) }
    crate::fs::remove(&a.from)
}
/// `cleanupLegacySkillDirs`: the old links to these skills go.
pub fn cleanup(cx: &Cx, global: bool, skills: &[String]) { if !skills.is_empty() { execute(&plan(cx, global, false, &[], Some(skills))); } }

fn dim(s: impl std::fmt::Display) -> String { format!("{}{s}{}", sgr("38;5;102"), sgr("0")) }
fn yellow(s: impl std::fmt::Display) -> String { format!("{}{s}{}", sgr("33"), sgr("0")) }

/// `runMigrate`.
pub fn run(cx: &Cx, args: &[String], cfg: &Config) -> R<()> {
    let o = crate::args::parse(args, &SPEC, false).check()?;
    let (json, dry) = (o.has("json"), o.has("dry-run"));
    let global = o.has("global") || cfg.text("scope") == Some("global");
    let locked = match if global { locks::read_global(cx) } else { locks::read_local(&cx.cwd) } {
        Ok(l) => locks::skills(&l).keys().cloned().collect(),
        Err(e) if e.is("SKILLS_INVALID_LOCAL_LOCK") || e.is("SKILLS_INVALID_GLOBAL_LOCK") => { if !json { ui::err_line(&yellow(format!("Warning: {}", ui::format_error(&e)))) } Vec::new() }
        Err(e) => return Err(e),
    };
    let p = plan(cx, global, o.has("all"), &locked, None);
    let scope = if global { "global" } else { "project" };
    if json {
        let d = if dry { Done::default() } else { execute(&p) };
        let skipped: Vec<Json> = p.skipped.iter().map(|s| obj! { "reason" => s.why, "skill" => s.skill.as_str(), "from" => s.from.as_str() }.maybe("to", s.to.as_deref()).into()).collect();
        let failed: Vec<Json> = d.failed.iter().map(|(i, e)| obj! { "action" => p.actions[*i].json(), "error" => e.as_str() }.into()).collect();
        let out: Obj = obj! { "scope" => scope, "dryRun" => dry, "canonicalDir" => p.dir.as_str(), "actions" => Json::Arr(p.actions.iter().map(Action::json).collect()), "applied" => Json::Arr(d.applied.iter().map(|i| p.actions[*i].json()).collect()), "skipped" => Json::Arr(skipped), "failed" => Json::Arr(failed) };
        ui::line(&Json::from(out).pretty());
        if !d.failed.is_empty() { ui::fail() }
        return Ok(());
    }
    let left = |why: &str| p.skipped.iter().filter(|s| s.why == why).collect::<Vec<_>>();
    let shown = |path: &str| sanitize_metadata(&short(cx, path));
    let to = short(cx, &p.dir);
    if !left("unsafe-destination").is_empty() {
        ui::err_line(&yellow(format!("Skipped migration: {} contains a symlink or resolves outside the {scope} directory.", sanitize_metadata(&to))));
        ui::fail();
        return Ok(());
    }
    let list = |head: String, l: &[&Skipped]| if !l.is_empty() { ui::line(""); ui::line(&head); for s in l { ui::line(&format!("  {} {}", dim("•"), shown(&s.from))) } };
    let (duplicates, conflicts, untracked) = (left("duplicate"), left("conflict"), left("untracked"));
    let same_head = dim(format!("{} already match {to} (left in place; safe to remove manually):", plural(duplicates.len(), "legacy copy", "legacy copies")));
    let clash = plural(conflicts.len(), "conflict", "conflicts");
    if p.actions.is_empty() {
        ui::line(&dim(format!("No {scope} legacy skills to migrate into {to}.")));
        list(same_head, &duplicates);
        list(yellow(format!("Skipped {clash} (different content already exists in {to}):")), &conflicts);
        if !untracked.is_empty() { ui::line(""); ui::line(&dim(format!("{} left untouched. Pass --all to include them.", plural(untracked.len(), "untracked legacy skill", "untracked legacy skills")))) }
        return Ok(());
    }
    ui::line("");
    ui::line(&format!("{}Planned {scope} migration to {}{to}{}{}:{}", sgr("1"), sgr("36"), sgr("0"), sgr("1"), sgr("0")));
    ui::line("");
    for a in &p.actions { ui::line(&if a.copy { format!("  {}copy{}   {} {} {}", sgr("36"), sgr("0"), shown(&a.from), dim("→"), shown(&a.to)) } else { format!("  {} {} {}", dim("unlink"), shown(&a.from), dim("(redundant canonical symlink)")) }) }
    list(same_head, &duplicates);
    list(yellow(format!("Skipped {clash} (canonical differs):")), &conflicts);
    let (links, groups) = (left("external-symlink").len(), left("category-dir").len());
    if links > 0 { ui::line(&dim(format!("Skipped {} not pointing to {to}.", plural(links, "symlink", "symlinks")))) }
    if groups > 0 { ui::line(&dim(format!("Skipped {} containing nested skills.", plural(groups, "category directory", "category directories")))) }
    if !untracked.is_empty() { ui::line(&dim(format!("Skipped {} (pass --all to include them).", plural(untracked.len(), "untracked skill", "untracked skills")))) }
    ui::line("");
    if dry { ui::line(&dim("Dry run complete. No files were changed.")); return Ok(()) }
    if !o.has("yes") && !cx.ci() && prompt::confirm(&format!("Apply {}?", plural(p.actions.len(), "migration action", "migration actions")), true) != Some(true) { ui::cancel("Migration cancelled"); return Ok(()) }
    let d = execute(&p);
    if !d.applied.is_empty() {
        ui::line(&format!("{} Migrated {} into {to}", pc::green("✓"), plural(d.applied.len(), "legacy skill entry", "legacy skill entries")));
        if d.applied.iter().any(|i| p.actions[*i].copy) { ui::line(&dim("Original legacy folders were kept in place and can be removed manually once verified.")) }
    }
    for (i, e) in &d.failed { ui::err_line(&format!("  {} Failed {}: {}", yellow("✗"), shown(&p.actions[*i].from), sanitize_metadata(e))) }
    if !d.failed.is_empty() { ui::fail() }
    Ok(())
}
