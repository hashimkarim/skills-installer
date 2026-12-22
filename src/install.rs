//! `skills install` with no source: the project's skills put back as
//! skills-lock.json has them (the install chunk).

use crate::agents::{self, Agent};
use crate::args::{self, flag, opt_s, Opt, Takes};
use crate::batch::{self, Ask, Fetched, Project};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::Skill;
use crate::fs::{exists, R};
use crate::json::Json;
use crate::lineage::{self, text};
use crate::parse::{self, Kind, Source};
use crate::place::{canonical, install_for, Mode, Placement, Target};
use crate::ui::{self, pc};
use crate::{coded, js, locks, sync, targets, update};

#[derive(Default)]
pub struct Options { agents: Vec<String>, dry: bool, frozen: Option<bool>, force: bool, pub no_config: bool, pub no_telemetry: bool }
const SPEC: [Opt; 7] = [opt_s("agent", 'a', Takes::List("an agent name")), flag("dry-run"), flag("frozen-lockfile"), flag("no-frozen-lockfile"), flag("force"), flag("no-config"), flag("no-telemetry")];
/// `parseInstallOptions`.
pub fn parse(args: &[String]) -> R<Options> {
    let p = args::parse(args, &SPEC, false).check()?;
    Ok(Options { agents: p.list("agent").unwrap_or_default(), dry: p.has("dry-run"), frozen: if p.has("no-frozen-lockfile") { Some(false) } else if p.has("frozen-lockfile") { Some(true) } else { None }, force: p.has("force"), no_config: p.has("no-config"), no_telemetry: p.has("no-telemetry") })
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
struct Group { key: String, source: String, /** The ref the lock names, where a commit is fetched in its place. */ locked: Option<Option<String>>, copy: bool, download: bool, names: Vec<String> }

fn named(l: &[impl AsRef<str>]) -> String { l.iter().map(|n| pc::cyan(n.as_ref())).collect::<Vec<_>>().join(", ") }
fn count(n: usize) -> String { format!("{} skill{}", pc::cyan(n.to_string()), if n == 1 { "" } else { "s" }) }

/// `runInstallFromLock`.
pub fn run(cx: &Cx, o: &Options, cfg: &Config) -> R<()> {
    let frozen = o.frozen.unwrap_or_else(|| cx.ci());
    let lock = if frozen || o.dry { locks::read_local(&cx.cwd)? } else { locks::read_local_and_migrate(&cx.cwd)? };
    let all = locks::skills(&lock);
    if all.is_empty() {
        if frozen { ui::error("Cannot install with --frozen-lockfile because skills-lock.json is absent or has no skills"); ui::fail(); return Ok(()) }
        ui::warning("No project skills found in skills-lock.json");
        ui::info(format!("Add project-level skills with {} (without {})", pc::cyan("skills add <package>"), pc::cyan("-g")));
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
        let copy = text(e, "installMode") == Some("copy");
        let pinned = !download && text(e, "commit").is_some();
        let Some(source) = (if download { text(e, "sourceUrl").map(String::from) } else { lineage::project_source(e, text(e, "commit")) }) else {
            ui::error(ui::format_error(&coded!(SKILLS_LOCK_MISSING_SOURCE_URL, "Cannot restore {}: skills-lock.json is missing sourceUrl for this generic Git source", pc::cyan(name))));
            failed.push(name.clone());
            continue;
        };
        let git_ref = e.get("ref").and_then(Json::as_str).map(String::from);
        let key = format!("{copy}:{download}:{source}\n{}", git_ref.as_deref().filter(|_| pinned).unwrap_or(""));
        match groups.iter_mut().find(|g| g.key == key) { Some(g) => g.names.push(name.clone()), None => groups.push(Group { key, source, locked: pinned.then_some(git_ref), copy, download, names: vec![name.clone()] }) }
    }
    if !there.is_empty() { ui::info(format!("{} already installed {}", count(there.len()), pc::dim("(use --force to reinstall)"))) }
    if !modified.is_empty() { ui::warning(format!("{} {} not match skills-lock.json; {} the locked version", named(&modified), if modified.len() == 1 { "does" } else { "do" }, if o.dry { "would restore" } else { "restoring" })) }
    let away = all.iter().count() - shipped.len() - there.len();
    if away > 0 { ui::info(format!("{} {} from skills-lock.json into {}", if o.dry { "Would restore" } else { "Restoring" }, count(away), pc::dim(".agents/skills/"))) }
    if !linked.is_empty() && (away > 0 || !there.is_empty()) { ui::info(format!("{} to {}", if o.dry { "Would link" } else { "Linking" }, linked.iter().map(|a| a.name).collect::<Vec<_>>().join(", "))) }
    if o.dry {
        for g in groups.drain(..) { ui::message(format!("{} {}", named(&g.names), pc::dim(format!("from {}{}", g.source, if g.copy { " (copy)" } else { "" })))) }
    } else { link(cx, &there, all, &linked)? }

    let own = |n: &String| all.get(n).and_then(|e| text(e, "skillName")).unwrap_or(n).to_string();
    let mut asks = Vec::new();
    for g in &groups {
        let source = if g.download { Source { kind: Kind::Download, url: g.source.clone(), git_ref: None, subpath: None, skill: None } } else { parse::source(&g.source, &cx.cwd, &cx.env, None)? };
        asks.push(Ask { full_depth: g.download.then_some(true), ..Ask::new(source, g.names.iter().map(own).collect()) });
    }
    let mut restored = 0;
    for ((g, a), f) in groups.iter().zip(&asks).zip(batch::fetch_all(cx, &asks)) {
        // Recorded under the ref the lock names, not the commit that was asked for.
        let f = match &g.locked { Some(r) => Fetched { source: Source { git_ref: r.clone(), ..f.source }, got: f.got }, None => f };
        let rename = |found: Vec<Skill>| -> R<Vec<Skill>> {
            Ok(found.into_iter().flat_map(|s| {
                let mine: Vec<&String> = g.names.iter().filter(|n| own(n).to_lowercase() == s.name.to_lowercase()).collect();
                if mine.is_empty() { vec![s] } else { mine.into_iter().map(|n| if n.to_lowercase() == s.name.to_lowercase() { s.clone() } else { s.clone().renamed(n) }).collect() }
            }).collect())
        };
        let renames = g.names.iter().any(|n| all.get(n).is_some_and(|e| text(e, "skillName").is_some()));
        let done = batch::install_project(cx, &f, &Project { skills: &a.skills, placement: Placement::project(&list, if g.copy { Mode::Copy } else { Mode::Symlink }), pick: if renames { Some(&rename) } else { None }, frozen: frozen.then_some(&lock), via: None, mode: g.copy.then_some("copy") });
        if let Some(e) = done.error { ui::error(format!("Failed to restore {} from {}: {e}", named(&g.names), pc::cyan(&g.source))); failed.extend(g.names.clone()); continue }
        restored += done.installed.len();
        ui::success(format!("Restored {}", named(&done.installed)));
        let lost: Vec<String> = g.names.iter().filter(|n| !done.installed.iter().any(|i| i.to_lowercase() == n.to_lowercase())).cloned().collect();
        if !lost.is_empty() { ui::error(format!("{} not found in {}", named(&lost), pc::cyan(&g.source))); failed.extend(lost) }
        for e in &done.failed { ui::error(e); ui::fail() }
    }
    if !frozen && !o.dry {
        match update::pin(cx, &there) {
            Ok(0) => {}
            Ok(n) => ui::info(format!("Recorded the installed commit for {} in skills-lock.json", count(n))),
            Err(e) => ui::warning(format!("Could not record installed commits: {}", ui::format_error(&e))),
        }
    }
    if !shipped.is_empty() {
        ui::info(format!("{} from node_modules", count(shipped.len())));
        let mut s = sync::Options { dry: o.dry, frozen: Some(frozen), yes: true, agents: Some(list.iter().map(|a| a.id.to_string()).collect()), ..sync::Options::default() };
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
fn link(cx: &Cx, names: &[String], all: &crate::json::Obj, list: &[&'static Agent]) -> R<()> {
    for n in names {
        let skill = Skill { name: n.clone(), description: String::new(), path: canonical(cx, false, n)?, skill_md: "SKILL.md".into(), plugin_name: None, internal: false, metadata: None, repo_path: None, link_root: None, renamed_from: None, whole: false, site: None };
        let mode = if all.get(n).and_then(|e| text(e, "installMode")) == Some("copy") { Mode::Copy } else { Mode::Symlink };
        for a in list {
            let t = Target::from(*a);
            if exists(&t.path(cx, false, n)?) { continue }
            if let Some(e) = install_for(cx, &skill, &t, false, mode, true, false).error { ui::error(format!("Failed to link {} to {}: {e}", pc::cyan(n), a.name)); ui::fail() }
        }
    }
    Ok(())
}
