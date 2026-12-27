//! How an install is shown: the plan, what came of it, and lists of skills
//! (the output and format chunks).

use crate::agents::Agent;
use crate::cx::Cx;
use crate::discover::sanitize_metadata;
use crate::path::{basename, dirname, SEP};
use crate::place::{category_error, nested_skills, Mode, Placed, Target};
use crate::ui::{self, pc};
use crate::{gitignore, js, locks};

/// `shortenPath`.
pub fn short(cx: &Cx, p: &str) -> String {
    for (dir, sign) in [(&cx.home, "~"), (&cx.cwd, ".")] { if let Some(rest) = p.strip_prefix(dir.as_str()) && (rest.is_empty() || rest.starts_with(SEP)) { return format!("{sign}{rest}") } }
    p.into()
}
/// `formatDisplayPath`: the same without a leading `./`.
pub fn display(cx: &Cx, p: &str) -> String { let s = short(cx, p); s.strip_prefix('.').and_then(|r| r.strip_prefix(SEP)).map_or(s.clone(), String::from) }
/// `pluralize`.
pub fn plural(n: usize, one: &str, more: &str) -> String { format!("{n} {}", if n == 1 { one } else { more }) }
/// `formatList`.
pub fn some_of(items: &[String], most: usize) -> String { if items.len() <= most { items.join(", ") } else { format!("{} +{} more", items[..most].join(", "), items.len() - most) } }
/// `kebabToTitle`.
pub fn title(name: &str) -> String { sanitize_metadata(name).split('-').map(|w| { let mut c = w.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().to_string() + c.as_str()) }).collect::<Vec<_>>().join(" ") }

/// `groupByPlugin`: the plugins' items by title, an item in each of its own, then the rest.
pub fn by_plugin<'a, T>(items: &'a [T], plugins: impl Fn(&T) -> Vec<String>) -> (Vec<(String, Vec<&'a T>)>, Vec<&'a T>) {
    let of: Vec<Vec<String>> = items.iter().map(|i| plugins(i).into_iter().filter(|p| !p.is_empty()).collect()).collect();
    let mut names: Vec<&String> = of.iter().flatten().collect();
    names.sort_by(|a, b| js::order(a, b));
    names.dedup();
    let having = |is: &dyn Fn(&Vec<String>) -> bool| items.iter().zip(&of).filter(|(_, l)| is(l)).map(|(i, _)| i).collect();
    (names.iter().map(|n| (title(n), having(&|l| l.contains(n)))).collect(), having(&Vec::is_empty))
}
/// The items with a plugin, by its name, then the rest.
fn ordered<'a, T>(items: &'a [T], plugin: impl Fn(&T) -> &Option<String>) -> Vec<&'a T> { let (g, rest) = by_plugin(items, |i| plugin(i).iter().cloned().collect()); g.into_iter().flat_map(|(_, l)| l).chain(rest).collect() }

/// `formatLabeledLines`: a label and its colour, the names it is about, and whether their folder isn't there.
type Labeled = (&'static str, fn(&'static str) -> String, Vec<String>, bool);
fn labeled(rows: &[Labeled]) -> Vec<String> {
    const MOST: usize = 3;
    rows.iter().filter(|r| !r.2.is_empty()).map(|(label, color, l, gone)| format!("  {}{}{} {}{}", color(label), if l.len() > MOST { pc::dim(format!(" ({})", l.len())) } else { String::new() }, color(":"), some_of(l, MOST), if *gone { format!(" {}", pc::dim("(project directory not found)")) } else { String::new() })).collect()
}
/// `commonLines`: the lines, when every item has the same.
fn common(groups: &[Vec<String>]) -> Option<Vec<String>> { groups.first().filter(|f| groups.len() > 1 && !f.is_empty() && groups.iter().all(|g| g == *f)).cloned() }
fn trimmed(l: &[String]) -> Vec<String> { std::iter::once(String::new()).chain(l.iter().map(|l| l.trim_start().to_string())).collect() }
/// A name with its plugin after it, in a column.
fn beside(name: &str, plugin: Option<&String>, widest: usize) -> String { plugin.filter(|p| !p.is_empty()).map_or(String::new(), |p| format!("{}{}", " ".repeat((widest + 2).saturating_sub(len(name)).max(2)), pc::dim(title(p)))) }
fn len(s: &str) -> usize { s.encode_utf16().count() }
fn push<K: PartialEq, T>(list: &mut Vec<(K, Vec<T>)>, k: K, x: T) { match list.iter_mut().find(|(o, _)| *o == k) { Some(g) => g.1.push(x), None => list.push((k, vec![x])) } }
/// `splitAgentsByCanonical`: the ones that read `.agents/skills`, and the others, by name.
fn split(list: impl Iterator<Item = &'static Agent>, global: bool) -> (Vec<String>, Vec<String>) {
    let (a, b): (Vec<&Agent>, Vec<&Agent>) = list.partition(|a| if global { a.reads_canonical_globally() } else { a.universal() });
    let names = |l: Vec<&Agent>| l.iter().map(|a| a.name.to_string()).collect();
    (names(a), names(b))
}

/// A skill in the plan, with lines of its own.
pub struct Planned { pub name: String, pub plugin: Option<String>, pub extra: Vec<String> }
/// Places a skill can't go, for each: the skill, the target's key, and the category folder in the way. And how many skills would be written over.
#[derive(Default)]
pub struct Plan { conflicts: Vec<(String, String, String, Vec<String>)>, overwritten: usize }
impl Plan {
    pub fn blocks(&self, skill: &str, t: &Target) -> bool { self.conflicts.iter().any(|(s, k, ..)| s == skill && *k == t.key()) }
    /// `formatConfirmProceedMessage`.
    pub fn question(&self, flagged: bool) -> String {
        if flagged { return "Security findings flagged above. Proceed with installation anyway?".into() }
        match self.overwritten { 0 => "Proceed with installation?".into(), n => format!("Proceed with installation? ({n} existing skill{} will be overwritten)", if n == 1 { "" } else { "s" }) }
    }
    /// `warnCategoryConflicts`.
    fn warn(&self) {
        if self.conflicts.is_empty() { return }
        if !ui::in_flow() { ui::info_line("") }
        let mut paths: Vec<&(String, String, String, Vec<String>)> = Vec::new();
        for c in &self.conflicts { match paths.iter_mut().find(|p| p.2 == c.2) { Some(p) => *p = c, None => paths.push(c) } }
        for (_, _, path, skills) in paths { ui::warn(&category_error(path, skills)) }
    }
}
/// `renderInstallSummary`.
pub fn plan(cx: &Cx, items: &[Planned], targets: &[Target], mode: Mode, global: bool, ask: bool, grouped: bool) -> Plan {
    let mut p = Plan::default();
    for i in items { for t in targets { if let Ok(at) = t.path(cx, global, &i.name) { let l = nested_skills(&at); if !l.is_empty() { p.conflicts.push((i.name.clone(), t.key(), at, l)) } } } }
    let list: Vec<&Planned> = if grouped { ordered(items, |i| &i.plugin) } else { items.iter().collect() };
    let agents: Vec<Vec<String>> = list.iter().map(|i| {
        let go: Vec<&Target> = targets.iter().filter(|t| !p.blocks(&i.name, t)).collect();
        let (universal, others) = split(go.iter().filter(|t| t.sub.is_none()).map(|t| t.agent), global);
        labeled(&[("universal", |s| pc::green(s), universal, false), (if mode == Mode::Symlink { "symlink" } else { "copy" }, |s| pc::dim(s), others, false), ("copy", |s| pc::dim(s), go.iter().filter(|t| t.sub.is_some()).map(|t| t.name()).collect(), false)])
    }).collect();
    let over = |i: &Planned| -> Vec<&Target> { targets.iter().filter(|t| t.installed(cx, global, &i.name)).collect() };
    p.overwritten = items.iter().filter(|i| over(i).iter().any(|t| !p.blocks(&i.name, t))).count();
    let shared = match list[..] { [one] => agents.first().filter(|l| !l.is_empty() && over(one).is_empty() && p.conflicts.is_empty()).cloned(), _ => common(&agents) };
    struct Entry<'a> { leaf: String, more: Vec<String>, plugin: Option<&'a String>, lines: Vec<String> }
    let mut dirs: Vec<(String, Vec<Entry>)> = Vec::new();
    for (i, agents) in list.iter().zip(agents) {
        let mut paths: Vec<String> = targets.iter().filter_map(|t| if mode == Mode::Copy { t.path(cx, global, &i.name) } else { t.canonical(cx, global, &i.name) }.ok()).collect();
        js::unique(&mut paths);
        let mut lines = if shared.is_some() { vec![] } else { agents };
        lines.extend(i.extra.iter().cloned());
        lines.extend(labeled(&[("overwrites", |s| pc::yellow(s), over(i).iter().filter(|t| !p.blocks(&i.name, t)).map(|t| t.name()).collect(), false)]));
        for t in targets {
            let Some((_, _, path, skills)) = p.conflicts.iter().find(|(s, k, ..)| *s == i.name && *k == t.key()) else { continue };
            let inside = format!("{}{}", skills[..skills.len().min(3)].join(", "), if skills.len() > 3 { ", …" } else { "" });
            lines.push(format!("  {} {} {}", pc::red("conflicts with category:"), t.name(), pc::dim(format!("({}/ contains {inside})", basename(path)))));
        }
        let (dir, leaf) = paths.first().map_or((String::new(), i.name.clone()), |f| (display(cx, &dirname(f)), basename(f)));
        push(&mut dirs, dir, Entry { leaf, more: paths.iter().skip(1).map(|p| display(cx, p)).collect(), plugin: i.plugin.as_ref().filter(|p| grouped && !p.is_empty()), lines });
    }
    let mut out: Vec<String> = Vec::new();
    for (n, (dir, entries)) in dirs.iter().enumerate() {
        if n > 0 { out.push(String::new()) }
        if !dir.is_empty() { out.push(pc::dim(dir)) }
        let widest = if entries.iter().any(|e| e.plugin.is_some()) { entries.iter().map(|e| len(&e.leaf)).max().unwrap_or(0) } else { 0 };
        for (i, e) in entries.iter().enumerate() {
            if i > 0 && (shared.is_none() || !e.lines.is_empty()) { out.push(String::new()) }
            out.push(format!("  {}{}", pc::cyan(&e.leaf), beside(&e.leaf, e.plugin, widest)));
            let few = e.more.len() <= 3;
            out.extend(e.more[..if few { e.more.len() } else { 2 }].iter().map(|p| format!("    {}", pc::dim(format!("+ {p}")))));
            if !few { out.push(format!("    {}", pc::dim(format!("… +{} more paths", e.more.len() - 2)))) }
            out.extend(e.lines.iter().map(|l| format!("  {l}")));
        }
    }
    if let Some(l) = shared { out.extend(trimmed(&l)) }
    ui::needed_note(&out.join("\n"), "Installation Summary", ask);
    p
}

/// `reportInstallResults`.
fn results(cx: &Cx, done: &[Placed], agents: &[&'static Agent], global: bool) {
    let (good, bad): (Vec<&Placed>, Vec<&Placed>) = done.iter().partition(|r| r.ok());
    if !good.is_empty() {
        let mut skills: Vec<(&str, Vec<&Placed>)> = Vec::new();
        for r in &good { push(&mut skills, r.skill.as_str(), *r) }
        let count = skills.len();
        let of = |name: &str| skills.iter().find(|(n, _)| *n == name).map_or(&[][..], |(_, l)| &l[..]);
        // One result to stand for each skill: one that says where its shared copy is, when there is one.
        let firsts: Vec<&Placed> = skills.iter().map(|(_, l)| *l.iter().find(|r| r.canonical.is_some()).unwrap_or(&l[0])).collect();
        let missing = |mine: &[&Placed], only: &dyn Fn(&Placed) -> bool| mine.iter().filter(|r| r.no_dir && only(r)).map(|r| r.agent()).collect::<Vec<_>>();
        let lines = |first: &Placed| {
            let mine = of(&first.skill);
            let (universal, others) = split(agents.iter().copied(), global);
            let linked = mine.iter().filter(|r| !r.unlinked && !r.skipped && !universal.contains(&r.agent())).map(|r| r.agent()).collect();
            let copied = mine.iter().filter(|r| r.unlinked && !r.skipped).map(|r| r.agent()).collect();
            let there = universal.into_iter().filter(|n| !bad.iter().any(|b| b.skill == first.skill && b.agent() == *n)).collect();
            labeled(&[("universal", |s| pc::green(s), there, false), ("symlinked", |s| pc::dim(s), linked, false), ("copied", |s| pc::yellow(s), copied, false), ("skipped", |s| pc::yellow(s), missing(mine, &|r| others.contains(&r.agent())), true)])
        };
        let shared = if firsts.iter().any(|r| r.mode == Mode::Copy) { None } else { common(&firsts.iter().map(|r| lines(r)).collect::<Vec<_>>()) };
        let (copies, links): (Vec<&Placed>, Vec<&Placed>) = ordered(&firsts, |r| &r.plugin).into_iter().copied().partition(|r| r.mode == Mode::Copy);
        let mut dirs: Vec<(String, Vec<&Placed>)> = Vec::new();
        for r in links { push(&mut dirs, r.canonical.as_ref().map_or(String::new(), |c| display(cx, &dirname(c))), r) }
        let mut out: Vec<String> = Vec::new();
        for (dir, entries) in &dirs {
            if !out.is_empty() { out.push(String::new()) }
            if !dir.is_empty() { out.push(pc::dim(dir)) }
            let leaf = |r: &Placed| r.canonical.as_ref().map_or_else(|| r.skill.clone(), |c| basename(c));
            let widest = if entries.iter().any(|r| r.plugin.is_some()) { entries.iter().map(|r| len(&leaf(r))).max().unwrap_or(0) } else { 0 };
            for (i, r) in entries.iter().enumerate() {
                if i > 0 && shared.is_none() { out.push(String::new()) }
                out.push(format!("  {} {}{}", pc::green("✓"), leaf(r), beside(&leaf(r), r.plugin.as_ref(), widest)));
                if shared.is_none() { out.extend(lines(r).iter().map(|l| format!("  {l}"))) }
            }
        }
        for r in copies {
            if !out.is_empty() { out.push(String::new()) }
            out.push(format!("{} {} {}", pc::green("✓"), r.skill, pc::dim("(copied)")));
            let mut paths: Vec<String> = of(&r.skill).iter().filter(|r| !r.no_dir).map(|r| short(cx, &r.path)).collect();
            js::unique(&mut paths);
            let few = paths.len() <= 4;
            out.extend(paths[..if few { paths.len() } else { 3 }].iter().map(|p| format!("  {} {p}", pc::dim("→"))));
            if !few { out.push(format!("  {}", pc::dim(format!("… +{} more paths", paths.len() - 3)))) }
            out.extend(labeled(&[("skipped", |s| pc::yellow(s), missing(of(&r.skill), &|_| true), true)]));
        }
        if let Some(l) = shared { out.extend(trimmed(&l)) }
        ui::success(ui::section(&pc::green(format!("Installed {count} skill{}", if count == 1 { "" } else { "s" })), &out.join("\n")));
        let mut failed: Vec<String> = good.iter().filter(|r| r.mode == Mode::Symlink && r.unlinked).map(|r| r.agent()).collect();
        js::unique(&mut failed);
        if !failed.is_empty() { ui::warning(format!("{}\n{}", pc::yellow(format!("Symlinks failed for: {}", some_of(&failed, 5))), pc::dim("Files were copied instead. On Windows, enable Developer Mode for symlink support."))) }
    }
    if bad.is_empty() { return }
    ui::error(std::iter::once(pc::red(format!("Failed to install {}", bad.len()))).chain(bad.iter().map(|r| format!("{} {} → {}: {}", pc::red("✗"), r.skill, r.agent(), pc::dim(r.error.as_deref().unwrap_or(""))))).collect::<Vec<_>>().join("\n"));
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
    ui::outro(format!("{}{}", pc::green("Done!"), pc::dim(" Review skills before use; they run with full agent permissions.")));
}

/// A skill in a list.
pub struct Listed { pub label: String, pub description: String, pub extra: Option<String>, pub plugins: Vec<String> }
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
    let (groups, rest) = by_plugin(l, |e| e.plugins.clone());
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
        (n > 0).then(|| format!("{n} {} {} new updates. Run `{} update {}` to update them.", if global { "global" } else { "project" }, if n == 1 { "skill has" } else { "skills have" }, crate::host::name(), if global { "-g" } else { "-p" }))
    }))
}
