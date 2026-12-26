//! Putting a skill where each agent reads it, as skills@1.12.2's installer
//! chunk does: the real folder in `.agents/skills/<name>`, the other agents
//! linked to it (relative symlinks; junctions on Windows) or given copies.

use crate::disk as fs;
use std::path::MAIN_SEPARATOR;

use crate::agents::Agent;
use crate::cx::Cx;
use crate::discover::{find_skill_md, sanitize_metadata, strip_escapes, Skill};
use crate::fs::{exists, read_text, real, said, Error, R};
use crate::path::{basename, dirname, normalize, relative, resolve};
use crate::{coded, join, ui};

/// How a skill reaches the agents that don't read `.agents/skills`. `Link` (sync's) links that folder to the source too.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Copy, Symlink, Link }
impl Mode { pub fn name(self) -> &'static str { match self { Mode::Copy => "copy", Mode::Symlink => "symlink", Mode::Link => "link" } } }

/// One place a skill goes: an agent, or a subagent of Eve's.
#[derive(Clone, PartialEq, Debug)]
pub struct Target { pub agent: &'static Agent, pub sub: Option<String> }
impl From<&'static Agent> for Target { fn from(agent: &'static Agent) -> Self { Target { agent, sub: None } } }
impl Target {
    /// `targetDisplayName`.
    pub fn name(&self) -> String { match &self.sub { Some(s) => format!("{} ({})", self.agent.name, strip_escapes(s)), None => self.agent.name.into() } }
    /// `targetKey`.
    pub fn key(&self) -> String { match &self.sub { Some(s) => format!("{}:{s}", self.agent.id), None => self.agent.id.into() } }
    /// `getAgentBaseDir`.
    pub fn base(&self, cx: &Cx, global: bool) -> String {
        let a = self.agent;
        if if global { a.reads_canonical_globally() } else { a.universal() } { return canonical_root(cx.base(global)) }
        if a.eve && let Some(s) = &self.sub { return crate::agents::eve_subagent_dir(s, &cx.cwd) }
        if global { a.global_dir(cx).unwrap_or_else(|| join!(cx.home, a.project)) } else { join!(cx.cwd, a.project) }
    }
    /// `getInstallPath`.
    pub fn path(&self, cx: &Cx, global: bool, skill: &str) -> R<String> { inside(self.base(cx, global), skill) }
    /// `getCanonicalPath`, told the agent.
    pub fn canonical(&self, cx: &Cx, global: bool, skill: &str) -> R<String> { if self.agent.eve { self.path(cx, global, skill) } else { canonical(cx, global, skill) } }
    /// `isSkillInstalled`.
    pub fn installed(&self, cx: &Cx, global: bool, skill: &str) -> bool { (!global || self.agent.has_global()) && self.path(cx, global, skill).is_ok_and(|p| exists(&p)) }
}
fn inside(base: String, skill: &str) -> R<String> { let p = join!(base, folder_name(skill)); if safe(&base, &p) { Ok(p) } else { Err(coded!(SKILLS_UNSAFE_SKILL_NAME, "{UNSAFE}")) } }
pub const UNSAFE: &str = "Invalid skill name: potential path traversal detected";
/// `getCanonicalPath`.
pub fn canonical(cx: &Cx, global: bool, skill: &str) -> R<String> { inside(canonical_root(cx.base(global)), skill) }

/// `sanitizeName`.
pub fn folder_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let lower: String = name.to_lowercase().nfc().collect();
    let mut s = String::new();
    let mut run = false;
    for ch in lower.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '.' || ch == '_' { s.push(ch); run = false } else if !run { s.push('-'); run = true }
    }
    let s = s.trim_matches(|c| c == '.' || c == '-').to_string();
    if s.chars().any(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) { return s.chars().take(255).collect() }
    let fallback = non_ascii_name(&lower);
    if !fallback.is_empty() { return fallback }
    let s: String = s.chars().take(255).collect();
    if s.is_empty() { "unnamed-skill".into() } else { s }
}
/// `sanitizeNonAsciiName`: letters, marks and numbers joined by `-`, at most 255 bytes.
fn non_ascii_name(lower: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let keep = |c: char| c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c);
    let mut cleaned = String::new();
    let mut run = false;
    for ch in lower.chars() { if keep(ch) { cleaned.push(ch); run = false } else if !run { cleaned.push('-'); run = true } }
    // `(^|-)[\p{M}-]+` → the separator alone: drop marks and dashes that follow the start or a dash.
    let mut tidy = String::new();
    let mut after_sep = true;
    for ch in cleaned.chars() {
        let mark_or_dash = ch == '-' || unicode_normalization::char::is_combining_mark(ch);
        if after_sep && mark_or_dash { if ch == '-' && !tidy.is_empty() && !tidy.ends_with('-') { tidy.push('-') } continue }
        after_sep = ch == '-';
        tidy.push(ch);
    }
    let mut out = String::new();
    for g in tidy.graphemes(true) { if out.len() + g.len() > 255 { break } out.push_str(g) }
    out.trim_end_matches('-').into()
}

/// `checkInstallNames`: two names must not end up in one folder, among those to install and with those already locked.
pub fn check_names<'a>(names: impl IntoIterator<Item = &'a str>, locked: impl IntoIterator<Item = &'a str>) -> R<()> {
    let clash = |a: &str, b: &str, folder: &str| Err(coded!(SKILLS_INSTALL_NAME_COLLISION, "\"{}\" and \"{}\" both install to \"{}\".", sanitize_metadata(a), sanitize_metadata(b), sanitize_metadata(folder)).fix("Rename one of the conflicting skills with --rename or the API rename option."));
    let mut there: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    for name in names { let folder = folder_name(name); if let Some(first) = there.get(&folder) && *first != name { return clash(first, name, &folder) } there.insert(folder, name); }
    for first in locked { let folder = folder_name(first); if let Some(second) = there.get(&folder) && *second != first { return clash(first, second, &folder) } }
    Ok(())
}

/// `getCanonicalSkillsDir`: `.agents/skills` under HOME (global) or the project.
pub fn canonical_root(base: &str) -> String { join!(base, ".agents", "skills") }

/// `defaultInstallMode`.
pub fn default_mode(cx: &Cx, targets: &[Target], global: bool) -> Mode {
    let mut bases: Vec<String> = targets.iter().map(|t| t.base(cx, global)).collect();
    bases.sort();
    bases.dedup();
    if bases.len() <= 1 || targets.iter().all(|t| t.agent.eve) { Mode::Copy } else { Mode::Symlink }
}

/// `shouldSkipProjectAgentDir`: a project that shows no sign of the agent isn't given its folder.
pub fn skips_agent_dir(cx: &Cx, a: &Agent, global: bool, creates_root: bool) -> bool {
    if global || a.universal() || creates_root || a.create_project_dir { return false }
    if let Some(f) = a.detect_project { return !f(&cx.cwd) }
    !exists(&join!(cx.cwd, a.project.split('/').next().unwrap_or("")))
}

/// `isPathSafe`: `target` is `base` or inside it.
pub fn safe(base: &str, target: &str) -> bool {
    let (b, t) = (normalize(&resolve(&[base])), normalize(&resolve(&[target])));
    t == b || t.starts_with(&format!("{b}{MAIN_SEPARATOR}"))
}
pub fn overlap(a: &str, b: &str) -> bool { safe(a, b) || safe(b, a) }

/// `findCategoryDirSkills`: the skills inside a real folder that isn't one itself.
pub fn nested_skills(path: &str) -> Vec<String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) || exists(&join!(path, "SKILL.md")) { return vec![] }
    crate::discover::entries(path).unwrap_or_default().into_iter().map(|e| e.name).filter(|n| exists(&join!(path, n, "SKILL.md"))).collect()
}
/// `SKILLS_CATEGORY_DIR_CONFLICT`.
pub fn category_error(path: &str, skills: &[String]) -> Error {
    coded!(SKILLS_CATEGORY_DIR_CONFLICT, "Refusing to replace {path}: it is a category directory with nested skills ({}{}). Installing would delete them.", skills[..skills.len().min(8)].join(", "), if skills.len() > 8 { ", ..." } else { "" }).fix("Move or rename the category directory, then install again.")
}
fn not_category(path: &str) -> R<()> { let l = nested_skills(path); if l.is_empty() { Ok(()) } else { Err(category_error(path, &l)) } }

/// Files and folders the tool never copies.
pub fn excluded(name: &str, is_dir: bool) -> bool { name == "metadata.json" || (is_dir && matches!(name, ".git" | "__pycache__" | "__pypackages__")) }

/// `isAllowedLinkTarget`: inside the repo and not under any `.git`.
pub fn allowed_link(root: &str, target: &str) -> bool {
    if target != root && !target.starts_with(&format!("{root}{}", MAIN_SEPARATOR)) { return false }
    !relative(root, target).split(MAIN_SEPARATOR).any(|p| p.eq_ignore_ascii_case(".git"))
}

/// `assertSkillMdCopyable`.
fn copyable(src: &str, root: &str) -> R<()> {
    let no = |why: String| Err(coded!(SKILLS_SKILL_MD_NOT_COPYABLE, "{why}, so the installed skill would have no SKILL.md").fix("Install from the folder that SKILL.md links to, or make SKILL.md a real file in the skill folder"));
    let names: Vec<String> = crate::discover::entries(src).unwrap_or_default().into_iter().map(|e| e.name).filter(|n| n.to_lowercase() == "skill.md").collect();
    let md = join!(src, names.iter().find(|n| *n == "SKILL.md").or(names.first()).map_or("SKILL.md", String::as_str));
    match fs::symlink_metadata(&md) {
        Err(_) => no("SKILL.md is missing".into()),
        Ok(m) if m.is_symlink() => match real(&md) {
            None => no("SKILL.md is a broken symlink".into()),
            Some(t) if !allowed_link(root, &t) => no(format!("SKILL.md is a symlink to {} outside the skill directory", sanitize_metadata(&fs::read_link(&md).unwrap_or_default().to_string_lossy()))),
            _ => Ok(()),
        },
        Ok(_) => Ok(()),
    }
}
/// `replaceWithSkillCopy`: a fresh copy of the skill folder at `dest`, as that agent wants it.
fn write_copy(s: &Skill, dest: &str, agent: &Agent) -> R<()> {
    let root = s.root();
    if !s.whole { copyable(&s.path, &root)? }
    not_category(dest)?;
    let _ = remove(dest);
    crate::fs::mkdirs(dest)?;
    copy_dir(&s.path, dest, &Copying { root: &root, agent, whole: s.whole }, &mut Vec::new())
}
/// The skill's files copied to `dest`, for no agent in particular.
pub fn copy(s: &Skill, dest: &str) -> R<()> { copy_dir(&s.path, dest, &Copying { root: &s.root(), agent: &crate::agents::all()[0], whole: s.whole }, &mut Vec::new()) }
pub use crate::fs::remove;

struct Copying<'a> { root: &'a str, agent: &'a Agent, whole: bool }
/// `copyDirectory`: links inside the repo are followed, others skipped with a warning; modes kept.
fn copy_dir(src: &str, dest: &str, c: &Copying, ancestors: &mut Vec<String>) -> R<()> {
    let real_src = real(src).unwrap_or_else(|| src.into());
    if ancestors.contains(&real_src) { ui::warn(&coded!(SKILLS_SYMLINK_CYCLE, "Skipping symlink that creates a directory cycle: {}", sanitize_metadata(src))); return Ok(()) }
    ancestors.push(real_src);
    crate::fs::mkdirs(dest)?;
    for e in crate::discover::entries(src).unwrap_or_default() {
        if !c.whole && excluded(&e.name, e.is_dir) { continue }
        let (s, d) = (join!(src, e.name), join!(dest, e.name));
        let mut is_dir = e.is_dir;
        if e.is_link {
            match real(&s) {
                None => { ui::warn(&coded!(SKILLS_BROKEN_SYMLINK, "Skipping broken symlink: {}", sanitize_metadata(&s))); continue }
                Some(t) if !allowed_link(c.root, &t) => { ui::warn(&coded!(SKILLS_SYMLINK_OUTSIDE_SKILL, "Skipping symlink that points outside the skill directory: {}", sanitize_metadata(&s))); continue }
                Some(t) => { is_dir = fs::metadata(&t).is_ok_and(|m| m.is_dir()); if is_dir && excluded(&e.name, true) { continue } }
            }
        }
        if is_dir { copy_dir(&s, &d, c, ancestors)?; continue }
        if c.agent.eve && e.name.eq_ignore_ascii_case("skill.md") { crate::fs::write(&d, &c.agent.skill_md(&read_text(&s)?)?)?; continue }
        fs::copy(&s, &d).map_err(|err| { let x = said(&err, "copyfile", &s); Error::new(x.code, format!("{} -> '{d}'", x.msg)) })?;
        crate::fs::chmod(&d, crate::fs::mode(&s).unwrap_or(0o644) & 0o777)?;
    }
    ancestors.pop();
    Ok(())
}

/// A link that loops back on itself.
fn eloop(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    { e.raw_os_error() == Some(libc::ELOOP) }
    #[cfg(not(unix))]
    { let _ = e; false }
}

/// `createSymlink`: false when a link couldn't be made (the caller copies instead).
fn link(target: &str, at: &str) -> R<bool> {
    let (rt, ra) = (real(target).unwrap_or_else(|| resolve(&[target])), real(at).unwrap_or_else(|| resolve(&[at])));
    if rt == ra { return Ok(true) }
    let parent_real = |p: &str| { let r = resolve(&[p]); real(&dirname(&r)).map_or(r.clone(), |d| join!(d, basename(&r))) };
    if parent_real(target) == parent_real(at) { return Ok(true) }
    match fs::symlink_metadata(at) {
        Ok(m) => { if m.is_dir() { not_category(at)? } let _ = remove(at); }
        Err(e) if eloop(&e) => { let _ = fs::remove_file(at); }
        Err(_) => {}
    }
    let dir = dirname(at);
    if crate::fs::mkdirs(&dir).is_err() { return Ok(false) }
    let real_dir = real(&dir).unwrap_or(dir);
    #[cfg(windows)]
    let made = { let _ = &real_dir; junction::create(resolve(&[target]), fs::exact(at)).is_ok() };
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(relative(&real_dir, target), at).is_ok();
    Ok(made)
}

/// The outcome for one skill in one place.
#[derive(Clone, Debug)]
pub struct Placed {
    pub skill: String,
    pub target: Target,
    pub plugin: Option<String>,
    pub path: String,
    pub canonical: Option<String>,
    pub mode: Mode,
    pub skipped: bool,
    /// Skipped because the project shows no sign of the agent (`missing-agent-project-directory`).
    pub no_dir: bool,
    /// Copied because a link couldn't be made (`symlinkFailed`).
    pub unlinked: bool,
    pub error: Option<String>,
}
impl Placed {
    pub fn ok(&self) -> bool { self.error.is_none() }
    pub fn agent(&self) -> String { self.target.name() }
    /// Whether anything is there because of it.
    pub fn wrote(&self) -> bool { self.ok() && (!self.skipped || self.no_dir) }
}

/// `installForAgent`.
pub fn install_for(cx: &Cx, s: &Skill, t: &Target, global: bool, mode: Mode, creates_root: bool, ready: bool) -> Placed {
    let a = t.agent;
    let folder = if s.name.is_empty() { basename(&s.path) } else { s.name.clone() };
    // Held in memory by the tool (a snapshot, a website's files): it has no folder to link to or overlap with.
    let on_disk = !s.whole && s.repo_path.is_none();
    let done = |path: String| Placed { skill: s.display().into(), target: t.clone(), plugin: s.plugin(), path, canonical: None, mode, skipped: false, no_dir: false, unlinked: false, error: None };
    let failed = |path: String, why: &str| Placed { error: Some(why.into()), ..done(path) };
    if global && !a.has_global() { return failed(String::new(), &format!("{} does not support global skill installation", a.name)) }
    let base = t.base(cx, global);
    let agent_dir = join!(base, folder_name(&folder));
    let canon_base = if a.eve && mode == Mode::Symlink { base.clone() } else { canonical_root(cx.base(global)) };
    let canonical = join!(canon_base, folder_name(&folder));
    if !safe(&canon_base, &canonical) || !safe(&base, &agent_dir) { return failed(agent_dir, UNSAFE) }
    let there = |path: &str| Placed { canonical: Some(canonical.clone()), mode: if on_disk { mode } else { Mode::Symlink }, ..done(path.into()) };
    let go = || -> R<Placed> {
        if on_disk && overlap(&s.path, &agent_dir) { return Ok(Placed { skipped: true, ..done(agent_dir.clone()) }) }
        let skip = skips_agent_dir(cx, a, global, creates_root);
        if mode == Mode::Copy {
            if skip { return Ok(Placed { skipped: true, no_dir: true, ..done(agent_dir.clone()) }) }
            write_copy(s, &agent_dir, a)?;
            return Ok(done(agent_dir.clone()));
        }
        if a.eve && mode == Mode::Symlink && skip { return Ok(Placed { skipped: true, no_dir: true, canonical: None, ..there(&agent_dir) }) }
        let is_canonical = on_disk && resolve(&[&s.path]) == resolve(&[&canonical]);
        if on_disk && !is_canonical && overlap(&s.path, &canonical) { return Ok(Placed { skipped: true, ..there(&canonical) }) }
        let reads_canonical = global && a.reads_canonical_globally();
        let ready = is_canonical || ready;
        if !ready { not_category(&canonical)? }
        if !reads_canonical && !skip { not_category(&agent_dir)? }
        if !ready && !(mode == Mode::Link && on_disk && link(&s.path, &canonical)?) { write_copy(s, &canonical, a)? }
        if reads_canonical { return Ok(there(&canonical)) }
        if skip { return Ok(Placed { skipped: true, no_dir: true, ..there(&canonical) }) }
        if link(&canonical, &agent_dir)? { return Ok(there(&agent_dir)) }
        write_copy(s, &agent_dir, a)?;
        Ok(Placed { unlinked: true, ..there(&agent_dir) })
    };
    go().unwrap_or_else(|e| failed(agent_dir.clone(), &e.msg))
}

/// `setInstalledSkillName`: the new name written into an installed copy; a link is left alone.
fn set_name(path: &str, name: &str) -> R<()> {
    let Ok(m) = fs::symlink_metadata(path) else { return Ok(()) };
    if m.is_symlink() { return Ok(()) }
    let Some(file) = (if m.is_dir() { find_skill_md(path) } else { Some(path.into()) }) else { return Ok(()) };
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) { return Ok(()) }
    let raw = read_text(&file)?;
    let named = crate::yaml::set_name(&raw, name);
    if named == raw { Ok(()) } else { crate::fs::write(&file, &named) }
}

/// Where and how skills are put.
pub struct Placement<'a> {
    pub global: bool,
    pub targets: Vec<Target>,
    pub mode: Mode,
    /// Whether the agent's folder is made in a project that has none (`createMissingAgentRoot`).
    pub creates_root: &'a dyn Fn(&Agent) -> bool,
    /// Pairs left alone.
    pub skip: &'a dyn Fn(&Skill, &Target) -> bool,
}
pub fn always(_: &Agent) -> bool { true }
pub fn never(_: &Agent) -> bool { false }
pub fn no_skip(_: &Skill, _: &Target) -> bool { false }
impl Placement<'static> {
    /// `projectPlacement`.
    pub fn project(agents: &[&'static Agent], mode: Mode, subs: Option<&[String]>) -> Self {
        let subs: Vec<Option<String>> = subs.filter(|l| !l.is_empty()).map_or(vec![None], |l| l.iter().map(|s| Some(s.clone()).filter(|s| !s.is_empty())).collect());
        Placement { global: false, targets: crate::targets::build(agents, &subs), mode, creates_root: &always, skip: &no_skip }
    }
}

/// `installToTargets`: every skill in every place, the outcomes in that order.
pub fn install(cx: &Cx, skills: &[Skill], p: &Placement) -> R<Vec<Placed>> {
    let mut out = Vec::new();
    for s in skills { install_one(cx, s, p, &mut out)? }
    Ok(out)
}
fn install_one(cx: &Cx, s: &Skill, p: &Placement, out: &mut Vec<Placed>) -> R<()> {
    let targets: Vec<&Target> = p.targets.iter().filter(|t| !(p.skip)(s, t)).collect();
    if targets.is_empty() { return Ok(()) }
    let all_roots = p.mode == Mode::Copy && targets.iter().all(|t| skips_agent_dir(cx, t.agent, p.global, (p.creates_root)(t.agent)));
    let one = |t: &Target, ready: bool| install_for(cx, s, t, p.global, p.mode, all_roots || (p.creates_root)(t.agent), ready);
    let mut done: Vec<Placed> = Vec::new();
    // The shared copy is written for the first agent of a group and linked for the rest; Eve and its subagents each keep their own.
    let mut ready: Vec<String> = Vec::new();
    for t in targets {
        let group = if t.agent.eve { t.key() } else { String::new() };
        let r = one(t, p.mode != Mode::Copy && ready.contains(&group));
        if p.mode != Mode::Copy && r.canonical.is_some() && r.wrote() { ready.push(group) }
        done.push(r);
    }
    if s.renamed_from.is_some() {
        let mut paths: Vec<&String> = Vec::new();
        for r in done.iter().filter(|r| r.wrote()) { for q in r.canonical.iter().chain([&r.path]) { if !q.is_empty() && !paths.contains(&q) { paths.push(q) } } }
        for q in paths { set_name(q, &s.name)? }
    }
    out.extend(done);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_follow_the_tool() {
        assert_eq!(folder_name("stitch::generate-design"), "stitch-generate-design");
        assert_eq!(folder_name("..My Skill.."), "my-skill");
        assert_eq!(folder_name("Ünïcode"), "n-code");
        assert_eq!(folder_name("日本語"), "日本語");
        assert_eq!(folder_name("!!!"), "unnamed-skill");
    }
}
