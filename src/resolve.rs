//! From a source to the skills it holds, on disk (`resolveSkills`).

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use crate::blob::{self, NoBlob};
use crate::cx::Cx;
use crate::discover::{self, Options, Skill};
use crate::fs::{Error, R};
use crate::git::Submodules;
use crate::parse::{Kind, Source};
use crate::path::{self, relative};
use crate::source::{self, Checkout, Modules, Scratch, Tree};
use crate::ui::{self, pc, Spinner};
use crate::{download, glob, join, notion, wellknown};

/// Chooses among the skills a repo's snapshots hold; None sends the whole install to a clone.
pub type Select<'a> = &'a RefCell<dyn FnMut(&[Skill]) -> Option<Vec<Skill>> + 'a>;
/// A clone several sources share.
pub type Shared<'a> = &'a (dyn Fn() -> R<Arc<Checkout>> + Sync);

/// What is wanted from a source.
#[derive(Default)]
pub struct Want<'a> {
    pub internal: bool,
    pub full_depth: Option<bool>,
    /// Skills asked for: one that isn't found widens the search to every folder.
    pub names: &'a [String],
    /// Those may be patterns (`cliSkillPatterns`).
    pub patterns: bool,
    /// Skills whose name another one has too are kept.
    pub duplicates: bool,
    /// The SKILL.md files wanted, by path (`skillPaths`).
    pub skill_paths: &'a [String],
    pub submodules: Option<Submodules>,
    pub shared: Option<Shared<'a>>,
    /// Whether to say that GitHub's limit slowed this down.
    pub say_limited: bool,
    pub select: Option<Select<'a>>,
}

/// The skills found, and what the lock files say about where they came from.
#[derive(Default)]
pub struct Resolved {
    /// The temp folders the skills are in, kept until this goes.
    pub kept: Vec<Arc<dyn Send + Sync>>,
    pub skills: Vec<Skill>,
    /// The top of the clone.
    pub top: Option<String>,
    pub commit: Option<String>,
    /// GitHub's tree, when the skills are skills.sh's snapshots.
    pub blob: Option<Tree>,
    /// Why snapshots weren't used, when GitHub's tree couldn't be read.
    pub fallback: Option<&'static str>,
    /// Where each folder was downloaded from, for sources that are downloads.
    pub downloads: Option<notion::Origin>,
    /// The folder that was looked through.
    pub root: Option<String>,
}
impl Resolved {
    /// `getSkillSourcePath`: a skill's SKILL.md, from the top of its repo or download.
    pub fn source_path(&self, s: &Skill) -> Option<String> {
        if let Some((_, root)) = self.downloads.as_ref().and_then(|d| crate::record::download_root(d, s)) { return Some(crate::record::download_path(root, &s.path, &s.skill_md)) }
        if let Some(p) = self.skill_path(s) { return Some(p) }
        let rel = relative(self.root.as_ref()?, &s.path).replace('\\', "/");
        if rel == ".." || rel.starts_with("../") { None } else if rel.is_empty() { Some(s.skill_md.clone()) } else { Some(format!("{rel}/{}", s.skill_md)) }
    }
    /// `getSkillRepoPaths`: a skill's SKILL.md, from the top of its repo.
    pub fn skill_path(&self, s: &Skill) -> Option<String> {
        if self.blob.is_some() { return s.repo_path.clone() }
        let top = self.top.as_ref()?;
        if s.site.is_some() { return None }
        let rel = relative(top, &s.path).replace('\\', "/");
        if rel == ".." || rel.starts_with("../") { return None }
        Some(if rel.is_empty() { s.skill_md.clone() } else { format!("{rel}/{}", s.skill_md) })
    }
}

/// Whether one of the skills asked for isn't among these.
fn missing(cx: &Cx, w: &Want, found: &[Skill]) -> bool {
    w.names.iter().any(|n| n != "*" && if w.patterns { discover::select_for_add(cx, found, std::slice::from_ref(n)).is_empty() } else { discover::select(found, std::slice::from_ref(n)).is_empty() })
}

/// Looks for a source's skills in a folder that holds it.
struct Look<'a, 'w> { cx: &'a Cx, s: &'a Source, w: &'a Want<'w> }
impl Look<'_, '_> {
    fn at(&self, dir: &str, more: Options) -> R<Vec<Skill>> { discover::discover(self.cx, dir, self.s.subpath.as_deref(), &Options { include_internal: self.w.internal, duplicates: more.duplicates || self.w.duplicates, ..more }) }
    /// The skills at the paths asked for, else those there are; every folder is gone through when one is missing.
    fn all(&self, dir: &str) -> R<Vec<Skill>> {
        let full_depth = self.w.full_depth == Some(true);
        if !self.w.skill_paths.is_empty() {
            let (mut exact, whole) = discover::discover_at(self.cx, dir, self.w.skill_paths, self.w.internal);
            if whole { return Ok(exact) }
            let there: Vec<String> = exact.iter().map(|s| path::resolve(&[&s.path])).collect();
            exact.extend(self.at(dir, Options { full_depth: true, duplicates: true, ..Options::default() })?.into_iter().filter(|s| !there.contains(&path::resolve(&[&s.path]))));
            return Ok(exact);
        }
        let found = self.at(dir, Options { full_depth, ..Options::default() })?;
        if !full_depth && missing(self.cx, self.w, &found) { self.at(dir, Options { full_depth: true, ..Options::default() }) } else { Ok(found) }
    }
    /// `discoverClone`: only the submodules that skills are looked for in are fetched, when that is enough.
    fn in_clone(&self, c: &Checkout, sp: &Spinner) -> R<Vec<Skill>> {
        let dir = c.root.as_str();
        let mut state = c.modules.lock().unwrap_or_else(|e| e.into_inner());
        let Some(origin) = &c.origin else { return self.all(dir) };
        let sub = self.s.subpath.as_deref();
        if sub.is_some_and(|p| !discover::contained(dir, &join!(dir, p))) { return self.all(dir) }
        let Some((modules, links)) = origin.links(dir) else { origin.fetch_submodules(dir, None, true); return self.all(dir) };
        if modules.is_empty() { return self.all(dir) }
        let fetch = |state: &mut Modules, paths: &[String]| -> bool {
            let pending: Vec<String> = paths.iter().filter(|p| !state.fetched.contains(p)).cloned().collect();
            if state.failed || pending.is_empty() { return !state.failed }
            let every = state.fetched.is_empty() && pending.len() == modules.len();
            state.fetched.extend(pending.iter().cloned());
            sp.message("Fetching submodules…");
            if !origin.fetch_submodules(dir, if every { None } else { Some(&pending) }, true) {
                state.failed = true;
                if !every { origin.fetch_submodules(dir, None, false); }
            }
            sp.message("Discovering skills…");
            !state.failed
        };
        if self.w.full_depth != Some(true) && self.w.skill_paths.is_empty() {
            let mapped = origin.mapped(dir);
            if modules.iter().all(|m| mapped.contains(m)) {
                let top = crate::fs::real(dir).ok_or_else(|| crate::fs::Error::from(format!("no folder at {dir}")))?;
                let looked = searched(dir, &top, &sub.map_or_else(|| dir.to_string(), |p| join!(dir, p)), &modules);
                if fetch(&mut state, &looked) && !links_into_unfetched(&top, &links, &modules, &state.fetched) {
                    let held: Arc<Mutex<Vec<Error>>> = Arc::default();
                    let keep = held.clone();
                    let found = ui::heard(Arc::new(move |e: &Error| if let Ok(mut l) = keep.lock() { l.push(e.clone()) }), || self.at(dir, Options { usual_only: true, ..Options::default() }))?;
                    let inside: Vec<String> = found.iter().map(|s| crate::fs::real(&s.path).unwrap_or_else(|| s.path.clone())).collect();
                    let theirs: Vec<String> = modules.iter().filter(|m| inside.iter().any(|d| within(&join!(top, m), d))).cloned().collect();
                    if !found.is_empty() && !missing(self.cx, self.w, &found) && fetch(&mut state, &theirs) {
                        for e in held.lock().unwrap_or_else(|e| e.into_inner()).iter() { ui::warn(e) }
                        return Ok(found);
                    }
                }
            }
        }
        fetch(&mut state, &modules);
        self.all(dir)
    }
}
/// `isInside`.
fn within(p: &str, dir: &str) -> bool { let r = relative(dir, p); r != ".." && !r.starts_with(&format!("..{}", path::SEP)) && !path::is_absolute(&r) }
/// Where a path in a repo leads, its links followed.
enum Leads { Inside(String), Submodule, Nowhere }
/// `resolveRepoPath`: also for what isn't there yet, up to the submodule it is in.
fn leads(top: &str, rel: &str, unfetched: &[String]) -> Leads {
    let parts = |p: &str| p.split(['/', '\\']).filter(|x| !x.is_empty() && *x != ".").map(String::from).collect::<Vec<_>>();
    let mut left: std::collections::VecDeque<String> = parts(rel).into();
    let (mut at, mut hops, mut gone): (Vec<String>, usize, bool) = (vec![], 0, false);
    while let Some(part) = left.pop_front() {
        if part == ".." { if at.pop().is_none() { return Leads::Nowhere } continue }
        at.push(part);
        if unfetched.contains(&at.join("/")) { return Leads::Submodule }
        if gone { continue }
        let here = join!(top, at.join("/"));
        let Ok(m) = crate::disk::symlink_metadata(&here) else { gone = true; continue };
        if !m.is_symlink() { continue }
        hops += 1;
        let to = crate::disk::read_link(&here).ok().map(|t| t.to_string_lossy().into_owned()).filter(|t| hops <= 40 && !t.is_empty() && !path::is_absolute(t) && !crate::re!(r"(?i)^[a-z]:[\\/]").is_match(t));
        let Some(to) = to else { return Leads::Nowhere };
        at.pop();
        for p in parts(&to).into_iter().rev() { left.push_front(p) }
    }
    Leads::Inside(if at.is_empty() { top.into() } else { join!(top, at.join("/")) })
}
/// `hasUnfetchedSubmoduleLink`.
fn links_into_unfetched(top: &str, links: &[String], modules: &[String], fetched: &[String]) -> bool {
    let left: Vec<String> = modules.iter().filter(|m| !fetched.contains(m)).cloned().collect();
    !left.is_empty() && links.iter().any(|l| matches!(leads(top, l, &left), Leads::Submodule))
}
/// `searchedSubmodules`: those that hold a folder skills are looked for in, or are in one.
fn searched(dir: &str, top: &str, at: &str, modules: &[String]) -> Vec<String> {
    let mut places = Vec::new();
    for p in discover::search_places(at) {
        if !within(&p.dir, dir) { continue }
        match leads(top, &relative(dir, &p.dir), modules) { Leads::Submodule => return modules.to_vec(), Leads::Inside(d) => places.push((d, p.depth)), Leads::Nowhere => {} }
    }
    modules.iter().filter(|m| { let m = join!(top, m); places.iter().any(|(d, depth)| within(d, &m) || within(&m, d) && relative(d, &m).split(path::SEP).count() <= *depth) }).cloned().collect()
}

pub fn resolve(cx: &Cx, s: &Source, w: &Want, sp: &mut Spinner) -> R<Resolved> {
    let look = Look { cx, s, w };
    let clone = |sp: &mut Spinner, started: bool| -> R<Resolved> {
        if started { sp.message("Cloning repository…") } else { sp.start("Cloning repository…") }
        let c = match w.shared { Some(share) => share()?, None => Arc::new(source::checkout(&cx.f, s, w.submodules.unwrap_or(cx.submodules), &cx.env)?) };
        sp.stop("Repository cloned");
        sp.start("Discovering skills…");
        let mut skills = look.in_clone(&c, sp)?;
        for s in &mut skills { s.link_root = Some(c.root.clone()) }
        Ok(Resolved { skills, top: Some(c.root.clone()), root: Some(c.root.clone()), commit: c.commit.clone(), kept: vec![c], ..Resolved::default() })
    };
    match s.kind {
        Kind::Local => { sp.start("Discovering skills…"); Ok(Resolved { skills: look.all(&s.url)?, root: Some(s.url.clone()), ..Resolved::default() }) }
        Kind::WellKnown | Kind::Download => {
            sp.start("Downloading source...");
            let page = if s.kind == Kind::Download { notion::get(cx, &s.url)? } else { None };
            let got = match page { Some(g) => g, None => download::get(cx, &s.url, &download::USUAL)? };
            sp.stop(format!("Downloaded {}", if got.is_md { "SKILL.md file" } else { "archive" }));
            sp.start("Discovering skills...");
            Ok(Resolved { skills: look.all(&got.root)?, downloads: Some(vec![(s.url.clone(), got.root.clone())]), root: Some(got.root), kept: vec![Arc::new(got.scratch)], ..Resolved::default() })
        }
        Kind::Github if w.full_depth != Some(true) && w.skill_paths.is_empty() && blob::applies(s) => {
            sp.start("Fetching skills…");
            let one = s.skill.as_deref().filter(|n| w.select.is_none() && !(w.patterns && glob::is_pattern(n)));
            let choose = |all: &[Skill]| -> Option<Vec<Skill>> { if missing(cx, w, all) { None } else { (w.select?.borrow_mut())(all) } };
            let got = blob::try_install(cx, s, one, w.internal, w.select.is_some().then_some(&choose))?;
            let fallback = match got {
                Ok(b) if w.select.is_some() || !missing(cx, w, &b.skills) => {
                    if w.select.is_none() { sp.stop(format!("Found {} skill{}", pc::green(b.skills.len().to_string()), if b.skills.len() > 1 { "s" } else { "" })) }
                    return Ok(Resolved { skills: b.skills, commit: b.commit, blob: Some(b.tree), kept: vec![Arc::new(b.scratch)], ..Resolved::default() });
                }
                Ok(_) => None,
                Err(NoBlob::NoTree(why)) => Some(why),
                Err(NoBlob::Other) => None,
            };
            let limited = fallback == Some("rate-limited") && w.say_limited;
            if limited {
                let words = pc::yellow("GitHub API rate limit reached, falling back to git clone (slower)");
                if ui::quiet() { ui::warning(words) } else { sp.stop(words) }
                if cx.env.some("GITHUB_TOKEN").or_else(|| cx.env.some("GH_TOKEN")).is_none() { ui::detail(pc::dim("Tip: run `gh auth login` or set GITHUB_TOKEN to use the fast path.")) }
            }
            Ok(Resolved { fallback, ..clone(sp, !limited)? })
        }
        _ => clone(sp, false),
    }
}

/// `resolveWellKnownSkills`: a site's own skills, every file fetched; None when it lists none.
pub fn site(cx: &Cx, url: &str, internal: bool) -> R<Option<Resolved>> {
    let mut all = wellknown::discover(cx, url, internal, false)?;
    if all.is_empty() { return Ok(None) }
    for s in &mut all { s.load(cx)? }
    on_disk(&all).map(Some)
}
/// A site's skills, their files written to a temp folder.
pub fn on_disk(all: &[wellknown::Site]) -> R<Resolved> {
    let scratch = Scratch::named("skills-site-")?;
    let skills = all.iter().enumerate().map(|(i, s)| s.skill(&join!(scratch.0, i.to_string()))).collect::<R<Vec<_>>>()?;
    Ok(Resolved { skills, kept: vec![Arc::new(scratch)], ..Resolved::default() })
}
