//! `skills sync`: the skills that a project's packages ship or ask for, put
//! where its agents read them, and taken away with the package (the sync chunk).

use std::cell::RefCell;
use crate::disk as fs;

use crate::add::detected;
use crate::agents::{self, Agent};
use crate::args::{self, flag, flag_s, opt, opt_s, Opt, Takes};
use crate::batch::{self, Ask, Project};
use crate::config::Config;
use crate::cx::{agent_id, Cx};
use crate::discover::{entries, parse_skill_md, Skill};
use crate::fs::{exists, Error, R};
use crate::gitignore::{self, candidate, Change};
use crate::json::{Json, Obj};
use crate::path::{basename, dirname, relative, resolve, SEP};
use crate::place::{canonical, canonical_root, folder_name, install_for, remove, skips_agent_dir, Mode, Placed, Placement, Target};
use crate::output::{print_done, short, some_of};
use crate::prompt;
use crate::shipped::{self, Request, Shipped};
use crate::targets::{self, choose_beside_universal};
use crate::ui::{self, pc, Spinner};
use crate::{coded, glob, js, locks, obj, record};

type List = Vec<&'static Agent>;
#[derive(Clone, Copy, PartialEq)]
pub enum Ignore { Auto, Always, Never }

#[derive(Default)]
pub struct Options {
    pub yes: bool, pub copy: bool, pub symlink: bool, pub dry: bool, pub no_cleanup: bool, pub no_remote: bool, pub recursive: bool,
    pub frozen: Option<bool>, pub(crate) gitignore: Option<Ignore>, pub no_telemetry: bool, pub no_config: bool,
    pub agents: Option<Vec<String>>, pub include: Vec<String>, pub exclude: Vec<String>,
}
const MODES: &str = "'auto', 'always', or 'never'";
const SPEC: [Opt; 16] = [
    flag_s("yes", 'y'), flag("copy"), flag("symlink"), flag("dry-run"), flag("no-cleanup"), flag("no-remote"), flag("frozen-lockfile"), flag("no-frozen-lockfile"), opt("gitignore", Takes::One(MODES)), flag("no-gitignore"),
    flag("no-telemetry"), flag("no-config"), flag_s("recursive", 'r'), opt_s("agent", 'a', Takes::List("an agent name")), opt("include", Takes::List("a pattern")), opt("exclude", Takes::List("a pattern")),
];
/// `parseSyncOptions`.
pub fn parse(args: &[String]) -> R<Options> {
    let mut given: Vec<String> = Vec::new();
    // Which of `--gitignore` and `--no-gitignore` came last.
    let mut never = None;
    let mut after = false;
    for (i, a) in args.iter().enumerate() {
        after = after || a == "--";
        if after { given.push(a.clone()); continue }
        if a == "--gitignore" {
            never = Some(false);
            given.push(if args.get(i + 1).is_none_or(|n| n.is_empty() || n.starts_with('-')) { "--gitignore=always".into() } else { a.clone() });
            continue;
        }
        if a.starts_with("--gitignore=") { never = Some(false) } else if a == "--no-gitignore" || a.starts_with("--no-gitignore=") { never = Some(true) }
        given.push(a.clone());
    }
    let p = args::parse(&given, &SPEC, false).check()?;
    let mut mode = None;
    for m in p.list("gitignore").unwrap_or_default() {
        mode = Some(match m.as_str() { "auto" => Ignore::Auto, "always" | "true" | "on" => Ignore::Always, "never" | "false" | "off" => Ignore::Never, _ => return Err(coded!(SKILLS_INVALID_OPTION_VALUE, "--gitignore must be {MODES}")) });
    }
    Ok(Options {
        yes: p.has("yes"), copy: p.has("copy"), symlink: p.has("symlink"), dry: p.has("dry-run"), no_cleanup: p.has("no-cleanup"), no_remote: p.has("no-remote"), recursive: p.has("recursive"),
        frozen: if p.has("no-frozen-lockfile") { Some(false) } else if p.has("frozen-lockfile") { Some(true) } else { None },
        gitignore: if never == Some(true) { Some(Ignore::Never) } else { mode }, no_telemetry: p.has("no-telemetry"), no_config: p.has("no-config"),
        agents: p.list("agent"), include: p.list("include").unwrap_or_default(), exclude: p.list("exclude").unwrap_or_default(),
    })
}

fn text<'a>(e: &'a Json, k: &str) -> Option<&'a str> { e.get(k).and_then(Json::as_str) }
/// `isOwnedBySync`.
fn owned(e: Option<&Json>) -> bool { e.is_some_and(|e| text(e, "sourceType") == Some("node_modules") || e.get("via").is_some()) }
fn in_modules(p: &str) -> bool { p.split(SEP).any(|s| s == "node_modules") }
fn link_target(p: &str) -> Option<String> { fs::read_link(p).ok().map(|t| resolve(&[&dirname(p), &t.to_string_lossy()])) }
/// `linksIntoNodeModules`.
fn linked(p: &str) -> bool { link_target(p).is_some_and(|t| in_modules(&t)) }
/// `matchesSkillPatterns`.
fn matches(package: &str, skill: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| { let (a, b) = p.split_once('#').unwrap_or((p, "**")); glob::matches(package, a) && glob::matches(&folder_name(skill), b) })
}
fn rel(cx: &Cx, p: &str) -> String { relative(&cx.cwd, p).replace(SEP, "/") }
/// `recordPathDirFlag`.
fn note_path(l: &mut Vec<gitignore::Path>, rel: String, is_dir: bool) { if !rel.is_empty() && !rel.starts_with("..") { candidate(l, rel, is_dir) } }
/// `warnSkippedSkill`.
fn skipped(name: &str, why: &str, package: Option<&str>) { ui::warning(format!("Skipped {}{}: {why}", pc::cyan(name), package.map(|p| format!(" {}", pc::dim(format!("from {p}")))).unwrap_or_default())) }

/// `getSkillDestinations`: the shared copy's place, then every agent's.
fn places(cx: &Cx, name: &str, l: &[&'static Agent]) -> R<Vec<String>> {
    let mut all = vec![canonical(cx, false, name)?];
    for a in l { all.push(Target::from(*a).path(cx, false, name)?) }
    js::unique(&mut all);
    Ok(all)
}
/// `matchesSyncHash`.
fn as_locked(at: &str, e: Option<&Json>) -> bool {
    let hashes: Vec<&str> = e.map(|e| ["computedHash", "eveHash"].iter().filter_map(|k| text(e, k)).filter(|h| !h.is_empty()).collect()).unwrap_or_default();
    !hashes.is_empty() && locks::folder_hash(at, None).is_ok_and(|h| hashes.contains(&h.as_str()))
}
/// `foreignDestReason`: why what is there isn't sync's to replace.
fn foreign(cx: &Cx, at: &str, own: &str, e: Option<&Json>) -> Option<String> {
    let m = fs::symlink_metadata(at).ok()?;
    if m.is_symlink() {
        let t = link_target(at)?;
        return (!in_modules(&t) && t != own).then(|| format!("{} is a symlink to {}", short(cx, at), short(cx, &t)));
    }
    if owned(e) && (basename(at).is_ascii() || as_locked(at, e)) { return None }
    Some(format!("{} already exists and was not installed by sync", short(cx, at)))
}
/// `isUnmanagedRepoDir`: a folder in the open that isn't what was installed.
fn unmanaged(cx: &Cx, at: &str, e: Option<&Json>) -> bool {
    !relative(&cx.cwd, at).starts_with('.') && fs::symlink_metadata(at).is_ok_and(|m| !m.is_symlink()) && !as_locked(at, e)
}
/// `blockedReason`.
fn blocked(cx: &Cx, name: &str, l: &[&'static Agent], e: Option<&Json>) -> R<Option<String>> {
    if let Some(e) = e.filter(|e| !owned(Some(e))) { return Ok(Some(format!("installed with `{} add` from {}", crate::host::name(), text(e, "source").unwrap_or("")))) }
    let all = places(cx, name, l)?;
    Ok(all.iter().find_map(|p| foreign(cx, p, &all[0], e)))
}
/// `findLockEntry`: one that sync doesn't own first.
fn entry<'a>(lock: &'a Json, name: &str) -> Option<&'a Json> {
    let all: Vec<&Json> = locks::skills(lock).iter().filter(|(k, _)| folder_name(k) == name).map(|(_, e)| e).collect();
    all.iter().find(|e| !owned(Some(e))).or(all.first()).copied()
}
fn same_entries(a: &Json, b: &Json, name: &str) -> bool {
    let of = |l: &Json| -> Vec<(String, Json)> { let mut v: Vec<_> = locks::skills(l).iter().filter(|(k, _)| folder_name(k) == name).map(|(k, e)| (k.clone(), locks::sorted(e))).collect(); v.sort_by(|a, b| js::order(&a.0, &b.0)); v };
    of(a) == of(b)
}
/// `failOnFrozenLock`.
fn refuse(changes: &[String]) -> bool {
    if changes.is_empty() { return false }
    ui::error(locks::frozen_error(changes));
    ui::fail();
    true
}

/// `selectsLockedSkill`.
fn selects(want: &str, name: &str, e: &Json) -> bool { folder_name(want) == folder_name(text(e, "skillName").unwrap_or(name)) || want == text(e, "skillPath").and_then(|p| p.rsplit('/').nth(1)).unwrap_or(".") }
/// `requestsLockedSkill`.
fn requests(r: &Request, name: &str, e: &Json) -> bool { r.locked(e) && (r.skills.is_empty() || r.skills.iter().any(|w| selects(w, name, e))) }

struct Stale { name: String, key: Option<String> }
/// A skill already fetched from a git source, and the agents that don't have it yet.
struct Cached { skill: Skill, source: String, agents: List }
/// What the `.gitignore` is told of beside what is on disk.
#[derive(Default)]
struct More { dry: bool, active: Vec<String>, pruned: Vec<String>, pruned_paths: Vec<String>, planned: Vec<gitignore::Path> }

struct Sync<'a> { cx: &'a Cx, o: &'a Options, frozen: bool, ignore: Ignore, lock: Json }
impl Sync<'_> {
    fn allowed(&self, package: &str, skill: &str) -> bool { (self.o.include.is_empty() || matches(package, skill, &self.o.include)) && !(!self.o.exclude.is_empty() && matches(package, skill, &self.o.exclude)) }
    /// `remoteAllowsSkill`.
    fn allows(&self, r: &Request, skill: &str) -> bool { r.declarers.iter().any(|p| self.allowed(p, skill)) }
    /// `filterRemoteRequests`.
    fn wanted(&self, l: Vec<Request>) -> Vec<Request> {
        let named = |p: &str, pattern: &str| glob::matches(p, pattern.split('#').next().unwrap_or(""));
        l.into_iter().filter_map(|mut r| {
            r.declarers.retain(|n| (self.o.include.is_empty() || self.o.include.iter().any(|p| named(n, p))) && !self.o.exclude.iter().any(|p| !p.contains('#') && glob::matches(n, p)));
            r.via = r.declarers.first()?.clone();
            if r.skills.is_empty() { return Some(r) }
            let keep: Vec<String> = r.skills.iter().filter(|n| self.allows(&r, n)).cloned().collect();
            (!keep.is_empty()).then_some(Request { skills: keep, ..r })
        }).collect()
    }
    fn entry(&self, key: &str) -> Option<&Json> { locks::skills(&self.lock).get(key) }

    /// `syncGitignore`.
    fn gitignore(&self, more: More) {
        if self.ignore == Ignore::Never || self.ignore == Ignore::Auto && self.frozen { return }
        let go = || -> R<()> {
            let cx = self.cx;
            let lock = locks::read_local(&cx.cwd).unwrap_or_else(|_| self.lock.clone());
            let (mut active, mut kept): (Vec<String>, Vec<String>) = (vec![], vec![]);
            let mut by_name: Vec<(String, &Json)> = Vec::new();
            for (k, e) in locks::skills(&lock).iter() { let n = folder_name(k); by_name.retain(|(x, _)| *x != n); by_name.push((n.clone(), e)); if owned(Some(e)) { active.push(n) } else { kept.push(n) } }
            let base = canonical_root(&cx.cwd);
            for e in entries(&base).unwrap_or_default() { if linked(&crate::join!(base, e.name)) { active.push(e.name) } }
            active.extend(more.active.iter().map(|n| folder_name(n)));
            if more.dry { let gone: Vec<String> = more.pruned.iter().map(|n| folder_name(n)).collect(); active.retain(|n| !gone.contains(n)) }
            js::unique(&mut active);
            let all: List = agents::all().iter().collect();
            let mut paths: Vec<gitignore::Path> = Vec::new();
            for n in &active {
                let dests = places(cx, n, &all)?;
                let e = by_name.iter().find(|(x, _)| x == n).map(|(_, e)| *e);
                for d in &dests {
                    let Ok(m) = fs::symlink_metadata(d) else { continue };
                    if gitignore::behind_link(d, &cx.cwd) { continue }
                    if foreign(cx, d, &dests[0], e).is_none() { note_path(&mut paths, rel(cx, d), m.is_dir()) }
                }
            }
            for (r, d) in &more.planned { note_path(&mut paths, r.clone(), *d) }
            let mut known: Vec<String> = vec![rel(cx, &base)];
            known.extend(agents::all().iter().map(|a| a.project.trim_end_matches('/').to_string()));
            let keep = |p: &str, m: Option<&fs::Metadata>| -> Option<bool> {
                let (dir, name) = p.rsplit_once('/').unwrap_or((".", p));
                if !known.iter().any(|k| k == dir) { return Some(m.is_some_and(fs::Metadata::is_dir)) }
                if let Some(m) = m { return if more.dry && more.pruned_paths.iter().any(|x| x == p) { None } else { Some(m.is_dir()) } }
                [&active, &kept].iter().any(|l| l.iter().any(|n| n == name)).then_some(false)
            };
            let done = gitignore::reconcile(&Change { cwd: &cx.cwd, paths: &paths, keep: &keep, dry: more.dry, only_git: self.ignore == Ignore::Auto })?;
            gitignore::say(&done, more.dry);
            Ok(())
        };
        if let Err(e) = go() { ui::warning(format!("Could not update .gitignore: {}", e.msg)) }
    }

    /// `processStaleSkills`: with `apply`, taken away; else the paths that would be. Also the names left because their lock entry changed meanwhile.
    fn prune(&self, l: &[Stale], apply: bool) -> R<(Vec<String>, Vec<String>)> {
        let (cx, mut paths, mut left) = (self.cx, vec![], vec![]);
        if l.is_empty() { return Ok((paths, left)) }
        let now = if apply { locks::read_local(&cx.cwd)? } else { self.lock.clone() };
        let all: List = agents::all().iter().collect();
        for s in l {
            let e = s.key.as_ref().and_then(|k| self.entry(k));
            if apply && !same_entries(&now, &self.lock, &s.name) { left.push(s.name.clone()); continue }
            let dests = places(cx, &s.name, &all)?;
            for d in &dests {
                if fs::symlink_metadata(d).is_err() { continue }
                let not_ours = *d != dests[0] && unmanaged(cx, d, e);
                if apply {
                    if not_ours && owned(e) { ui::warn(&coded!(SKILLS_REMOVE_UNMANAGED_DIR_KEPT, "Kept {}: it is not an unmodified copy installed by skills", short(cx, d)).fix("Delete it by hand if you no longer need it")); continue }
                    if foreign(cx, d, &dests[0], e).is_none() { remove(d)? }
                } else if !not_ours && foreign(cx, d, &dests[0], e).is_none() { paths.push(rel(cx, d)) }
            }
            if apply {
                if let Some(k) = &s.key { locks::remove_local(&cx.cwd, k)?; }
                ui::info(format!("Removed {} {}", pc::cyan(&s.name), pc::dim("(no longer provided by a dependency)")));
            }
        }
        Ok((paths, left))
    }

    /// One package's skill in every agent's folder: Eve's as its own copy, the rest beside the shared one.
    fn install(&self, s: &Skill, list: &[&'static Agent], mode: Mode) -> Vec<Placed> {
        let (eves, others): (List, List) = list.iter().partition(|a| a.eve);
        let one = |a: &'static Agent, mode: Mode, creates: bool, ready: bool| install_for(self.cx, s, &Target::from(a), false, mode, creates, ready);
        let mut out: Vec<Placed> = Vec::new();
        let mut ready = false;
        for a in others {
            let r = one(a, mode, mode == Mode::Copy, ready);
            if mode != Mode::Copy { ready = ready || r.canonical.is_some() && r.wrote() }
            out.push(r);
        }
        // Last, as a copy takes longer than a link: what is shown for a skill is the first that was done.
        out.extend(eves.into_iter().map(|a| one(a, Mode::Copy, true, false)));
        out
    }
}

/// `runSync`.
pub fn run(cx: &Cx, o: &mut Options, cfg: &Config) -> R<()> {
    if !ui::in_flow() { return ui::flow(|| run(cx, o, cfg)) }
    let caller = cx.caller();
    if caller.is_some() { o.yes = true }
    ui::line("");
    match caller { Some(name) => detected(name, "installing"), None => ui::intro(pc::bg_cyan(pc::black(format!(" {} sync ", crate::host::name())))) }
    let mut sp = Spinner::new();
    sp.start("Scanning node_modules for skills…");
    let found = shipped::find(cx, o.recursive)?;
    if !found.errors.is_empty() {
        sp.stop(pc::red("Could not discover skills from package.json"));
        for e in &found.errors { ui::error(ui::format_error(e)) }
        ui::outro(pc::red("Fix the package.json error and run sync again."));
        ui::fail();
        return Ok(());
    }
    let ignore = o.gitignore.unwrap_or(match (cfg.flag("gitignore"), cfg.text("gitignore")) { (Some(false), _) => Ignore::Never, (_, Some("always")) => Ignore::Always, _ => Ignore::Auto });
    let frozen = o.frozen.unwrap_or_else(|| cx.ci());
    let mut me = Sync { cx, o, frozen, ignore, lock: Json::Null };
    let ships: Vec<Shipped> = found.skills.into_iter().filter(|s| me.allowed(&s.package, &s.skill.name)).collect();
    let remote = me.wanted(found.remote);
    sp.stop(if ships.is_empty() { pc::yellow("No skills found") } else { format!("Found {} skill{} in node_modules", pc::green(ships.len().to_string()), if ships.len() > 1 { "s" } else { "" }) });
    for w in &found.warnings { ui::warning(ui::format_error(w)) }
    me.lock = locks::read_local(&cx.cwd)?;

    let shipped_names: Vec<String> = ships.iter().map(|s| folder_name(&s.skill.name)).collect();
    let mut stale: Vec<Stale> = Vec::new();
    if !o.no_cleanup && !found.incomplete {
        let (mut old, mut current): (Vec<(String, String)>, Vec<String>) = (vec![], vec![]);
        for (k, e) in locks::skills(&me.lock).iter() {
            let still = remote.iter().any(|r| requests(r, k, e) && me.allows(r, k));
            let n = folder_name(k);
            if owned(Some(e)) && !(text(e, "sourceType") != Some("node_modules") && (o.no_remote || still)) { old.retain(|(x, _)| *x != n); old.push((n, k.clone())) } else { current.push(n) }
        }
        let mut names: Vec<String> = old.iter().map(|(n, _)| n.clone()).collect();
        let base = canonical_root(&cx.cwd);
        for e in entries(&base).unwrap_or_default() { if linked(&crate::join!(base, e.name)) { names.push(e.name) } }
        js::unique(&mut names);
        names.retain(|n| !shipped_names.contains(n) && !current.contains(n));
        names.sort_by(|a, b| js::order(a, b));
        stale = names.into_iter().map(|n| Stale { key: old.iter().find(|(x, _)| *x == n).map(|(_, k)| k.clone()), name: n }).collect();
        if frozen && refuse(&stale.iter().map(|s| format!("{} is no longer provided by a dependency", s.name)).collect::<Vec<_>>()) { return Ok(()) }
    }
    // Of each source, what isn't here yet; all of it when none is.
    let mut to_fetch: Vec<Request> = Vec::new();
    for r in remote.iter().filter(|_| !o.no_remote) {
        let (mut here, mut away): (Vec<(&String, &Json)>, Vec<String>) = (vec![], vec![]);
        for (n, e) in locks::skills(&me.lock).iter().filter(|(n, e)| requests(r, n, e) && me.allows(r, n)) {
            if exists(&crate::join!(canonical(cx, false, n)?, "SKILL.md")) { here.push((n, e)) } else { away.push(text(e, "skillName").unwrap_or(n).into()) }
        }
        if here.is_empty() { to_fetch.push(r.clone()); continue }
        if !r.skills.is_empty() { away = r.skills.iter().filter(|w| !here.iter().any(|(n, e)| selects(w, n, e))).cloned().collect() }
        if !away.is_empty() { to_fetch.push(Request { skills: away, ..r.clone() }) }
    }
    let mut cached: Vec<Cached> = Vec::new();
    if !o.no_remote {
        for (n, e) in locks::skills(&me.lock).iter() {
            let known = remote.iter().any(|r| requests(r, n, e) && me.allows(r, n));
            if shipped_names.contains(&folder_name(n)) || !known { continue }
            if let Some(skill) = parse_skill_md(&crate::join!(canonical(cx, false, n)?, "SKILL.md"), cx.internal(), false) { cached.push(Cached { skill, source: text(e, "source").unwrap_or("").into(), agents: vec![] }) }
        }
    }
    let any = !ships.is_empty() || !to_fetch.is_empty() || !cached.is_empty();
    if !any && stale.is_empty() {
        me.gitignore(More { dry: o.dry, ..More::default() });
        ui::outro(pc::dim("Nothing to sync."));
        return Ok(());
    }
    for s in &ships {
        ui::info(format!("{} {}", pc::cyan(&s.skill.name), pc::dim(format!("from {}", s.package))));
        ui::message(pc::dim(format!("  {}", s.skill.description)));
    }
    let list = if any { choose(cx, o, cfg, caller.and_then(agent_id), &mut sp)? } else { vec![] };

    // Of the packages that ship a skill of one name, the one closest to the project.
    let mut by_name: Vec<(&String, Vec<&Shipped>)> = Vec::new();
    for (n, s) in shipped_names.iter().zip(&ships) { match by_name.iter_mut().find(|(x, _)| *x == n) { Some((_, l)) => l.push(s), None => by_name.push((n, vec![s])) } }
    let mut install: Vec<&Shipped> = Vec::new();
    for (n, l) in &by_name {
        let min = l.iter().map(|s| s.depth).min().unwrap_or(0);
        let (first, others): (Vec<&Shipped>, Vec<&Shipped>) = l.iter().partition(|s| s.depth == min);
        for s in others { skipped(&s.skill.name, &format!("{} is closer to the project", first[0].package), Some(&s.package)) }
        if first.len() > 1 {
            let all = first.iter().map(|s| s.package.as_str()).collect::<Vec<_>>().join(", ");
            for s in first { skipped(&s.skill.name, &format!("shipped by {all}; drop this one with --exclude {}#{n}", s.package), Some(&s.package)) }
            continue;
        }
        let e = locks::skills(&me.lock).iter().filter(|(k, _)| folder_name(k) == **n).map(|(_, e)| e).next_back();
        match blocked(cx, n, &list, e)? { Some(why) => skipped(&first[0].skill.name, &why, Some(&first[0].package)), None => install.push(first[0]) }
    }
    let mut again: Vec<Cached> = Vec::new();
    for mut c in cached {
        for a in &list { if !exists(&Target::from(*a).path(cx, false, &c.skill.name)?) { c.agents.push(a) } }
        if c.agents.is_empty() { continue }
        match blocked(cx, &c.skill.name, &c.agents, me.entry(&c.skill.name))? { Some(why) => skipped(&c.skill.name, &why, None), None => again.push(c) }
    }
    if frozen {
        let mut changes = Vec::new();
        for s in &install { changes.extend(locks::change_reason(&me.lock, &s.skill.name, &obj! { "computedHash" => locks::folder_hash(&s.skill.path, None)? }.maybe("version", s.version.as_deref()))) }
        if refuse(&changes) { return Ok(()) }
    }
    let installs = !install.is_empty() || !to_fetch.is_empty() || !again.is_empty();
    if !installs && stale.is_empty() {
        me.gitignore(More { dry: o.dry, ..More::default() });
        ui::line("");
        ui::outro(pc::yellow("Nothing to sync."));
        return Ok(());
    }
    let mode = if o.copy || !o.symlink && cfg.text("mode") == Some("copy") { Mode::Copy } else { Mode::Link };
    let mut lines: Vec<String> = stale.iter().map(|s| format!("{} {} {}", if o.dry { "Would remove" } else { "Remove" }, pc::cyan(&s.name), pc::dim("(no longer provided by a dependency)"))).collect();
    for s in &install {
        let arrow = format!("{} {} {}", short(cx, &canonical(cx, false, &s.skill.name)?), if mode == Mode::Link { "→" } else { "copied from" }, short(cx, &s.skill.path));
        lines.extend([format!("{} {}", pc::cyan(&s.skill.name), pc::dim(format!("← {}", s.package))), format!("  {}", pc::dim(arrow))]);
    }
    for r in &to_fetch { lines.push(format!("{} {}", pc::cyan(record::project_source(&r.source)), pc::dim(format!("← {} (remote)", r.via)))) }
    for c in &again { lines.push(format!("{} {}", pc::cyan(&c.skill.name), pc::dim(format!("← {} (cached), {} to {}", c.source, if mode == Mode::Copy { "copy" } else { "link" }, some_of(&c.agents.iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), 5))))) }
    ui::line("");
    ui::note(&lines.join("\n"), "Sync Summary");

    if o.dry {
        let (mut planned, mut names): (Vec<gitignore::Path>, Vec<String>) = (vec![], vec![]);
        let mut plan = |p: String, is_dir: bool| if !gitignore::behind_link(&p, &cx.cwd) { note_path(&mut planned, rel(cx, &p), is_dir) };
        for s in &install {
            names.push(folder_name(&s.skill.name));
            for a in &list {
                let copy = a.eve || mode == Mode::Copy;
                if !copy { plan(canonical(cx, false, &s.skill.name)?, false) }
                if !skips_agent_dir(cx, a, false, copy) { plan(Target::from(*a).path(cx, false, &s.skill.name)?, copy) }
            }
        }
        for c in &again { names.push(folder_name(&c.skill.name)); for a in &c.agents { plan(Target::from(*a).path(cx, false, &c.skill.name)?, mode == Mode::Copy) } }
        let (pruned_paths, _) = me.prune(&stale, false)?;
        me.gitignore(More { dry: true, active: names, pruned: stale.iter().map(|s| s.name.clone()).collect(), pruned_paths, planned });
        ui::outro(pc::dim("Dry run — nothing changed."));
        return Ok(());
    }
    if !o.yes && prompt::confirm("Proceed with sync?", true) != Some(true) { ui::cancel("Sync cancelled"); return Ok(()) }
    let (_, left) = me.prune(&stale, true)?;
    if !installs {
        me.gitignore(More::default());
        ui::outro(pc::green("Done!"));
        return Ok(());
    }
    // What the lock says may have changed while the question was open.
    me.lock = locks::read_local(&cx.cwd)?;
    let still = |name: &str, l: &[&'static Agent], package: Option<&str>| -> R<bool> { let n = folder_name(name); Ok(match blocked(cx, &n, l, entry(&me.lock, &n))? { Some(why) => { skipped(name, &why, package); false } None => true }) };
    let mut keep = Vec::new();
    for c in again { if still(&c.skill.name, &c.agents, None)? { keep.push(c) } }
    let mut now = Vec::new();
    for s in install { if still(&s.skill.name, &list, Some(&s.package))? { now.push(s) } }

    sp.start("Syncing skills…");
    let mut done: Vec<(String, Placed)> = Vec::new();
    for c in &keep { for a in &c.agents { done.push((c.source.clone(), install_for(cx, &c.skill, &Target::from(*a), false, if mode == Mode::Copy { Mode::Copy } else { Mode::Symlink }, true, false))) } }
    for s in &now { done.extend(me.install(&s.skill, &list, mode).into_iter().map(|r| (s.package.clone(), r))) }
    sp.stop("Sync complete");
    let good: Vec<&(String, Placed)> = done.iter().filter(|(_, r)| r.ok()).collect();
    let bad: Vec<&(String, Placed)> = done.iter().filter(|(_, r)| !r.ok()).collect();
    if !frozen {
        let made: Vec<(String, Obj)> = now.iter().filter(|s| good.iter().any(|(_, r)| r.skill == s.skill.name)).filter_map(|s| {
            let hash = locks::folder_hash(&s.skill.path, None).ok()?;
            let eve = match good.iter().find(|(_, r)| r.skill == s.skill.name && r.target.agent.eve) { Some((_, r)) => Some(locks::folder_hash(&r.path, None).ok()?), None => None };
            Some((s.skill.name.clone(), obj! { "source" => s.package.as_str(), "sourceType" => "node_modules", "skillPath" => s.md.as_str() }.maybe("version", s.version.as_deref()).maybe("via", s.via.as_deref()).with("computedHash", hash.as_str()).maybe("eveHash", eve.filter(|h| *h != hash))))
        }).collect();
        let _ = locks::add_local(&cx.cwd, made);
    }
    let mut active: Vec<String> = good.iter().map(|(_, r)| r.skill.clone()).collect();
    let claimed = RefCell::new(shipped_names);
    active.extend(me.fetch(&to_fetch, &list, mode == Mode::Copy, &left, &claimed)?);
    me.gitignore(More { active, ..More::default() });
    ui::line("");
    if !good.is_empty() {
        let mut by: Vec<&(String, Placed)> = Vec::new();
        for r in &good { if !by.iter().any(|b| b.1.skill == r.1.skill) { by.push(r) } }
        let lines: Vec<String> = by.iter().flat_map(|(p, r)| [Some(format!("{} {} {}", pc::green("✓"), r.skill, pc::dim(format!("← {p}")))), r.canonical.as_ref().map(|c| format!("  {}", pc::dim(short(cx, c))))]).flatten().collect();
        ui::note(&lines.join("\n"), &pc::green(format!("Synced {} skill{}", by.len(), if by.len() == 1 { "" } else { "s" })));
    }
    if !bad.is_empty() {
        ui::fail();
        ui::line("");
        ui::error(pc::red(format!("Failed to install {}", bad.len())));
        for (_, r) in bad { ui::message(format!("  {} {} → {}: {}", pc::red("✗"), r.skill, r.target.agent.name, pc::dim(r.error.as_deref().unwrap_or("")))) }
    }
    ui::line("");
    print_done(None);
    Ok(())
}

impl Sync<'_> {
    /// The git sources packages ask for: fetched and installed; the names. `left`: skills whose lock entry changed; `claimed`: names this sync has given out.
    fn fetch(&self, l: &[Request], list: &[&'static Agent], copy: bool, left: &[String], claimed: &RefCell<Vec<String>>) -> R<Vec<String>> {
        let (cx, mut names) = (self.cx, vec![]);
        // With the lock held as it is, each commit it names is fetched for the skills that are from it.
        let mut asks: Vec<(&Request, Ask)> = Vec::new();
        for r in l {
            let mine: Vec<(&String, &Json)> = if self.frozen { locks::skills(&self.lock).iter().filter(|(n, e)| requests(r, n, e)).collect() } else { vec![] };
            if mine.is_empty() || !r.skills.iter().all(|w| mine.iter().any(|(n, e)| selects(w, n, e))) { asks.push((r, Ask::new(r.source.clone(), r.skills.clone()))); continue }
            let mut by: Vec<(Option<&str>, Vec<String>)> = Vec::new();
            for (n, e) in mine { let (c, name) = (text(e, "commit"), text(e, "skillName").unwrap_or(n).to_string()); match by.iter_mut().find(|(x, _)| *x == c) { Some((_, l)) => l.push(name), None => by.push((c, vec![name])) } }
            for (c, skills) in by { asks.push((r, Ask::new(crate::parse::Source { git_ref: c.map(String::from).or(r.source.git_ref.clone()), ..r.source.clone() }, skills))) }
        }
        let got = batch::fetch_all(cx, &asks.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>());
        for ((r, a), f) in asks.iter().zip(&got) {
            let label = record::project_source(&r.source);
            let pick = |found: Vec<Skill>| -> R<Vec<Skill>> {
                let mut out = Vec::new();
                for s in found {
                    let base = folder_name(&s.name);
                    if !self.allows(r, &base) { continue }
                    let renamed = locks::skills(&self.lock).iter().find(|(_, e)| text(e, "skillName").is_some_and(|n| folder_name(n) == base) && r.locked(e)).map(|(k, _)| k.clone());
                    let s = match renamed { Some(n) => s.renamed(&n), None => s };
                    let n = folder_name(&s.name);
                    let why = blocked(cx, &n, list, entry(&self.lock, &n))?.or_else(|| left.contains(&n).then(|| "ownership changed while waiting for confirmation".into()));
                    let why = if claimed.borrow().contains(&n) { Some("another source in this sync provides it".into()) } else { why };
                    match why { Some(w) => ui::warning(format!("Skipped {} from {label}: {w}", pc::cyan(&n))), None => { claimed.borrow_mut().push(n); out.push(s) } }
                }
                Ok(out)
            };
            let via = |_: &str| Some(r.via.clone());
            let done = batch::install_project(cx, f, &Project { skills: &a.skills, placement: Placement::project(list, if copy { Mode::Copy } else { Mode::Symlink }, None), pick: Some(&pick), frozen: self.frozen.then_some(&self.lock), via: Some(&via), subs: None, record: true });
            if let Some(e) = done.error { ui::error(format!("Failed to install from {}: {e}", pc::cyan(&label))); ui::fail(); continue }
            if !done.installed.is_empty() { ui::success(format!("Installed {} from {label}", done.installed.iter().map(pc::cyan).collect::<Vec<_>>().join(", "))) }
            names.extend(done.installed);
            for e in &done.failed { ui::error(e) }
            if !done.failed.is_empty() { ui::fail() }
        }
        Ok(names)
    }
}

/// The agents to install for.
fn choose(cx: &Cx, o: &Options, cfg: &Config, caller: Option<&'static str>, sp: &mut Spinner) -> R<List> {
    let ok = |l: List| -> List { l.into_iter().filter(|a| cfg.allows(a.id)).collect() };
    let universal: List = agents::all().iter().filter(|a| a.in_universal_list()).collect();
    if let Some(id) = caller.filter(|_| o.agents.as_ref().is_none_or(Vec::is_empty)) {
        let mut l: List = agents::find(id).into_iter().collect();
        l.extend(universal);
        js::unique(&mut l);
        let l = ok(l);
        if l.is_empty() { ui::error(ui::format_error(&crate::remove::no_agents())); return Err(Error::exit(1)) }
        return Ok(l);
    }
    let named = o.agents.clone().or_else(|| cfg.list("agents.default").filter(|l| !l.is_empty()));
    if let Some(l) = named.filter(|l| !l.is_empty()) {
        if l.iter().any(|a| a == "*") { let all = ok(agents::all().iter().collect()); ui::info(format!("Installing to all {} agents", all.len())); return Ok(all) }
        if let Err(e) = targets::check(&l, cfg) { ui::error(ui::format_error(&e)); return Err(Error::exit(1)) }
        return Ok(l.iter().filter_map(|a| agents::find(a)).collect());
    }
    sp.start("Loading agents…");
    let found = ok(agents::detected(cx));
    if found.len() > 1 { sp.stop(format!("Detected {} agents: {}", found.len(), some_of(&found.iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), 5))) } else { sp.clear() }
    if found.is_empty() && o.yes { ui::info("Installing to universal agents"); return Ok(ok(universal)) }
    if found.len() == 1 || o.yes { let mut l = found; l.extend(ok(universal)); js::unique(&mut l); return Ok(l) }
    let others: List = ok(agents::all().iter().filter(|a| !a.universal()).collect()).into_iter().filter(|a| found.is_empty() || found.contains(a)).collect();
    let usual: List = found.iter().filter(|a| !a.in_universal_list()).copied().collect();
    let Some(l) = choose_beside_universal(cx, &others, &universal, false, &usual, true) else { ui::cancel("Sync cancelled"); return Err(Error::exit(0)) };
    Ok(ok(l))
}
