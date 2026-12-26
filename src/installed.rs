//! What is installed, read from the agents' folders themselves
//! (`listInstalledSkills` in the installer chunk).

use std::collections::HashMap;

use crate::agents::{self, Agent};
use crate::cx::Cx;
use crate::discover::{entries, skill_at, Entry, Skill};
use crate::fs::{exists, real};
use crate::json::Obj;
use crate::path::{basename, dirname, resolve};
use crate::place::{canonical_root, folder_name, safe, Target};
use crate::{join, js};

/// Where one agent reads an installed skill, and whether it gets there by a link.
#[derive(Clone, Debug, PartialEq)]
pub struct Reads { pub agent: &'static Agent, pub path: String, pub linked: bool, pub canonical: Option<String> }
#[derive(Clone, Debug)]
pub struct Installed { pub name: String, pub description: String, pub path: String, pub global: bool, pub agents: Vec<&'static Agent>, pub metadata: Option<Obj>, pub reads: Vec<Reads> }

/// `getAgentSkillsDirMap`: each agent's folder in this scope, for the agents that have one.
pub fn dirs(cx: &Cx, global: bool) -> Vec<(&'static Agent, String)> {
    agents::all().iter().filter_map(|a| Some((a, if global { a.global_dir(cx)? } else { join!(cx.cwd, a.project) }))).collect()
}
/// `getAllSubagentSkillsDirs`.
pub fn subagent_dirs(cx: &Cx) -> Vec<String> { agents::eve_subagents(&cx.cwd).iter().map(|s| agents::eve_subagent_dir(s, &cx.cwd)).collect() }
/// `isDirEntryOrSymlinkToDir`.
pub fn is_folder(e: &Entry, at: &str) -> bool { e.is_dir || e.is_link && crate::disk::metadata(at).is_ok_and(|m| m.is_dir()) }

/// `hasDirectorySymlink`: whether a folder on the way up from `path` to the one that holds `to` is a link.
fn through_link(path: &str, to: &str) -> bool {
    let mut dir = resolve(&[path]);
    while !safe(&dir, to) {
        if crate::disk::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) { return true }
        let up = dirname(&dir);
        if up == dir { break }
        dir = up;
    }
    false
}

/// A folder read once: its real path, what it holds, and the names of the skills there once asked for.
struct Folder { real: String, entries: Option<Vec<Entry>> }
#[derive(Default)]
struct Read { skills: HashMap<String, Option<Skill>>, folders: HashMap<String, std::rc::Rc<Folder>>, names: HashMap<String, std::rc::Rc<Vec<String>>> }
impl Read {
    fn skill(&mut self, dir: &str, link: bool) -> Option<Skill> {
        let dir = if link { real(dir).unwrap_or_else(|| dir.into()) } else { dir.into() };
        if let Some(s) = self.skills.get(&dir) { return s.clone() }
        let s = skill_at(&dir);
        self.skills.insert(dir, s.clone());
        s
    }
    fn folder(&mut self, dir: &str) -> std::rc::Rc<Folder> {
        self.folders.entry(dir.into()).or_insert_with(|| { let real = real(dir).unwrap_or_else(|| dir.into()); let entries = entries(&real); Folder { real, entries }.into() }).clone()
    }
    /// Whether the folder has the skill, under one of these folder names or its own.
    fn has(&mut self, dir: &str, folders: &[String], name: &str) -> bool {
        let f = self.folder(dir);
        let Some(all) = &f.entries else { return false };
        for n in folders {
            let at = join!(f.real, n);
            if safe(&f.real, &at) && all.iter().any(|e| e.name == *n && (!e.is_link || exists(&at))) { return true }
        }
        if !self.names.contains_key(&f.real) {
            let l = all.iter().filter_map(|e| { let at = join!(f.real, e.name); (is_folder(e, &at) && safe(&f.real, &at)).then(|| self.skill(&at, e.is_link))?.map(|s| s.name) }).collect();
            self.names.insert(f.real.clone(), std::rc::Rc::new(l));
        }
        self.names[&f.real].iter().any(|n| n == name)
    }
}

struct Scope { global: bool, path: String, /** None: the shared folder. */ agents: Option<Vec<&'static Agent>> }

/// `listInstalledSkills`. `scope`: None for both. `only`: these agents. `each`: told of every folder looked at, and the skill's name when it holds one.
pub fn list(cx: &Cx, scope: Option<bool>, only: Option<&[String]>, each: &mut dyn FnMut(&str, Option<&str>)) -> Vec<Installed> {
    let wanted = |a: &Agent| only.is_none_or(|l| l.iter().any(|x| x == a.id));
    let check: Vec<&'static Agent> = agents::detected(cx).into_iter().filter(|a| wanted(a)).collect();
    let mut scopes: Vec<Scope> = Vec::new();
    for global in scope.map_or(vec![false, true], |g| vec![g]) {
        scopes.push(Scope { global, path: canonical_root(cx.base(global)), agents: None });
        let mut add = |path: String, a: &'static Agent, if_there: bool| match scopes.iter_mut().find(|s| s.global == global && s.path == path) {
            Some(s) => if let Some(l) = &mut s.agents { l.push(a) },
            None => if !if_there || exists(&path) { scopes.push(Scope { global, path, agents: Some(vec![a]) }) },
        };
        let all = dirs(cx, global);
        for a in &check {
            let Some((_, d)) = all.iter().find(|(x, _)| x == a) else { continue };
            add(d.clone(), a, false);
            if !global && a.eve { for d in subagent_dirs(cx) { add(d, a, false) } }
        }
        for (a, d) in &all { if wanted(a) && !check.contains(a) { add(d.clone(), a, true) } }
    }
    let mut read = Read::default();
    let mut out: Vec<Installed> = Vec::new();
    for s in &scopes {
        let base = |a: &'static Agent| Target::from(a).base(cx, s.global);
        let named: Option<Vec<&'static Agent>> = only.map(|l| l.iter().filter_map(|n| agents::find(n)).filter(|a| (!s.global || a.has_global()) && base(a) == s.path).collect());
        if s.agents.is_none() && named.as_ref().is_some_and(Vec::is_empty) { continue }
        let f = read.folder(&s.path);
        let Some(entries) = &f.entries else { continue };
        let linked = if s.agents.is_some() { let c = canonical_root(cx.base(s.global)); real(&c).is_some_and(|c| real(&s.path) == Some(c)) && through_link(&s.path, &c) } else { through_link(&s.path, cx.base(s.global)) };
        for e in entries {
            let dir = join!(s.path, e.name);
            if !is_folder(e, &dir) { continue }
            let Some(skill) = read.skill(&join!(f.real, e.name), e.is_link) else { each(&dir, None); continue };
            each(&dir, Some(&skill.name));
            let (mut has, mut readers) = (Vec::new(), Vec::new());
            match &s.agents {
                Some(l) => { has.extend(l.iter().filter(|a| check.contains(a))); if has.is_empty() { has.push(l[0]) } readers = l.clone() }
                None => {
                    if let Some(n) = &named { readers = n.clone() }
                    let loose: String = crate::re!(r"[/\\:\x00]").replace_all(&crate::re!(r"\s+").replace_all(&skill.name.to_lowercase(), "-"), "").into();
                    let mut names = vec![e.name.clone(), folder_name(&skill.name), loose];
                    js::unique(&mut names);
                    for a in &check {
                        if s.global && !a.has_global() { continue }
                        let b = base(a);
                        let shared = b == s.path;
                        if shared && safe(&b, &dir) || read.has(&b, &names, &skill.name) { has.push(*a); if named.is_none() && shared { readers.push(*a) } }
                    }
                }
            }
            let at = out.iter().position(|x| x.global == s.global && x.name == skill.name).unwrap_or_else(|| {
                out.push(Installed { name: skill.name.clone(), description: skill.description.clone(), path: dir.clone(), global: s.global, agents: vec![], metadata: skill.metadata.clone().and_then(|m| m.as_obj().cloned()), reads: vec![] });
                out.len() - 1
            });
            let x = &mut out[at];
            for a in has { if !x.agents.contains(&a) { x.agents.push(a) } }
            let link = e.is_link || linked;
            for a in readers { if !x.reads.iter().any(|r| r.agent == a && r.path == dir) { x.reads.push(Reads { agent: a, path: dir.clone(), linked: link, canonical: if link { real(&dir) } else { None } }) } }
        }
    }
    out
}
/// The name a skill folder goes by.
pub fn name_of(dir: &str, name: Option<&str>) -> String { name.map_or_else(|| basename(dir), String::from) }
