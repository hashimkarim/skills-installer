//! The skills CLI's commands, as far as they are ported: `add` from a GitHub
//! repo at a commit, its listing, and `update` of one global skill.

use crate::fetch::Fetcher;
use crate::fs::R;
use crate::json::{Json, Obj};
use crate::path::relative;
use crate::run::Env;
use crate::{agents, bail, discover, join, locks, obj, place, source};

use crate::agents::{Agent, Ctx};
use crate::discover::{Options, Skill};
use crate::place::{Mode, Placed};

/// A skill a repo offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed { pub name: String, pub description: String }

/// What a call prints: to this terminal when shown, else kept for an error.
struct Out { shown: bool, lines: Vec<String> }
impl Out {
    fn say(&mut self, line: impl Into<String>) { let l = line.into(); if self.shown { println!("{l}") } else { self.lines.push(l) } }
    fn warn(&mut self, line: impl Into<String>) { let l = line.into(); if self.shown { eprintln!("{l}") } else { self.lines.push(l) } }
}

fn cwd() -> String { std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| ".".into()) }
fn real(p: &str) -> String { std::fs::canonicalize(p).map_or_else(|_| p.to_string(), |r| r.to_string_lossy().into_owned()) }

/// The repo as GitHub names it, said when it moved.
fn canonical_repo(f: &Fetcher, repo: &str, out: &mut Out) -> String {
    match source::full_name(f, repo) {
        Some(n) if n != repo => { if !n.eq_ignore_ascii_case(repo) { out.say(format!("{repo} has moved to {n}")) } n }
        _ => repo.to_string(),
    }
}

/// Discovery, again at full depth when a requested name wasn't found (`resolveSkills`).
fn find(root: &str, names: &[String]) -> Vec<Skill> {
    let include_internal = !names.is_empty();
    let first = discover::discover(root, &Options { full_depth: false, include_internal });
    if names.iter().any(|n| !discover::matches_any(&first, n)) { discover::discover(root, &Options { full_depth: true, include_internal }) } else { first }
}

/// `add <tree-url> -l`: the skills in a repo at a commit, in the order the tool prints them.
pub fn list(env: &Env, repo: &str, pin: &str) -> R<Vec<Listed>> {
    let f = Fetcher::new(env)?;
    let mut out = Out { shown: false, lines: vec![] };
    let repo = canonical_repo(&f, repo, &mut out);
    let (_scratch, root) = source::download(&f, &repo, pin)?;
    let skills = find(&real(&root), &[]);
    if skills.is_empty() { bail!("No valid skills found. Skills require a SKILL.md with name and description.") }
    // `groupByPlugin`: plugins sorted by name first, then the rest, each in discovery order.
    let mut plugins: Vec<&str> = skills.iter().filter_map(|s| s.plugin_name.as_deref()).collect();
    plugins.sort_by(|a, b| crate::js::order(a, b));
    plugins.dedup();
    let listed = |s: &Skill| Listed { name: s.name.clone(), description: s.description.clone() };
    let mut list: Vec<Listed> = plugins.iter().flat_map(|p| skills.iter().filter(move |s| s.plugin_name.as_deref() == Some(p))).map(listed).collect();
    list.extend(skills.iter().filter(|s| s.plugin_name.is_none()).map(listed));
    Ok(list)
}

/// The agents a non-interactive add targets (`chooseTargetAgents` with `-y`, then `skipAgentsWithoutGlobalDir`).
fn targets<'a>(all: &'a [Agent], ctx: &Ctx, global: bool, out: &mut Out) -> Vec<&'a Agent> {
    let installed: Vec<&Agent> = all.iter().filter(|a| a.detected(ctx)).collect();
    if !global && let Some(a) = installed.iter().find(|a| a.project_exclusive) { return vec![*a] }
    let mut list: Vec<&Agent> = if installed.is_empty() { all.iter().collect() } else {
        let mut l = installed.clone();
        for a in all.iter().filter(|a| a.in_universal_list() && a.reads_canonical_globally()) { if !l.iter().any(|x| x.id == a.id) { l.push(a) } }
        l
    };
    if global {
        let (keep, skip): (Vec<&Agent>, Vec<&Agent>) = list.iter().partition(|a| a.global_dir(ctx).is_some());
        if !skip.is_empty() && !keep.is_empty() {
            out.say(format!("Skipping {}: no global skills directory", skip.iter().map(|a| a.id).collect::<Vec<_>>().join(", ")));
            list = keep;
        }
    }
    list
}

/// The SKILL.md path from the repo root, as the lock records it.
fn skill_path(root: &str, s: &Skill) -> String {
    let rel = relative(root, &s.path).replace('\\', "/");
    if rel.is_empty() { s.skill_md.clone() } else { format!("{rel}/{}", s.skill_md) }
}

/// `sourceSkillHash` for a skill installed under its own name (`--rename` isn't ported): the folder's file hash.
fn source_hash(s: &Skill, root: &str) -> String { locks::hash_files(locks::files(&s.path, root)) }

/// `add <tree-url> -g|-p -s NAME… -y`. `project`: the project folder for `-p`.
pub fn add(home: &str, env: &Env, repo: &str, pin: &str, names: &[String], project: Option<&str>, shown: bool) -> R<()> {
    let mut out = Out { shown, lines: vec![] };
    match add_inner(home, env, repo, pin, names, project, &mut out) {
        Ok(()) => Ok(()),
        Err(e) if out.lines.is_empty() => Err(e),
        Err(e) => Err(format!("{}\n{}", e.msg, out.lines.join("\n")).into()),
    }
}

fn add_inner(home: &str, env: &Env, repo: &str, pin: &str, names: &[String], project: Option<&str>, out: &mut Out) -> R<()> {
    let f = Fetcher::new(env)?;
    let repo = canonical_repo(&f, repo, out);
    out.say(format!("Source: https://github.com/{repo}.git @ {pin}"));
    let (_scratch, root) = source::download(&f, &repo, pin)?;
    let root = real(&root);
    let skills = find(&root, names);
    if skills.is_empty() { bail!("No valid skills found. Skills require a SKILL.md with name and description.") }
    let selected = discover::select(&skills, names);
    if selected.is_empty() {
        let avail: Vec<String> = skills.iter().map(|s| format!("  - {}", s.name)).collect();
        bail!("No matching skills found for: {}\nAvailable skills:\n{}", names.join(", "), avail.join("\n"))
    }
    let global = project.is_none();
    let base = project.map_or_else(|| home.to_string(), String::from);
    let here = project.map_or_else(cwd, String::from);
    let ctx = Ctx::new(&here, home, env);
    let all = agents::all();
    let targets = targets(&all, &ctx, global, out);
    // The tool rewrites SKILL.md's frontmatter for Eve, and writes Eve's folder even where the project has none; that rewrite isn't built in.
    if let Some(a) = targets.iter().find(|a| a.project_exclusive) {
        if a.detected(&ctx) { bail!("installing into {} projects isn't supported yet; use npx skills", a.id) }
        bail!("no agent was found here, so this would install for every agent, {} included, and {} isn't supported yet. Set up an agent first, or use npx skills", a.id, a.id)
    }
    let mode = place::default_mode(&targets, global, &base, &ctx);
    out.say(format!("Installing to: {}", targets.iter().map(|a| a.id).collect::<Vec<_>>().join(", ")));

    let mut installed: Vec<&Skill> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    let mut warn: Vec<String> = Vec::new();
    for s in &selected {
        let mut ready = false;
        let mut ok = false;
        for a in &targets {
            match place::install_for(&s.name, &s.path, &root, a, global, &base, &ctx, mode, ready, &mut warn) {
                Ok(p) => {
                    ok = true;
                    if mode == Mode::Symlink { ready = true }
                    if let Placed::Skipped(dir) = &p { warn.push(format!("skipped {}: {dir} (project directory not found)", a.id)) }
                }
                Err(e) => failed.push(format!("✗ {} → {}: {}", s.name, a.id, e.msg)),
            }
        }
        if ok {
            installed.push(s);
            let at = join!(place::canonical_root(&base), place::folder_name(&s.name));
            out.say(format!("✓ {}", relative(&base, &at)));
        }
    }
    for w in warn { out.warn(w) }

    let commit = pin.to_lowercase();
    let mut entries: Vec<(String, Obj)> = Vec::new();
    if global {
        let tree = source::tree(&f, &repo, Some(pin)).map(|(t, _)| t);
        for s in &installed {
            let path = skill_path(&root, s);
            let hash = match &tree { Some(t) => locks::tree_hash(t, &path).unwrap_or_default(), None => source_hash(s, &root) };
            let e = obj! { "source" => repo.as_str(), "sourceType" => "github", "sourceUrl" => format!("https://github.com/{repo}.git"), "ref" => pin, "commit" => commit.as_str(), "skillPath" => path, "skillFolderHash" => hash }
                .maybe("pluginName", s.plugin_name.as_deref());
            entries.push((s.name.clone(), e));
        }
        if let Err(e) = locks::add_global(home, env, entries) { bail!("Installed {} but could not record it in {}: {}", names_of(&installed), locks::global_path(home, env), e.msg) }
    } else {
        for s in &installed {
            let e = obj! { "source" => repo.as_str(), "ref" => pin, "commit" => commit.as_str(), "skillPath" => skill_path(&root, s), "sourceType" => "github", "computedHash" => source_hash(s, &root) };
            entries.push((s.name.clone(), e));
        }
        if let Err(e) = locks::add_project(&base, entries) { bail!("Installed {} but could not record it in {}: {}", names_of(&installed), locks::project_path(&base), e.msg) }
    }
    if !failed.is_empty() { bail!("Failed to install {}:\n{}", failed.len(), failed.join("\n")) }
    Ok(())
}
fn names_of(list: &[&Skill]) -> String { list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ") }

/// `update -g NAME -y`: a tracked skill reinstalled when its folder changed upstream or went missing. Never past a commit.
pub fn update(home: &str, env: &Env, name: &str, shown: bool) -> R<()> {
    let mut out = Out { shown, lines: vec![] };
    let lock = locks::read_global(home, env)?;
    let skills = lock.get("skills").and_then(Json::as_obj).cloned().unwrap_or_default();
    let Some((key, entry)) = skills.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(k, v)| (k.clone(), v.clone())) else {
        out.say(format!("No installed skills found matching: {name}"));
        return Ok(());
    };
    let text = |k: &str| entry.get(k).and_then(Json::as_str).filter(|s| !s.is_empty()).map(String::from);
    if text("sourceType").as_deref() != Some("github") { bail!("only skills from GitHub can be updated yet; {key} came from {}. Use npx skills for it", text("sourceType").unwrap_or("an unknown source".into())) }
    let Some(repo) = text("source").filter(|r| crate::pat::repo(r)) else { bail!("{key}: its lock entry names no GitHub repo") };
    let git_ref = text("ref");
    let path = text("skillPath").unwrap_or_else(|| "SKILL.md".into());
    let f = Fetcher::new(env)?;
    out.say(format!("Checking skills from source: {repo}"));
    let Some((tree, branch)) = source::tree(&f, &repo, git_ref.as_deref()) else { bail!("Failed to check skills from {repo}: GitHub's API did not answer") };
    let Some(latest) = locks::tree_hash(&tree, &path) else { bail!("Failed to check skills from {repo}: {path} is no longer in the repo") };
    let here = cwd_or(home);
    let ctx = Ctx::new(&here, home, env);
    let all = agents::all();
    let folder = place::folder_name(&key);
    let canonical = join!(place::canonical_root(home), folder);
    let on_disk = discover::find_skill_md(&canonical).is_some() || all.iter().filter_map(|a| a.global_dir(&ctx)).any(|d| discover::find_skill_md(&join!(d, folder)).is_some());
    if text("skillFolderHash").as_deref() == Some(latest.as_str()) && on_disk { out.say("✓ All global skills are up to date"); return Ok(()) }
    let commit = match &git_ref { Some(r) if crate::pat::commit(r) => r.to_lowercase(), _ => source::commit_of(&f, &repo, &tree, &branch).ok_or_else(|| crate::fs::Error::from(format!("Failed to check skills from {repo}: could not find the commit for {branch}")))? };
    let (_scratch, root) = source::download(&f, &repo, &commit)?;
    let root = real(&root);
    let dir = path.rsplit_once('/').map_or_else(|| root.clone(), |(folder, _)| join!(root, folder));
    let want = text("skillName").unwrap_or(key.clone());
    let skill = discover::discover(&dir, &Options { full_depth: false, include_internal: true }).into_iter().find(|s| s.name.eq_ignore_ascii_case(&want) || discover::normalize_name(&s.name) == discover::normalize_name(&want));
    let Some(skill) = skill else { bail!("Failed to update {key}: {path} no longer holds it") };
    // `placementResolver`: the canonical copy alone when it exists, else the copies there are, else a fresh add's targets.
    let copy_mode = text("installMode").as_deref() == Some("copy");
    let mut warn = Vec::new();
    let universal = all.iter().find(|a| a.id == "universal").expect("in the table");
    // `existingCopies`: agents with a real folder holding a SKILL.md file at their install path, one per real path.
    let mut seen: Vec<String> = Vec::new();
    let copies: Vec<&Agent> = all.iter().filter(|a| !a.owns_canonical && a.global_dir(&ctx).is_some()).filter(|a| {
        let p = join!(place::agent_base(a, true, home, &ctx), folder);
        let is_dir = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
        let md_is_file = || discover::find_skill_md(&p).is_some_and(|m| std::fs::symlink_metadata(m).is_ok_and(|m| m.is_file()));
        match (is_dir && md_is_file()).then(|| real(&p)) { Some(r) if !seen.contains(&r) => { seen.push(r); true } _ => false }
    }).collect();
    let (targets, mode): (Vec<&Agent>, Mode) = if !copy_mode && discover::find_skill_md(&canonical).is_some() { (vec![universal], Mode::Symlink) }
        else if !copies.is_empty() { (copies, Mode::Copy) }
        else { let t = targets(&all, &ctx, true, &mut out); let m = place::default_mode(&t, true, home, &ctx); (t, m) };
    let mut ready = false;
    let mut placed = false;
    let mut failed: Vec<String> = Vec::new();
    for a in &targets {
        match place::install_for(&key, &skill.path, &root, a, true, home, &ctx, mode, ready, &mut warn) {
            Ok(_) => { placed = true; if mode == Mode::Symlink { ready = true } }
            Err(e) => failed.push(format!("{}: {}", a.id, e.msg)),
        }
    }
    for w in warn { out.warn(w) }
    if !placed { bail!("Failed to update {key}: {}", failed.join("; ")) }
    let updated = entry.as_obj().cloned().unwrap_or_default().with("skillFolderHash", latest.as_str()).with("commit", commit.as_str());
    locks::add_global(home, env, vec![(key.clone(), updated)])?;
    out.say(format!("  ✓ Updated {key}"));
    Ok(())
}
fn cwd_or(home: &str) -> String { std::env::current_dir().map_or_else(|_| home.to_string(), |p| p.to_string_lossy().into_owned()) }
