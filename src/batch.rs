//! Several sources fetched at once and put in place, for the commands that
//! work from a lock file or a list (the pipeline chunk's `fetchSources`,
//! `installFetched` and `installFromSource`).

use std::sync::{Arc, OnceLock};

use crate::cx::Cx;
use crate::discover::{self, Skill};
use crate::fs::{Error, R};
use crate::git::Submodules;
use crate::json::{Json, Obj};
use crate::parse::{Kind, Source};
use crate::place::{self, Placement};
use crate::record::{self, Extra, Put};
use crate::resolve::{resolve, site, Resolved, Want};
use crate::source::{self, Checkout};
use crate::ui::{self, Spinner};
use crate::{locks, obj};

/// A source, and the skills wanted from it.
#[derive(Clone)]
pub struct Ask { pub source: Source, pub skills: Vec<String>, pub full_depth: Option<bool>, pub internal: Option<bool>, pub duplicates: bool, pub submodules: Option<Submodules>, /** The SKILL.md files wanted, by path. */ pub skill_paths: Vec<String> }
impl Ask { pub fn new(source: Source, skills: Vec<String>) -> Self { Ask { source, skills, full_depth: None, internal: None, duplicates: false, submodules: None, skill_paths: vec![] } } }
pub struct Fetched { pub source: Source, pub got: R<Resolved> }

/// `fetchSource`.
pub fn fetch(cx: &Cx, a: &Ask, shared: Option<&(dyn Fn() -> R<Arc<Checkout>> + Sync)>, say_limited: bool) -> Fetched {
    let internal = a.internal.unwrap_or(!a.skills.is_empty());
    let got = (|| {
        if a.source.kind == Kind::WellKnown && let Some(r) = site(cx, &a.source.url, internal)? { return Ok(r) }
        resolve(cx, &a.source, &Want { internal, full_depth: a.full_depth, names: &a.skills, duplicates: a.duplicates, submodules: a.submodules, skill_paths: &a.skill_paths, shared, say_limited, ..Want::default() }, &mut Spinner::silent())
    })();
    Fetched { source: a.source.clone(), got }
}
/// `fetchSources`: a repo wanted more than once is cloned once.
pub fn fetch_all(cx: &Cx, asks: &[Ask]) -> Vec<Fetched> {
    if asks.is_empty() { return vec![] }
    let label = if asks.len() == 1 { "source" } else { "sources" };
    let mut sp = Spinner::new();
    sp.start(&format!("Downloading {} {label}…", asks.len()));
    let key = |a: &Ask| matches!(a.source.kind, Kind::Github | Kind::Gitlab | Kind::Git).then(|| (a.source.url.clone(), a.source.git_ref.clone(), a.submodules));
    let mut keys: Vec<_> = asks.iter().filter_map(key).collect();
    crate::js::unique(&mut keys);
    let clones: Vec<(_, OnceLock<R<Arc<Checkout>>>)> = keys.into_iter().filter(|k| asks.iter().filter(|a| key(a).as_ref() == Some(k)).count() > 1).map(|k| (k, OnceLock::new())).collect();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let out = {
        let words = &sp;
        ui::each_of(cx.fetches(), asks, |a| {
            let mine = key(a).and_then(|k| clones.iter().find(|(c, _)| *c == k));
            // Every skill of the repo may be wanted, so the shared clone holds all of it.
            let whole = Source { subpath: None, ..a.source.clone() };
            let share = || -> R<Arc<Checkout>> { mine.expect("shared").1.get_or_init(|| source::checkout(&cx.f, &whole, a.submodules.unwrap_or(cx.submodules), &cx.env).map(Arc::new)).clone() };
            let r = fetch(cx, a, mine.is_some().then_some(&share), true);
            words.message(&format!("Downloaded {} of {} {label}…", done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1, asks.len()));
            r
        })
    };
    sp.stop(format!("Downloaded {} {label}", asks.len()));
    out
}

/// What came of putting a source's skills in place.
#[derive(Default)]
pub struct Outcome { pub installed: Vec<Put>, pub failed: Vec<String>, pub error: Option<String> }
/// Changes which skills are taken, or refuses.
pub type Pick<'a> = &'a dyn Fn(Vec<Skill>) -> R<Vec<Skill>>;
/// `installFetched`.
pub fn install(cx: &Cx, f: &Fetched, skills: &[String], p: &Placement, pick: Option<Pick>) -> Outcome {
    let found = match &f.got { Ok(g) => g, Err(e) => return Outcome { error: Some(e.msg.clone()), ..Outcome::default() } };
    let go = || -> R<Outcome> {
        let mut l: Vec<Skill> = if skills.is_empty() { found.skills.clone() } else { discover::select(&found.skills, skills).into_iter().cloned().collect() };
        if l.is_empty() { return Err("No matching skills found".into()) }
        if let Some(pick) = pick { l = pick(l)? }
        let done = place::install(cx, &l, p)?;
        let failed = done.iter().filter_map(|r| Some(format!("{} → {}: {}", r.skill, r.agent(), r.error.as_ref()?))).collect();
        Ok(Outcome { installed: record::installed(&l, &done)?, failed, error: None })
    };
    go().unwrap_or_else(|e| Outcome { error: Some(e.msg), ..Outcome::default() })
}

/// `installFromSource`: put in the project and recorded; with `frozen`, checked against that lock instead.
pub struct Project<'a> { pub skills: &'a [String], pub placement: Placement<'a>, pub pick: Option<Pick<'a>>, pub frozen: Option<&'a Json>, pub via: Option<&'a dyn Fn(&str) -> Option<String>>, /** Eve's subagents, as the lock has them. */ pub subs: Option<&'a [String]>, /** Whether the lock is written here, rather than by the caller. */ pub record: bool }
pub struct Installed { pub installed: Vec<String>, pub failed: Vec<String>, pub error: Option<String>, pub entries: Vec<(String, Obj)> }
pub fn install_project(cx: &Cx, f: &Fetched, o: &Project) -> Installed {
    let entry = |h: &str| -> Obj { obj! { "computedHash" => h } };
    let pick = |l: Vec<Skill>| -> R<Vec<Skill>> {
        let l = match o.pick { Some(p) => p(l)?, None => l };
        let Some(lock) = o.frozen else { return Ok(l) };
        let mut changes = Vec::new();
        for s in l.iter().filter(|s| s.site.is_none() || !o.placement.targets.is_empty()) { changes.extend(locks::change_reason(lock, &s.name, &entry(&record::hash(s, None)?))) }
        if changes.is_empty() { Ok(l) } else { Err(Error::from(locks::frozen_error(&changes))) }
    };
    let mut out = install(cx, f, o.skills, &o.placement, Some(&pick));
    let (mut error, mut entries) = (out.error.take(), vec![]);
    if let Some(lock) = o.frozen {
        let changes: Vec<String> = out.installed.iter().filter_map(|p| locks::change_reason(lock, &p.skill.name, &entry(&p.hash))).collect();
        if !changes.is_empty() { error = Some(locks::frozen_error(&changes)) }
    } else if let Ok(g) = &f.got && !out.installed.is_empty() {
        if let Some(subs) = o.subs.filter(|l| !l.is_empty()) { for p in &mut out.installed { p.subagents = Some(subs.to_vec()) } }
        entries = record::project_entries(&f.source, g, &out.installed, Extra { via: o.via, mode: None });
        if o.record && let Err(e) = locks::add_local(&cx.cwd, std::mem::take(&mut entries)) { error = Some(e.msg) }
    }
    Installed { entries, installed: out.installed.iter().map(|p| p.skill.name.clone()).collect(), failed: out.failed, error }
}
