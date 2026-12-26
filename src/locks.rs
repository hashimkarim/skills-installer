//! The skills CLI's two lock files and its hashes, as skills@1.12.2 writes
//! them: keys sorted at every level, two-space JSON with a final newline,
//! written to a temporary file and renamed, one process at a time.

use crate::disk as fs;
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use crate::cx::Cx;
use crate::fs::{read_text, real, Error, R};
use crate::json::{Json, Obj};
use crate::path::{is_absolute, relative, resolve, SEP};
use crate::place::{allowed_link, folder_name};
use crate::{coded, join, obj};

/// `getSkillLockPath`.
pub fn global_path(cx: &Cx) -> String { cx.env.some("XDG_STATE_HOME").map_or_else(|| join!(cx.home, ".agents", ".skill-lock.json"), |x| join!(x, "skills", ".skill-lock.json")) }
pub fn project_path(cwd: &str) -> String { join!(cwd, "skills-lock.json") }

#[derive(Clone, Copy, PartialEq)]
pub enum Which { Global, Local, Config }
impl Which {
    fn invalid(self, path: &str, why: &str) -> Error {
        let m = format!("Invalid {path}: {why}. Fix or delete the file, then retry.");
        Error::new(if self == Which::Global { "SKILLS_INVALID_GLOBAL_LOCK" } else { "SKILLS_INVALID_LOCAL_LOCK" }, m)
    }
    fn busy(self, path: &str) -> Error {
        let (code, what) = match self { Which::Global => ("SKILLS_GLOBAL_LOCK_BUSY", "the global skill lock"), Which::Local => ("SKILLS_LOCAL_LOCK_BUSY", "skills-lock.json"), Which::Config => ("SKILLS_CONFIG_LOCK_BUSY", "the config file") };
        Error::new(code, format!("Timed out waiting for {path}: another skills process is updating {what}. If none is running, delete the file, then retry."))
    }
}

fn random(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|b| format!("{b:02x}")).collect()
}

const STALE: Duration = Duration::from_secs(5);
/// A mutex that is there already, rather than one that can't be made.
fn taken(e: &std::io::Error) -> bool { e.kind() == std::io::ErrorKind::AlreadyExists || (cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied) }
fn make(path: &str) -> std::io::Result<fs::File> { fs::OpenOptions::new().write(true).create_new(true).open(fs::exact(path)) }
fn old(m: &fs::Metadata) -> bool { m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|d| d > STALE) }
#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool { use std::os::unix::fs::MetadataExt; a.ino() == b.ino() && a.modified().ok() == b.modified().ok() }
#[cfg(not(unix))]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool { a.modified().ok() == b.modified().ok() && a.created().ok() == b.created().ok() }

#[derive(PartialEq)]
enum Guard { Acquired, Busy, Unavailable }
/// `withRecoverLock`: `<mutex>.recover` held while `f` removes the mutex, so nobody removes one that was just made.
fn guarded(recover: &str, wait: bool, f: impl FnOnce()) -> Guard {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        match make(recover) { Ok(_) => break, Err(e) if !taken(&e) => return Guard::Unavailable, Err(_) => {} }
        let there = fs::symlink_metadata(recover).ok();
        if there.as_ref().is_some_and(|m| !m.is_file()) { return Guard::Unavailable }
        if Instant::now() >= end { return Guard::Busy }
        if there.as_ref().is_some_and(old) && fs::remove_file(recover).is_ok() { continue }
        if !wait { return Guard::Busy }
        std::thread::sleep(Duration::from_millis(10));
    }
    f();
    let _ = fs::remove_file(recover);
    Guard::Acquired
}

/// Removes the mutex when the work is done, whichever way it ends, if it is still ours.
struct Held { mutex: String, recover: String, token: String }
impl Drop for Held {
    fn drop(&mut self) {
        let release = || if fs::read_to_string(&self.mutex).is_ok_and(|t| t == self.token) { let _ = fs::remove_file(&self.mutex); };
        if guarded(&self.recover, true, release) == Guard::Unavailable { release() }
    }
}
/// `withFileLock`: `<path>.lock` held while `f` runs. One left behind for five seconds is taken over.
pub fn alone<T>(path: &str, which: Which, f: impl FnOnce() -> R<T>) -> R<T> {
    let mutex = format!("{}.lock", resolve(&[path]));
    let held = Held { recover: format!("{mutex}.recover"), token: format!("{}:{}", std::process::id(), random(6)), mutex };
    let end = Instant::now() + Duration::from_secs(10);
    let failed = |e: &std::io::Error, held: Held| { let e = crate::fs::said(e, "open", &held.mutex); std::mem::forget(held); e };
    loop {
        match make(&held.mutex) {
            Ok(mut file) => {
                if let Err(e) = std::io::Write::write_all(&mut file, held.token.as_bytes()) { let _ = fs::remove_file(&held.mutex); return Err(failed(&e, held)) }
                break;
            }
            Err(e) if taken(&e) => {}
            Err(e) => return Err(failed(&e, held)),
        }
        let there = fs::symlink_metadata(&held.mutex).ok();
        if there.as_ref().is_some_and(|m| !m.is_file()) || Instant::now() >= end { let e = which.busy(&held.mutex); std::mem::forget(held); return Err(e) }
        if let Some(stale) = there.filter(old) {
            let mut removed = false;
            guarded(&held.recover, false, || if fs::symlink_metadata(&held.mutex).is_ok_and(|now| now.is_file() && old(&now) && same_file(&now, &stale)) { removed = fs::remove_file(&held.mutex).is_ok() });
            if removed { continue }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let r = f();
    drop(held);
    r
}

pub fn sorted(v: &Json) -> Json {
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
fn write(path: &str, lock: &Json) -> R<()> { crate::fs::write_atomic(path, &format!("{}\n", sorted(lock).pretty()), None) }

/// `readLockFile`: missing gives `empty`; anything without a numeric version and a map of skills is refused.
fn read(path: &str, empty: Obj, which: Which) -> R<Json> {
    let text = match read_text(path) { Ok(t) => t, Err(e) if e.is("ENOENT") => return Ok(empty.into()), Err(e) => return Err(e) };
    let j = crate::json::read(&text).map_err(|e| which.invalid(path, &e))?;
    let all = j.get("skills").and_then(Json::as_obj).filter(|_| j.get("version").is_some_and(|v| v.as_num().is_some()));
    let Some(all) = all else { return Err(which.invalid(path, "expected an object with \"version\" and \"skills\"")) };
    if let Some((name, _)) = all.iter().find(|(_, e)| e.as_obj().is_none()) { return Err(which.invalid(path, &format!("skill entry \"{}\" is not an object", crate::discover::sanitize_metadata(name)))) }
    Ok(j)
}
/// A lock's entries.
pub fn skills(lock: &Json) -> &Obj { static NONE: std::sync::LazyLock<Obj> = std::sync::LazyLock::new(Obj::new); lock.get("skills").and_then(Json::as_obj).unwrap_or(&NONE) }
fn skills_mut(lock: &mut Json) -> &mut Obj { lock.as_obj_mut().and_then(|o| o.get_mut("skills")).and_then(Json::as_obj_mut).expect("checked by read") }
fn version(lock: &Json) -> f64 { lock.get("version").and_then(Json::as_num).unwrap_or(0.0) }

/// `readSkillLock`, migrating versions before 3 as the tool does.
pub fn read_global(cx: &Cx) -> R<Json> {
    let mut lock = read(&global_path(cx), obj! { "version" => 3, "skills" => Obj::new(), "dismissed" => Obj::new() }, Which::Global)?;
    if version(&lock) >= 3.0 { return Ok(lock) }
    let all = skills_mut(&mut lock);
    for n in all.keys().cloned().collect::<Vec<_>>() {
        if let Some(Json::Obj(e)) = all.get_mut(&n) {
            if e.str("skillFolderHash").is_none() { e.set("skillFolderHash", "") }
            e.remove("contentHash");
        }
    }
    if let Some(o) = lock.as_obj_mut() { o.set("version", 3) }
    Ok(lock)
}
/// `updateSkillLock`.
fn update_global<T>(cx: &Cx, change: impl FnOnce(&mut Json) -> T) -> R<T> {
    let path = global_path(cx);
    crate::fs::mkdirs_for(&path)?;
    alone(&path, Which::Global, || { let mut lock = read_global(cx)?; let r = change(&mut lock); write(&path, &lock)?; Ok(r) })
}
/// `addSkillsToLock`: each entry gets `installedAt` (kept from before) and `updatedAt`.
pub fn add_global(cx: &Cx, entries: Vec<(String, Obj)>) -> R<()> {
    if entries.is_empty() { return Ok(()) }
    update_global(cx, |lock| {
        let now = crate::js::iso(crate::js::now_ms());
        let all = skills_mut(lock);
        for (name, entry) in entries {
            let installed = all.get(&name).and_then(|e| e.get("installedAt")).filter(|v| **v != Json::Null).cloned().unwrap_or_else(|| now.clone().into());
            all.set(name, entry.with("installedAt", installed).with("updatedAt", now.as_str()));
        }
    })
}
/// `removeSkillFromLock`.
pub fn remove_global(cx: &Cx, name: &str) -> R<bool> { update_global(cx, |lock| skills_mut(lock).remove(name).is_some()) }

/// `updatePreferences`: a broken lock is a warning here.
fn prefer(cx: &Cx, change: impl FnOnce(&mut Obj)) -> R<()> {
    match update_global(cx, |lock| if let Some(o) = lock.as_obj_mut() { change(o) }) { Err(e) if e.is("SKILLS_INVALID_GLOBAL_LOCK") => { crate::ui::warn(&e); Ok(()) } r => r }
}
/// `getLastSelectedAgents`.
pub fn last_agents(cx: &Cx) -> R<Option<Vec<String>>> { Ok(read_global(cx)?.get("lastSelectedAgents").and_then(Json::as_arr).map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect())) }
pub fn save_agents(cx: &Cx, agents: &[String]) -> R<()> { prefer(cx, |o| o.set("lastSelectedAgents", agents)) }
/// `getLastSelectedScope`: whether it was the global one.
pub fn last_scope(cx: &Cx) -> R<Option<bool>> { Ok(match read_global(cx)?.get("lastSelectedScope").and_then(Json::as_str) { Some("global") => Some(true), Some("project") => Some(false), _ => None }) }
pub fn save_scope(cx: &Cx, global: bool) -> R<()> { prefer(cx, |o| o.set("lastSelectedScope", if global { "global" } else { "project" })) }
pub fn dismissed(cx: &Cx, prompt: &str) -> R<bool> { Ok(read_global(cx)?.get("dismissed").and_then(|d| d.get(prompt)) == Some(&Json::Bool(true))) }
pub fn dismiss(cx: &Cx, prompt: &str) -> R<()> { prefer(cx, |o| { let d = o.get("dismissed").and_then(Json::as_obj).cloned().unwrap_or_default().with(prompt, true); o.set("dismissed", d) }) }

/// `getInstalledSkillDir`.
pub fn installed_dir(name: &str, cwd: &str) -> String { join!(cwd, ".agents", "skills", folder_name(name)) }
fn raw_local(path: &str) -> R<Json> { read(path, obj! { "version" => 2, "skills" => Obj::new() }, Which::Local) }
/// `readLocalLock`: local folders as full paths, and version 1's hashes brought up to date where the files still match them.
pub fn read_local(cwd: &str) -> R<Json> {
    let path = project_path(cwd);
    let mut lock = raw_local(&path)?;
    let v = version(&lock);
    if v != 2.0 && v != 1.0 { return Err(Which::Local.invalid(&path, &format!("unsupported lock version {} (expected 2)", crate::json::number(v)))) }
    let all = skills_mut(&mut lock);
    for n in all.keys().cloned().collect::<Vec<_>>() {
        let Some(Json::Obj(e)) = all.get_mut(&n) else { continue };
        if e.str("sourceType") == Some("local") && let Some(s) = e.str("source").filter(|s| !is_absolute(s)) { let s = resolve(&[cwd, s]); e.set("source", s) }
        if v != 1.0 { continue }
        let dir = installed_dir(&n, cwd);
        let same = e.str("computedHash").is_some_and(|h| !h.is_empty() && has_skill_md(&dir) && legacy_hash(&dir).as_deref() == Some(h));
        e.set("computedHash", if same { folder_hash(&dir, None).unwrap_or_default() } else { String::new() });
    }
    if let Some(o) = lock.as_obj_mut() { o.set("version", 2) }
    Ok(lock)
}
/// The same, version 1 written back as version 2 (`persistMigration`).
pub fn read_local_and_migrate(cwd: &str) -> R<Json> {
    let path = project_path(cwd);
    if version(&raw_local(&path)?) != 1.0 { return read_local(cwd) }
    alone(&path, Which::Local, || {
        let old = version(&raw_local(&path)?) == 1.0;
        let lock = read_local(cwd)?;
        if old { write_local(&lock, cwd, &path)? }
        Ok(lock)
    })
}
/// `hasSkillMdEntry`.
fn has_skill_md(dir: &str) -> bool { fs::metadata(join!(dir, "SKILL.md")).is_ok() || crate::discover::entries(dir).unwrap_or_default().iter().find(|e| e.name.to_lowercase() == "skill.md").is_some_and(|e| fs::metadata(join!(dir, e.name)).is_ok()) }
/// `computeLegacySkillFolderHash`: version 1's.
fn legacy_hash(dir: &str) -> Option<String> {
    fn walk(top: &str, dir: &str, out: &mut Vec<(String, Vec<u8>)>) -> Option<()> {
        for e in crate::discover::entries(dir)? {
            let full = join!(dir, e.name);
            if e.is_dir { if !matches!(e.name.as_str(), ".git" | "node_modules") { walk(top, &full, out)? } } else if e.is_file { out.push((relative(top, &full).replace('\\', "/"), fs::read(&full).ok()?)) }
        }
        Some(())
    }
    let mut all = Vec::new();
    walk(dir, dir, &mut all)?;
    all.sort_by(|a, b| crate::js::locale_order(&a.0, &b.0));
    let mut h = Sha256::new();
    for (path, bytes) in all { h.update(path); h.update(bytes) }
    Some(hex(h))
}
fn hex(h: Sha256) -> String { h.finalize().iter().map(|b| format!("{b:02x}")).collect() }

/// `getLockedSkillState`: what is on disk, next to what the lock says.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State { Missing, Modified, Tracked }
pub fn state(entry: &Json, dir: &str) -> State {
    if !has_skill_md(dir) { return State::Missing }
    let Some(want) = entry.get("computedHash").and_then(Json::as_str).filter(|h| !h.is_empty()) else { return State::Modified };
    if folder_hash(dir, None).is_ok_and(|h| h == want) { State::Tracked } else { State::Modified }
}
/// `getPortableLocalSource`: a folder's path from the lock file, with `/`.
fn portable(source: &str, dir: &str) -> String {
    let full = resolve(&[dir, source]);
    let rel = relative(dir, &full);
    if is_absolute(&rel) { return full.replace(SEP, "/") }
    let rel = rel.replace(SEP, "/");
    if rel.is_empty() { ".".into() } else if rel == ".." || rel.starts_with("../") { rel } else { format!("./{rel}") }
}
/// `normalizeLockEntry`.
fn as_written(e: &Json, cwd: &str) -> Json { match e.as_obj() { Some(o) if o.str("sourceType") == Some("local") => o.clone().with("source", portable(o.str("source").unwrap_or(""), cwd)).into(), _ => e.clone() } }
fn write_local(lock: &Json, cwd: &str, path: &str) -> R<()> {
    let all: Obj = skills(lock).iter().map(|(k, e)| (k.clone(), as_written(e, cwd))).collect();
    write(path, &Json::Obj(obj! { "version" => 2, "skills" => all }))
}
/// `addSkillsToLocalLock`: entries replace same-name ones. Whether that changed the file: it isn't written otherwise.
pub fn add_local(cwd: &str, entries: Vec<(String, Obj)>) -> R<bool> {
    if entries.is_empty() { return Ok(false) }
    let path = project_path(cwd);
    let entries: Obj = entries.into_iter().map(|(n, e)| (n, e.into())).collect();
    alone(&path, Which::Local, || {
        let mut lock = read_local(cwd)?;
        let all = skills_mut(&mut lock);
        let same = |a: &Json, b: &Json| sorted(&as_written(a, cwd)) == sorted(&as_written(b, cwd));
        let new: Vec<_> = entries.iter().filter(|(n, e)| !all.get(n).is_some_and(|old| same(old, e))).collect();
        if new.is_empty() { return Ok(false) }
        for (n, e) in new { all.set(n.clone(), e.clone()) }
        write_local(&lock, cwd, &path)?;
        Ok(true)
    })
}
/// `removeSkillFromLocalLock`.
pub fn remove_local(cwd: &str, name: &str) -> R<bool> {
    let path = project_path(cwd);
    alone(&path, Which::Local, || { let mut lock = read_local(cwd)?; if skills_mut(&mut lock).remove(name).is_none() { return Ok(false) } write_local(&lock, cwd, &path)?; Ok(true) })
}
/// `readLocalLockForPinning`: the file as it is, version 2 only.
pub fn read_local_to_pin(cwd: &str) -> R<Json> {
    let path = project_path(cwd);
    let lock = raw_local(&path)?;
    if version(&lock) != 2.0 { return Err(Which::Local.invalid(&path, &format!("expected version 2 to record commits, found version {}", crate::json::number(version(&lock))))) }
    Ok(lock)
}
/// `pinLocalSkillCommits`: commits recorded for the entries that are still as they were read. How many.
pub fn pin_local(cwd: &str, pins: &[(String, Json, String)]) -> R<usize> {
    if pins.is_empty() { return Ok(0) }
    let path = project_path(cwd);
    alone(&path, Which::Local, || {
        let mut lock = read_local_to_pin(cwd)?;
        let all = skills_mut(&mut lock);
        let mut n = 0;
        for (name, entry, commit) in pins {
            if let Some(Json::Obj(e)) = all.get_mut(name) && !e.get("commit").is_some_and(Json::truthy) && sorted(&Json::Obj(e.clone())) == sorted(entry) { e.set("commit", commit); n += 1 }
        }
        if n > 0 { write(&path, &lock)? }
        Ok(n)
    })
}
/// `lockChangeReason`: how an install would change what is locked.
pub fn change_reason(lock: &Json, name: &str, entry: &Obj) -> Option<String> {
    let text = |o: &Json, k: &str| o.get(k).and_then(Json::as_str).filter(|v| !v.is_empty()).map(String::from);
    let Some(old) = skills(lock).get(name) else { return Some(format!("{name} is not in skills-lock.json")) };
    let new = Json::Obj(entry.clone());
    let Some(hash) = text(old, "computedHash") else { return Some(format!("{name} has no content hash in skills-lock.json (migrated from version 1, and the installed skill was missing or did not match)")) };
    if Some(&hash) != text(&new, "computedHash").as_ref() { return Some(format!("{name} has changed since skills-lock.json was written")) }
    let (was, is) = (text(old, "version"), text(&new, "version"));
    let said = |v: &Option<String>| v.clone().unwrap_or_else(|| "unknown".into());
    (was != is).then(|| format!("{name} comes from version {}, skills-lock.json has {}", said(&is), said(&was)))
}
/// `frozenLockfileError`.
pub fn frozen_error(changes: &[String]) -> String { format!("Cannot install with --frozen-lockfile because skills-lock.json is not up to date:\n{}\nRun again with --no-frozen-lockfile to update it.", changes.iter().map(|c| format!("  {c}")).collect::<Vec<_>>().join("\n")) }

/// `computeSkillFolderHash`. `root`: the clone the folder is in.
pub fn folder_hash(dir: &str, root: Option<&str>) -> R<String> {
    let Some(own) = real(dir) else { return Err(coded!(ENOENT, "ENOENT: no such file or directory, realpath '{dir}'")) };
    Ok(hash_files(files(dir, root.unwrap_or(&own))))
}
/// `computeSkillFileHash`.
pub fn file_hash(dir: &str, md: &str) -> R<String> { Ok(hash_files(vec![File { path: md.into(), content: fs::read(join!(dir, md)).map_err(|e| crate::fs::said(&e, "open", &join!(dir, md)))? }])) }

/// One file of a skill folder for hashing: its path from the folder and its bytes.
pub struct File { pub path: String, pub content: Vec<u8> }

/// `collectSkillFolderFiles`: what would be copied, links followed inside the repo.
pub fn files(dir: &str, root: &str) -> Vec<File> {
    fn walk(dir: &str, real_dir: &str, prefix: &str, root: &str, ancestors: &mut Vec<String>, out: &mut Vec<File>) {
        if ancestors.iter().any(|a| a == real_dir) { return }
        ancestors.push(real_dir.into());
        for e in crate::discover::entries(dir).unwrap_or_default() {
            let skip = crate::place::excluded(&e.name, e.is_dir);
            if skip { continue }
            let full = join!(dir, e.name);
            let rel = format!("{prefix}{}", e.name);
            let (mut is_dir, mut child_real) = (e.is_dir, join!(real_dir, e.name));
            if e.is_link {
                let Some(t) = real(&full) else { continue };
                if !allowed_link(root, &t) { continue }
                is_dir = fs::metadata(&t).is_ok_and(|m| m.is_dir());
                if is_dir && crate::place::excluded(&e.name, true) { continue }
                child_real = t;
            } else if !is_dir && !e.is_file { continue }
            if is_dir { walk(&full, &child_real, &format!("{rel}/"), root, ancestors, out) } else if let Ok(content) = fs::read(&full) { out.push(File { path: rel, content }) }
        }
        ancestors.pop();
    }
    let real_dir = real(dir).unwrap_or_else(|| dir.to_string());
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
    hex(h)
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
