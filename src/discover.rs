//! Finding skills in a folder, as skills@1.11.0's `discoverSkills` does. Directory listings are sorted by name, as Node's
//! `readdir` (libuv's scandir) returns them.

use std::fs;
use std::path::Path;

use crate::fs::{real, R};
use crate::json::{Json, Obj};
use crate::path::{basename, normalize, relative, resolve};
use crate::join;

use crate::{agents, yaml};

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The skill's folder.
    pub path: String,
    /// `SKILL.md`, or the other casing it was found under.
    pub skill_md: String,
    pub plugin_name: Option<String>,
    /// `metadata.internal`: shown and matched by patterns only when asked for.
    pub internal: bool,
    /// Its SKILL.md's path in the repo, when it came from a skills.sh snapshot.
    pub repo_path: Option<String>,
}

pub struct Entry { pub name: String, pub is_dir: bool, pub is_link: bool, pub is_file: bool }

/// `readdir(dir, { withFileTypes: true })`, sorted by name; None when it can't be read.
pub fn entries(dir: &str) -> Option<Vec<Entry>> {
    let mut out: Vec<Entry> = fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| {
        let t = e.file_type().ok();
        Entry { name: e.file_name().to_string_lossy().into_owned(), is_dir: t.is_some_and(|t| t.is_dir()), is_link: t.is_some_and(|t| t.is_symlink()), is_file: t.is_some_and(|t| t.is_file()) }
    }).collect();
    out.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    Some(out)
}

fn is_file_following(p: &str) -> bool { fs::metadata(p).is_ok_and(|m| m.is_file()) }

/// `findSkillMdInEntries`: `SKILL.md` itself, else the smallest other casing.
fn skill_md_in(dir: &str, entries: &[Entry]) -> Option<String> {
    let mut fallback: Option<&str> = None;
    for e in entries {
        if e.name.to_lowercase() != "skill.md" { continue }
        if !(e.is_file || (e.is_link && is_file_following(&join!(dir, e.name)))) { continue }
        if e.name == "SKILL.md" { return Some(join!(dir, e.name)) }
        if fallback.is_none_or(|f| e.name.as_str() < f) { fallback = Some(&e.name) }
    }
    fallback.map(|f| join!(dir, f))
}
pub fn find_skill_md(dir: &str) -> Option<String> { skill_md_in(dir, &entries(dir)?) }

/// `stripTerminalEscapes` then line breaks to spaces, trimmed (`sanitizeMetadata`).
pub fn sanitize_metadata(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let find = |from: usize, pat: &[char]| (from..c.len()).find(|&k| c[k..].starts_with(pat));
    while i < c.len() {
        if c[i] != '\x1b' { out.push(c[i]); i += 1; continue }
        let Some(&next) = c.get(i + 1) else { i += 1; continue };
        let start = i + 2;
        i = match next {
            ']' => match (find(start, &['\x07']), find(start, &['\x1b', '\\'])) {
                (Some(b), st) if st.is_none_or(|s| b < s) => b + 1,
                (_, Some(s)) => s + 2,
                _ => start,
            },
            'P' | '^' | '_' => find(start, &['\x1b', '\\']).map_or(start, |s| s + 2),
            '[' => {
                let mut j = start;
                while j < c.len() && ('0'..='?').contains(&c[j]) { j += 1 }
                while j < c.len() && (' '..='/').contains(&c[j]) { j += 1 }
                if j < c.len() && ('@'..='~').contains(&c[j]) { j + 1 } else { start }
            }
            _ => i + 2,
        };
    }
    let mut flat = String::new();
    let mut in_break = false;
    for ch in out.chars() {
        if ch == '\r' || ch == '\n' { if !in_break { flat.push(' ') } in_break = true } else { flat.push(ch); in_break = false }
    }
    crate::js::trim(&flat).into()
}

/// Why a SKILL.md was skipped, printed as the tool's warning.
fn skipped(path: &str, why: &str) -> Option<Skill> { eprintln!("⚠ Skipped {} — {}", sanitize_metadata(path), sanitize_metadata(why)); None }

pub fn is_internal(meta: Option<&Json>) -> bool {
    meta.and_then(Json::as_obj).and_then(|m| m.get("internal")).is_some_and(|v| matches!(v, Json::Bool(true)) || matches!(v.as_str(), Some("true" | "1")))
}

/// `parseSkillMd`.
fn parse_skill_md(path: &str, include_internal: bool) -> Option<Skill> {
    let text = match fs::read(path) { Ok(b) => crate::fs::text_of(b), Err(e) => return skipped(path, &format!("failed to read file: {e}")) };
    let data = match yaml::parse(&text) { Ok(d) => d, Err(e) => return skipped(path, &format!("YAML parse error: {e}")) };
    let truthy = |k: &str| data.get(k).is_some_and(|v| match v { Json::Null => false, Json::Bool(b) => *b, Json::Str(s) => !s.is_empty(), Json::Num(n) => *n != 0.0, _ => true });
    let missing: Vec<&str> = ["name", "description"].into_iter().filter(|k| !truthy(k)).collect();
    if !missing.is_empty() { return skipped(path, &format!("missing required frontmatter field(s): {}", missing.join(", "))) }
    let (Some(name), Some(desc)) = (data.str("name"), data.str("description")) else {
        let kind = |k: &str| match data.get(k) { Some(Json::Str(_)) => "string", Some(Json::Num(_)) => "number", Some(Json::Bool(_)) => "boolean", _ => "object" };
        return skipped(path, &format!("frontmatter \"name\" and \"description\" must be strings (got {} and {})", kind("name"), kind("description")));
    };
    let (name, description) = (sanitize_metadata(name), sanitize_metadata(desc));
    let empty: Vec<&str> = [("name", &name), ("description", &description)].into_iter().filter(|(_, v)| v.is_empty()).map(|(k, _)| k).collect();
    if !empty.is_empty() { return skipped(path, &format!("empty required frontmatter field(s): {}", empty.join(", "))) }
    let internal = is_internal(data.get("metadata"));
    if internal && !include_internal && !internal_from_env() { return None }
    Some(Skill { name, description, path: crate::path::dirname(path), skill_md: basename(path), plugin_name: None, internal, repo_path: None })
}
pub fn internal_from_env() -> bool { matches!(std::env::var("INSTALL_INTERNAL_SKILLS").as_deref(), Ok("1" | "true")) }

fn contained(base: &str, target: &str) -> bool { let (b, t) = (normalize(&resolve(&[base])), normalize(&resolve(&[target]))); t == b || t.starts_with(&format!("{b}{}", std::path::MAIN_SEPARATOR)) }

/// `readContainedJson`.
fn contained_json(base: &str, rel: &str) -> Option<Json> {
    let (rb, rt) = (real(base)?, real(&join!(base, rel))?);
    if !contained(&rb, &rt) { return None }
    crate::json::parse(&crate::fs::text_of(fs::read(&rt).ok()?))
}
fn relative_ok(p: &str) -> bool { p.starts_with("./") }

/// `forEachLocalPlugin`: (plugin folder, plugin entry) for a marketplace's plugins, then a single plugin.json.
fn plugins(base: &str) -> Vec<(String, Obj)> {
    let mut out = Vec::new();
    if let Some(m) = contained_json(base, ".claude-plugin/marketplace.json").filter(|m| m.as_obj().is_some()) {
        let root = m.get("metadata").and_then(|x| x.get("pluginRoot"));
        let root_ok = match root { None => true, Some(Json::Str(s)) => relative_ok(s), _ => false };
        if root_ok {
            let root = root.and_then(Json::as_str).unwrap_or("");
            for p in m.get("plugins").and_then(Json::as_arr).unwrap_or(&[]) {
                let Some(p) = p.as_obj() else { continue };
                let source = match p.get("source") { None => "", Some(Json::Str(s)) if relative_ok(s) => s, _ => continue };
                let dir = join!(base, root, source);
                if contained(base, &dir) { out.push((dir, p.clone())) }
            }
        }
    }
    if let Some(Json::Obj(p)) = contained_json(base, ".claude-plugin/plugin.json") { out.push((base.into(), p)) }
    out
}
fn skill_paths(p: &Obj) -> Vec<String> { p.get("skills").and_then(Json::as_arr).map(|a| a.iter().filter_map(Json::as_str).map(String::from).collect()).unwrap_or_default() }

/// `getPluginSkillPaths`.
fn plugin_skill_dirs(base: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (dir, p) in plugins(base) {
        for s in skill_paths(&p).iter().filter(|s| relative_ok(s)) {
            let d = join!(dir, s);
            if contained(base, &d) { out.push(d) }
        }
        out.push(join!(dir, "skills"));
    }
    out
}
/// `getPluginGroupings`: a skill folder to its plugin's name.
fn plugin_groups(base: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (dir, p) in plugins(base) {
        let Some(name) = p.str("name").filter(|n| !n.is_empty()) else { continue };
        let paths = skill_paths(&p);
        if paths.is_empty() { continue }
        let clean = sanitize_metadata(name);
        if clean.is_empty() { continue }
        for s in paths.iter().filter(|s| relative_ok(s)) {
            let d = join!(dir, s);
            if contained(base, &d) { out.push((resolve(&[&d]), clean.clone())) }
        }
    }
    out
}
/// `getSkillsShSearchDirs`.
fn skills_sh_dirs(base: &str) -> Vec<String> { contained_json(base, "skills.sh.json").map(|c| skills_sh_paths(&c)).unwrap_or_default().iter().map(|d| join!(base, d)).collect() }
/// `parseSkillsShPaths`.
pub fn skills_sh_paths(cfg: &Json) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in cfg.get("paths").and_then(Json::as_arr).unwrap_or(&[]) {
        let Some(e) = e.as_str().filter(|e| e.starts_with("./") && !e.contains('\\')) else { continue };
        let n = posix_normalize(e);
        let n = n.trim_end_matches('/');
        if n.is_empty() || n == "." || n == ".." || n.starts_with("../") || n.starts_with('/') { continue }
        if !out.iter().any(|x| x == n) { out.push(n.into()) }
    }
    out
}
fn posix_normalize(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg { "" | "." => {} ".." => { if parts.last().is_some_and(|l| *l != "..") { parts.pop(); } else { parts.push("..") } } s => parts.push(s) }
    }
    let s = parts.join("/");
    if p.ends_with('/') && !s.is_empty() { format!("{s}/") } else if s.is_empty() { ".".into() } else { s }
}

/// The names in the source repo's own skills-lock.json, normalised.
fn source_locked_names(base: &str) -> Vec<String> {
    let Some(lock) = contained_json(base, "skills-lock.json") else { return vec![] };
    if !matches!(lock.get("version").and_then(Json::as_num), Some(v) if v == 1.0 || v == 2.0) { return vec![] }
    lock.get("skills").and_then(Json::as_obj).map(|s| s.keys().map(|k| normalize_name(k)).collect()).unwrap_or_default()
}

/// `normalizeSkillName`.
pub fn normalize_name(n: &str) -> String {
    let lower = n.to_lowercase();
    let mut out = String::new();
    let mut run = false;
    for ch in lower.chars() {
        if ch.is_whitespace() || ch == '_' { if !run { out.push('-') } run = true } else { out.push(ch); run = false }
    }
    out
}

const STANDARD_DIRS: [&str; 4] = ["skills", "skills/.curated", "skills/.experimental", "skills/.system"];
pub const CONTAINER_SKIP: [&str; 3] = ["node_modules", ".git", "__pycache__"];
const SKIP: [&str; 5] = ["node_modules", ".git", "__pycache__", "dist", "build"];

struct Candidate { md: String, real: Option<String> }

pub struct Options { pub full_depth: bool, pub include_internal: bool }

/// `discoverSkills(top, subpath)`: only what is under `subpath`, when there is one.
pub fn discover(top: &str, subpath: Option<&str>, opts: &Options) -> R<Vec<Skill>> {
    if let Some(p) = subpath && !contained(top, &join!(top, p)) { return Err(crate::coded!(SKILLS_SUBPATH_OUTSIDE_REPO, "Invalid subpath: \"{p}\" resolves outside the repository directory. Subpath must not contain \"..\" segments that escape the base path.")) }
    let at = subpath.map_or_else(|| top.to_string(), |p| join!(top, p));
    let base = at.as_str();
    let real_base = real(top);
    let within = |t: &str| real_base.as_deref().is_some_and(|b| t == b || t.starts_with(&format!("{b}{}", std::path::MAIN_SEPARATOR)));
    let locked = source_locked_names(top);
    let groups = plugin_groups(base);
    let project_dirs = agents::project_dirs();
    let enhance = |mut s: Skill| { let key = resolve(&[&s.path]); s.plugin_name = groups.iter().find(|(d, _)| *d == key).map(|(_, n)| n.clone()); s };
    let installed_here = |s: &Skill| {
        if locked.is_empty() { return false }
        let rel = relative(top, &s.path).replace('\\', "/");
        let rel = rel.split('/').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("/");
        if !project_dirs.iter().any(|d| rel == *d || rel.starts_with(&format!("{d}/"))) { return false }
        locked.contains(&normalize_name(&s.name)) || locked.contains(&normalize_name(&basename(&s.path)))
    };
    let mut skills: Vec<Skill> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut parsed: Vec<String> = Vec::new();

    if let Some(md) = find_skill_md(base) {
        let p = resolve(&[&md]);
        if let Some(r) = real(&p).filter(|r| within(r)) {
            parsed.push(r);
            if let Some(s) = parse_skill_md(&p, opts.include_internal) && !installed_here(&s) {
                names.push(s.name.clone());
                skills.push(enhance(s));
                if !opts.full_depth { return Ok(skills) }
            }
        }
    }

    // `resolveRealCase`: a relative path matched segment by segment, exact first, then ignoring case.
    let real_case = |rel: &str| -> Option<String> {
        let mut cur = base.to_string();
        for seg in rel.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".") {
            let list = entries(&cur)?;
            let dirs: Vec<&Entry> = list.iter().filter(|e| e.is_dir || e.is_link).collect();
            let lower = seg.to_lowercase();
            let m = dirs.iter().find(|e| e.name == seg).or_else(|| dirs.iter().find(|e| e.name.to_lowercase() == lower))?;
            let next = join!(cur, m.name);
            if m.is_link && !real(&next).is_some_and(|r| within(&r)) { return None }
            cur = next;
        }
        Some(cur)
    };
    let sh = skills_sh_dirs(base);
    let plugin_dirs = plugin_skill_dirs(base);
    let mut raw: Vec<String> = vec![base.to_string()];
    raw.extend(STANDARD_DIRS.iter().chain(project_dirs.iter()).filter_map(|d| real_case(d)));
    raw.extend(sh);
    let base_is_container = basename(&resolve(&[base])) == "skills" && !Path::new(&join!(base, "skills")).is_dir();
    let deep: Vec<String> = raw.iter().skip(if base_is_container { 0 } else { 1 }).cloned().collect();
    let mut dirs: Vec<String> = Vec::new();
    for d in raw.iter().chain(plugin_dirs.iter()) { if !dirs.contains(d) { dirs.push(d.clone()) } }

    let candidate = |md: String| { let md = resolve(&[&md]); let r = real(&md); Candidate { md, real: r } };
    fn collect(dir: &str, max: usize, depth: usize, list: Option<Vec<Entry>>, out: &mut Vec<String>) {
        let Some(list) = list.or_else(|| entries(dir)) else { return };
        for e in list.iter().filter(|e| e.is_dir) {
            let child = join!(dir, e.name);
            if let Some(md) = find_skill_md(&child) { out.push(md) } else if depth < max && !CONTAINER_SKIP.contains(&e.name.as_str()) { collect(&child, max, depth + 1, None, out) }
        }
    }
    let mut cands: Vec<Candidate> = Vec::new();
    for d in &dirs {
        let Some(list) = entries(d) else { continue };
        if plugin_dirs.contains(d) && !deep.contains(d) && let Some(md) = skill_md_in(d, &list) { cands.push(candidate(md)); continue }
        let mut found = Vec::new();
        collect(d, if deep.contains(d) { 3 } else { 1 }, 1, Some(list), &mut found);
        cands.extend(found.into_iter().map(candidate));
    }
    let mut register = |cands: Vec<Candidate>, skills: &mut Vec<Skill>| {
        let mut todo = Vec::new();
        for c in cands {
            let Some(r) = c.real.filter(|r| within(r)) else { continue };
            if parsed.contains(&r) { continue }
            parsed.push(r);
            todo.push(c.md);
        }
        for s in todo.iter().filter_map(|md| parse_skill_md(md, opts.include_internal)) {
            if names.contains(&s.name) || installed_here(&s) { continue }
            names.push(s.name.clone());
            skills.push(enhance(s));
        }
    };
    register(cands, &mut skills);
    if skills.is_empty() || opts.full_depth {
        // `findSkillDirs`: the folder itself, then every subfolder to depth 5.
        fn walk(dir: &str, depth: usize, out: &mut Vec<String>) {
            if depth > 5 { return }
            let list = entries(dir).unwrap_or_default();
            if let Some(md) = skill_md_in(dir, &list) { out.push(md) }
            for e in list.iter().filter(|e| e.is_dir && !SKIP.contains(&e.name.as_str())) { walk(&join!(dir, e.name), depth + 1, out) }
        }
        let mut all = Vec::new();
        walk(base, 0, &mut all);
        register(all.into_iter().map(candidate).collect(), &mut skills);
    }
    Ok(skills)
}

/// `filterSkills`: case-insensitive name matches, else normalised ones; in discovery order.
pub fn select<'a>(skills: &'a [Skill], wanted: &[String]) -> Vec<&'a Skill> {
    let mut hit = vec![false; skills.len()];
    for w in wanted {
        let lw = w.to_lowercase();
        let exact: Vec<usize> = (0..skills.len()).filter(|&i| skills[i].name.to_lowercase() == lw).collect();
        let picks = if exact.is_empty() { let nw = normalize_name(w); (0..skills.len()).filter(|&i| normalize_name(&skills[i].name) == nw).collect() } else { exact };
        for i in picks { hit[i] = true }
    }
    skills.iter().zip(hit).filter(|(_, h)| *h).map(|(s, _)| s).collect()
}
pub fn matches_any(skills: &[Skill], name: &str) -> bool { !select(skills, &[name.to_string()]).is_empty() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_loses_escapes_and_line_breaks() {
        assert_eq!(sanitize_metadata("  a\x1b[31mred\x1b[0m\r\n\nb "), "ared b");
        assert_eq!(sanitize_metadata("x\x1b]0;title\x07y"), "xy");
    }
    #[test]
    fn names_normalise_like_the_tool() {
        assert_eq!(normalize_name("My Skill_name"), "my-skill-name");
        assert_eq!(posix_normalize("./a/../b/"), "b/");
    }
}
