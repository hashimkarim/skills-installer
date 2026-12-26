//! Where an update puts a skill: over the copies that are there, else where
//! an install without questions would (`placementResolver` in the update
//! chunk). In a project, nothing outside of it is written to.

use crate::disk as fs;

use crate::agents::{self, Agent};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::entries;
use crate::fs::{exists, R};
use crate::path::{dirname, SEP};
use crate::place::{self, canonical, default_mode, Mode, Placement, Target};
use crate::targets::{automatic, build, skip_without_global};
use crate::join;

/// `tryRealpathSync`: `Err(true)` when there is nothing there.
fn real(p: &str) -> Result<String, bool> { if let Err(e) = fs::canonicalize(p) { return Err(e.kind() == std::io::ErrorKind::NotFound) } crate::fs::real(p).ok_or(false) }
/// `isWithinRoot`.
fn within(root: &str, p: &str) -> bool { p == root || p.starts_with(&if root.ends_with(SEP) { root.to_string() } else { format!("{root}{SEP}") }) }
/// `isSkillWithin`: the folder and its SKILL.md really are under `root`.
pub fn skill_within(root: &str, dir: &str, md: &str) -> bool { [dir.to_string(), join!(dir, md)].iter().all(|p| real(p).is_ok_and(|r| within(root, &r))) }
/// `isPathOccupied`.
pub fn occupied(p: &str) -> bool { match fs::symlink_metadata(p) { Ok(_) => true, Err(e) => e.kind() != std::io::ErrorKind::NotFound } }
/// `hasProjectParent`: the nearest folder that exists is in the project.
pub fn in_project(p: &str, root: &str) -> bool {
    let mut parent = dirname(p);
    loop {
        match real(&parent) { Ok(r) => return within(root, &r), Err(false) => return false, Err(true) => {} }
        let up = dirname(&parent);
        if occupied(&parent) || up == parent { return false }
        parent = up;
    }
}
/// `resolveContainedPath`.
fn contained(p: &str, project: Option<&str>) -> Option<String> {
    let at = real(p).ok()?;
    let Some(root) = project else { return Some(at) };
    let inside = |x: &str| x != root && within(root, x);
    (inside(&real(&dirname(p)).ok()?) && inside(&at)).then_some(at)
}
/// `findSkillMdFileSync`.
fn skill_md(dir: &str) -> Option<String> {
    let exact = join!(dir, "SKILL.md");
    if exists(&exact) { return Some(exact) }
    entries(dir)?.into_iter().map(|e| e.name).filter(|n| n.to_lowercase() == "skill.md").min().map(|n| join!(dir, n))
}
/// `resolveExistingCopy`: a real folder with a skill in it.
fn copy_at(p: &str, project: Option<&str>) -> Option<String> {
    if !fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) { return None }
    let at = contained(p, project)?;
    fs::symlink_metadata(skill_md(&at)?).is_ok_and(|m| m.is_file()).then_some(at)
}

/// The agents an install without questions would choose, asked for once.
#[derive(Default)]
pub struct Places { usual: Option<Vec<&'static Agent>> }
impl Places {
    /// `subs`: Eve's subagents the lock names; `mode`: how the lock says it was put.
    pub fn of(&mut self, cx: &Cx, cfg: &Config, global: bool, name: Option<&str>, subs: Option<&[String]>, mode: Option<Mode>) -> R<Placement<'static>> {
        let eves: Vec<&'static Agent> = agents::all().iter().filter(|a| a.eve).collect();
        let root = if global { None } else { real(&cx.cwd).ok() };
        let root = root.as_deref();
        let subs = subs.filter(|s| !global && !s.is_empty());
        let each: Vec<Option<String>> = subs.map_or(vec![None], |l| l.iter().map(|s| (!s.is_empty()).then(|| s.clone())).collect());
        let made = |targets, mode, anew: bool| Placement { global, targets, mode, creates_root: if anew { &|a: &Agent| a.eve } else { &place::never }, skip: &place::no_skip };
        let keep = |targets: Vec<Target>, mode: Mode| -> R<Vec<Target>> {
            let Some(name) = name.filter(|_| !global) else { return Ok(targets) };
            let Some(root) = root else { return Ok(vec![]) };
            if mode != Mode::Copy && !in_project(&canonical(cx, false, name)?, root) { return Ok(vec![]) }
            let mut out = Vec::new();
            for t in targets { if in_project(&t.path(cx, false, name)?, root) { out.push(t) } }
            Ok(out)
        };
        if let Some(name) = name {
            // `hasOwnCanonicalSkill`: Eve may have it as one file.
            let own = |t: &Target| -> R<bool> { let p = t.path(cx, false, name)?; let one = format!("{p}.md"); Ok(copy_at(&p, root).is_some() || t.agent.eve && fs::symlink_metadata(&one).is_ok_and(|m| m.is_file()) && contained(&one, root).is_some()) };
            // `refreshTargets`: Eve's subagents are only written to where the config allows it, or where the skill already is.
            let refresh = |l: Vec<Target>| -> R<Vec<Target>> { let mut out = Vec::new(); for t in l { if subs.is_none() || !t.agent.eve || cfg.allows(t.agent.id) || root.is_some() && own(&t)? { out.push(t) } } Ok(out) };
            if mode != Some(Mode::Copy) && self.shared(cx, global, name, root)? {
                let mut list: Vec<&'static Agent> = agents::find("universal").into_iter().collect();
                if root.is_some() { for a in &eves { if subs.is_some() || own(&Target::from(*a))? { list.push(a) } } }
                return Ok(made(refresh(keep(build(&list, &each), Mode::Symlink)?)?, Mode::Symlink, true));
            }
            // `existingCopies`.
            let mut found: Vec<Target> = Vec::new();
            if global || root.is_some() {
                let mut seen: Vec<String> = Vec::new();
                for a in agents::all().iter().filter(|a| !a.eve && (!global || a.has_global())) {
                    let Some(at) = copy_at(&Target::from(a).path(cx, global, name)?, root) else { continue };
                    if !seen.contains(&at) { seen.push(at); found.push(a.into()) }
                }
                if root.is_some() {
                    let wanted = if subs.is_some() { keep(build(&eves, &each), Mode::Copy)? } else { vec![] };
                    for a in &eves {
                        let mine: Vec<&Target> = wanted.iter().filter(|t| t.agent == *a).collect();
                        if mine.is_empty() { if own(&Target::from(*a))? { found.push((*a).into()) } continue }
                        let mut there = !found.is_empty();
                        for t in &mine { there = there || own(t)? }
                        if there { found.extend(mine.into_iter().cloned()) }
                    }
                }
            }
            let found = refresh(found)?;
            if !found.is_empty() { return Ok(made(found, Mode::Copy, true)) }
        }
        let mut list = self.usual.get_or_insert_with(|| skip_without_global(automatic(cx, !global, cfg), global, &[])).clone();
        if subs.is_some() { for a in &eves { if cfg.allows(a.id) && !list.contains(a) { list.push(a) } } }
        let targets = build(&list, &each);
        let mode = mode.unwrap_or_else(|| default_mode(cx, &targets, global));
        Ok(made(keep(targets, mode)?, mode, subs.is_some()))
    }
    /// `hasCanonicalInstall`.
    fn shared(&self, cx: &Cx, global: bool, name: &str, root: Option<&str>) -> R<bool> {
        let dir = canonical(cx, global, name)?;
        let Some(md) = Some(&dir).filter(|d| exists(d)).and_then(|d| skill_md(d)).filter(|m| exists(m)) else { return Ok(false) };
        Ok(global || root.is_some() && contained(&dir, root).is_some() && contained(&md, root).is_some())
    }
}
