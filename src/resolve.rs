//! From a source to the skills it holds, on disk (`resolveSkills`).

use crate::blob::{self, Pick};
use crate::discover::{self, Options, Skill};
use crate::fetch::Fetcher;
use crate::fs::R;
use crate::git::Submodules;
use crate::json::Json;
use crate::parse::{Kind, Source};
use crate::path::relative;
use crate::run::Env;
use crate::source::{self, Scratch};
use crate::bail;

/// What is wanted from a source.
#[derive(Default)]
pub struct Want<'a> {
    /// Skills asked for by name: one that isn't found widens the search to every folder.
    pub names: &'a [String],
    pub internal: bool,
    pub full_depth: Option<bool>,
    pub pick: Option<Pick<'a>>,
    pub submodules: Submodules,
}

/// The skills found, and what the lock files say about where they came from.
pub struct Resolved {
    _scratch: Option<Scratch>,
    pub root: String,
    pub skills: Vec<Skill>,
    pub commit: Option<String>,
    /// GitHub's tree, when the skills are skills.sh snapshots.
    pub snapshot: Option<Json>,
}
impl Resolved {
    /// The folder links may point into.
    pub fn link_root<'a>(&'a self, s: &'a Skill) -> &'a str { if self.snapshot.is_some() { &s.path } else { &self.root } }
    /// `getSkillRepoPaths`: a skill's SKILL.md, from the top of the repo.
    pub fn skill_path(&self, s: &Skill) -> String {
        if let Some(p) = &s.repo_path { return p.clone() }
        let rel = relative(&self.root, &s.path).replace('\\', "/");
        if rel.is_empty() { s.skill_md.clone() } else { format!("{rel}/{}", s.skill_md) }
    }
}

fn missing(found: &[Skill], names: &[String]) -> bool { names.iter().any(|n| n != "*" && !discover::matches_any(found, n)) }

pub fn resolve(f: &Fetcher, s: &Source, w: &Want, env: &Env) -> R<Resolved> {
    if !matches!(s.kind, Kind::Github) { bail!("{}", unsupported(s)) }
    if w.full_depth != Some(true) && blob::applies(s) {
        let snap = blob::try_install(f, s, if w.pick.is_some() { None } else { s.skill.as_deref() }, w.internal, w.pick, env)?;
        if let Some(snap) = snap.filter(|b| w.pick.is_some() || !missing(&b.skills, w.names)) {
            return Ok(Resolved { root: snap.scratch.0.clone(), _scratch: Some(snap.scratch), skills: snap.skills, commit: snap.commit, snapshot: Some(snap.tree) });
        }
        if f.rate_limited() { eprintln!("GitHub API rate limit reached, falling back to git clone (slower)") }
    }
    let c = source::checkout(f, s, w.submodules, env)?;
    let look = |full_depth: bool| discover::discover(&c.root, s.subpath.as_deref(), &Options { full_depth, include_internal: w.internal });
    let mut skills = look(w.full_depth == Some(true))?;
    if w.full_depth != Some(true) && missing(&skills, w.names) { skills = look(true)? }
    Ok(Resolved { root: c.root.clone(), _scratch: Some(c.scratch), skills, commit: c.commit, snapshot: None })
}

/// Why a source can't be used yet, in the words of what it is.
fn unsupported(s: &Source) -> String {
    let what = match s.kind { Kind::Local => "a local folder", Kind::Gitlab => "a GitLab repo", Kind::Git => "a git URL", Kind::WellKnown => "a website", Kind::Download => "a direct download", Kind::Github => "a GitHub repo" };
    format!("{} is {what}, which isn't supported as a source yet; use npx skills", s.url)
}
