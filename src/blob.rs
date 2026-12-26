//! The tool's fast path (`tryBlobInstall`): for the owners it lists, a repo
//! at its default branch is read from skills.sh's snapshots, each checked file
//! by file against GitHub's tree. What it can't confirm is left to a clone.
//! It matters beyond speed: the lock files say less about such a skill.

use crate::disk as fs;

use sha1::{Digest, Sha1};

use crate::agents;
use crate::discover::{is_internal, sanitize_metadata, skills_sh_paths, Skill, CONTAINER_SKIP};
use crate::cx::Cx;
use crate::ui::each;
use crate::fs::R;
use crate::js::encode_uri;
use crate::json::Json;
use crate::parse::{Kind, Source};
use crate::source::{self, Scratch, Tree};
use crate::join;

const OWNERS: [&str; 4] = ["vercel", "vercel-labs", "heygen-com", "remotion-dev"];
/// A repo that serves its own snapshots.
const SELF_HOSTED: (&str, &str) = ("zapier/connectors", "https://connectors-skills.zapier.com/download/");

/// `toSkillSlug`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        let c = if crate::js::is_space(c) || c == '_' { '-' } else { c };
        if c == '-' && out.ends_with('-') || !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') { continue }
        out.push(c);
    }
    out.strip_prefix('-').unwrap_or(&out).trim_end_matches('-').into()
}

/// One file or folder of a GitHub tree.
struct Item<'a> { path: &'a str, kind: &'a str, sha: &'a str, mode: &'a str }
fn items(tree: &Json) -> Vec<Item<'_>> {
    fn text<'a>(e: &'a Json, k: &str) -> Option<&'a str> { e.get(k).and_then(Json::as_str) }
    tree.get("tree").and_then(Json::as_arr).unwrap_or(&[]).iter().filter_map(|e| Some(Item { path: text(e, "path")?, kind: text(e, "type")?, sha: text(e, "sha").unwrap_or(""), mode: text(e, "mode").unwrap_or("") })).collect()
}
fn is_md(path: &str) -> bool { path.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case("skill.md")) }

/// `findSkillMdPaths`: where a tree holds skills, in the order the tool finds them.
fn skill_paths(tree: &[Item], subpath: &str, extra: &[String]) -> Vec<String> {
    let sub = if subpath.is_empty() || subpath.ends_with('/') { subpath.to_string() } else { format!("{subpath}/") };
    let mds: Vec<&str> = tree.iter().filter(|i| i.kind == "blob" && is_md(i.path) && i.path.starts_with(&sub)).map(|i| i.path).collect();
    let folders_of: Vec<&str> = mds.iter().map(|p| folder(p).trim_end_matches('/')).collect();
    let dirs = agents::project_dirs();
    let mut prefixes: Vec<(String, bool)> = ["", "skills/", "skills/.curated/", "skills/.experimental/", "skills/.system/"].iter().map(|s| s.to_string()).chain(dirs.iter().map(|d| format!("{d}/"))).map(|p| (p, false)).collect();
    for e in extra { let p = format!("{e}/"); if !prefixes.iter().any(|(q, _)| *q == p) { prefixes.push((p, true)) } }
    let sub_is_container = (sub == "skills/" || sub.ends_with("/skills/")) && !tree.iter().any(|i| i.path.starts_with(&format!("{sub}skills/")));
    let mut found: Vec<String> = Vec::new();
    for (prefix, is_extra) in &prefixes {
        let full = format!("{sub}{prefix}");
        for md in &mds {
            let Some(rest) = md.strip_prefix(full.as_str()) else { continue };
            let parts: Vec<&str> = rest.split('/').collect();
            let take = match parts.len() {
                1 => !is_extra,
                2 => true,
                3 | 4 if !prefix.is_empty() || sub_is_container => {
                    let folders = &parts[..parts.len() - 1];
                    let inside_a_skill = (1..folders.len()).any(|n| folders_of.contains(&format!("{full}{}", folders[..n].join("/")).as_str()));
                    !folders.iter().any(|d| CONTAINER_SKIP.contains(d)) && !inside_a_skill
                }
                _ => false,
            };
            if take && !found.iter().any(|f| f == md) { found.push(md.to_string()) }
        }
    }
    if !found.is_empty() { return found }
    mds.iter().filter(|p| { let parts: Vec<&str> = p[sub.len()..].split('/').collect(); parts.len() <= 6 && !parts.iter().any(|d| crate::discover::SKIP.contains(d)) }).map(|p| p.to_string()).collect()
}

/// The same for a whole tree as GitHub gives it.
pub fn md_paths(tree: &Json) -> Vec<String> { skill_paths(&items(tree), "", &[]) }

/// `fetchTreeSkillFrontmatters`: the name of each of these SKILL.md files and whether it is internal, by its path and blob.
/// Raw files when GitHub serves them; else the API, for a few.
pub fn read_tree(cx: &Cx, repo: &str, branch: &str, wanted: &[(String, String)]) -> Vec<(String, bool)> {
    let valid: Vec<&(String, String)> = wanted.iter().filter(|(_, sha)| crate::pat::sha(sha)).collect();
    let Some((first, rest)) = valid.split_first().filter(|_| crate::pat::api_repo(repo)) else { return vec![] };
    let host = crate::parse::github_host(&cx.env);
    let checked = |sha: &str, t: String| Some(t).filter(|t| blob_sha(t) == sha.to_lowercase());
    let texts: Vec<Option<String>> = match (host == "github.com").then(|| cx.f.raw(repo, branch, &first.0)).flatten() {
        Some(t) => std::iter::once(checked(&first.1, t)).chain(crate::ui::each_of(cx.asks(), rest, |(p, sha)| checked(sha, cx.f.raw(repo, branch, p)?))).collect(),
        None => cx.f.blobs(&host, repo, &valid.iter().take(8).map(|(_, sha)| sha.as_str()).collect::<Vec<_>>(), cx.asks()),
    };
    texts.into_iter().flatten().filter_map(|t| {
        let data = crate::yaml::parse(&t).ok()?;
        let field = |k: &str| data.str(k).map(sanitize_metadata).filter(|v| !v.is_empty());
        field("description")?;
        Some((field("name")?, is_internal(data.get("metadata"))))
    }).collect()
}

fn blob_sha(text: &str) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", text.len()));
    h.update(text);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
/// `isExcludedPath`: what is never installed, so never missed.
fn excluded(path: &str) -> bool {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    parts.iter().enumerate().any(|(i, p)| *p == "metadata.json" || (i + 1 < parts.len() && matches!(*p, ".git" | "__pycache__" | "__pypackages__")))
}
/// `getSkillFolderPath`, with its slash.
fn folder(md: &str) -> &str { if md.eq_ignore_ascii_case("skill.md") { "" } else { &md[..md.len() - 8] } }

/// `hasCurrentSnapshot`: every file is there, and each is the one in the tree.
fn current(tree: &[Item], md: &str, files: &[(String, String)]) -> bool {
    let at = folder(md);
    let blobs: Vec<(&str, &str)> = tree.iter().filter(|i| i.kind == "blob").filter_map(|i| Some((i.path.strip_prefix(at)?, i.sha))).collect();
    let there = |p: &str| files.iter().any(|(f, _)| f == p);
    (if at.is_empty() { there(md) } else { blobs.iter().filter(|(p, _)| !excluded(p)).all(|(p, _)| there(p)) }) && files.iter().all(|(p, text)| blobs.iter().any(|(b, sha)| b == p && *sha == blob_sha(text)))
}

/// What the snapshots gave: the skills written to a temp folder, GitHub's tree, and its commit when that is certain.
pub struct Snapshot { pub scratch: Scratch, pub skills: Vec<Skill>, pub tree: Tree, pub commit: Option<String> }
/// Why there were none: GitHub's tree couldn't be read, or something in them wasn't certain.
pub enum NoBlob { NoTree(&'static str), Other }

/// Picks among the skills a repo holds; None sends the whole install to a clone.
pub type Pick<'a> = &'a dyn Fn(&[Skill]) -> Option<Vec<Skill>>;

/// Whether its owner is one whose snapshots are used.
pub fn owner_allowed(s: &Source) -> bool { s.kind == Kind::Github && s.owner_repo().is_some_and(|r| OWNERS.contains(&r.to_lowercase().split('/').next().unwrap_or(""))) }
pub fn applies(s: &Source) -> bool {
    s.kind == Kind::Github && s.owner_repo().is_some_and(|r| { let r = r.to_lowercase(); r == SELF_HOSTED.0 || OWNERS.contains(&r.split('/').next().unwrap_or("")) })
}

/// `tryBlobInstall`. `one`: the only skill wanted, by name. `Err` is a SKILL.md whose YAML doesn't parse.
pub fn try_install(cx: &Cx, s: &Source, one: Option<&str>, internal: bool, pick: Option<Pick>) -> R<Result<Snapshot, NoBlob>> {
    let (f, no) = (&cx.f, Ok(Err(NoBlob::Other)));
    let Some(repo) = s.owner_repo().filter(|r| s.git_ref.is_none() && crate::pat::api_repo(r)) else { return no };
    let Some(tree) = source::tree(f, "github.com", &repo, None) else { return Ok(Err(NoBlob::NoTree(if f.rate_limited() { "rate-limited" } else { "tree-unavailable" }))) };
    let branch = tree.branch.as_str();
    let list = items(&tree.json);
    let sub = s.subpath.as_deref().unwrap_or("");
    let trimmed = sub.trim_end_matches('/');
    let config = if trimmed.is_empty() { "skills.sh.json".to_string() } else { format!("{trimmed}/skills.sh.json") };
    let extra = if list.iter().any(|i| i.kind == "blob" && i.path == config) { f.raw(&repo, branch, &config).and_then(|t| crate::json::parse(&t)).map(|c| skills_sh_paths(&c)).unwrap_or_default() } else { vec![] };
    let mut paths = skill_paths(&list, sub, &extra);
    if paths.is_empty() { return no }
    let want = one.map(slug).filter(|w| !w.is_empty());
    if let Some(w) = &want {
        let by_folder: Vec<String> = paths.iter().filter(|p| p.rsplit('/').nth(1).is_some_and(|d| slug(d) == *w)).cloned().collect();
        if !by_folder.is_empty() { paths = by_folder }
    }
    let texts = each(&paths, |p| f.raw(&repo, branch, p));
    if pick.is_some() && paths.iter().zip(&texts).any(|(p, t)| t.as_ref().is_none_or(|t| !list.iter().any(|i| i.path == p && i.sha == blob_sha(t)))) { return no }
    let mut skills: Vec<Skill> = Vec::new();
    for (path, text) in paths.iter().zip(texts) {
        let Some(text) = text.filter(|t| !t.is_empty()) else { continue };
        let data = crate::yaml::parse(&text).map_err(crate::fs::Error::from)?;
        let field = |k: &str| data.str(k).filter(|v| !v.is_empty()).map(sanitize_metadata);
        let (Some(name), Some(description)) = (field("name"), field("description")) else { continue };
        let hidden = is_internal(data.get("metadata"));
        if hidden && !internal { continue }
        skills.push(Skill { name, description, path: String::new(), skill_md: path.rsplit('/').next().unwrap_or("SKILL.md").into(), plugin_names: vec![], internal: hidden, metadata: data.get("metadata").cloned(), repo_path: Some(path.clone()), link_root: None, renamed_from: None, whole: false, site: None });
    }
    if skills.is_empty() { return no }
    if let Some(pick) = pick { match pick(&skills) { None => return no, Some(l) => skills = l } }
    else if let Some(w) = &want && skills.iter().any(|s| slug(&s.name) == *w) { skills.retain(|s| slug(&s.name) == *w) }
    let lower = repo.to_lowercase();
    let (owner, name) = lower.split_once('/').expect("a repo");
    let from = cx.env.some("SKILLS_DOWNLOAD_URL").unwrap_or("https://skills.sh");
    let urls: Vec<String> = skills.iter().map(|s| { let g = encode_uri(&slug(&s.name)); if lower == SELF_HOSTED.0 { format!("{}{g}/snapshot.json", SELF_HOSTED.1) } else { format!("{from}/api/download/{}/{}/{g}", encode_uri(owner), encode_uri(name)) } }).collect();
    let answers = each(&urls, |u| f.json(u));
    let scratch = Scratch::new()?;
    let mask = source::umask();
    for (i, (s, answer)) in skills.iter_mut().zip(answers).enumerate() {
        let md = s.repo_path.clone().expect("set above");
        let Some(files) = answer.as_ref().and_then(|a| a.get("files")).and_then(Json::as_arr) else { return no };
        let files: Option<Vec<(String, String)>> = files.iter().map(|f| Some((f.get("path")?.as_str()?.to_string(), f.get("contents")?.as_str()?.to_string()))).collect();
        let Some(mut files) = files else { return no };
        let at = folder(&md);
        if at.is_empty() { files.retain(|(p, _)| p.eq_ignore_ascii_case("skill.md")) }
        if !current(&list, &md, &files) { return no }
        let dir = join!(scratch.0, i.to_string(), "skill");
        crate::fs::mkdirs(&dir)?;
        for (path, text) in &files {
            let to = join!(dir, path);
            if !to.starts_with(&dir) { continue }
            crate::fs::mkdirs_for(&to)?;
            fs::write(&to, text).map_err(|e| crate::fs::Error::from(format!("write {to}: {e}")))?;
            let run = list.iter().any(|i| i.mode == "100755" && i.path.strip_prefix(at) == Some(path));
            crate::fs::chmod(&to, (if run { 0o755 } else { 0o666 }) & !mask)?;
        }
        s.path = dir;
    }
    let commit = source::commit_of(f, "github.com", &repo, &tree);
    Ok(Ok(Snapshot { scratch, skills, commit, tree }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_the_ones_skills_sh_uses() {
        assert_eq!([slug("My Skill_name"), slug("a: b"), slug("-x--y-"), slug("é")], ["my-skill-name", "a-b", "x-y", ""]);
    }
}
