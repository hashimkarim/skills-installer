//! The skills CLI's two lock files and its hashes, as skills@1.11.0 writes
//! them: keys sorted at every level, two-space JSON with a final newline,
//! written to a temporary file and renamed.

use std::fs;

use sha2::{Digest, Sha256};

use crate::fs::R;
use crate::json::{Json, Obj};
use crate::run::Env;
use crate::{bail, join, obj};

use crate::place::allowed_link;

/// `getSkillLockPath`.
pub fn global_path(home: &str, env: &Env) -> String {
    env.some("XDG_STATE_HOME").map_or_else(|| join!(home, ".agents", ".skill-lock.json"), |x| join!(x, "skills", ".skill-lock.json"))
}
pub fn project_path(cwd: &str) -> String { join!(cwd, "skills-lock.json") }

fn sorted(v: &Json) -> Json {
    match v {
        Json::Obj(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| crate::js::order(a, b));
            Json::Obj(keys.into_iter().map(|k| (k.clone(), sorted(o.get(k).expect("listed key")))).collect())
        }
        Json::Arr(a) => Json::Arr(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}
/// `writeLockFile`: sorted, and atomic.
fn write(path: &str, lock: &Json) -> R<()> {
    let target = fs::canonicalize(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned());
    let mut suffix = [0u8; 6];
    let _ = getrandom::fill(&mut suffix);
    let tmp = format!("{target}.{}.{}.tmp", std::process::id(), suffix.iter().map(|b| format!("{b:02x}")).collect::<String>());
    crate::fs::write(&tmp, &format!("{}\n", sorted(lock).pretty()))?;
    if let Err(e) = fs::rename(&tmp, &target) { let _ = fs::remove_file(&tmp); bail!("could not write {path}: {e}") }
    Ok(())
}
/// `readLockFile`: missing gives `empty`; anything without a numeric version and a skills object is refused.
fn read(path: &str, empty: Json, kind: &str) -> R<Json> {
    let text = match fs::read(path) { Ok(b) => crate::fs::text_of(b), Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty), Err(e) => bail!("could not read {path}: {e}") };
    let Some(j) = crate::json::parse(&text) else { bail!("Invalid {kind} lock file at {path}: not valid JSON") };
    if !j.get("version").is_some_and(|v| v.as_num().is_some()) || !j.get("skills").is_some_and(|s| s.as_obj().is_some()) {
        bail!("Invalid {kind} lock file at {path}: expected an object with \"version\" and \"skills\"")
    }
    Ok(j)
}

/// `readSkillLock`, migrating versions before 3 as the tool does.
pub fn read_global(home: &str, env: &Env) -> R<Json> {
    let mut lock = read(&global_path(home, env), Json::Obj(obj! { "version" => 3, "skills" => Obj::new(), "dismissed" => Obj::new() }), "global")?;
    if lock.get("version").and_then(Json::as_num).is_some_and(|v| v >= 3.0) { return Ok(lock) }
    let o = lock.as_obj_mut().expect("checked");
    if let Some(Json::Obj(skills)) = o.get_mut("skills") {
        let names: Vec<String> = skills.keys().cloned().collect();
        for n in names {
            if let Some(Json::Obj(e)) = skills.get_mut(&n) {
                if !matches!(e.get("skillFolderHash"), Some(Json::Str(_))) { e.set("skillFolderHash", "") }
                e.remove("contentHash");
            }
        }
    }
    o.set("version", 3);
    Ok(lock)
}

/// `addSkillsToLock`: each entry gets `installedAt` (kept from before) and `updatedAt`.
pub fn add_global(home: &str, env: &Env, entries: Vec<(String, Obj)>) -> R<()> {
    if entries.is_empty() { return Ok(()) }
    let path = global_path(home, env);
    crate::fs::mkdirs_for(&path)?;
    let mut lock = read_global(home, env)?;
    let now = crate::js::iso(crate::js::now_ms());
    let skills = lock.as_obj_mut().and_then(|o| o.get_mut("skills")).and_then(Json::as_obj_mut).expect("checked");
    for (name, entry) in entries {
        let installed = skills.get(&name).and_then(|e| e.get("installedAt")).cloned().unwrap_or_else(|| now.clone().into());
        skills.set(name, entry.with("installedAt", installed).with("updatedAt", now.as_str()));
    }
    write(&path, &lock)
}

/// `addSkillsToLocalLock`: entries replace same-name ones; only version and skills are written.
pub fn add_project(cwd: &str, entries: Vec<(String, Obj)>) -> R<()> {
    if entries.is_empty() { return Ok(()) }
    let path = project_path(cwd);
    let lock = read(&path, Json::Obj(obj! { "version" => 2, "skills" => Obj::new() }), "local")?;
    let version = lock.get("version").and_then(Json::as_num).unwrap_or(2.0);
    if version != 2.0 { bail!("{path} has lock version {version}; the built-in installer writes version 2 only. Run `npx skills` once to migrate it.") }
    let mut skills = lock.get("skills").and_then(Json::as_obj).cloned().unwrap_or_default();
    for (name, entry) in entries { skills.set(name, entry) }
    write(&path, &Json::Obj(obj! { "version" => 2, "skills" => skills }))
}

/// One file of a skill folder for hashing: its path from the folder and its bytes.
pub struct File { pub path: String, pub content: Vec<u8> }

/// `collectSkillFolderFiles`: what would be copied, links followed inside the repo.
pub fn files(dir: &str, root: &str) -> Vec<File> {
    fn walk(dir: &str, real_dir: &str, prefix: &str, root: &str, ancestors: &mut Vec<String>, out: &mut Vec<File>) {
        if ancestors.iter().any(|a| a == real_dir) { return }
        ancestors.push(real_dir.into());
        for e in crate::discover::entries(dir).unwrap_or_default() {
            let excluded = e.name == "metadata.json" || (e.is_dir && matches!(e.name.as_str(), ".git" | "__pycache__" | "__pypackages__"));
            if excluded { continue }
            let full = join!(dir, e.name);
            let rel = format!("{prefix}{}", e.name);
            let (mut is_dir, mut child_real) = (e.is_dir, join!(real_dir, e.name));
            if e.is_link {
                let Some(t) = fs::canonicalize(&full).ok().map(|p| p.to_string_lossy().into_owned()) else { continue };
                if !allowed_link(root, &t) { continue }
                is_dir = fs::metadata(&t).is_ok_and(|m| m.is_dir());
                if is_dir && matches!(e.name.as_str(), ".git" | "__pycache__" | "__pypackages__") { continue }
                child_real = t;
            } else if !is_dir && !e.is_file { continue }
            if is_dir { walk(&full, &child_real, &format!("{rel}/"), root, ancestors, out) } else if let Ok(content) = fs::read(&full) { out.push(File { path: rel, content }) }
        }
        ancestors.pop();
    }
    let real_dir = fs::canonicalize(dir).map_or_else(|_| dir.to_string(), |p| p.to_string_lossy().into_owned());
    let mut out = Vec::new();
    walk(dir, &real_dir, "", root, &mut Vec::new(), &mut out);
    out
}

/// `hashSkillFiles`: sha256 over path, NUL, length, NUL, bytes, paths sorted
/// by their UTF-8 bytes; text without a NUL has CRLF read as LF.
pub fn hash_files(mut files: Vec<File>) -> String {
    for f in &mut files {
        f.path = f.path.replace('\\', "/");
        if !f.content.contains(&0) && f.content.windows(2).any(|w| w == b"\r\n") {
            let mut out = Vec::with_capacity(f.content.len());
            let mut i = 0;
            while i < f.content.len() { if f.content[i] == b'\r' && f.content.get(i + 1) == Some(&b'\n') { i += 1; continue } out.push(f.content[i]); i += 1 }
            f.content = out;
        }
    }
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut h = Sha256::new();
    for f in &files {
        h.update(f.path.as_bytes());
        h.update(b"\0");
        h.update(f.content.len().to_string().as_bytes());
        h.update(b"\0");
        h.update(&f.content);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// `getSkillFolderHashFromTree`: the git tree SHA of the skill's folder, from GitHub's tree answer.
pub fn tree_hash(tree: &Json, skill_path: &str) -> Option<String> {
    let p = skill_path.replace('\\', "/");
    let is_md = |name: &str| name.to_lowercase() == "skill.md";
    let folder = match p.rsplit_once('/') {
        Some((dir, name)) if is_md(name) => dir.trim_end_matches('/').to_string(),
        None if is_md(&p) => String::new(),
        _ => p.trim_end_matches('/').to_string(),
    };
    if folder.is_empty() { return tree.get("sha").and_then(Json::as_str).map(String::from) }
    let entries = tree.get("tree").and_then(Json::as_arr).unwrap_or(&[]);
    let trees = || entries.iter().filter(|e| e.get("type").and_then(Json::as_str) == Some("tree"));
    let path_of = |e: &Json| e.get("path").and_then(Json::as_str).unwrap_or("").to_string();
    if let Some(e) = trees().find(|e| path_of(e) == folder) { return e.get("sha").and_then(Json::as_str).map(String::from) }
    let fl = folder.to_lowercase();
    let m: Vec<&Json> = trees().filter(|e| path_of(e).to_lowercase() == fl).collect();
    if m.len() == 1 { m[0].get("sha").and_then(Json::as_str).map(String::from) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_hash_is_the_tools() {
        // sha256("SKILL.md\0" "3\0" "a\nb") with CRLF read as LF.
        let h = hash_files(vec![File { path: "SKILL.md".into(), content: b"a\r\nb".to_vec() }]);
        let mut want = Sha256::new();
        want.update(b"SKILL.md\x003\x00a\nb");
        assert_eq!(h, want.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>());
    }
    #[test]
    fn the_tree_hash_is_the_folders_entry() {
        let t = crate::json::parse(r#"{"sha":"root","tree":[{"path":"skills/A","type":"tree","sha":"a1"},{"path":"skills/a/SKILL.md","type":"blob","sha":"b"}]}"#).unwrap();
        assert_eq!(tree_hash(&t, "skills/A/SKILL.md").as_deref(), Some("a1"));
        assert_eq!(tree_hash(&t, "skills/a/SKILL.md").as_deref(), Some("a1"));
        assert_eq!(tree_hash(&t, "SKILL.md").as_deref(), Some("root"));
        assert_eq!(tree_hash(&t, "other/SKILL.md"), None);
    }
}
