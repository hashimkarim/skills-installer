//! `skills remove` (the remove chunk).

use crate::agents::{self, Agent};
use crate::args::{flag, flag_s, opt_s, Opt, Takes};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::{entries, sanitize_metadata};
use crate::fs::{real, Error, R};
use crate::installed::{dirs, is_folder, subagent_dirs};
use crate::json::{Json, Obj};
use crate::path::{basename, dirname, relative, resolve, SEP};
use crate::place::{self, canonical_root, folder_name, Target};
use crate::prompt::{self, Item};
use crate::ui::{self, pc, Spinner};
use crate::{coded, join, js, locks, targets, telemetry};

const SPEC: [Opt; 10] = [
    flag_s("global", 'g'), flag_s("project", 'p'), flag_s("yes", 'y'), flag("all"), flag_s("quiet", 'q'), flag("no-lockfile"), flag("no-telemetry"), flag("no-config"),
    opt_s("skill", 's', Takes::List("a skill name")), opt_s("agent", 'a', Takes::List("an agent name")),
];
#[derive(Clone, Default)]
pub struct Options { pub global: Option<bool>, pub yes: bool, pub all: bool, pub quiet: bool, pub no_lock: bool, pub no_telemetry: bool, pub no_config: bool, pub agent: Option<Vec<String>>, pub strict: bool }
/// `parseRemoveOptions`.
pub fn parse(args: &[String]) -> R<(Vec<String>, Options)> {
    let p = crate::args::parse(args, &SPEC, false).check()?;
    let mut names = p.list("skill").unwrap_or_default();
    names.extend(p.words.iter().cloned());
    Ok((names, Options { global: p.either("global", "project"), yes: p.has("yes") || p.has("all"), all: p.has("all"), quiet: p.has("quiet"), no_lock: p.has("no-lockfile"), no_telemetry: p.has("no-telemetry"), no_config: p.has("no-config"), agent: p.list("agent"), strict: false }))
}

/// `resolveSkillsToRemove`: names, or a source for every skill from it.
pub fn meant(asked: &[String], folders: &[String], locked: &Obj, by_source: bool) -> Vec<String> {
    let mut known: Vec<(String, &String)> = Vec::new();
    for n in folders.iter().chain(locked.keys()) { let k = folder_name(n); match known.iter_mut().find(|(x, _)| *x == k) { Some(x) => x.1 = n, None => known.push((k, n)) } }
    let mut out: Vec<String> = Vec::new();
    for n in asked {
        if let Some((_, hit)) = known.iter().find(|(k, _)| *k == folder_name(n)) { out.push((*hit).clone()); continue }
        if by_source { out.extend(locked.iter().filter(|(_, e)| e.get("source").and_then(Json::as_str) == Some(n)).map(|(k, _)| k.clone())) }
    }
    js::unique(&mut out);
    out
}
fn cancelled() -> Error { ui::cancel("Removal cancelled"); Error::exit(0) }
fn fail(e: Error) -> Error { ui::error(ui::format_error(&e)); Error::exit(1) }
pub fn no_agents() -> Error { coded!(SKILLS_NO_TARGET_AGENTS, "No allowed agents to target.").fix("Name agents that config.agents allows, or widen config.agents.include.") }

/// `findUntrackedSkills`, and what is said of them.
pub fn untracked(there: &[String], keys: &[String]) -> Option<Error> {
    let loose: Vec<&str> = there.iter().filter(|f| !keys.iter().any(|k| folder_name(k) == folder_name(f))).map(String::as_str).collect();
    (!loose.is_empty()).then(|| coded!(SKILLS_REMOVE_UNTRACKED_SKIPPED, "Skipped {} untracked skill(s) not recorded in the lock file: {}", loose.len(), loose.join(", ")).fix("Remove them by name, e.g. skills remove <name>"))
}

/// `removeCommand`.
pub fn run(cx: &Cx, mut names: Vec<String>, mut o: Options, cfg: &Config) -> R<()> {
    if o.quiet && !ui::quiet() { return ui::quietly(|| run(cx, names, o, cfg)) }
    if let Some(c) = cx.caller() { o.yes = true; crate::add::detected(c, "removing") }
    if names.iter().any(|n| n == "*") { o.all = true; names.retain(|n| n != "*") }
    let allowed: Vec<&'static Agent> = agents::all().iter().filter(|a| cfg.allows(a.id)).collect();
    if o.agent.as_ref().is_some_and(|l| l.iter().any(|a| a == "*")) { o.agent = Some(allowed.iter().map(|a| a.id.to_string()).collect()) }
    if o.all && !names.is_empty() { return Err(fail(coded!(SKILLS_REMOVE_ALL_WITH_NAMES, "Cannot combine --all with specific skill names.").fix(format!("Use `skills remove --all` to remove every skill, or omit --all to remove only the named skills.\n   Example: skills remove {} -y", names[0])))) }
    let global = o.global.unwrap_or(cfg.text("scope") == Some("global"));
    let keep_lock = !o.no_lock && cfg.flag("lockfile") != Some(false);
    let mut sp = Spinner::new();
    sp.start("Scanning for installed skills…");
    let there = scan(cx, global, &mut |m| ui::warning(m));
    sp.stop(format!("Found {} unique installed skill(s)", there.len()));
    let lock = if global { locks::read_global(cx)? } else { locks::read_local(&cx.cwd)? };
    let locked = locks::skills(&lock);
    let keys: Vec<String> = locked.keys().cloned().collect();
    let asked = if o.all { &keys } else { &names };
    let mut selected = if asked.is_empty() { vec![] } else { meant(asked, &there, locked, true) };
    if there.is_empty() && selected.is_empty() && !(o.quiet && !names.is_empty()) { ui::outro(pc::yellow("No skills found to remove.")); return Ok(()) }
    let only = o.agent.clone().filter(|l| !l.is_empty());
    if let Some(l) = &only {
        agents::check(l).map_err(fail)?;
        if cfg.has_agent_rules() { targets::check(l, cfg).map_err(fail)? }
    }
    if o.all {
        if let Some(w) = untracked(&there, &keys) { ui::warning(ui::format_error(&w)) }
    } else if !names.is_empty() {
        if selected.is_empty() { ui::error(ui::format_error(&coded!(SKILLS_NO_MATCHING_SKILLS, "No matching skills found for: {}", names.join(", ")))); return Ok(()) }
    } else {
        let items: Vec<Item> = there.iter().map(|n| Item::of(n, n)).collect();
        let on = prompt::multiselect(&format!("Select skills to remove {}", pc::dim("(space to toggle)")), &items, vec![], true).ok_or_else(cancelled)?;
        selected = meant(&on.iter().map(|i| there[*i].clone()).collect::<Vec<_>>(), &there, locked, false);
    }
    if !global {
        let l = tracked_globally(cx, &selected)?;
        if !l.is_empty() { return Err(fail(coded!(SKILLS_REMOVE_GLOBALLY_TRACKED, "Tracked in the global lock: {}", l.join(", ")).fix(format!("Remove globally with: skills remove {} -g", l.join(" "))))) }
    }
    if selected.is_empty() {
        ui::outro(pc::yellow(if o.all { format!("No {} skills found to remove.", if global { "globally managed" } else { "lock-tracked" }) } else { "No skills found to remove.".into() }));
        return Ok(());
    }
    let to: Vec<&'static Agent> = match &only { Some(l) => l.iter().filter_map(|n| agents::find(n)).collect(), None => allowed };
    if to.is_empty() { return Err(fail(no_agents())) }
    if !o.yes {
        ui::info_line("");
        let lines: Vec<String> = selected.iter().map(|s| format!("  {} {s}", pc::red("•"))).collect();
        if ui::quiet() { ui::err_line(&[&["Skills to remove:".to_string()][..], &lines].concat().join("\n")) } else { ui::info("Skills to remove:"); for l in lines { ui::message(l) } }
        ui::info_line("");
        if prompt::confirm(&format!("Are you sure you want to uninstall {} skill(s)?", selected.len()), true) != Some(true) { return Err(cancelled()) }
    }
    sp.start("Removing skills…");
    let lock = if global { locks::read_global(cx) } else { locks::read_local(&cx.cwd) }.ok();
    let done = remove(cx, &selected, &to, global, keep_lock, o.strict, &mut |m| ui::warning(m))?;
    sp.stop("Removal process complete");
    let (good, bad): (Vec<&Removed>, Vec<&Removed>) = done.iter().partition(|r| r.error.is_none());
    let (kept, gone): (Vec<&Removed>, Vec<&Removed>) = good.iter().partition(|r| !r.kept_by.is_empty());
    for r in &gone {
        let entry = lock.as_ref().and_then(|l| l.get("skills")).and_then(|l| l.get(&r.skill));
        if let Some(e) = entry { telemetry::count_locked(cx, "remove", e, &r.skill, only.clone().unwrap_or_default()) }
    }
    if !gone.is_empty() { ui::success(pc::green(format!("Successfully removed {} skill(s)", gone.len()))) }
    for r in kept { ui::info(format!("Removed {} from {}; kept canonical copy (still used by {})", sanitize_metadata(&r.skill), to.iter().map(|a| a.name).collect::<Vec<_>>().join(", "), r.kept_by.join(", "))) }
    if !bad.is_empty() {
        if o.strict { ui::fail() }
        ui::error(pc::red(format!("Failed to remove {} skill(s)", bad.len())));
        for r in bad { ui::detail(format!("  {} {}: {}", pc::red("✗"), r.skill, r.error.as_deref().unwrap_or(""))) }
    }
    ui::info_line("");
    ui::outro(pc::green("Done!"));
    Ok(())
}

/// `scanInstalledSkillNames`: the skill folders any agent has.
pub fn scan(cx: &Cx, global: bool, warn: &mut dyn FnMut(String)) -> Vec<String> {
    let mut all = vec![canonical_root(cx.base(global))];
    all.extend(dirs(cx, global).into_iter().map(|d| d.1));
    if !global { all.extend(subagent_dirs(cx)) }
    let mut out: Vec<String> = Vec::new();
    for d in all {
        let Some(l) = entries(&d) else {
            if let Err(e) = std::fs::read_dir(&d) && e.kind() != std::io::ErrorKind::NotFound { warn(format!("Could not scan directory {d}: {}", crate::fs::said(&e, "scandir", &d))) }
            continue;
        };
        for e in l.iter().filter(|e| !e.name.starts_with('.')) { let at = join!(d, e.name); if is_folder(e, &at) && crate::discover::find_skill_md(&at).is_some() { out.push(e.name.clone()) } }
    }
    out.sort_by(|a, b| js::order(a, b));
    out.dedup();
    out
}
/// `findGloballyTrackedSkills`: when the project is HOME itself, what only the global lock tracks.
pub fn tracked_globally(cx: &Cx, selected: &[String]) -> R<Vec<String>> {
    let (here, home) = (real(&canonical_root(&cx.cwd)), real(&canonical_root(&cx.home)));
    if here.is_none() || here != home { return Ok(vec![]) }
    let (local, global) = (locks::read_local(&cx.cwd)?, locks::read_global(cx)?);
    let names: Vec<String> = locks::skills(&global).keys().map(|k| folder_name(k)).collect();
    Ok(selected.iter().filter(|s| !locks::skills(&local).has(s) && names.contains(&folder_name(s))).cloned().collect())
}

/// `isUnmanagedProjectDir`: a folder of the project's own that isn't an unchanged installed copy.
fn unmanaged(cx: &Cx, path: &str, entry: Option<&Json>) -> bool {
    if relative(&cx.cwd, path).split(SEP).next().unwrap_or("").starts_with('.') { return false }
    let Some(e) = entry else { return true };
    let text = |k: &str| e.get(k).and_then(Json::as_str);
    if text("sourceType") == Some("local") && text("source").is_some_and(|s| place::overlap(s, path)) { return true }
    locks::folder_hash(path, None).ok().as_deref() != text("computedHash")
}
fn with_real_parent(p: &str) -> String { let r = resolve(&[p]); real(&dirname(&r)).map_or(r.clone(), |d| join!(d, basename(&r))) }
/// `cleanAgentPath`.
fn clean(cx: &Cx, path: &str, canonical: &str, entry: Option<&Json>, check: bool) -> R<()> {
    let Ok(m) = std::fs::symlink_metadata(path) else { return Ok(()) };
    if m.is_symlink() { if with_real_parent(path) == with_real_parent(canonical) { return Ok(()) } } else {
        let r = real(path);
        if r.is_some() && r == real(canonical) { return Ok(()) }
        if check && unmanaged(cx, path, entry) { ui::warn(&coded!(SKILLS_REMOVE_UNMANAGED_DIR_KEPT, "Kept {path}: it is not an unmodified copy installed by skills").fix("Delete it by hand if you no longer need it")); return Ok(()) }
    }
    place::remove(path)
}

/// What came of removing one skill. `kept_by`: the agents that still use the shared copy.
#[derive(Clone, Debug, Default)]
pub struct Removed { pub skill: String, pub error: Option<String>, pub kept_by: Vec<String> }
/// `removeInstalledSkills`. `strict`: a folder that can't be removed fails the skill rather than warns.
pub fn remove(cx: &Cx, skills: &[String], to: &[&'static Agent], global: bool, keep_lock: bool, strict: bool, warn: &mut dyn FnMut(String)) -> R<Vec<Removed>> {
    let has_scope = |a: &Agent| !global || a.has_global();
    let to: Vec<&'static Agent> = to.iter().filter(|a| has_scope(a)).copied().collect();
    if to.is_empty() { return Err(no_agents()) }
    let project = if global { None } else { Some(locks::read_local(&cx.cwd)?) };
    let mut one = |name: &String| -> R<Removed> {
        let canonical = place::canonical(cx, global, name)?;
        let entry = project.as_ref().and_then(|l| locks::skills(l).get(name));
        for a in &to {
            let native = if global { a.global_dir(cx) } else { None }.unwrap_or_else(|| join!(cx.cwd, a.project));
            let mut paths = vec![Target::from(*a).path(cx, global, name)?, join!(native, folder_name(name))];
            if !global && a.eve { paths.extend(subagent_dirs(cx).iter().map(|d| join!(d, folder_name(name)))) }
            js::unique(&mut paths);
            for p in paths.iter().filter(|p| **p != canonical) {
                if let Err(e) = clean(cx, p, &canonical, entry, project.is_some()) { if strict { return Err(e) } warn(format!("Could not remove skill from {}: {}", a.name, e.msg)) }
            }
        }
        let at = |a: &'static Agent| Target::from(a).path(cx, global, name);
        let mut shared = false;
        for a in &to { if at(a)? == canonical { shared = true; break } }
        let mut kept_by = Vec::new();
        for a in agents::detected(cx).into_iter().filter(|a| has_scope(a) && !to.contains(a)) {
            let p = at(a)?;
            if !(shared && p == canonical) && std::fs::symlink_metadata(&p).is_ok() { kept_by.push(a.name.to_string()) }
        }
        if kept_by.is_empty() { place::remove(&canonical)? }
        if global { locks::read_global(cx)?; } else { locks::read_local(&cx.cwd)?; }
        if keep_lock && kept_by.is_empty() { if global { locks::remove_global(cx, name)?; } else { locks::remove_local(&cx.cwd, name)?; } }
        Ok(Removed { skill: name.clone(), error: None, kept_by })
    };
    Ok(skills.iter().map(|n| one(n).unwrap_or_else(|e| Removed { skill: n.clone(), error: Some(e.msg), ..Removed::default() })).collect())
}
