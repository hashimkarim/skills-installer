//! `skills install` with no source: the project's skills put back as
//! skills-lock.json has them (the install chunk).

use crate::agents::{self, Agent};
use crate::args::{self, flag, opt_s, Opt, Takes};
use crate::batch::{self, Ask, Fetched, Project};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::{sanitize_metadata, Skill};
use crate::fs::{exists, real, R};
use crate::json::{Json, Obj};
use crate::lineage::{self, text};
use crate::parse::{self, Kind, Source};
use crate::place::{canonical, install_for, Mode, Placement};
use crate::output::some_of;
use crate::remove::with_real_parent;
use crate::resolve::Resolved;
use crate::ui::{self, pc};
use crate::update::At;
use crate::{coded, js, locks, sync, targets, update};

#[derive(Default)]
pub struct Options { agents: Vec<String>, copy: bool, dry: bool, frozen: Option<bool>, force: bool, pub no_config: bool, pub no_telemetry: bool }
const SPEC: [Opt; 8] = [opt_s("agent", 'a', Takes::List("an agent name")), flag("copy"), flag("dry-run"), flag("frozen-lockfile"), flag("no-frozen-lockfile"), flag("force"), flag("no-config"), flag("no-telemetry")];
/// `parseInstallOptions`.
pub fn parse(args: &[String]) -> R<Options> {
    let p = args::parse(args, &SPEC, false).check()?;
    Ok(Options { agents: p.list("agent").unwrap_or_default(), copy: p.has("copy"), dry: p.has("dry-run"), frozen: if p.has("no-frozen-lockfile") { Some(false) } else if p.has("frozen-lockfile") { Some(true) } else { None }, force: p.has("force"), no_config: p.has("no-config"), no_telemetry: p.has("no-telemetry") })
}

/// `resolveRestoreAgents`.
fn agents_for(cx: &Cx, cfg: &Config, named: &[String]) -> R<Vec<&'static Agent>> {
    let ok = |a: &&'static Agent| cfg.allows(a.id);
    if named.iter().any(|a| a == "*") { return Ok(agents::all().iter().filter(ok).collect()) }
    let find = |l: &[String]| -> Vec<&'static Agent> { l.iter().filter_map(|a| agents::find(a)).collect() };
    let mut l: Vec<&'static Agent> = if !named.is_empty() { targets::check(named, cfg)?; find(named) }
        else if let Some(d) = cfg.list("agents.default").filter(|d| !d.is_empty()) { find(&d).into_iter().filter(ok).collect() }
        else {
            let last = locks::last_agents(cx).ok().flatten().map(|l| find(&l)).unwrap_or_default();
            if last.is_empty() { agents::detected(cx) } else { last }.into_iter().filter(ok).collect()
        };
    l.extend(agents::all().iter().filter(|a| a.in_universal_list()).filter(ok));
    js::unique(&mut l);
    Ok(l)
}

/// Skills put back from one source, at one commit.
struct Group { key: String, source: String, /** The ref the lock names, where a commit is fetched in its place. */ locked: Option<Option<String>>, copy: bool, download: bool, /** From a website. */ site: bool, subs: Option<Vec<String>>, names: Vec<String> }

/// `selectLockedSkills`: the locked skills among those a source has now, which are gone or could be several, and which moved (from there to there).
#[derive(Default)]
struct Selected { skills: Vec<Skill>, lost: Vec<String>, unclear: Vec<String>, moved: Vec<(String, String)> }
fn select(found: &[Skill], at: &Resolved, names: &[String], all: &Obj) -> Selected {
    let there: Vec<At> = found.iter().filter_map(|s| Some(At { path: lineage::tidy(&at.source_path(s).filter(|p| !p.is_empty())?), skill: s.clone() })).collect();
    let own = |n: &str| all.get(n).map_or(n.to_string(), |e| lineage::source_name(e, n).into());
    let to = |s: &Skill, n: &str| if s.name == n { s.clone() } else { s.clone().renamed(n) };
    let now = update::locate(names, all, &there);
    let mut out = Selected { lost: now.gone, unclear: now.unclear, ..Selected::default() };
    for (n, path) in now.at {
        let Some(a) = there.iter().rev().find(|a| a.path == lineage::tidy(&path)) else { out.lost.push(n); continue };
        out.skills.push(to(&a.skill, &n));
        if all.get(&n).and_then(|e| text(e, "skillPath")).is_some_and(|p| lineage::tidy(p) != lineage::tidy(&path)) { out.moved.push((n, path)) }
    }
    for n in names.iter().filter(|n| all.get(n).is_some_and(|e| text(e, "skillPath").is_none())) {
        match crate::discover::select(found, &[own(n)])[..] { [] => out.lost.push(n.clone()), [one] => out.skills.push(to(one, n)), _ => out.unclear.push(n.clone()) }
    }
    out
}
/// `linksToSharedCopy`.
fn links_to(at: &str, shared: &str) -> bool { crate::disk::symlink_metadata(at).is_ok_and(|m| m.is_symlink()) && with_real_parent(at) != with_real_parent(shared) && real(at) == real(shared) }

fn named(l: &[impl AsRef<str>]) -> String { l.iter().map(|n| pc::cyan(sanitize_metadata(n.as_ref()))).collect::<Vec<_>>().join(", ") }
fn count(n: usize) -> String { format!("{} skill{}", pc::cyan(n.to_string()), if n == 1 { "" } else { "s" }) }

/// `runInstallFromLock`.
pub fn run(cx: &Cx, o: &Options, cfg: &Config) -> R<()> {
    if !ui::in_flow() { return ui::flow(|| run(cx, o, cfg)) }
    let every = if o.copy { Some(Mode::Copy) } else { match cfg.text("mode") { Some("copy") => Some(Mode::Copy), Some("symlink") => Some(Mode::Symlink), _ => None } };
    let frozen = o.frozen.unwrap_or_else(|| cx.ci());
    let lock = if frozen || o.dry { locks::read_local(&cx.cwd)? } else { locks::read_local_and_migrate(&cx.cwd)? };
    let all = locks::skills(&lock);
    if all.is_empty() {
        if frozen { ui::error("Cannot install with --frozen-lockfile because skills-lock.json is absent or has no skills"); ui::fail(); return Ok(()) }
        ui::warning("No project skills found in skills-lock.json");
        ui::info(format!("Add project-level skills with {} (without {})", pc::cyan(crate::host::named("skills add <package>")), pc::cyan("-g")));
        return Ok(());
    }
    let list = match agents_for(cx, cfg, &o.agents) { Ok(l) => l, Err(e) => { ui::error(ui::format_error(&e)); ui::fail(); return Ok(()) } };
    let linked: Vec<&'static Agent> = list.iter().filter(|a| !a.universal()).copied().collect();
    let (mut shipped, mut there, mut modified, mut failed): (Vec<String>, Vec<String>, Vec<String>, Vec<String>) = Default::default();
    let mut groups: Vec<Group> = Vec::new();
    for (name, e) in all.iter() {
        if text(e, "sourceType") == Some("node_modules") { shipped.push(name.clone()); continue }
        if !o.force {
            match locks::state(e, &locks::installed_dir(name, &cx.cwd)) { locks::State::Tracked => { there.push(name.clone()); continue } locks::State::Modified => modified.push(name.clone()), locks::State::Missing => {} }
        }
        let download = text(e, "sourceType") == Some("download");
        let copy = every.map_or(text(e, "installMode") == Some("copy"), |m| m == Mode::Copy);
        let pinned = !download && text(e, "commit").is_some();
        let Some(source) = (if download { text(e, "sourceUrl").map(String::from) } else { lineage::clone_url(e).map(|u| lineage::with_ref(&u, text(e, "commit").or(text(e, "ref")))) }) else {
            ui::error(ui::format_error(&coded!(SKILLS_LOCK_MISSING_SOURCE_URL, "Cannot restore {}: skills-lock.json is missing sourceUrl for this generic Git source", pc::cyan(sanitize_metadata(name)))));
            failed.push(name.clone());
            continue;
        };
        let git_ref = e.get("ref").and_then(Json::as_str).map(String::from);
        let subs = e.get("subagents").and_then(Json::as_arr).map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect::<Vec<_>>());
        let kind = text(e, "sourceType").unwrap_or("");
        let key = format!("{copy}\n{kind}\n{source}\n{pinned}{}\n{subs:?}", git_ref.as_deref().filter(|_| pinned).unwrap_or(""));
        match groups.iter_mut().find(|g| g.key == key) { Some(g) => g.names.push(name.clone()), None => groups.push(Group { key, source, locked: pinned.then_some(git_ref), copy, download, site: kind == "well-known", subs, names: vec![name.clone()] }) }
    }
    if !there.is_empty() { ui::info(format!("{} already installed {}", count(there.len()), pc::dim("(use --force to reinstall)"))) }
    if !modified.is_empty() { ui::warning(format!("{} {} not match skills-lock.json; {} the locked version", named(&modified), if modified.len() == 1 { "does" } else { "do" }, if o.dry { "would restore" } else { "restoring" })) }
    let away = all.iter().count() - shipped.len() - there.len();
    if away > 0 { ui::info(format!("{} {} from skills-lock.json into {}", if o.dry { "Would restore" } else { "Restoring" }, count(away), pc::dim(".agents/skills/"))) }
    if !linked.is_empty() && (away > 0 || !there.is_empty()) { ui::info(format!("{} to {}", match (every, o.dry) { (Some(Mode::Copy), true) => "Would copy", (Some(Mode::Copy), _) => "Copying", (_, true) => "Would link", _ => "Linking" }, some_of(&linked.iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), 5))) }
    if o.dry {
        for g in groups.drain(..) { ui::message(format!("{} {}", named(&g.names), pc::dim(format!("from {}{}", sanitize_metadata(&g.source), if g.copy { " (copy)" } else { "" })))) }
    } else { link(cx, &there, all, &linked, every)? }

    let own = |n: &String| all.get(n).and_then(|e| text(e, "skillName")).unwrap_or(n).to_string();
    let mut asks = Vec::new();
    for g in &groups {
        let source = if g.download { Source { kind: Kind::Download, url: g.source.clone(), git_ref: None, subpath: None, skill: None } } else { parse::source(&g.source, &cx.cwd, &cx.env, None)? };
        let paths: Option<Vec<String>> = if g.site { None } else { g.names.iter().map(|n| text(all.get(n)?, "skillPath").map(String::from)).collect() };
        let mut paths = paths.unwrap_or_default();
        js::unique(&mut paths);
        asks.push(Ask { internal: Some(true), full_depth: (g.download && paths.is_empty()).then_some(true), skill_paths: paths, ..Ask::new(source, g.names.iter().map(own).collect()) });
    }
    let mut restored = 0;
    let mut entries: Vec<(String, Obj)> = Vec::new();
    let via = |n: &str| all.get(n).and_then(|e| text(e, "via")).map(String::from);
    for (g, f) in groups.iter().zip(batch::fetch_all(cx, &asks)) {
        // Recorded under the ref the lock names, not the commit that was asked for.
        let f = match &g.locked { Some(r) => Fetched { source: Source { git_ref: r.clone(), ..f.source }, got: f.got }, None => f };
        let chosen = std::cell::RefCell::new(Selected::default());
        let pick = |found: Vec<Skill>| -> R<Vec<Skill>> {
            let Ok(at) = &f.got else { return Ok(vec![]) };
            let mut s = select(&found, at, &g.names, all);
            let l = std::mem::take(&mut s.skills);
            *chosen.borrow_mut() = s;
            Ok(l)
        };
        let from = pc::cyan(sanitize_metadata(&g.source));
        let done = batch::install_project(cx, &f, &Project { skills: &[], placement: Placement::project(&list, if g.copy { Mode::Copy } else { Mode::Symlink }, g.subs.as_deref()), pick: Some(&pick), frozen: frozen.then_some(&lock), via: Some(&via), subs: g.subs.as_deref(), record: false });
        if let Some(e) = done.error { ui::error(format!("Failed to restore {} from {from}: {e}", named(&g.names))); failed.extend(g.names.clone()); continue }
        for (n, e) in done.entries { let mode = all.get(&n).and_then(|e| text(e, "installMode")); entries.push((n, e.maybe("installMode", mode))) }
        let chosen = chosen.into_inner();
        for (n, to) in &chosen.moved { ui::info(format!("{} moved to {}", pc::cyan(sanitize_metadata(n)), pc::dim(sanitize_metadata(to)))) }
        restored += done.installed.len();
        if !done.installed.is_empty() { ui::success(format!("Restored {}", named(&done.installed))) }
        if !chosen.lost.is_empty() { ui::error(format!("{} not found in {from}", named(&chosen.lost))); failed.extend(chosen.lost) }
        for n in chosen.unclear { ui::error(format!("Cannot restore {} from {from}: more than one skill in the source has that name", pc::cyan(sanitize_metadata(&n)))); failed.push(n) }
        for e in &done.failed { ui::error(e); ui::fail() }
    }
    if !frozen && !entries.is_empty() && let Err(e) = locks::add_local(&cx.cwd, entries) { ui::error(format!("Failed to update skills-lock.json: {}", ui::format_error(&e))); ui::fail() }
    if !frozen && !o.dry {
        match update::pin(cx, &there) {
            Ok(0) => {}
            Ok(n) => ui::info(format!("Recorded the installed commit for {} in skills-lock.json", count(n))),
            Err(e) => ui::warning(format!("Could not record installed commits: {}", ui::format_error(&e))),
        }
    }
    if !shipped.is_empty() {
        ui::info(format!("{} from node_modules", count(shipped.len())));
        let mut s = sync::Options { copy: o.copy, dry: o.dry, frozen: Some(frozen), yes: true, agents: Some(list.iter().map(|a| a.id.to_string()).collect()), ..sync::Options::default() };
        match sync::run(cx, &mut s, cfg) {
            Err(e) if e.exits().is_none() => { ui::error(format!("Failed to sync node_modules skills: {}", ui::format_error(&e))); failed.extend(shipped) }
            r => r?,
        }
    }
    if !failed.is_empty() {
        ui::error(format!("{} to restore {} skill{} from skills-lock.json: {}", if restored > 0 { format!("Restored {restored} skill{}; failed", if restored == 1 { "" } else { "s" }) } else { "Failed".into() }, failed.len(), if failed.len() == 1 { "" } else { "s" }, named(&failed)));
        ui::fail();
    }
    Ok(())
}
/// `linkInstalledSkills`: what is there already, given to the agents that don't have it.
fn link(cx: &Cx, names: &[String], all: &Obj, list: &[&'static Agent], every: Option<Mode>) -> R<()> {
    for n in names {
        let shared = canonical(cx, false, n)?;
        let skill = Skill { name: n.clone(), description: String::new(), path: shared.clone(), skill_md: "SKILL.md".into(), plugin_names: vec![], internal: false, metadata: None, repo_path: None, link_root: None, renamed_from: None, whole: false, site: None };
        let e = all.get(n);
        let mode = every.unwrap_or(if e.and_then(|e| text(e, "installMode")) == Some("copy") { Mode::Copy } else { Mode::Symlink });
        let subs: Option<Vec<String>> = e.and_then(|e| e.get("subagents")).and_then(Json::as_arr).map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect());
        for t in Placement::project(list, mode, subs.as_deref()).targets {
            let at = t.path(cx, false, n)?;
            if exists(&at) && !(mode == Mode::Copy && links_to(&at, &shared)) { continue }
            if let Some(e) = install_for(cx, &skill, &t, false, mode, true, false).error { ui::error(format!("Failed to link {} to {}: {e}", pc::cyan(sanitize_metadata(n)), t.agent.name)); ui::fail() }
        }
    }
    Ok(())
}
