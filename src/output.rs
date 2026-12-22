//! How an install is shown: the plan, what came of it, and lists of skills
//! (the output and format chunks).

use crate::agents::Agent;
use crate::cx::Cx;
use crate::discover::sanitize_metadata;
use crate::path::{basename, SEP};
use crate::place::{category_error, nested_skills, Mode, Placed, Target};
use crate::ui::{self, pc};
use crate::{gitignore, js, locks};

/// `shortenPath`.
pub fn short(cx: &Cx, p: &str) -> String {
    for (dir, sign) in [(&cx.home, "~"), (&cx.cwd, ".")] { if let Some(rest) = p.strip_prefix(dir.as_str()) && (rest.is_empty() || rest.starts_with(SEP)) { return format!("{sign}{rest}") } }
    p.into()
}
/// `formatList`.
pub fn some_of(items: &[String], most: usize) -> String { if items.len() <= most { items.join(", ") } else { format!("{} +{} more", items[..most].join(", "), items.len() - most) } }
/// `kebabToTitle`.
pub fn title(name: &str) -> String { sanitize_metadata(name).split('-').map(|w| { let mut c = w.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().to_string() + c.as_str()) }).collect::<Vec<_>>().join(" ") }

/// `groupByPlugin`: the plugins' items by title, then the rest.
pub fn by_plugin<'a, T>(items: &'a [T], plugin: impl Fn(&T) -> Option<&str>) -> (Vec<(String, Vec<&'a T>)>, Vec<&'a T>) {
    let mut names: Vec<String> = items.iter().filter_map(|i| plugin(i).filter(|p| !p.is_empty()).map(String::from)).collect();
    names.sort_by(|a, b| js::order(a, b));
    names.dedup();
    let of = |n: &str| items.iter().filter(|i| plugin(i) == Some(n)).collect();
    (names.iter().map(|n| (title(n), of(n))).collect(), items.iter().filter(|i| plugin(i).is_none_or(str::is_empty)).collect())
}

fn labeled(rows: &[(String, Vec<String>, bool)]) -> Vec<String> {
    rows.iter().filter(|(_, l, _)| !l.is_empty()).map(|(label, l, gone)| format!("  {label} {}{}", some_of(l, 5), if *gone { format!(" {}", pc::dim("(project directory not found)")) } else { String::new() })).collect()
}
/// `splitAgentsByCanonical`: the ones that read `.agents/skills`, and the others, by name.
fn split(list: impl Iterator<Item = &'static Agent>, global: bool) -> (Vec<String>, Vec<String>) {
    let (a, b): (Vec<&Agent>, Vec<&Agent>) = list.partition(|a| if global { a.reads_canonical_globally() } else { a.universal() });
    let names = |l: Vec<&Agent>| l.iter().map(|a| a.name.to_string()).collect();
    (names(a), names(b))
}

/// A skill in the plan, with lines of its own.
pub struct Planned { pub name: String, pub plugin: Option<String>, pub extra: Vec<String> }
/// Places a skill can't go, for each: the skill, the target's key, and the category folder in the way.
#[derive(Default)]
pub struct Plan { conflicts: Vec<(String, String, String, Vec<String>)> }
impl Plan {
    pub fn blocks(&self, skill: &str, t: &Target) -> bool { self.conflicts.iter().any(|(s, k, ..)| s == skill && *k == t.key()) }
    /// `warnCategoryConflicts`.
    fn warn(&self) {
        if self.conflicts.is_empty() { return }
        ui::info_line("");
        let mut paths: Vec<&(String, String, String, Vec<String>)> = Vec::new();
        for c in &self.conflicts { match paths.iter_mut().find(|p| p.2 == c.2) { Some(p) => *p = c, None => paths.push(c) } }
        for (_, _, path, skills) in paths { ui::warn(&category_error(path, skills)) }
    }
}
/// `renderInstallSummary`.
pub fn plan(cx: &Cx, items: &[Planned], targets: &[Target], mode: Mode, global: bool, ask: bool, grouped: bool) -> Plan {
    let mut p = Plan::default();
    for i in items { for t in targets { if let Ok(at) = t.path(cx, global, &i.name) { let l = nested_skills(&at); if !l.is_empty() { p.conflicts.push((i.name.clone(), t.key(), at, l)) } } } }
    let mut out: Vec<String> = Vec::new();
    let mut show = |out: &mut Vec<String>, group: &[&Planned]| for i in group {
        if !out.is_empty() { out.push(String::new()) }
        let mut paths: Vec<String> = targets.iter().filter_map(|t| if mode == Mode::Copy { t.path(cx, global, &i.name) } else { t.canonical(cx, global, &i.name) }.ok()).map(|p| pc::cyan(short(cx, &p))).collect();
        js::unique(&mut paths);
        out.extend(paths);
        let go: Vec<&Target> = targets.iter().filter(|t| !p.blocks(&i.name, t)).collect();
        let (universal, others) = split(go.iter().filter(|t| t.sub.is_none()).map(|t| t.agent), global);
        let subs = go.iter().filter(|t| t.sub.is_some()).map(|t| t.name()).collect();
        out.extend(labeled(&[(pc::green("universal:"), universal, false), (pc::dim(if mode == Mode::Symlink { "symlink →" } else { "copy →" }), others, false), (pc::dim("copy →"), subs, false)]));
        out.extend(i.extra.iter().cloned());
        out.extend(labeled(&[(pc::yellow("overwrites:"), go.iter().filter(|t| t.installed(cx, global, &i.name)).map(|t| t.name()).collect(), false)]));
        for t in targets {
            let Some((_, _, path, skills)) = p.conflicts.iter().find(|(s, k, ..)| *s == i.name && *k == t.key()) else { continue };
            let inside = format!("{}{}", skills[..skills.len().min(3)].join(", "), if skills.len() > 3 { ", …" } else { "" });
            out.push(format!("  {} {} {}", pc::red("conflicts with category:"), t.name(), pc::dim(format!("({}/ contains {inside})", basename(path)))));
        }
    };
    if grouped { grouped_lines(&mut out, items, |i| i.plugin.as_deref(), &mut show) } else { show(&mut out, &items.iter().collect::<Vec<_>>()) }
    ui::info_line("");
    ui::needed_note(&out.join("\n"), "Installation Summary", ask);
    p
}
/// `pushByPlugin`.
fn grouped_lines<'a, T>(out: &mut Vec<String>, items: &'a [T], plugin: impl Fn(&T) -> Option<&str>, show: &mut dyn FnMut(&mut Vec<String>, &[&'a T])) {
    let (groups, rest) = by_plugin(items, plugin);
    for (t, l) in &groups { out.push(String::new()); out.push(pc::bold(t)); show(out, l) }
    if rest.is_empty() { return }
    if !groups.is_empty() { out.push(String::new()); out.push(pc::bold("General")) }
    show(out, &rest);
}

/// `reportInstallResults`.
fn results(cx: &Cx, done: &[Placed], agents: &[&'static Agent], global: bool) {
    let (good, bad): (Vec<&Placed>, Vec<&Placed>) = done.iter().partition(|r| r.ok());
    if !good.is_empty() {
        let mut firsts: Vec<&Placed> = Vec::new();
        for r in &good { if !firsts.iter().any(|f| f.skill == r.skill) { firsts.push(r) } }
        let count = firsts.len();
        let mut out = Vec::new();
        grouped_lines(&mut out, &firsts, |r| r.plugin.as_deref(), &mut |out, l| for first in l {
            let mine: Vec<&Placed> = good.iter().filter(|r| r.skill == first.skill).copied().collect();
            let missing = |only: &dyn Fn(&Placed) -> bool| mine.iter().filter(|r| r.no_dir && only(r)).map(|r| r.agent()).collect::<Vec<_>>();
            if first.mode == Mode::Copy {
                out.push(format!("{} {} {}", pc::green("✓"), first.skill, pc::dim("(copied)")));
                let mut paths: Vec<String> = mine.iter().filter(|r| !r.no_dir).map(|r| short(cx, &r.path)).collect();
                js::unique(&mut paths);
                out.extend(paths.iter().map(|p| format!("  {} {p}", pc::dim("→"))));
                out.extend(labeled(&[(pc::yellow("skipped:"), missing(&|_| true), true)]));
            } else {
                out.push(format!("{} {}", pc::green("✓"), first.canonical.as_ref().map_or_else(|| first.skill.clone(), |c| short(cx, c))));
                let (universal, others) = split(agents.iter().copied(), global);
                let linked = mine.iter().filter(|r| !r.unlinked && !r.skipped && !universal.contains(&r.agent())).map(|r| r.agent()).collect();
                let copied = mine.iter().filter(|r| r.unlinked && !r.skipped).map(|r| r.agent()).collect();
                let skipped = missing(&|r| others.contains(&r.agent()));
                out.extend(labeled(&[(pc::green("universal:"), universal, false), (pc::dim("symlinked:"), linked, false), (pc::yellow("copied:"), copied, false), (pc::yellow("skipped:"), skipped, true)]));
            }
        });
        ui::note(&out.join("\n"), &pc::green(format!("Installed {count} skill{}", if count == 1 { "" } else { "s" })));
        let failed: Vec<String> = good.iter().filter(|r| r.mode == Mode::Symlink && r.unlinked).map(|r| r.agent()).collect();
        if !failed.is_empty() {
            ui::warning(pc::yellow(format!("Symlinks failed for: {}", some_of(&failed, 5))));
            ui::detail(pc::dim("  Files were copied instead. On Windows, enable Developer Mode for symlink support."));
        }
    }
    if bad.is_empty() { return }
    ui::info_line("");
    ui::error(pc::red(format!("Failed to install {}", bad.len())));
    for r in bad { ui::detail(format!("  {} {} → {}: {}", pc::red("✗"), r.skill, r.agent(), pc::dim(r.error.as_deref().unwrap_or("")))) }
    ui::fail();
}
/// `finishAddInstall`.
pub fn finish(cx: &Cx, done: &[Placed], agents: &[&'static Agent], global: bool, plan: &Plan, notice: Option<Notice>) {
    results(cx, done, agents, global);
    plan.warn();
    print_done(notice);
}
/// `printDone`.
pub fn print_done(notice: Option<Notice>) {
    if let Some(n) = notice.and_then(|n| n.join().ok().flatten()) { ui::info(n) }
    ui::info_line("");
    ui::outro(format!("{}{}", pc::green("Done!"), pc::dim("  Review skills before use; they run with full agent permissions.")));
}

/// A skill in a list.
pub struct Listed { pub label: String, pub description: String, pub extra: Option<String>, pub plugin: Option<String> }
/// `logAutoSelectedSkills`.
pub fn chosen(l: &[Listed]) {
    let [one] = l else { return ui::info(format!("Installing all {} skills", l.len())) };
    ui::info(format!("Skill: {}", pc::cyan(&one.label)));
    if !one.description.is_empty() { ui::message(pc::dim(&one.description)) }
}
/// `showSkillList`.
pub fn list(l: &[Listed], last: &str) {
    ui::line("");
    ui::step(pc::bold("Available Skills"));
    let show = |l: &[&Listed]| for e in l {
        ui::message(format!("  {}", pc::cyan(&e.label)));
        ui::message(format!("    {}", pc::dim(&e.description)));
        if let Some(x) = &e.extra { ui::message(format!("    {}", pc::dim(x))) }
    };
    let (groups, rest) = by_plugin(l, |e| e.plugin.as_deref());
    for (t, g) in &groups { ui::line(&pc::bold(t)); show(g); ui::line("") }
    if !rest.is_empty() { if !groups.is_empty() { ui::line(&pc::bold("General")) } show(&rest) }
    ui::line("");
    ui::outro(last);
}

/// `applyResultsGitignore`.
pub fn ignore(cx: &Cx, done: &[Placed]) {
    let mut paths: Vec<String> = done.iter().filter(|r| r.ok()).flat_map(|r| if r.skipped { vec![r.canonical.clone()] } else { vec![r.canonical.clone(), Some(r.path.clone())] }).flatten().filter(|p| !p.is_empty()).collect();
    js::unique(&mut paths);
    gitignore::add(&cx.cwd, &paths);
}

/// Counts, while the install goes on, the skills with something new upstream.
pub type Notice = std::thread::JoinHandle<Option<String>>;
const BUDGET: std::time::Duration = std::time::Duration::from_millis(1500);
/// `startUpdateNotice`: only for a person at a terminal.
pub fn notice(cx: &Cx, global: bool, installing: &[String]) -> Option<Notice> {
    use std::io::IsTerminal;
    let ci = cx.ci();
    if ui::quiet() || ci || !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() { return None }
    let lock = if global { locks::read_global(cx) } else { locks::read_local(&cx.cwd) }.ok()?;
    // Repo, ref, SKILL.md's path, and the tree or commit it was installed at.
    let list: Vec<(String, Option<String>, String, String)> = locks::skills(&lock).iter().filter(|(n, _)| !installing.contains(n)).filter_map(|(_, e)| {
        let text = |k: &str| e.get(k).and_then(crate::json::Json::as_str).filter(|s| !s.is_empty()).map(String::from);
        if text("sourceType").as_deref() != Some("github") { return None }
        let pin = if global { text("skillFolderHash").filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())) } else { text("commit") }?;
        Some((text("source")?, text("ref"), text("skillPath")?, pin))
    }).collect();
    if list.is_empty() { return None }
    let (f, host) = (crate::fetch::Fetcher::new(&cx.env).ok()?, crate::parse::github_host(&cx.env));
    Some(std::thread::spawn(move || {
        let end = std::time::Instant::now() + BUDGET;
        let mut trees: Vec<(String, String, Option<crate::json::Json>)> = Vec::new();
        let mut spent = false;
        // None: GitHub's limit or the time ran out, so the count would be wrong.
        let mut tree = |repo: &str, at: &str| -> Option<Option<crate::json::Json>> {
            if let Some((_, _, t)) = trees.iter().find(|(r, a, _)| r == repo && a == at) { return Some(t.clone()) }
            let left = end.checked_duration_since(std::time::Instant::now()).filter(|_| !spent)?;
            let t = match f.tree_quietly(&host, repo, at, left) { Ok((t, low)) => { spent = low; t } Err(()) => return None };
            trees.push((repo.into(), at.into(), t.clone()));
            Some(t)
        };
        let mut n = 0;
        for (repo, git_ref, path, pin) in &list {
            let Some(now) = tree(repo, git_ref.as_deref().unwrap_or("HEAD"))?.and_then(|t| locks::tree_hash(&t, path)) else { continue };
            let was = if global { Some(pin.clone()) } else { tree(repo, pin)?.and_then(|t| locks::tree_hash(&t, path)) };
            if was.is_some_and(|w| w != now) { n += 1 }
        }
        (n > 0).then(|| format!("{n} {} {} new updates. Run `skills update {}` to update them.", if global { "global" } else { "project" }, if n == 1 { "skill has" } else { "skills have" }, if global { "-g" } else { "-p" }))
    }))
}
