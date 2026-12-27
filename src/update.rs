//! `skills update` and `skills check` (the update chunk).

use std::collections::BTreeSet;
use std::sync::Mutex;

use crate::args::{flag, flag_s, opt, Opt, Takes};
use crate::batch::{self, Ask, Fetched};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::{self, sanitize_metadata, Skill};
use crate::existing::{in_project, occupied, skill_within, Places};
use crate::fs::{exists, real, Error, R};
use crate::json::{Json, Obj};
use crate::lineage::{self, is_git, source_name, text};
use crate::parse::{self, Kind, Source};
use crate::path::{basename, dirname};
use crate::place::{self, canonical, canonical_root, folder_name, Mode, Placed};
use crate::prompt::{self, Item};
use crate::record::{self, download_path, Extra};
use crate::source::{self, Checkout, Tree};
use crate::ui::{self, sgr};
use crate::{agents, blob, coded, git, installed, join, locks, obj, prune, remove, telemetry, wellknown};

const SPEC: [Opt; 11] = [flag_s("global", 'g'), flag_s("project", 'p'), flag_s("yes", 'y'), flag("prune"), flag("discover"), flag("bypass-audit"), flag("audit"), flag("no-telemetry"), flag("no-config"), flag("json"), opt("source", Takes::Single("a skill source"))];
#[derive(Default, Clone)]
pub struct Options { pub global: bool, pub project: bool, pub yes: bool, pub prune: bool, pub discover: bool, pub no_audit: bool, pub source: Option<String>, pub skills: Option<Vec<String>>, pub check: bool, pub json: bool }
/// `parseUpdateOptions`.
pub fn parse(args: &[String]) -> R<Options> {
    let p = crate::args::parse(args, &SPEC, false).check()?;
    Ok(Options { global: p.has("global"), project: p.has("project"), yes: p.has("yes"), prune: p.has("prune"), discover: p.has("discover"), no_audit: p.has("bypass-audit"), source: p.last("source").filter(|s| !s.is_empty()), skills: (!p.words.is_empty()).then(|| p.words.clone()), check: false, json: p.has("json") })
}

fn reset() -> String { sgr("0") }
fn dimmed(s: &str) -> String { format!("{}{s}{}", sgr("38;5;102"), reset()) }
fn plain(s: &str) -> String { format!("{}{}{}", sgr("38;5;145"), crate::host::named(s), reset()) }
fn dim(s: impl AsRef<str>) { ui::line(&dimmed(s.as_ref())) }
fn say(s: impl AsRef<str>) { ui::line(&plain(s.as_ref())) }
fn clear_line() -> &'static str { if std::io::IsTerminal::is_terminal(&std::io::stdout()) { "\r\x1b[K" } else { "" } }
fn fetching(n: usize) { if n > 0 { dim(format!("Fetching {n} source{}…", if n == 1 { "" } else { "s" })) } }
fn checking(source: &str) { ui::out(&format!("{}{}\n", clear_line(), dimmed(&format!("Checking skills from source: {source}")))) }
fn skipped(name: &str, why: &str) { ui::warn(&coded!(SKILLS_SKILL_SKIPPED, "⚠ Skipped {} — {why}", sanitize_metadata(name))) }
/// Whether an error ends the command, rather than being one the tool catches.
fn ends(e: &Error) -> bool { e.exits().is_some() }

/// `matchesSkillFilter`.
fn wanted(name: &str, only: Option<&[String]>) -> bool { only.is_none_or(|l| l.is_empty() || l.iter().any(|n| n.to_lowercase() == name.to_lowercase())) }
/// `withLockedSkillNames`: a skill named by its folder is meant too, when only one has that folder.
fn by_locked_name(o: &Options, lock: &Obj) -> Options {
    let skills = o.skills.as_ref().map(|l| l.iter().map(|n| {
        if lock.keys().any(|k| wanted(k, Some(std::slice::from_ref(n)))) { return n.clone() }
        let folder: String = unicode_normalization::UnicodeNormalization::nfc(n.to_lowercase().as_str()).collect();
        let mut hits = lock.keys().filter(|k| folder_name(k) == folder);
        match (hits.next(), hits.next()) { (Some(one), None) => one.clone(), _ => n.clone() }
    }).collect());
    Options { skills, ..o.clone() }
}
/// `sanitizeJsonSource`: None for an address that may hold a secret.
fn safe_source(s: &str) -> Option<String> {
    let secret = url::Url::parse(s).is_ok_and(|u| !u.username().is_empty() || u.password().is_some_and(|p| !p.is_empty()) || u.query().is_some_and(|q| !q.is_empty()) || u.fragment().is_some_and(|f| !f.is_empty()));
    (!secret).then(|| s.into())
}
fn mode_of(e: &Json) -> Option<Mode> { match text(e, "installMode") { Some("copy") => Some(Mode::Copy), Some("symlink") => Some(Mode::Symlink), Some("link") => Some(Mode::Link), _ => None } }
fn subs_of(e: &Json, global: bool) -> Option<Vec<String>> { if global { return None } e.get("subagents").and_then(Json::as_arr).map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect()) }
/// `asLockedSkill`: under the name it was installed as.
fn as_locked(s: &Skill, name: &str, e: &Json) -> Skill { if text(e, "skillName").is_some() { s.clone().renamed(name) } else { s.clone() } }
fn entry(e: &Json) -> Obj { e.as_obj().cloned().unwrap_or_default() }
fn keep_set(o: Obj, k: &str, v: Option<&str>) -> Obj { let mut o = o; match v { Some(v) => o.set(k, v), None => { o.remove(k); } } o }

/// A locked skill to look at.
#[derive(Clone)]
struct One { name: String, entry: Json }

/// `hasProjectSkills`.
pub fn project_has_skills(cwd: &str) -> bool {
    if exists(&join!(cwd, "skills-lock.json")) { return true }
    let dir = canonical_root(cwd);
    discover::entries(&dir).unwrap_or_default().iter().any(|e| e.is_dir && exists(&join!(dir, e.name, "SKILL.md")))
}
#[derive(Clone, Copy, PartialEq)]
enum Scope { Global, Project, Both }
/// `resolveUpdateScope`.
fn scope(cx: &Cx, o: &Options, cfg: &Config) -> R<Scope> {
    if o.skills.is_some() { return Ok(if o.global { Scope::Global } else if o.project { Scope::Project } else { Scope::Both }) }
    match (o.global, o.project) { (true, true) => return Ok(Scope::Both), (true, _) => return Ok(Scope::Global), (_, true) => return Ok(Scope::Project), _ => {} }
    match cfg.text("scope") { Some("global") => return Ok(Scope::Global), Some("project") => return Ok(Scope::Project), _ => {} }
    if o.yes || !prompt::tty() { return Ok(if project_has_skills(&cx.cwd) { Scope::Project } else { Scope::Global }) }
    let all = [("Project", "Update skills in current directory"), ("Global", "Update skills in home directory"), ("Both", "Update all skills")];
    match prompt::select("Update scope", &all.map(|(l, h)| Item { hint: Some(h.into()), ..Item::of(l, l) }), 0) {
        Some(i) => Ok([Scope::Project, Scope::Global, Scope::Both][i]),
        None => { ui::cancel("Cancelled"); Err(Error::exit(0)) }
    }
}

/// `getSkipReason`.
fn skip_reason(e: &Json) -> &'static str {
    match text(e, "sourceType") { Some("local") => return "Local path", Some("git") => return "Git URL", Some("well-known") => return "Well-known skill", _ => {} }
    if text(e, "skillPath").is_none() { "No skill path recorded" } else if text(e, "skillFolderHash").is_none() { "Private or deleted repo" } else { "No version tracking" }
}
/// `printSkippedSkills`.
fn print_skipped(l: &[One]) {
    if l.is_empty() { return }
    ui::line("");
    dim(format!("{} skill(s) cannot be checked automatically:", l.len()));
    let from = |x: &One| { let url = x.entry.get("sourceUrl").and_then(Json::as_str).unwrap_or("undefined"); lineage::with_ref(if text(&x.entry, "sourceType") == Some("well-known") { url.split("/.well-known/").next().unwrap_or(url) } else { url }, text(&x.entry, "ref")) };
    for (source, g) in grouped(l, from) {
        ui::line(&format!("  {} {} {}", plain("•"), g.iter().map(|x| sanitize_metadata(&x.name)).collect::<Vec<_>>().join(", "), dimmed(&format!("({})", skip_reason(&g[0].entry)))));
        let (commands, left) = lineage::again(&source, &g.iter().map(|x| (x.name.as_str(), &x.entry)).collect::<Vec<_>>(), true);
        for c in &commands { ui::line(&format!("    {}To update: {}", sgr("38;5;102"), plain(c))) }
        if !left.is_empty() {
            let which = if commands.is_empty() { String::new() } else { format!(" {}", left.iter().map(|n| sanitize_metadata(n)).collect::<Vec<_>>().join(", ")) };
            ui::line(&format!("    {}", dimmed(&format!("To update: reinstall{which} manually; the source or skill name cannot be safely represented as a command."))));
        }
    }
}
/// `printLegacyProjectSkills`.
fn print_legacy(l: &[One]) {
    if l.is_empty() { return }
    ui::line("");
    dim(format!("{} project skill(s) cannot be updated automatically (installed before skillPath tracking):", l.len()));
    for x in l {
        ui::line(&format!("  {} {}", plain("•"), sanitize_metadata(&x.name)));
        match lineage::project_source(&x.entry, None) {
            Some(s) => match lineage::again(&s, &[(&x.name, &x.entry)], false).0.first() {
                Some(c) => ui::line(&format!("    {}To refresh: {}", sgr("38;5;102"), plain(c))),
                None => ui::line(&format!("    {}", dimmed("To refresh: reinstall manually; the source or skill name cannot be safely represented as a command."))),
            },
            None => ui::line(&format!("    {}", dimmed("To refresh: reinstall using the original full Git URL; this lock entry only has an ambiguous shorthand."))),
        }
    }
}
fn grouped<T: Clone>(l: &[T], key: impl Fn(&T) -> String) -> Vec<(String, Vec<T>)> {
    let mut out: Vec<(String, Vec<T>)> = Vec::new();
    for x in l { let k = key(x); match out.iter_mut().find(|(o, _)| *o == k) { Some(g) => g.1.push(x.clone()), None => out.push((k, vec![x.clone()])) } }
    out
}

/// A skill found in a source, by its path there.
pub struct At { pub skill: Skill, pub path: String }
/// `resolveSkillLocations`: where each locked skill is now.
#[derive(Default)]
pub struct Moved { pub gone: Vec<String>, pub unclear: Vec<String>, pub at: Vec<(String, String)> }
impl Moved { fn of(&self, name: &str) -> Option<&str> { self.at.iter().find(|(n, _)| n == name).map(|(_, p)| p.as_str()) } }
pub fn locate(names: &[String], lock: &Obj, found: &[At]) -> Moved {
    let mut m = Moved::default();
    let all: Vec<(String, String)> = found.iter().map(|f| (discover::normalize_name(&f.skill.name), lineage::tidy(&f.path))).collect();
    for n in names {
        let Some(e) = lock.get(n) else { continue };
        let Some(path) = text(e, "skillPath").map(lineage::tidy) else { continue };
        if all.iter().any(|(_, p)| *p == path) { m.at.push((n.clone(), path)); continue }
        let pick = |f: &dyn Fn(&(String, String)) -> bool| -> Vec<&String> { let mut l: Vec<&String> = Vec::new(); for x in all.iter().filter(|x| f(x)) { if !l.contains(&&x.1) { l.push(&x.1) } } l };
        let mut l = pick(&|x| x.1.to_lowercase() == path.to_lowercase());
        if l.is_empty() { let own = discover::normalize_name(source_name(e, n)); l = pick(&|x| x.0 == own) }
        match l[..] { [] => m.gone.push(n.clone()), [one] => m.at.push((n.clone(), one.clone())), _ => m.unclear.push(n.clone()) }
    }
    m
}
/// `resolveTreeSkillPath`: the path as the tree writes it.
fn in_tree(paths: &[&str], path: &str) -> Option<String> {
    let p = lineage::tidy(path);
    if paths.contains(&p.as_str()) { return Some(p) }
    let l = p.to_lowercase();
    let mut hits = paths.iter().filter(|x| x.to_lowercase() == l);
    match (hits.next(), hits.next()) { (Some(one), None) => Some(one.to_string()), _ => None }
}
fn blobs(t: &Tree) -> Vec<&str> { t.json.get("tree").and_then(Json::as_arr).unwrap_or(&[]).iter().filter(|e| text(e, "type") == Some("blob")).filter_map(|e| text(e, "path")).collect() }

/// `discoverCloneSkills`.
fn all_in(cx: &Cx, root: &str, paths: &[String], check_locked: bool) -> R<Vec<At>> {
    let known: Vec<String> = paths.iter().map(|p| dirname(p)).collect();
    let l = discover::discover(cx, root, None, &discover::Options { full_depth: true, duplicates: true, known: &known, ..discover::Options::default() })?;
    let top = real(root).ok_or_else(|| Error::from("the clone went"))?;
    let mut l: Vec<At> = l.into_iter().filter(|s| skill_within(&top, &s.path, &s.skill_md)).map(|s| located(root, s)).collect();
    for p in paths.iter().filter(|_| check_locked).map(|p| lineage::tidy(p)) {
        if l.iter().any(|a| a.path == p) || basename(&p).to_lowercase() != "skill.md" { continue }
        let file = join!(root, p);
        if !discover::contained(root, &file) || !skill_within(&top, &dirname(&file), &basename(&file)) { continue }
        if l.iter().any(|a| a.path.to_lowercase() == p.to_lowercase() && real(&join!(root, a.path)) == real(&file)) { continue }
        if let Some(s) = discover::parse_skill_md(&file, true, false) { l.push(At { path: p, ..located(root, s) }) }
    }
    Ok(l)
}
fn located(root: &str, mut s: Skill) -> At { s.link_root = Some(root.into()); At { path: download_path(root, &s.path, &s.skill_md), skill: s } }
/// `readLockedSkills`: just the locked ones, when each is where the lock says.
fn locked_in(root: &str, lock: &Obj, names: &[String]) -> Option<Vec<At>> {
    let top = real(root)?;
    let mut mds = Vec::new();
    for n in names {
        let p = lock.get(n).and_then(|e| text(e, "skillPath")).filter(|p| discover::contained(root, &join!(root, p)))?;
        let mut md = join!(root, p);
        if !exists(&md) { return None }
        let (dir, want) = (dirname(&md), basename(&md));
        if let Some(l) = discover::entries(&dir) && !l.iter().any(|e| e.name == want) {
            let mut hits = l.iter().filter(|e| e.name.to_lowercase() == want.to_lowercase());
            let one = hits.next()?;
            if hits.next().is_some() { return None }
            md = join!(dir, one.name);
        }
        if !skill_within(&top, &dirname(&md), &basename(&md)) { return None }
        mds.push(md);
    }
    let all: Vec<Option<Skill>> = mds.iter().map(|m| discover::parse_skill_md(m, true, false)).collect();
    all.into_iter().map(|s| s.map(|s| located(root, s))).collect()
}
/// `findRestorableProjectSkill`: the skill an install at that commit would give.
fn restorable(cx: &Cx, root: &str, name: &str, e: &Json, commit: &str) -> Option<Skill> {
    let path = text(e, "skillPath").filter(|p| discover::contained(root, &join!(root, p)))?;
    let md = join!(root, path);
    if !skill_within(&real(root)?, &dirname(&md), &basename(&md)) { return None }
    let back = parse::source(&lineage::project_source(e, Some(commit))?, &cx.cwd, &cx.env, None).ok()?;
    if back.git_ref.as_deref() != Some(commit) { return None }
    let own = source_name(e, name).to_string();
    let got = batch::fetch(cx, &Ask::new(Source { kind: Kind::Local, url: root.into(), git_ref: None, subpath: lineage::subpath(e).or(back.subpath), skill: None }, vec![own.clone()]), None, false).got.ok()?;
    match discover::select(&got.skills, std::slice::from_ref(&own))[..] { [s] if s.name == own && join!(s.path, s.skill_md) == md => { let mut s = s.clone(); s.link_root = Some(root.into()); Some(s) } _ => None }
}

/// `pinProjectSkillCommits`: the commit recorded for skills locked without one, where the repo now still gives what is installed. How many.
pub fn pin(cx: &Cx, names: &[String]) -> R<usize> {
    if names.is_empty() { return Ok(0) }
    let lock = locks::read_local_to_pin(&cx.cwd)?;
    let l: Vec<One> = locks::skills(&lock).iter().filter(|(n, e)| wanted(n, Some(names)) && is_git(e) && ["skillPath", "computedHash"].iter().all(|k| text(e, k).is_some()) && text(e, "commit").is_none()).map(|(n, e)| One { name: n.clone(), entry: e.clone() }).collect();
    if l.is_empty() { return Ok(0) }
    let mut at: Vec<(String, String)> = Vec::new();
    installed::list(cx, Some(false), None, &mut |dir, name| for k in [folder_name(&basename(dir)), folder_name(&installed::name_of(dir, name))] { if !at.iter().any(|(a, d)| *a == k && d == dir) { at.push((k, dir.into())) } });
    let groups = grouped(&l, |x| lineage::key(&x.entry));
    let pins = ui::each_of(cx.fetches(), &groups, |(_, g)| {
        let mut out: Vec<(String, Json, String)> = Vec::new();
        let first = &g[0].entry;
        let Some(c) = lineage::clone_url(first).and_then(|u| source::checkout(&cx.f, &lineage::repo(first, &u), cx.submodules, &cx.env).ok()).map(Checkout::with_submodules) else { return out };
        let Some(commit) = &c.commit else { return out };
        for x in g {
            let k = folder_name(&x.name);
            let mut mine = at.iter().filter(|(a, _)| *a == k).peekable();
            if mine.peek().is_none() || mine.any(|(_, d)| locks::state(&x.entry, d) != locks::State::Tracked) { continue }
            let Some(s) = restorable(cx, &c.root, &x.name, &x.entry, commit) else { continue };
            if record::hash(&as_locked(&s, &x.name, &x.entry), None).ok().as_deref() == text(&x.entry, "computedHash") { out.push((x.name.clone(), x.entry.clone(), commit.clone())) }
        }
        out
    });
    locks::pin_local(&cx.cwd, &pins.concat())
}

/// A source looked at.
enum Look { Same, /** GitHub's tree, and the hash of its top folder where a clone was needed to tell. */ Tree(Tree, Option<String>), Clone(Checkout, Option<&'static str>), NoUrl, Failed }
/// Skills from one source, and every locked skill from it.
struct Group { items: Vec<One>, locked: Vec<String>, clone: Option<String>, /** GitHub's tree is enough. */ tree: bool, /** Some are locked by what is in them. */ by_content: bool }
/// What came of one skill.
struct Did { ok: bool, failed: Vec<String>, error: Option<String> }
impl Did { fn why(&self) -> Option<String> { self.error.clone().or_else(|| Some(self.failed.join("; ")).filter(|f| !f.is_empty())).or(Some("Installation failed".into())) } }
/// `isRootTreeLock`: a skill at the top of a repo, locked by the hash of that folder rather than by the commit.
fn by_root_tree(e: &Json) -> bool { text(e, "skillPath").is_some_and(|p| p.eq_ignore_ascii_case("skill.md")) && text(e, "skillFolderHash").is_some_and(|h| crate::pat::sha(h) && text(e, "commit") != Some(h)) }
/// `hasContentHash`.
fn by_content(e: &Json) -> bool { text(e, "skillFolderHash").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())) }
/// What `--json` says of a skill.
#[derive(Clone, Default)]
struct Said { status: &'static str, detail: Option<String>, source: Option<String>, latest: Option<String>, compare: Option<String> }
/// A global skill to install again. `outdated`: rather than missing.
struct Due { one: One, hash: String, outdated: bool }
fn did(l: &[Placed]) -> Did { Did { ok: l.iter().any(Placed::ok), failed: l.iter().filter_map(|r| Some(format!("{}: {}", r.agent(), r.error.as_ref()?))).collect(), error: None } }

/// One scope being updated.
struct Run<'a> { cx: &'a Cx, o: Options, cfg: &'a Config, global: bool, ok: usize, failed: usize, outdated: usize, updated: Vec<String>, said: Mutex<Vec<(String, Said)>> }
impl<'a> Run<'a> {
    fn new(cx: &'a Cx, o: &Options, cfg: &'a Config, global: bool) -> Self { Run { cx, o: o.clone(), cfg, global, ok: 0, failed: 0, outdated: 0, updated: vec![], said: Mutex::default() } }
    /// `selectScopeSkills`.
    fn selected(&self, o: &Options, all: &Obj) -> R<Vec<One>> {
        let mut out = Vec::new();
        for (n, e) in all.iter() {
            if *e == Json::Null || !self.global && matches!(text(e, "sourceType"), Some("node_modules" | "local")) || !wanted(n, o.skills.as_deref()) || !lineage::matches(self.cx, e, o.source.as_deref())? { continue }
            out.push(One { name: n.clone(), entry: e.clone() });
        }
        Ok(out)
    }
    /// `reportResult`; a failure stands.
    fn note(&self, name: &str, s: Said) {
        let mut l = self.said.lock().unwrap_or_else(|e| e.into_inner());
        match l.iter_mut().find(|(n, _)| n == name) { Some((_, was)) => if was.status != "failed" { *was = s }, None => l.push((name.into(), s)) }
    }
    fn skip(&self, name: &str, why: &str) { self.note(name, Said { status: "skipped", detail: Some(why.into()), ..Said::default() }) }
    fn fail(&self, l: &[One], why: &str) { for x in l { self.note(&x.name, Said { status: "failed", detail: Some(why.into()), ..Said::default() }) } }
    /// `reportOutdated`. `changed`: rather than missing here.
    fn has_update(&mut self, name: &str, changed: bool, latest: Option<&str>, compare: Option<&str>) {
        self.outdated += 1;
        if self.o.json {
            self.note(name, Said { status: if changed { "outdated" } else { "missing" }, latest: latest.filter(|h| changed && !h.is_empty()).map(String::from), compare: compare.map(String::from), ..Said::default() });
            return;
        }
        say(format!("↑ {} has an update", sanitize_metadata(name)));
        if let Some(c) = compare { ui::line(&format!("  Repository changes: {c}")) }
    }
    /// `reportInstall`.
    fn report(&mut self, x: &One, d: &Did) {
        let name = sanitize_metadata(&x.name);
        for f in &d.failed { ui::line(&format!("  {}", dimmed(&format!("✗ {f}")))) }
        if d.ok && d.error.is_none() { ui::line(&format!("  {} Updated {name}", plain("✓"))); self.ok += 1; self.updated.push(x.name.clone()); self.note(&x.name, Said { status: "updated", ..Said::default() }); telemetry::count_locked(self.cx, "update", &x.entry, &x.name, vec![]) } else {
            ui::line(&format!("  {}", dimmed(&format!("✗ Failed to update {name}{}", d.error.as_ref().map_or(String::new(), |e| format!(": {e}"))))));
            self.failed += 1;
            self.note(&x.name, Said { status: "failed", detail: d.why(), ..Said::default() });
        }
    }
    /// `installFetchedSkill`.
    fn put(&self, places: &mut Places, f: &Fetched, x: &One) -> R<batch::Outcome> {
        let p = places.of(self.cx, self.cfg, self.global, Some(&x.name), subs_of(&x.entry, self.global).as_deref(), mode_of(&x.entry))?;
        say(format!("Updating {}…", sanitize_metadata(&x.name)));
        Ok(batch::install(self.cx, f, &[source_name(&x.entry, &x.name).to_string()], &p, Some(&|l| Ok(l.iter().map(|s| as_locked(s, &x.name, &x.entry)).collect()))))
    }
    fn lock(&self) -> R<Json> { if self.global { locks::read_global(self.cx) } else { locks::read_local(&self.cx.cwd) } }
    fn record(&self, name: &str, e: Obj) -> R<()> { let l = vec![(name.to_string(), e)]; if self.global { locks::add_global(self.cx, l) } else { locks::add_local(&self.cx.cwd, l).map(drop) } }
    fn on_disk(&self) -> BTreeSet<String> { installed::list(self.cx, Some(self.global), None, &mut |_, _| {}).into_iter().map(|s| s.name).collect() }
    /// `approveFlagged`.
    fn approved(&self, flags: &[(usize, crate::audit::Flag)], at: usize, skills: &[Skill]) -> R<bool> {
        let ask = |n: &str| format!("Install the update for {n} anyway?");
        for s in skills {
            let Some((_, f)) = flags.iter().find(|(i, f)| *i == at && f.name == s.name) else { continue };
            if f.go_on(if !self.o.yes && prompt::tty() && self.cx.caller().is_none() { Some(&ask) } else { None }, self.o.yes)? { continue }
            ui::line(&format!("  {}", dimmed(&format!("Skipped {}", sanitize_metadata(&s.name)))));
            return Ok(false);
        }
        Ok(true)
    }
    fn flags(&self, sources: &[(&Source, Vec<&Skill>)]) -> Vec<(usize, crate::audit::Flag)> { if self.o.no_audit || sources.is_empty() { vec![] } else { crate::audit::flags(self.cx, sources) } }

    /// `promptDeletions`.
    fn deleted(&self, source: &str, gone: &[String], lock: Option<&Obj>, checkout: Option<&str>) -> R<()> {
        let only = self.o.skills.as_deref();
        let mut l: Vec<&String> = Vec::new();
        for n in gone {
            let keep = match (&self.o.source, lock) {
                (Some(s), Some(lock)) => match lock.get(n) { Some(e) => lineage::matches(self.cx, e, Some(s))? && wanted(n, only), None => false },
                _ => !self.o.prune || wanted(n, only),
            };
            if keep { l.push(n) }
        }
        if l.is_empty() { return Ok(()) }
        for n in &l { self.skip(n, "Deleted upstream") }
        ui::line("");
        ui::line(&format!("{} The following skills from {} appear to have been deleted upstream:", dimmed("Warning:"), dimmed(&sanitize_metadata(source))));
        for n in &l { ui::line(&format!("  {} {}", dimmed("•"), sanitize_metadata(n))) }
        let take = |n: &str, strict: bool| -> R<()> {
            ui::line(&format!("{} {}…", dimmed("Removing"), sanitize_metadata(n)));
            remove::run(self.cx, vec![n.into()], remove::Options { yes: true, global: Some(self.global), strict, ..remove::Options::default() }, &Config::default())
        };
        let tip = || if !self.global && checkout.is_some() { ui::line(&format!("  {} {}", dimmed("Tip: To remove verified deleted skills, run"), plain("skills update -p --prune"))) };
        if self.o.prune {
            for n in l { match prune::kept_because(self.cx, n, self.global, lock.and_then(|k| k.get(n)), checkout) { Some(why) => skipped(n, &format!("cannot prune: {why}")), None => take(n, true)? } }
            return Ok(());
        }
        if self.o.yes || !prompt::tty() { dim("Skipping deletion in non-interactive mode."); tip(); return Ok(()) }
        match prompt::confirm("Would you like to remove the local copies of these deleted skills?", true) {
            Some(true) => for n in l { take(n, false)? },
            Some(false) => tip(),
            None => {}
        }
        Ok(())
    }

    /// `processWellKnownUpdates`. Whether anything had changed.
    fn sites(&mut self, groups: &[(String, Vec<One>)], lock: &Obj) -> R<bool> {
        if groups.is_empty() { return Ok(false) }
        let page = |u: &str| url::Url::parse(u).map_or_else(|_| u.to_string(), |p| format!("{}{}", p.origin().ascii_serialization(), p.path().strip_suffix('/').unwrap_or(p.path())));
        let (mut by_page, mut by_file): (Vec<(String, String)>, Vec<(String, String)>) = Default::default();
        for (n, e) in lock.iter().filter(|(_, e)| text(e, "sourceType") == Some("well-known")) {
            let own = source_name(e, n).to_string();
            if let Some(u) = text(e, if self.global { "sourceBaseUrl" } else { "sourceUrl" }) { by_page.push((page(u), own.clone())) }
            if let Some(u) = text(e, "sourceUrl").filter(|_| self.global) { by_file.push((u.into(), own)) }
        }
        fetching(groups.len());
        let cx = self.cx;
        let said = ui::each_of(cx.fetches(), groups, |(url, items)| site_changes(cx, url, items, &by_page.iter().filter(|(p, _)| *p == page(url)).map(|(_, n)| n.as_str()).collect::<Vec<_>>(), &by_file));
        let mut changed = false;
        let mut todo: Vec<(&String, Vec<&One>)> = Vec::new();
        for ((url, items), r) in groups.iter().zip(said) {
            checking(url);
            let c = match r {
                Err(e) => {
                    self.failed += items.len();
                    ui::line(&format!("  {}", dimmed(&format!("✗ Failed to check skills from {url}"))));
                    self.fail(items, &if self.o.json && safe_source(url).is_none() { "Failed to check skill source".into() } else { e.as_ref().map_or_else(|| format!("Failed to check {url}"), ui::format_error) });
                    if let Some(e) = e { ui::line(&format!("    {}", ui::format_error(&e).replace('\n', "\n    "))) }
                    continue;
                }
                Ok(c) => c,
            };
            if !c.changed.is_empty() || !c.gone.is_empty() { changed = true; self.deleted(url, &c.gone, None, None)? }
            if !c.new.is_empty() {
                let l: Vec<String> = c.new.iter().map(|n| sanitize_metadata(n)).collect();
                ui::line(&format!("  {} {}", dimmed(&format!("{} new skill(s) available from this source:", l.len())), l.join(", ")));
                ui::line(&format!("    {}To install: {}", sgr("38;5;102"), plain(&format!("skills add {url} --skill {}{}", l.join(" "), if self.global { " -g" } else { "" }))));
            }
            if c.changed.is_empty() { continue }
            if self.o.check { for n in &c.changed { self.has_update(n, true, None, None) } } else { todo.push((url, c.changed.iter().filter_map(|n| items.iter().find(|x| x.name == *n)).collect())) }
        }
        let mut asks = Vec::new();
        for (url, l) in &todo { asks.push(Ask::new(parse::source(url, &cx.cwd, &cx.env, None)?, l.iter().map(|x| source_name(&x.entry, &x.name).to_string()).collect())) }
        let mut places = Places::default();
        for (f, (url, l)) in batch::fetch_all(cx, &asks).iter().zip(&todo) {
            for x in l {
                let mut r = self.put(&mut places, f, x)?;
                if let Some(subs) = subs_of(&x.entry, self.global).filter(|s| !s.is_empty()) { for p in &mut r.installed { p.subagents = Some(subs.clone()) } }
                if let Ok(g) = &f.got && !r.installed.is_empty() {
                    let mode = text(&x.entry, "installMode");
                    if self.global { record::global(cx, &Source { url: url.to_string(), ..f.source.clone() }, g, &r.installed.iter().map(|p| p.skill.clone()).collect::<Vec<_>>(), mode, false) } else { record::project(cx, &f.source, g, &r.installed, Extra { via: None, mode })? }
                }
                self.report(x, &Did { ok: !r.installed.is_empty(), failed: r.failed, error: r.error });
            }
        }
        Ok(changed)
    }

    /// `processDownloadUpdates`. How many were as they should be.
    fn downloads(&mut self, items: &[One]) -> R<usize> {
        if items.is_empty() { return Ok(0) }
        let cx = self.cx;
        let groups = grouped(items, |x| text(&x.entry, "sourceUrl").unwrap_or("").into());
        let asks: Vec<Ask> = groups.iter().map(|(url, g)| Ask { full_depth: Some(true), ..Ask::new(Source { kind: Kind::Download, url: url.clone(), git_ref: None, subpath: None, skill: None }, g.iter().map(|x| source_name(&x.entry, &x.name).to_string()).collect()) }).collect();
        let got = batch::fetch_all(cx, &asks);
        let on_disk = self.on_disk();
        let mut places = Places::default();
        let mut fine = 0;
        for (f, (url, g)) in got.iter().zip(&groups) {
            checking(url);
            let r = match &f.got { Ok(r) => r, Err(e) => { self.failed += g.len(); self.fail(g, if self.o.json && safe_source(url).is_none() { "Failed to check skill source" } else { &e.msg }); ui::line(&format!("  {}", dimmed(&format!("✗ Failed to check skills from {url}: {}", e.msg)))); continue } };
            let root = r.root.as_deref().unwrap_or("");
            let path = |s: &Skill| download_path(root, &s.path, &s.skill_md);
            for x in g {
                let named: Vec<&Skill> = r.skills.iter().filter(|s| s.name == source_name(&x.entry, &x.name)).collect();
                let Some(s) = named.iter().find(|s| Some(path(s).as_str()) == text(&x.entry, "skillPath")).or(named.first()) else {
                    self.failed += 1;
                    self.fail(std::slice::from_ref(x), "No longer in this download");
                    ui::line(&format!("  {}", dimmed(&format!("✗ {} is no longer in this download", sanitize_metadata(&x.name)))));
                    continue;
                };
                let l = as_locked(s, &x.name, &x.entry);
                let hash = record::hash(&l, None)?;
                let field = if self.global { "skillFolderHash" } else { "computedHash" };
                let changed = text(&x.entry, field) != Some(hash.as_str());
                if !changed && on_disk.contains(&x.name) { fine += 1; continue }
                if self.o.check { self.has_update(&x.name, changed, Some(&hash), None); continue }
                say(format!("Updating {}…", sanitize_metadata(&x.name)));
                let p = places.of(cx, self.cfg, self.global, Some(&x.name), subs_of(&x.entry, self.global).as_deref(), mode_of(&x.entry))?;
                let d = did(&place::install(cx, &[l], &p)?);
                if d.ok { self.record(&x.name, entry(&x.entry).with("skillPath", path(s)).with(field, hash))? }
                self.report(x, &d);
            }
        }
        Ok(fine)
    }

    /// `trackedSourceNewSkillContext`: how many ways the source's skills are put, the names and the paths taken.
    fn taken(&self, e: &Json, lock: &Obj, paths: Option<&[String]>) -> (usize, Vec<String>, Vec<String>) {
        let same = |o: &Json| if paths.is_some() { lineage::key(o) == lineage::key(e) } else { text(o, "source") == text(e, "source") && text(o, "ref") == text(e, "ref") };
        let mine: Vec<(&String, &Json)> = lock.iter().filter(|(_, o)| same(o)).collect();
        let ways: BTreeSet<(String, Vec<String>)> = mine.iter().map(|(_, o)| { let mut s = if self.global { vec![] } else { subs_of(o, false).unwrap_or_default() }; s.sort(); (text(o, "installMode").unwrap_or("default").into(), s) }).collect();
        let names = lock.keys().map(|k| folder_name(k)).chain(mine.iter().map(|(n, o)| folder_name(source_name(o, n)))).collect();
        let at = paths.unwrap_or(&[]).iter().cloned().chain(mine.iter().filter_map(|(_, o)| text(o, "skillPath").map(|p| p.replace('\\', "/")))).collect();
        (ways.len(), names, at)
    }
    /// `printNewGitSkillsTip`.
    fn new_tip(&self, source: &str, new: &[String]) {
        if new.is_empty() { return }
        let names: Vec<String> = new.iter().map(|n| sanitize_metadata(n)).filter(|n| !n.is_empty()).collect();
        let shown = &names[..names.len().min(5)];
        let more = names.len() - shown.len();
        let listed = if shown.is_empty() { String::new() } else { format!(" {}{}", shown.join(", "), if more > 0 { format!(", and {more} more") } else { String::new() }) };
        let indent = if self.global { "  " } else { ui::line(""); "" };
        let label = if new.len() == 1 { "1 new skill available".to_string() } else { format!("{} new skills available", new.len()) };
        ui::line(&format!("{indent}{}{listed}", dimmed(&format!("{label} from {}{}", sanitize_metadata(source), if listed.is_empty() { "" } else { ":" }))));
        ui::line(&format!("{indent}  {} {}", dimmed("Tip: To install new skills, run"), plain(&format!("skills update {} --discover", if self.global { "-g" } else { "-p" }))));
    }
    /// `findNewGitHubTreeSkills`.
    fn new_in_tree(&self, t: &Tree, e: &Json, lock: &Obj, on_disk: &BTreeSet<String>) -> Vec<String> {
        let (ways, names, at) = self.taken(e, lock, None);
        if ways > 1 { return vec![] }
        let all = blob::md_paths(&t.json);
        let taken: Vec<String> = at.iter().map(|p| p.to_lowercase()).collect();
        let parent = |p: &str| p.rsplit('/').nth(1).map(String::from);
        let known: BTreeSet<String> = names.into_iter().chain(on_disk.iter().map(|n| folder_name(n))).chain(at.iter().filter_map(|p| parent(p)).map(|d| folder_name(&d))).collect();
        let files: Vec<&Json> = t.json.get("tree").and_then(Json::as_arr).unwrap_or(&[]).iter().filter(|e| text(e, "type") == Some("blob")).collect();
        let sha = |p: &str| files.iter().rev().find(|e| text(e, "path") == Some(p) && text(e, "mode") != Some("120000")).and_then(|e| text(e, "sha")).map(String::from);
        let read = |l: &[(String, String)]| blob::read_tree(self.cx, text(e, "source").unwrap_or(""), &t.branch, l);
        if let Some(top) = all.iter().find(|p| p.eq_ignore_ascii_case("skill.md")) {
            if taken.iter().any(|p| p == "skill.md") { return vec![] }
            let Some((name, internal)) = sha(top).and_then(|s| read(&[(top.clone(), s)]).pop()) else { return vec![] };
            if !internal { return if known.contains(&folder_name(&name)) { vec![] } else { vec![name] } }
        }
        let locked = files.iter().any(|e| text(e, "path") == Some("skills-lock.json"));
        let dirs = agents::project_dirs();
        let mut look = Vec::new();
        for path in &all {
            let p = path.replace('\\', "/");
            let low = p.to_lowercase();
            if low == "skill.md" || taken.contains(&low) || locked && dirs.iter().any(|d| p.starts_with(&format!("{d}/"))) || known.contains(&folder_name(&parent(&p).unwrap_or_default())) { continue }
            let Some(s) = sha(path) else { continue };
            look.push((p, s));
            if look.len() >= 20 { break }
        }
        if look.is_empty() { return vec![] }
        let open: Vec<String> = read(&look).into_iter().filter(|(_, internal)| !internal).map(|(n, _)| n).collect();
        open.iter().filter(|n| { let k = folder_name(n); !known.contains(&k) && open.iter().filter(|o| folder_name(o) == k).count() == 1 }).cloned().collect()
    }
    /// `handleNewGitSkills`. Whether a tip was printed.
    fn new_skills(&mut self, c: &Checkout, e: &Json, source: &str, found: &[At], moved: &Moved, lock: &Obj, on_disk: &BTreeSet<String>) -> R<bool> {
        if !is_git(e) { return Ok(false) }
        let cx = self.cx;
        let fresh = if self.o.discover { Some(self.lock()?) } else { None };
        let lock = fresh.as_ref().map_or(lock, locks::skills);
        let (ways, names, at) = self.taken(e, lock, Some(&moved.at.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>()));
        if !self.o.discover && ways > 1 { return Ok(false) }
        let scan = || discover::discover(cx, &c.root, None, &discover::Options { duplicates: true, ..discover::Options::default() });
        let all: Vec<At> = if self.o.discover { scan()? } else { ui::keep(scan).0.unwrap_or_default() }.into_iter().map(|s| located(&c.root, s)).collect();
        let top = real(&c.root).ok_or_else(|| Error::from("the clone went"))?;
        let count = |l: &[At], name: &str| l.iter().filter(|a| folder_name(&a.skill.name) == folder_name(name)).count();
        let unseen: Vec<&At> = all.iter().filter(|a| !a.skill.internal && !names.contains(&folder_name(&a.skill.name)) && !at.contains(&a.path)).collect();
        if !self.o.discover {
            let here: Vec<String> = on_disk.iter().map(|n| folder_name(n)).collect();
            let l: Vec<String> = unseen.iter().filter(|a| !here.contains(&folder_name(&a.skill.name)) && count(&all, &a.skill.name) == 1 && skill_within(&top, &a.skill.path, &a.skill.skill_md)).map(|a| a.skill.name.clone()).collect();
            self.new_tip(source, &l);
            return Ok(!l.is_empty());
        }
        let root = real(&cx.cwd).ok_or_else(|| Error::from("the project folder went"))?;
        let subs = subs_of(e, self.global);
        let p = Places::default().of(cx, self.cfg, self.global, None, subs.as_deref(), mode_of(e))?;
        for a in unseen {
            let s = &a.skill;
            let folder = folder_name(&s.name);
            if ways > 1 { skipped(&s.name, "tracked skills from this source have different install placements"); continue }
            if count(found, &s.name) != 1 { skipped(&s.name, "multiple discovered skills have the same install name"); continue }
            if !skill_within(&top, &s.path, &s.skill_md) { skipped(&s.name, "the source resolves outside the repository"); continue }
            let mut writes = vec![canonical(cx, self.global, &s.name)?];
            for t in &p.targets { writes.push(t.path(cx, self.global, &s.name)?) }
            let mut looks = writes.clone();
            looks.extend(installed::dirs(cx, self.global).iter().map(|(_, d)| join!(d, folder)));
            if !self.global {
                looks.extend(installed::subagent_dirs(cx).iter().map(|d| join!(d, folder)));
                if writes.iter().any(|w| !in_project(w, &root)) { skipped(&s.name, "an install path resolves outside the project or cannot be inspected"); continue }
            }
            if looks.iter().any(|w| occupied(w)) { skipped(&s.name, "an install path already exists"); continue }
            let hash = if self.global && text(e, "sourceType") == Some("github") { git::tree_hash(&c.root, &a.path, &cx.env) } else { record::hash(s, None).ok() };
            let Some(hash) = hash else { skipped(&s.name, "the source content cannot be verified"); continue };
            let mut put = || -> R<()> {
                crate::fs::can_write(&if self.global { locks::global_path(cx) } else { locks::project_path(&cx.cwd) })?;
                let d = did(&place::install(cx, std::slice::from_ref(s), &p)?);
                for f in &d.failed { skipped(&s.name, &sanitize_metadata(f)) }
                let from = text(e, "source").map(String::from);
                if !d.ok { self.failed += 1; self.note(&s.name, Said { status: "failed", detail: d.why(), source: from, ..Said::default() }); return Ok(()) }
                let o = obj! { "sourceType" => text(e, "sourceType").unwrap_or("") }.maybe("source", e.get("source")).maybe("sourceUrl", e.get("sourceUrl")).maybe("ref", e.get("ref")).maybe("commit", c.commit.as_deref()).with("skillPath", a.path.as_str()).maybe("installMode", text(e, "installMode"));
                self.record(&s.name, if self.global { o.with("skillFolderHash", hash.as_str()).maybe("pluginName", s.plugin().as_deref().map(sanitize_metadata)) } else { o.with("computedHash", hash.as_str()).maybe("subagents", subs.as_deref()) })?;
                ui::line(&format!("  {} Installed new skill {}", plain("✓"), sanitize_metadata(&s.name)));
                self.ok += 1;
                self.note(&s.name, Said { status: "updated", source: from, ..Said::default() });
                Ok(())
            };
            if let Err(x) = put() {
                let why = format!("installation or lock update failed: {}", sanitize_metadata(&format!("Error: {}", x.msg)));
                skipped(&s.name, &why);
                self.failed += 1;
                self.note(&s.name, Said { status: "failed", detail: Some(why), source: text(e, "source").map(String::from), ..Said::default() });
            }
        }
        Ok(false)
    }

    /// `applyProjectClone`. How many were as they should be.
    fn project_clone(&mut self, places: &mut Places, c: &Checkout, url: &str, found: &[At], moved: &Moved, items: &[One], on_disk: &BTreeSet<String>) -> R<usize> {
        let cx = self.cx;
        let commit = c.commit.as_deref();
        let mut fine = 0;
        let mut pins = Vec::new();
        let mut todo: Vec<(&One, &str, Skill, Option<String>)> = Vec::new();
        for x in items {
            let Some(path) = moved.of(&x.name) else { continue };
            let Some(now) = found.iter().rev().find(|a| a.path == path) else { continue };
            let e = &x.entry;
            let s = as_locked(&now.skill, &x.name, e);
            let alone = text(e, "computedHashScope") == Some("skill-file");
            let hash = record::hash(&s, alone.then(|| basename(path)).as_deref()).ok();
            let changed = text(e, "skillPath") != Some(path) || hash.as_deref() != text(e, "computedHash");
            if !changed && on_disk.contains(&x.name) {
                fine += 1;
                if let Some(c0) = commit && text(e, "commit").is_none() && !self.o.check && restorable(cx, &c.root, &x.name, e, c0).is_some() { pins.push((x.name.clone(), entry(e).with("commit", c0))) }
                continue;
            }
            if self.o.check { let to = changed.then(|| lineage::compare_url(url, text(e, "commit"), commit)).flatten(); self.has_update(&x.name, changed, hash.as_deref(), to.as_deref()); continue }
            todo.push((x, path, s, hash.filter(|_| !alone)));
        }
        if !pins.is_empty() { locks::add_local(&cx.cwd, pins)?; }
        let from = parse::source(url, &cx.cwd, &cx.env, None);
        let flags = if todo.is_empty() { vec![] } else { let from = from?; self.flags(&[(&from, todo.iter().map(|t| &t.2).collect())]) };
        for (x, path, s, hash) in todo {
            if !self.approved(&flags, 0, std::slice::from_ref(&s))? { continue }
            say(format!("Updating {}…", sanitize_metadata(&x.name)));
            let p = places.of(cx, self.cfg, false, Some(&x.name), subs_of(&x.entry, false).as_deref(), mode_of(&x.entry))?;
            let d = did(&place::install(cx, std::slice::from_ref(&s), &p)?);
            if d.ok {
                let hash = if text(&x.entry, "computedHashScope") == Some("skill-file") { record::hash(&s, None).ok() } else { hash };
                if let Some(h) = hash { let mut e = entry(&x.entry); e.remove("computedHashScope"); self.record(&x.name, keep_set(e.with("skillPath", path).with("computedHash", h), "commit", commit))? }
            }
            self.report(x, &d);
        }
        Ok(fine)
    }

    /// `applyGlobalUpdates`.
    fn global_updates(&mut self, places: &mut Places, l: Vec<Due>) -> R<()> {
        let cx = self.cx;
        say(format!("Found {} global update(s)", l.len()));
        ui::line("");
        let (mut todo, mut asks) = (Vec::new(), Vec::new());
        for Due { one: x, hash, .. } in l {
            let Some(from) = lineage::update_source(&x.entry) else {
                self.failed += 1;
                self.fail(std::slice::from_ref(&x), "Lock file is missing sourceUrl for this generic Git source");
                ui::line(&format!("  {}", dimmed(&format!("✗ Cannot update {}: lock file is missing sourceUrl for this generic Git source", sanitize_metadata(&x.name)))));
                continue;
            };
            let mut s = parse::source(&from, &cx.cwd, &cx.env, (text(&x.entry, "sourceType") == Some("github")).then_some("github.com"))?;
            if let Some(sub) = lineage::subpath(&x.entry) { s.subpath = Some(sub) }
            asks.push(Ask { full_depth: Some(lineage::full_depth(&x.entry)), ..Ask::new(s, vec![source_name(&x.entry, &x.name).to_string()]) });
            todo.push((x, hash));
        }
        let got = batch::fetch_all(cx, &asks);
        let skills: Vec<Vec<Skill>> = todo.iter().zip(&got).map(|((x, _), f)| f.got.as_ref().map(|g| discover::select(&g.skills, &[source_name(&x.entry, &x.name).to_string()]).into_iter().map(|s| as_locked(s, &x.name, &x.entry)).collect()).unwrap_or_default()).collect();
        let flags = self.flags(&got.iter().zip(&skills).map(|(f, s)| (&f.source, s.iter().collect())).collect::<Vec<_>>());
        for (i, (x, hash)) in todo.iter().enumerate() {
            if !self.approved(&flags, i, &skills[i])? { continue }
            let r = self.put(places, &got[i], x)?;
            if !r.installed.is_empty() { self.record(&x.name, keep_set(entry(&x.entry).with("skillFolderHash", hash.as_str()), "commit", got[i].got.as_ref().ok().and_then(|g| g.commit.as_deref())))? }
            self.report(x, &Did { ok: !r.installed.is_empty(), failed: r.failed, error: r.error });
        }
        Ok(())
    }

    /// `findUnchangedProjectGroups`, for one: every skill is as locked, and the remote is still at that commit.
    fn unchanged(&self, g: &Group, lock: &Obj, on_disk: &BTreeSet<String>) -> bool {
        let (Some(url), Some(pin)) = (&g.clone, text(&g.items[0].entry, "commit").filter(|c| crate::pat::sha(c)).map(str::to_lowercase)) else { return false };
        let cx = self.cx;
        !cx.f.stand_in() && g.locked.iter().all(|n| lock.get(n).and_then(|e| text(e, "commit")).map(str::to_lowercase).as_ref() == Some(&pin))
            && g.items.iter().all(|x| text(&x.entry, "computedHash").is_some() && on_disk.contains(&x.name))
            && g.items.iter().all(|x| locks::state(&x.entry, &locks::installed_dir(&x.name, &cx.cwd)) == locks::State::Tracked)
            && git::remote_head(url, text(&g.items[0].entry, "ref"), &cx.env).as_ref() == Some(&pin)
    }
    /// `fetchGlobalSource`.
    fn look_globally(&self, g: &Group, paths: &[String]) -> Look {
        let (cx, e) = (self.cx, &g.items[0].entry);
        let clone = || source::checkout(&cx.f, &lineage::repo(e, lineage::address(e)), cx.submodules, &cx.env);
        let mut note = None;
        if g.tree {
            match source::tree(&cx.f, &parse::github_host(&cx.env), text(e, "source").unwrap_or(""), text(e, "ref")) {
                Some(t) => {
                    let there = { let b = blobs(&t); paths.iter().all(|p| in_tree(&b, p).is_some()) };
                    if there {
                        // GitHub names the commit for the top folder, so whether that one changed takes a clone to say.
                        if !g.items.iter().any(|x| by_root_tree(&x.entry) && ["commit", "skillFolderHash"].iter().all(|k| text(&x.entry, k) != Some(t.sha()))) { return Look::Tree(t, None) }
                        return clone().map_or(Look::Failed, |c| Look::Tree(t, git::tree_hash(&c.root, "SKILL.md", &cx.env)));
                    }
                    note = Some("Skill paths changed; resolving via Git clone")
                }
                None => note = Some("GitHub API unavailable; checking via Git clone"),
            }
        }
        clone().map_or(Look::Failed, |c| Look::Clone(c.with_submodules(), note))
    }
    /// `compareGlobalSkill`.
    fn compare(&self, x: &One, path: &str, now: Option<String>, on_disk: &BTreeSet<String>, due: &mut Vec<Due>) -> R<()> {
        let was = text(&x.entry, "skillPath").unwrap_or("");
        let moved = path != was;
        let relocated = moved && (text(&x.entry, "sourceType") != Some("github") || path.to_lowercase() != lineage::tidy(was).to_lowercase());
        let now = now.filter(|h| !h.is_empty());
        if !relocated && now.is_none() { return Ok(()) }
        let e = if moved { entry(&x.entry).with("skillPath", path) } else { entry(&x.entry) };
        let outdated = relocated || now.as_deref() != text(&x.entry, "skillFolderHash");
        if outdated || !on_disk.contains(&x.name) { due.push(Due { one: One { name: x.name.clone(), entry: e.into() }, hash: now.unwrap_or_default(), outdated }) }
        else if moved && !self.o.check { self.record(&x.name, e)? }
        Ok(())
    }

    /// `updateScopeSkills`. How many skills it was about.
    fn run(&mut self) -> R<usize> {
        let (cx, global) = (self.cx, self.global);
        let all = self.lock()?;
        let all = locks::skills(&all);
        let named = by_locked_name(&self.o, all);
        let o = &named;
        self.o = named.clone();
        let selected = self.selected(o, all)?;
        if if global { all.is_empty() } else { selected.is_empty() } {
            if o.skills.is_none() && o.source.is_none() {
                dim(if global { "No global skills tracked in lock file." } else { "No project skills to update." });
                ui::line(&format!("{} {}", dimmed(&format!("Install {}skills with", if global { "" } else { "project " })), plain(&format!("skills add <package>{}", if global { " -g" } else { "" }))));
            }
            return Ok(0);
        }
        let count = selected.len();
        let (mut sites, mut downloads, mut gits, mut skips, mut legacy): (Vec<One>, Vec<One>, Vec<One>, Vec<One>, Vec<One>) = Default::default();
        let site_url = if global { "sourceBaseUrl" } else { "sourceUrl" };
        for x in selected {
            let e = &x.entry;
            let hash = text(e, if global { "skillFolderHash" } else { "computedHash" });
            let has_path = text(e, "skillPath").is_some();
            let to = match text(e, "sourceType") {
                Some("well-known") if text(e, site_url).is_some() && text(e, "wellKnownDigest").is_some() => &mut sites,
                Some("download") if text(e, "sourceUrl").is_some() => &mut downloads,
                _ if global && (!has_path || hash.is_none() && !is_git(e)) => { self.skip(&x.name, skip_reason(e)); &mut skips }
                _ if !global && !has_path => { self.skip(&x.name, "Installed before skillPath tracking"); &mut legacy }
                _ => &mut gits,
            };
            to.push(x);
        }
        if !global {
            if gits.is_empty() && sites.is_empty() && downloads.is_empty() { dim("No project skills can be updated in place."); print_legacy(&legacy); return Ok(count) }
            let mut l: Vec<&str> = agents::all().iter().filter(|a| !a.universal() && !place::skips_agent_dir(cx, a, false, false)).map(|a| a.name).collect();
            if exists(&join!(cx.cwd, ".agents")) { l.insert(0, "Universal") }
            if !l.is_empty() { say(format!("Updating for: {}", l.join(", "))) }
            say(format!("Checking {} skill(s)…", gits.len() + sites.len() + downloads.len()));
            ui::line("");
        }
        let before = (self.ok, self.failed);
        let sites_changed = self.sites(&grouped(&sites, |x| text(&x.entry, site_url).unwrap_or("").into()), all)?;
        let sites_did = (self.ok, self.failed) != before;
        let downloads_fine = self.downloads(&downloads)?;
        let fresh = if global { None } else { Some(self.lock()?) };
        let lock = fresh.as_ref().map_or(all, locks::skills);
        let on_disk = self.on_disk();
        let key = |e: &Json| if o.discover { lineage::key(e) } else { format!("{}\n{}", if global { text(e, "source").unwrap_or("") } else { lineage::address(e) }, text(e, "ref").unwrap_or("")) };
        let groups: Vec<Group> = grouped(&gits, |x| key(&x.entry)).into_iter().map(|(k, items)| Group { locked: lock.iter().filter(|(_, e)| key(e) == k).map(|(n, _)| n.clone()).collect(), clone: if global { None } else { lineage::clone_url(&items[0].entry) }, tree: false, by_content: false, items }).map(|mut g| {
            if global && !o.discover && text(&g.items[0].entry, "sourceType") == Some("github") {
                g.tree = !g.items.iter().any(|x| by_content(&x.entry));
                g.by_content = g.locked.iter().any(|n| lock.get(n).is_some_and(by_content));
            }
            g
        }).collect();
        let me = &*self;
        let same: Vec<bool> = if !global && !o.discover { ui::each_of(cx.asks(), &groups, |g| me.unchanged(g, lock, &on_disk)) } else { vec![false; groups.len()] };
        fetching(if global { groups.len() } else { groups.iter().zip(&same).filter(|(g, s)| g.clone.is_some() && !**s).count() });
        let paths = |g: &Group| -> Vec<String> { g.locked.iter().filter_map(|n| text(lock.get(n)?, "skillPath").map(String::from)).collect() };
        let jobs: Vec<(&Group, bool)> = groups.iter().zip(same).collect();
        let only_asks = groups.iter().all(|g| g.tree);
        let looks = ui::each_of(if only_asks { cx.asks() } else { cx.fetches() }, &jobs, |(g, same)| {
            if global { return me.look_globally(g, &paths(g)) }
            if *same { return Look::Same }
            let Some(url) = &g.clone else { return Look::NoUrl };
            source::checkout(&cx.f, &lineage::repo(&g.items[0].entry, url), cx.submodules, &cx.env).map_or(Look::Failed, |c| Look::Clone(c.with_submodules(), None))
        });
        let mut places = Places::default();
        let mut updates: Vec<Due> = Vec::new();
        let mut fine = downloads_fine;
        let mut noted = false;
        for (g, look) in groups.iter().zip(looks) {
            let e = &g.items[0].entry;
            let source = if global { text(e, "source").unwrap_or("") } else { lineage::address(e) };
            let secret = o.json && safe_source(source).is_none();
            let source = if secret { "[redacted]" } else { source };
            let why = if secret { "Failed to check skill source".to_string() } else { format!("Failed to check skills from {source}") };
            if let Look::Same = look { fine += g.items.len(); continue }
            if global { checking(source) }
            let (c, note) = match look {
                Look::Clone(c, note) => (c, note),
                Look::Tree(t, root) => { self.from_tree(&t, root.as_deref(), g, source, lock, &on_disk, &mut updates)?; continue }
                failed => {
                    self.failed += g.items.len();
                    self.fail(&g.items, if matches!(failed, Look::NoUrl) { "Lock file is missing sourceUrl for this generic Git source" } else { &why });
                    if global { ui::line(&format!("  {}", dimmed(&format!("✗ Failed to check skills from {source}")))) }
                    else if matches!(failed, Look::NoUrl) { dim(format!("✗ Cannot update {source}: skills-lock.json is missing sourceUrl for this generic Git source")) }
                    else { dim(format!("✗ Failed to check for deleted skills from {source}")) }
                    continue;
                }
            };
            if let Some(n) = note { ui::line(&format!("  {}", dimmed(n))) }
            let mut checked = false;
            let mut go = || -> R<()> {
                let locked = if !global && !o.discover { locked_in(&c.root, lock, &g.locked) } else { None };
                let found = match locked { Some(l) => l, None => all_in(cx, &c.root, &paths(g), g.by_content)? };
                // `checkAndPromptForDeletions`.
                let moved = locate(&g.locked, lock, &found);
                if !moved.unclear.is_empty() {
                    ui::line("");
                    ui::line(&format!("{} Multiple current paths match these skills from {}; skipping them rather than deleting or migrating the wrong skill:", dimmed("Warning:"), dimmed(&sanitize_metadata(source))));
                    for n in &moved.unclear { ui::line(&format!("  {} {}", dimmed("•"), sanitize_metadata(n))); self.skip(n, "Multiple current paths match this skill") }
                }
                self.deleted(source, &moved.gone, Some(lock), (!global).then_some(c.root.as_str()))?;
                checked = true;
                if !global && !(moved.gone.is_empty() && moved.unclear.is_empty()) { noted = true }
                if self.new_skills(&c, e, source, &found, &moved, lock, &on_disk)? { noted = true }
                if !global { fine += self.project_clone(&mut places, &c, g.clone.as_deref().unwrap_or(""), &found, &moved, &g.items, &on_disk)?; return Ok(()) }
                for x in &g.items {
                    let Some(path) = moved.of(&x.name) else { continue };
                    let was = text(&x.entry, "skillFolderHash");
                    let by_tree = text(e, "sourceType") == Some("github") && was.is_none_or(crate::pat::sha);
                    let mut now = if by_tree { git::tree_hash(&c.root, path, &cx.env) } else { Some(locks::folder_hash(&join!(c.root, dirname(path)), Some(&c.root))?) };
                    if by_tree && path.eq_ignore_ascii_case("skill.md") && now.as_deref() != was { now = c.commit.clone().or(now) }
                    self.compare(x, path, now, &on_disk, &mut updates)?;
                }
                Ok(())
            };
            if let Err(x) = go() {
                if ends(&x) || x.is("SKILLS_AUDIT_BLOCKED") { return Err(x) }
                if global || !checked { self.fail(&g.items, &why) }
                if global { ui::line(&format!("  {}", dimmed(&format!("✗ Failed to check skills from {source}")))); self.failed += g.items.len() }
                else { dim(format!("✗ Failed to check for deleted skills from {source}")); if !checked { self.failed += g.items.len() } }
            }
        }
        if !global {
            self.tidy_old();
            if fine > 0 {
                if noted { ui::line("") }
                if fine == gits.len() + downloads.len() && !sites_did { say("✓ All project skills are up to date") } else { dim(format!("{fine} project skill(s) already up to date")) }
            }
            print_legacy(&legacy);
            return Ok(count);
        }
        if !gits.is_empty() { ui::out(clear_line()) }
        let others_changed = sites_changed || downloads_fine < downloads.len();
        let checked = gits.len() + skips.len() + sites.len() + downloads.len();
        if checked == 0 { if o.skills.is_none() && o.source.is_none() { dim("No global skills to check.") } return Ok(0) }
        if updates.is_empty() { if !others_changed && skips.is_empty() && self.failed == 0 { say("✓ All global skills are up to date") } }
        else if o.check { for d in &updates { self.has_update(&d.one.name, d.outdated, Some(&d.hash), None) } }
        else { self.global_updates(&mut places, updates)? }
        self.tidy_old();
        print_skipped(&skips);
        Ok(checked)
    }
    /// `cleanupUpdatedLegacy`.
    fn tidy_old(&self) { if !self.o.check { crate::migrate::cleanup(self.cx, self.global, &self.updated) } }
    fn from_tree(&mut self, t: &Tree, root: Option<&str>, g: &Group, source: &str, lock: &Obj, on_disk: &BTreeSet<String>, due: &mut Vec<Due>) -> R<()> {
        let there = blobs(t);
        for x in &g.items {
            let was = text(&x.entry, "skillPath").unwrap_or("");
            let path = in_tree(&there, was).unwrap_or_else(|| was.into());
            let own = text(&x.entry, "skillFolderHash");
            let same = by_root_tree(&x.entry) && (text(&x.entry, "commit") == Some(t.sha()) || root.is_some() && root == own);
            let now = if same { own.map(String::from) } else { locks::tree_hash(&t.json, &path) };
            self.compare(x, &path, now, on_disk, due)?;
        }
        if !self.o.discover { self.new_tip(source, &self.new_in_tree(t, &g.items[0].entry, lock, on_disk)) }
        Ok(())
    }
}

/// What a website's index says of its installed skills.
struct Site { changed: Vec<String>, gone: Vec<String>, new: Vec<String> }
/// `checkWellKnownForUpdates`.
fn site_changes(cx: &Cx, url: &str, items: &[One], locked: &[&str], by_file: &[(String, String)]) -> Result<Site, Option<Error>> {
    let index = wellknown::index(cx, url).map_err(Some)?.ok_or(None)?;
    let mut s = Site { changed: vec![], gone: vec![], new: vec![] };
    let mut unsure: Vec<&One> = Vec::new();
    let digest = |x: &One| text(&x.entry, "wellKnownDigest").map(String::from);
    for x in items {
        match index.iter().rev().find(|e| e.name == source_name(&x.entry, &x.name)) {
            None => s.gone.push(x.name.clone()),
            Some(e) if !e.v2 => unsure.push(x),
            Some(e) => if digest(x).as_deref() != Some(e.digest()) { s.changed.push(x.name.clone()) },
        }
    }
    s.new = index.iter().filter(|e| !locked.contains(&e.name.as_str()) && !by_file.iter().any(|(u, n)| *u == e.source_url() && *n == e.name)).map(|e| e.name.clone()).collect();
    if unsure.is_empty() { return Ok(s) }
    let tracked: Vec<&wellknown::Entry> = index.iter().filter(|e| unsure.iter().any(|x| source_name(&x.entry, &x.name) == e.name)).collect();
    let mut partial = Vec::new();
    let mut now: Vec<(String, String)> = Vec::new();
    for (e, r) in tracked.iter().zip(ui::each(&tracked, |e| e.fetch(cx))) {
        match r { Ok(Some(k)) => now.push((k.install_name.clone(), k.digest())), Err(x) if x.is("SKILLS_WELLKNOWN_FILE_FETCH_FAILED") => partial.push(e.name.clone()), _ => {} }
    }
    if now.is_empty() { return Err(None) }
    for x in unsure {
        let own = source_name(&x.entry, &x.name);
        if partial.iter().any(|p| p == own) { continue }
        let d = now.iter().rev().find(|(n, _)| n == own).map(|(_, d)| d.clone());
        if d.is_none() || d != digest(x) { s.changed.push(x.name.clone()) }
    }
    Ok(s)
}

/// `findModifiedProjectSkills`.
fn modified(cx: &Cx, o: &Options, lock: &Obj) -> R<Vec<String>> {
    let o = by_locked_name(o, lock);
    let mut l = Vec::new();
    for (n, e) in lock.iter() { if wanted(n, o.skills.as_deref()) && lineage::matches(cx, e, o.source.as_deref())? { l.push((n, e)) } }
    if l.is_empty() { return Ok(vec![]) }
    let here = installed::list(cx, Some(false), None, &mut |_, _| {});
    let at = |name: &str| here.iter().rev().find(|s| folder_name(&s.name) == folder_name(name)).map_or_else(|| locks::installed_dir(name, &cx.cwd), |s| s.path.clone());
    Ok(l.into_iter().filter(|(n, e)| locks::state(e, &at(n)) == locks::State::Modified).map(|(n, _)| n.clone()).collect())
}
fn say_modified(l: &[String]) { for n in l { say(format!("✎ {} has local changes", sanitize_metadata(n))) } }

/// `runUpdate`.
pub fn run(cx: &Cx, mut o: Options, cfg: &Config) -> R<()> {
    if !ui::in_flow() { return ui::flow(|| run(cx, o, cfg)) }
    if o.check { o.discover = false; o.prune = false; o.yes = true }
    if !o.json { return in_words(cx, &o, cfg) }
    let mut out = Vec::new();
    ui::aside(true);
    let r = in_json(cx, &o, cfg, &mut out);
    if let Err(e) = &r && !ends(e) { out.push(obj! { "status" => "failed", "error" => e.msg.as_str() }.maybe("code", Some(e.code).filter(|c| c.starts_with("SKILLS_"))).into()) }
    ui::aside(false);
    ui::line(&Json::Arr(out).pretty());
    r
}
/// `runUpdateJson`.
fn in_json(cx: &Cx, o: &Options, cfg: &Config, out: &mut Vec<Json>) -> R<()> {
    if !o.check && !o.yes {
        let why = "The --json flag requires --yes to run non-interactively.";
        ui::err_line(why);
        out.push(obj! { "status" => "failed", "error" => why }.into());
        ui::fail();
        return Ok(());
    }
    let scope = scope(cx, o, cfg)?;
    let (mut failed, mut issues) = (0, false);
    for global in [true, false] {
        if scope == if global { Scope::Project } else { Scope::Global } { continue }
        let mut r = Run::new(cx, o, cfg, global);
        let first = r.lock()?;
        let first = locks::skills(&first);
        let selected: Vec<One> = r.selected(&by_locked_name(o, first), first)?;
        r.run()?;
        failed += r.failed;
        let changed = if o.check && !global { modified(cx, o, first)? } else { vec![] };
        say_modified(&changed);
        let now = if o.check { None } else { Some(r.lock()?) };
        let lock = now.as_ref().map_or(first, locks::skills);
        let said = std::mem::take(&mut *r.said.lock().unwrap_or_else(|e| e.into_inner()));
        let own = |n: &str| selected.iter().find(|x| x.name == n);
        let mut names: Vec<&String> = selected.iter().map(|x| &x.name).collect();
        names.extend(said.iter().filter(|(n, s)| own(n).is_none() && s.status != "skipped").map(|(n, _)| n));
        names.extend(changed.iter().filter(|n| own(n).is_none() && !said.iter().any(|(s, _)| s == *n)));
        for n in names {
            let s = said.iter().find(|(s, _)| s == n).map(|(_, s)| s.clone());
            let differs = changed.contains(n);
            let status = s.as_ref().map_or(if differs { "modified" } else { "up_to_date" }, |s| s.status);
            let s = s.unwrap_or_default();
            if o.check && (differs || !matches!(status, "up_to_date" | "skipped")) { issues = true }
            let source = match own(n) { Some(x) => if global { text(&x.entry, "source") } else { Some(lineage::address(&x.entry)) }.and_then(safe_source), None => s.source.as_deref().or_else(|| text(lock.get(n)?, "source")).and_then(safe_source) };
            let hash = lock.get(n).and_then(|e| text(e, if global { "skillFolderHash" } else { "computedHash" })).filter(|_| !matches!(status, "failed" | "skipped"));
            let pruned = !o.check && s.detail.as_deref() == Some("Deleted upstream") && lock.get(n).is_none();
            let null = |v: Option<&str>| v.map_or(Json::Null, Json::from);
            out.push(obj! { "name" => n, "scope" => if global { "global" } else { "project" }, "source" => null(source.as_deref()), "status" => status, "hash" => null(hash) }
                .maybe("latestHash", s.latest.as_deref()).maybe("compareUrl", s.compare.as_deref()).maybe("modified", differs.then_some(true))
                .maybe("error", (status == "failed").then(|| s.detail.clone().unwrap_or_else(|| if o.check { "Check failed" } else { "Update failed" }.into())))
                .maybe("reason", if status != "skipped" { None } else if pruned { Some("Deleted upstream; removed by --prune".to_string()) } else { s.detail }).into());
        }
    }
    if failed > 0 || issues { ui::fail() }
    Ok(())
}
/// `runUpdateFlow`.
fn in_words(cx: &Cx, o: &Options, cfg: &Config) -> R<()> {
    let word = if o.check { "check" } else { "update" };
    let scope = scope(cx, o, cfg)?;
    match &o.skills { Some(l) if !o.check => say(format!("Updating {}…", l.join(", "))), _ => say("Checking for skill updates…") }
    ui::line("");
    let headers = scope == Scope::Both && o.skills.is_none();
    let (mut ok, mut failed, mut found, mut outdated, mut changed) = (0, 0, 0, 0, 0);
    for global in [true, false] {
        if scope == if global { Scope::Project } else { Scope::Global } { continue }
        if headers { ui::line(&format!("{}{}{}", sgr("1"), if global { "Global Skills" } else { "Project Skills" }, reset())) }
        let mut r = Run::new(cx, o, cfg, global);
        found += r.run()?;
        ok += r.ok; failed += r.failed; outdated += r.outdated;
        if global && headers { ui::line("") }
        if !global && o.check && let Ok(lock) = locks::read_local(&cx.cwd) { let l = modified(cx, o, locks::skills(&lock))?; say_modified(&l); changed = l.len() }
    }
    if o.source.is_some() { if found == 0 && changed == 0 { dim("No installed skills found for the requested source.") } }
    else if let Some(l) = o.skills.as_ref().filter(|_| found == 0) {
        dim(format!("No installed skills found matching: {}", l.join(", ")));
        if let Some(s) = l.iter().find(|n| n.contains('/')) { ui::line(&format!("{} {}", dimmed("To filter by source, run"), plain(&format!("skills {word} --source {s}")))) }
    }
    ui::line("");
    let command = |c: &str| format!("{}{}{}{}", sgr("1"), crate::host::named(&format!("{c} ")).trim_end(), reset(), sgr("38;5;145"));
    if ok > 0 { say(format!("✓ Updated {ok} skill(s)")) }
    if failed > 0 { dim(format!("Failed to {word} {failed} skill(s)")); ui::fail() }
    if outdated > 0 { say(format!("{outdated} skill(s) can be updated; run {}{} to install", command("skills update"), if o.source.is_some() { " with the same filters" } else { "" })); ui::fail() }
    if changed > 0 { say(format!("{changed} skill(s) differ from skills-lock.json{}", if o.source.is_some() { String::new() } else { format!("; run {} to restore them", command("skills install --force")) })); ui::fail() }
    ui::line("");
    Ok(())
}
