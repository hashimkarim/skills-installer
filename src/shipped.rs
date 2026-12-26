//! The skills that packages in `node_modules` ship, and the ones a
//! package.json asks for under `skills` (`discoverNodeModuleSkills` in the
//! sync chunk).

use crate::cx::Cx;
use crate::discover::{entries, find_skill_md, parse_skill_md, Skill};
use crate::fs::{exists, read_text, real, Error, R};
use crate::json::{self, Json, Obj};
use crate::parse::{self, Kind, Source};
use crate::path::{basename, dirname, relative, SEP};
use crate::place::{folder_name, safe};
use crate::{coded, glob, join, js, record, yaml};

/// A skill in a package. `depth`: how far from the project; `via`: the package whose `skills` names it.
#[derive(Clone)]
pub struct Shipped { pub skill: Skill, pub package: String, pub version: Option<String>, pub md: String, pub depth: usize, pub via: Option<String> }
/// A git source a package.json asks for, and the packages that do.
#[derive(Clone)]
pub struct Request { pub source: Source, pub skills: Vec<String>, pub via: String, pub declarers: Vec<String> }
impl Request {
    /// `isFromRequest`.
    pub fn locked(&self, e: &Json) -> bool { let text = |k: &str| e.get(k).and_then(Json::as_str); e.get("via").is_some() && text("source") == Some(&record::project_source(&self.source)) && text("ref") == self.source.git_ref.as_deref() }
}
#[derive(Default)]
pub struct Found { pub skills: Vec<Shipped>, pub remote: Vec<Request>, pub warnings: Vec<Error>, pub errors: Vec<Error>, /** A package.json couldn't be read, so some skills may be missing. */ pub incomplete: bool }

struct Npm { package: String, skills: Vec<String> }
/// `parseSkillsField`.
fn field(cx: &Cx, list: &[Json], by: &str) -> R<(Vec<Npm>, Vec<(Source, Vec<String>)>, Vec<Error>)> {
    let (mut npm, mut remote, mut errors) = (vec![], vec![], vec![]);
    for raw in list {
        let texts = |v: &Json| v.as_arr().and_then(|l| l.iter().map(|x| x.as_str().map(String::from)).collect::<Option<Vec<_>>>());
        let read = || Some(match raw {
            Json::Str(s) => (s.clone(), vec![], None),
            _ => (raw.get("source")?.as_str()?.to_string(), match raw.get("skills") { None => vec![], Some(l) => texts(l)? }, match raw.get("ref") { None => None, Some(r) => Some(r.as_str()?.to_string()) }),
        });
        let Some((source, mut skills, git_ref)) = read() else { errors.push(coded!(SKILLS_PACKAGE_SKILLS_INVALID_ENTRY, "{by}: invalid \"skills\" entry {}", raw.stringify(""))); continue };
        if let Some(package) = source.strip_prefix("npm:") {
            if git_ref.is_some() { errors.push(coded!(SKILLS_PACKAGE_SKILLS_REF_NOT_ALLOWED, "{by}: \"ref\" cannot be used with \"{source}\"")) } else { npm.push(Npm { package: package.into(), skills }) }
            continue;
        }
        let mut s = parse::source(&source, &cx.cwd, &cx.env, None)?;
        if !matches!(s.kind, Kind::Github | Kind::Gitlab | Kind::Git) { errors.push(coded!(SKILLS_PACKAGE_SKILLS_NOT_GIT_SOURCE, "{by}: \"{source}\" is not a git source")) }
        else if git_ref.is_some() && s.git_ref.is_some() { errors.push(coded!(SKILLS_PACKAGE_SKILLS_DUPLICATE_REF, "{by}: \"{source}\" already has a ref; remove \"ref\"")) }
        else {
            if git_ref.is_some() { s.git_ref = git_ref }
            skills.extend(s.skill.clone().filter(|n| !n.is_empty()));
            remote.push((s, skills));
        }
    }
    Ok((npm, remote, errors))
}

fn manifest(text: &str) -> Result<Obj, &'static str> { match json::parse(text) { None => Err("invalid JSON"), Some(Json::Obj(o)) => Ok(o), Some(_) => Err("expected a JSON object") } }
fn unreadable(path: &str, why: &str) -> Error { coded!(SKILLS_INVALID_PACKAGE_JSON, "Cannot load {}: {}", crate::discover::sanitize_metadata(path), crate::discover::sanitize_metadata(why)).fix("Fix package.json or reinstall the package; previously synced skills are kept until it can be read") }
/// `readPackageJsonOrRecord`: None when there is none, or it can't be read, which is kept in `bad`.
fn package_json(dir: &str, bad: &mut Vec<(String, Error)>) -> Option<Obj> {
    let path = join!(dir, "package.json");
    let why = match read_text(&path) { Ok(t) => match manifest(&t) { Ok(p) => return Some(p), Err(why) => why.to_string() }, Err(e) if e.is("ENOENT") => return None, Err(e) if e.code.is_empty() => "could not read file".into(), Err(e) => format!("could not read file ({})", e.code) };
    let e = unreadable(&path, &why);
    match bad.iter_mut().find(|(p, _)| *p == path) { Some(x) => x.1 = e, None => bad.push((path, e)) }
    None
}
/// `readRootPackageJson`.
fn root_manifest(cwd: &str) -> Result<Option<Obj>, Error> {
    let path = join!(cwd, "package.json");
    let no = |why: String| unreadable(&path, &why);
    let unread = |e: &std::io::Error| no(format!("could not read file ({})", crate::fs::said(e, "open", &path).code));
    match crate::disk::symlink_metadata(&path) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(unread(&e)), Ok(_) => {} }
    if let Err(e) = crate::disk::canonicalize(&path) { return Err(unread(&e)) }
    let (Some(base), Some(at)) = (real(cwd), real(&path)) else { return Err(no("could not read file".into())) };
    if !safe(&base, &at) { return Err(no("symlink target is outside the project directory".into())) }
    let text = read_text(&at).map_err(|e| no(format!("could not read file ({})", e.code)))?;
    manifest(&text).map(Some).map_err(|why| no(why.into()))
}

/// `discoverPackageSkills`.
fn in_package(cx: &Cx, dir: &str, package: &str, depth: usize, bad: &mut Vec<(String, Error)>) -> Vec<Shipped> {
    let Some(pkg) = package_json(dir, bad) else { return vec![] };
    let version = pkg.str("version").filter(|v| !v.is_empty()).map(String::from);
    let of = |skill: Skill, md: String| Shipped { skill, package: package.into(), version: version.clone(), md, depth, via: None };
    if find_skill_md(dir).is_some() && let Some(s) = parse_skill_md(&join!(dir, "SKILL.md"), cx.internal(), false) { return vec![of(s, "SKILL.md".into())] }
    let mut out = Vec::new();
    for sub in ["skills", "dist/skills"] {
        for e in entries(&join!(dir, sub)).unwrap_or_default() {
            if let Some(s) = parse_skill_md(&join!(dir, sub, e.name, "SKILL.md"), cx.internal(), true) { out.push(of(s, format!("{sub}/{}/SKILL.md", e.name))) }
        }
    }
    out
}
/// `findInstalledPackage`: as Node would find it.
fn installed(from: &str, package: &str) -> Option<String> {
    let mut d = from.to_string();
    loop {
        let at = join!(d, "node_modules", package);
        if exists(&join!(at, "package.json")) { return Some(at) }
        let up = dirname(&d);
        if up == d { return None }
        d = up;
    }
}
/// `findWorkspacePackages`.
fn workspaces(cwd: &str, pkg: &Obj) -> Vec<String> {
    let texts = |v: Option<&Json>| -> Vec<String> { v.and_then(Json::as_arr).unwrap_or(&[]).iter().filter_map(Json::as_str).map(String::from).collect() };
    let mut all = match pkg.get("workspaces") { Some(l @ Json::Arr(_)) => texts(Some(l)), Some(o) => texts(o.get("packages")), None => vec![] };
    if let Some(y) = read_text(&join!(cwd, "pnpm-workspace.yaml")).ok().and_then(|t| yaml::document(&t).ok()) { all.extend(texts(y.get("packages"))) }
    let (no, yes): (Vec<String>, Vec<String>) = all.into_iter().partition(|p| p.starts_with('!'));
    let mut dirs: Vec<String> = Vec::new();
    for p in yes {
        for p in glob::braces(&p) {
            let segs: Vec<&str> = p.split('/').filter(|s| !matches!(*s, "" | ".")).collect();
            walk(cwd, &segs, &mut dirs);
        }
    }
    dirs.retain(|d| exists(&join!(d, "package.json")));
    let mut dirs: Vec<String> = dirs.into_iter().filter(|d| { let rel = relative(cwd, d).replace(SEP, "/"); !rel.is_empty() && !no.iter().any(|p| glob::matches(&rel, &p[1..])) }).collect();
    dirs.sort_by(|a, b| js::order(a, b));
    dirs.dedup();
    dirs
}
/// The folders under `dir` that a pattern's parts lead to, none of them in `node_modules`.
fn walk(dir: &str, segs: &[&str], out: &mut Vec<String>) {
    let Some((first, rest)) = segs.split_first() else { out.push(dir.into()); return };
    if *first == "node_modules" { return }
    let folders = |links: bool| entries(dir).unwrap_or_default().into_iter().filter(move |e| (e.is_dir || links && e.is_link) && e.name != "node_modules");
    if *first == "**" {
        walk(dir, rest, out);
        for e in folders(false).filter(|e| !e.name.starts_with('.')) { walk(&join!(dir, e.name), segs, out) }
    } else if glob::is_pattern(first) { for e in folders(true).filter(|e| glob::matches(&e.name, first)) { walk(&join!(dir, e.name), rest, out) } }
    else if exists(&join!(dir, first)) { walk(&join!(dir, first), rest, out) }
}

/// `discoverNodeModuleSkills`.
pub fn find(cx: &Cx, recursive: bool) -> R<Found> {
    let mut out = Found::default();
    let root = match root_manifest(&cx.cwd) { Ok(Some(p)) => p, Ok(None) => return Ok(out), Err(e) => { out.errors.push(e); return Ok(out) } };
    let mut bad: Vec<(String, Error)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut add = |l: Vec<Shipped>, out: &mut Found| for s in l { let at = real(&s.skill.path).unwrap_or_else(|| s.skill.path.clone()); if !seen.contains(&at) { seen.push(at); out.skills.push(s) } };
    struct Project { name: String, dir: String, pkg: Obj, depth: usize }
    let mut projects = vec![Project { name: ".".into(), dir: cx.cwd.clone(), pkg: root.clone(), depth: 0 }];
    if recursive { for d in workspaces(&cx.cwd, &root) { if let Some(p) = package_json(&d, &mut bad) { projects.push(Project { name: p.str("name").map_or_else(|| relative(&cx.cwd, &d).replace(SEP, "/"), String::from), dir: d, pkg: p, depth: 1 }) } } }
    let mut declarers: Vec<(String, String, usize)> = Vec::new();
    for p in &projects {
        let mut names: Vec<String> = ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"].iter().filter_map(|k| p.pkg.get(k)?.as_obj()).flat_map(|o| o.keys().cloned().collect::<Vec<_>>()).collect();
        js::unique(&mut names);
        let there: Vec<(String, String)> = names.into_iter().filter_map(|n| installed(&p.dir, &n).map(|d| (n, d))).collect();
        add(there.iter().flat_map(|(n, d)| in_package(cx, d, n, p.depth, &mut bad)).collect(), &mut out);
        declarers.push((p.name.clone(), p.dir.clone(), p.depth));
        declarers.extend(there.into_iter().map(|(n, d)| (n, d, p.depth + 1)));
    }
    let mut visited: Vec<String> = Vec::new();
    let mut i = 0;
    while i < declarers.len() {
        let (name, dir, depth) = declarers[i].clone();
        i += 1;
        let Some(at) = real(&dir).filter(|d| !visited.contains(d)) else { continue };
        visited.push(at.clone());
        let top = name == ".";
        let pkg = if top { Some(root.clone()) } else { package_json(&dir, &mut bad) };
        let Some(raw) = pkg.as_ref().and_then(|p| p.get("skills")) else { continue };
        let Some(list) = raw.as_arr() else { if top { out.errors.push(coded!(SKILLS_PACKAGE_SKILLS_NOT_ARRAY, "package.json: \"skills\" must be an array")) } continue };
        let (npm, remote, mut problems) = field(cx, list, &name)?;
        for (source, skills) in remote {
            match out.remote.iter_mut().find(|r| r.source.url == source.url && r.source.git_ref == source.git_ref && r.source.subpath == source.subpath && r.skills == skills) {
                Some(r) => if !r.declarers.contains(&name) { r.declarers.push(name.clone()) },
                None => out.remote.push(Request { source, skills, via: name.clone(), declarers: vec![name.clone()] }),
            }
        }
        for n in npm {
            let Some(d) = installed(&at, &n.package) else { problems.push(coded!(SKILLS_PACKAGE_SKILLS_UNRESOLVED_NPM, "{name}: cannot resolve \"npm:{}\"; is it a dependency?", n.package)); continue };
            let l = in_package(cx, &d, &n.package, depth, &mut bad).into_iter().filter(|s| n.skills.is_empty() || n.skills.contains(&basename(&s.skill.path)) || n.skills.contains(&folder_name(&s.skill.name))).map(|s| Shipped { via: Some(name.clone()), ..s }).collect();
            add(l, &mut out);
            declarers.push((n.package, d, depth + 1));
        }
        if top { out.errors.append(&mut problems) } else { out.warnings.append(&mut problems) }
    }
    out.incomplete = !bad.is_empty();
    out.warnings.extend(bad.into_iter().map(|(_, e)| e));
    Ok(out)
}
