//! From a source to the skills it holds, on disk (`resolveSkills`).

use std::cell::RefCell;
use std::sync::Arc;

use crate::blob::{self, NoBlob};
use crate::cx::Cx;
use crate::discover::{self, Options, Skill};
use crate::fs::R;
use crate::git::Submodules;
use crate::parse::{Kind, Source};
use crate::path::relative;
use crate::source::{self, Checkout, Scratch, Tree};
use crate::ui::{self, pc, Spinner};
use crate::{download, glob, notion, wellknown};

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
    /// Folders looked in first.
    pub known: &'a [String],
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

pub fn resolve(cx: &Cx, s: &Source, w: &Want, sp: &mut Spinner) -> R<Resolved> {
    let look = |sp: &mut Spinner, dir: &str, words: &str, link_root: Option<&str>| -> R<Vec<Skill>> {
        sp.start(words);
        let find = |full_depth: bool| discover::discover(cx, dir, s.subpath.as_deref(), &Options { full_depth, include_internal: w.internal, duplicates: w.duplicates, known: w.known });
        let full = w.full_depth == Some(true);
        let mut found = find(full)?;
        if !full && missing(cx, w, &found) { found = find(true)? }
        if let Some(r) = link_root { for s in &mut found { s.link_root = Some(r.into()) } }
        Ok(found)
    };
    let clone = |sp: &mut Spinner, started: bool| -> R<Resolved> {
        if started { sp.message("Cloning repository…") } else { sp.start("Cloning repository…") }
        let c = match w.shared { Some(share) => share()?, None => Arc::new(source::checkout(&cx.f, s, w.submodules.unwrap_or(cx.submodules), &cx.env)?) };
        sp.stop("Repository cloned");
        let skills = look(sp, &c.root, "Discovering skills…", Some(&c.root))?;
        Ok(Resolved { skills, top: Some(c.root.clone()), root: Some(c.root.clone()), commit: c.commit.clone(), kept: vec![c], ..Resolved::default() })
    };
    match s.kind {
        Kind::Local => Ok(Resolved { skills: look(sp, &s.url, "Discovering skills…", None)?, root: Some(s.url.clone()), ..Resolved::default() }),
        Kind::WellKnown | Kind::Download => {
            sp.start("Downloading source...");
            let page = if s.kind == Kind::Download { notion::get(cx, &s.url)? } else { None };
            let got = match page { Some(g) => g, None => download::get(cx, &s.url, &download::USUAL)? };
            sp.stop(format!("Downloaded {}", if got.is_md { "SKILL.md file" } else { "archive" }));
            Ok(Resolved { skills: look(sp, &got.root, "Discovering skills...", None)?, downloads: Some(vec![(s.url.clone(), got.root.clone())]), root: Some(got.root), kept: vec![Arc::new(got.scratch)], ..Resolved::default() })
        }
        Kind::Github if w.full_depth != Some(true) && blob::applies(s) => {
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
    let skills = all.iter().enumerate().map(|(i, s)| s.skill(&crate::join!(scratch.0, i.to_string()))).collect::<R<Vec<_>>>()?;
    Ok(Resolved { skills, kept: vec![Arc::new(scratch)], ..Resolved::default() })
}
