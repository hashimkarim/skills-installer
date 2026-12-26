//! What the lock files say of an install (the pipeline chunk's `record…`).

use crate::cx::Cx;
use crate::discover::{strip_escapes, Skill};
use crate::fs::{Error, R};
use crate::json::Obj;
use crate::parse::{Kind, Source};
use crate::path::{is_absolute, relative};
use crate::place::Placed;
use crate::resolve::Resolved;
use crate::{coded, locks, notion, obj, source, ui, wellknown, yaml};

/// A skill that was put somewhere, its hash, and Eve's subagents it went to.
pub struct Put { pub skill: Skill, pub hash: String, pub subagents: Option<Vec<String>> }

/// `sourceSkillHash`. `only`: SKILL.md alone, under this name.
pub fn hash(s: &Skill, only: Option<&str>) -> R<String> {
    if s.renamed_from.is_none() { return match only { Some(md) => locks::file_hash(&s.path, md), None => locks::folder_hash(&s.path, Some(&s.root())) } }
    let mut files = match only { Some(md) => vec![locks::File { path: md.into(), content: crate::fs::read_text(&crate::join!(s.path, md))?.into_bytes() }], None => locks::files(&s.path, &s.root()) };
    let mut others: Vec<&String> = files.iter().map(|f| &f.path).filter(|p| p.to_lowercase() == "skill.md").collect();
    others.sort();
    let md = others.iter().find(|p| **p == "SKILL.md").or(others.first()).map(|p| p.to_string());
    if let Some(f) = files.iter_mut().find(|f| Some(&f.path) == md.as_ref()) { f.content = yaml::set_name(&crate::fs::text_of(std::mem::take(&mut f.content)), &s.name).into_bytes() }
    Ok(locks::hash_files(files))
}
/// `lockedSubagents`: kept when a skill went to a subagent of Eve's; the root is "".
pub fn subagents(done: &[Placed], skill: &str) -> Option<Vec<String>> {
    let mut l: Vec<String> = done.iter().filter(|r| r.ok() && r.skill == skill && r.target.agent.eve).map(|r| r.target.sub.clone().unwrap_or_default()).collect();
    crate::js::unique(&mut l);
    l.iter().any(|s| !s.is_empty()).then_some(l)
}
/// `collectInstalled`: the skills that got somewhere.
pub fn installed(skills: &[Skill], done: &[Placed]) -> R<Vec<Put>> {
    let mut out = Vec::new();
    for s in skills {
        let mine = || done.iter().filter(|r| r.ok() && r.skill == s.display());
        let Some(r) = mine().find(|r| !r.skipped || r.canonical.is_some()).or_else(|| mine().next()) else { continue };
        let hash = if s.site.is_some() { locks::folder_hash(r.canonical.as_deref().unwrap_or(&r.path), None)? } else { hash(s, None)? };
        out.push(Put { skill: s.clone(), hash, subagents: subagents(done, &r.skill) });
    }
    Ok(out)
}

/// `getLockSource`.
fn lock_source(url: &str, repo: Option<&str>) -> Option<String> {
    let web = url.starts_with("http://") || url.starts_with("https://");
    if url.starts_with("git@") || url.starts_with("ssh://") || (web && url::Url::parse(url).is_ok_and(|u| u.host_str() != Some("github.com"))) { return Some(url.into()) }
    repo.map(String::from)
}
/// `getProjectLockSource`.
pub fn project_source(s: &Source) -> String { lock_source(&s.url, s.owner_repo().as_deref()).unwrap_or_else(|| s.url.clone()) }

/// `downloadSkillPath`.
pub fn download_path(root: &str, dir: &str, md: &str) -> String { let r = relative(root, dir).replace('\\', "/"); if r.is_empty() { md.into() } else { format!("{r}/{md}") } }
/// `findDownloadRoot`: the innermost folder a skill was downloaded into, and from where.
pub fn download_root<'a>(roots: &'a notion::Origin, s: &Skill) -> Option<&'a (String, String)> { roots.iter().filter(|(_, r)| { let r = relative(r, &s.path); !r.starts_with("..") && !is_absolute(&r) }).max_by_key(|(_, r)| r.len()) }
/// `downloadLockFields`: where each skill was downloaded from. A secret in the address keeps it out of the lock, and that is said.
fn downloaded(roots: &notion::Origin, skills: &[&Skill]) -> Vec<Option<Obj>> {
    let mut secret: Vec<(&str, Vec<&str>)> = Vec::new();
    let out = skills.iter().map(|s| {
        let (url, root) = download_root(roots, s)?;
        let u = url::Url::parse(url).ok();
        if !u.as_ref().is_some_and(|u| u.query().is_none_or(str::is_empty) && u.username().is_empty() && u.password().is_none()) {
            match secret.iter_mut().find(|(x, _)| x == url) { Some((_, l)) => l.push(&s.name), None => secret.push((url, vec![&s.name])) }
            return None;
        }
        Some(obj! { "source" => if notion::is_pack_url(url) { "notion" } else { url.as_str() }, "sourceUrl" => url.as_str(), "sourceType" => "download", "skillPath" => download_path(root, &s.path, &s.skill_md) })
    }).collect();
    for (url, names) in secret {
        let bare = url::Url::parse(url).map_or(url.to_string(), |u| format!("{}{}", u.origin().ascii_serialization(), u.path()));
        ui::warn(&coded!(SKILLS_DOWNLOAD_NOT_LOCKED, "Not recording {} in the lock file: {bare} has a query string or credentials, which may be secret", names.join(", ")).fix("To let `skills update` fetch it again, serve it from a URL without them."));
    }
    out
}

/// What the caller adds to each entry.
#[derive(Default, Clone, Copy)]
pub struct Extra<'a> { /** Who asks for a skill, by its name. */ pub via: Option<&'a dyn Fn(&str) -> Option<String>>, pub mode: Option<&'a str> }

/// `recordProjectLock`'s entries.
pub fn project_entries(s: &Source, found: &Resolved, put: &[Put], x: Extra) -> Vec<(String, Obj)> {
    let skills: Vec<&Skill> = put.iter().map(|p| &p.skill).collect();
    let mut from = found.downloads.as_ref().map(|roots| downloaded(roots, &skills));
    put.iter().enumerate().filter_map(|(i, p)| {
        let e = if let Some(l) = &mut from { l[i].take()?.with("computedHash", p.hash.as_str()) }
            else if let Some(site) = &p.skill.site { obj! { "source" => wellknown::site_name(&s.url), "sourceType" => "well-known", "wellKnownDigest" => site.digest.as_str(), "sourceUrl" => s.url.as_str(), "computedHash" => p.hash.as_str() } }
            else {
                let path = found.skill_path(&p.skill);
                // A snapshot of a skill at the top of a repo is its SKILL.md alone.
                let scope = (found.blob.is_some() && path.as_ref().is_some_and(|p| !p.contains('/'))).then_some("skill-file");
                obj! { "source" => project_source(s) }.maybe("sourceUrl", matches!(s.kind, Kind::Git | Kind::Gitlab).then_some(s.url.as_str())).maybe("ref", s.git_ref.as_deref())
                    .maybe("commit", found.commit.as_deref()).maybe("skillPath", path.as_deref()).with("sourceType", s.kind.name()).with("computedHash", p.hash.as_str()).maybe("computedHashScope", scope)
            };
        Some((p.skill.name.clone(), e.maybe("skillName", p.skill.renamed_from.as_deref()).maybe("via", x.via.and_then(|f| f(&p.skill.name))).maybe("subagents", p.subagents.as_deref()).maybe("installMode", x.mode)))
    }).collect()
}
/// `recordProjectLock`.
pub fn project(cx: &Cx, s: &Source, found: &Resolved, put: &[Put], x: Extra) -> R<()> { locks::add_local(&cx.cwd, project_entries(s, found, put, x)).map(drop) }
/// The same, a lock that can't be written said for each skill.
pub fn project_or_say(cx: &Cx, s: &Source, found: &Resolved, put: &[Put], x: Extra) {
    let l = project_entries(s, found, put, x);
    let names: Vec<String> = l.iter().map(|(n, _)| n.clone()).collect();
    if let Err(e) = locks::add_local(&cx.cwd, l) { for n in names { unwritten(&n, &locks::project_path(&cx.cwd), &e) } }
}
/// `reportLockWriteFailure`.
fn unwritten(skill: &str, path: &str, e: &Error) { ui::error(format!("Installed {} but could not record it in {path}: {}", strip_escapes(skill), e.msg)); ui::fail() }

/// `recordGlobalLock` and `recordGlobalWellKnownLock`. `say`: whether a lock that can't be written is said.
pub fn global(cx: &Cx, s: &Source, found: &Resolved, skills: &[Skill], mode: Option<&str>, say: bool) {
    let path = locks::global_path(cx);
    let _ = global_or(cx, s, found, skills, mode, &|name, e| { if say { unwritten(name, &path, &e) } Ok(()) });
}
/// The same, `refused` told of each skill that can't be recorded; its error ends it.
pub fn global_or(cx: &Cx, s: &Source, found: &Resolved, skills: &[Skill], mode: Option<&str>, refused: &dyn Fn(&str, Error) -> R<()>) -> R<()> {
    let list: Vec<&Skill> = skills.iter().collect();
    let repo = s.owner_repo();
    let mut l: Vec<(String, Obj)> = Vec::new();
    if let Some(roots) = &found.downloads {
        for (x, e) in list.iter().zip(downloaded(roots, &list)) {
            let Some(e) = e else { continue };
            match hash(x, None) { Ok(h) => l.push((x.name.clone(), e.maybe("skillName", x.renamed_from.as_deref()).with("skillFolderHash", h).maybe("pluginName", x.plugin().as_deref()).maybe("installMode", mode))), Err(e) => refused(&x.name, e)? }
        }
    } else if skills.first().is_some_and(|x| x.site.is_some()) {
        for x in skills {
            let Some(site) = &x.site else { continue };
            l.push((x.name.clone(), obj! { "source" => wellknown::site_name(&s.url), "sourceType" => "well-known", "wellKnownDigest" => site.digest.as_str(), "sourceUrl" => site.url.as_str(), "skillFolderHash" => "", "sourceBaseUrl" => s.url.as_str() }.maybe("skillName", x.renamed_from.as_deref()).maybe("installMode", mode)));
        }
    } else {
        if skills.is_empty() || (repo.is_none() && s.kind != Kind::Local) { return Ok(()) }
        let tree = match (&found.blob, &repo) { (None, Some(r)) if s.kind == Kind::Github => source::tree(&cx.f, &crate::parse::github_host(&cx.env), r, s.git_ref.as_deref()), _ => None };
        for x in skills {
            let at = found.skill_path(x);
            let folder = || locks::folder_hash(&x.path, Some(&x.root()));
            let h = match (&at, found.blob.as_ref().or(tree.as_ref())) {
                (Some(p), Some(t)) => Ok(locks::tree_hash(&t.json, p).or_else(|| found.top.as_ref().filter(|_| found.blob.is_none()).and_then(|top| crate::git::tree_hash(top, p, &cx.env))).unwrap_or_default()),
                (Some(_), None) => folder(),
                (None, _) if s.kind == Kind::Local => folder(),
                _ => Ok(String::new()),
            };
            match h {
                Ok(h) => l.push((x.name.clone(), obj! { "source" => lock_source(&s.url, repo.as_deref()).or_else(|| repo.clone()).unwrap_or_else(|| s.url.clone()), "sourceType" => s.kind.name(), "sourceUrl" => s.url.as_str() }
                    .maybe("ref", s.git_ref.as_deref()).maybe("commit", found.commit.as_deref()).maybe("skillPath", at.as_deref()).maybe("skillName", x.renamed_from.as_deref())
                    .with("skillFolderHash", h).maybe("pluginName", x.plugin().as_deref()).maybe("installMode", mode))),
                Err(e) => refused(&x.name, e)?,
            }
        }
    }
    if l.is_empty() { return Ok(()) }
    let names: Vec<String> = l.iter().map(|(n, _)| n.clone()).collect();
    if let Err(e) = locks::add_global(cx, l) { for n in names { refused(&n, e.clone())? } }
    Ok(())
}
