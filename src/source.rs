//! A source on disk: a git clone, or for a GitHub repo without git, its
//! tarball; and the GitHub API answers the skills CLI also asks for (the
//! repo's own name, a tree, the newest commit on a branch).

use crate::disk as fs;
use std::io::Read;
use std::sync::Mutex;

use crate::fetch::{self, Fetcher};
use crate::fs::R;
use crate::git::{self, Origin, Submodules};
use crate::json::Json;
use crate::parse::{Kind, Source};
use crate::run::Env;
use crate::{bail, join};

/// GitHub's list of what a repo holds, and the ref that answered.
#[derive(Clone, Debug)]
pub struct Tree { pub json: Json, pub branch: String }
impl Tree { pub fn sha(&self) -> &str { self.json.get("sha").and_then(Json::as_str).unwrap_or("") } }

/// `fetchRepoTree`: the tree at `git_ref`, else at `HEAD`, `main`, `master`.
pub fn tree(f: &Fetcher, host: &str, repo: &str, git_ref: Option<&str>) -> Option<Tree> {
    let refs: Vec<&str> = git_ref.filter(|r| !r.is_empty()).map_or_else(|| vec!["HEAD", "main", "master"], |r| vec![r]);
    let ends: Vec<String> = refs.iter().map(|r| fetch::tree_end(repo, r)).collect();
    f.api(host, repo, &ends, |j, i| whole_tree(j).map(|whole| whole.then(|| Tree { json: j.clone(), branch: refs[i].into() }))).ok().flatten()
}
/// `parseRepoTree`: whether GitHub gave all of the tree; None when it is no tree.
pub fn whole_tree(j: &Json) -> Option<bool> {
    if j.get("truncated").is_some_and(|t| *t != Json::Bool(false) && *t != Json::Null) { return Some(false) }
    (j.get("sha").and_then(Json::as_str).is_some() && j.get("tree").and_then(Json::as_arr).is_some()).then_some(true)
}

/// The newest commit on a branch, and its tree.
fn newest(f: &Fetcher, host: &str, repo: &str, branch: Option<&str>) -> Option<(String, Option<String>)> {
    f.api(host, repo, &[fetch::commits_end(repo, branch)], |j, _| {
        let latest = j.as_arr()?.first()?;
        let sha = latest.get("sha")?.as_str()?;
        let tree = latest.get("commit").and_then(|c| c.get("tree")).and_then(|t| t.get("sha")).and_then(Json::as_str).map(String::from);
        crate::pat::sha(sha).then(|| (sha.to_string(), tree))
    }).ok()
}
/// `fetchTreeCommit`: the newest commit on the branch the tree came from, if it is that tree's.
pub fn commit_of(f: &Fetcher, host: &str, repo: &str, tree: &Tree) -> Option<String> {
    newest(f, host, repo, (tree.branch != "HEAD").then_some(&tree.branch)).filter(|(sha, t)| sha == tree.sha() || t.as_deref() == Some(tree.sha())).map(|(sha, _)| sha.to_lowercase())
}

/// A source's files in a temp folder, and the commit they are at.
pub struct Checkout {
    /** Kept so that the folder is. */ _scratch: Scratch,
    pub root: String,
    pub commit: Option<String>,
    /// How git was run for it; None when it is a tarball.
    pub origin: Option<Origin>,
    /// Held while skills are looked for in it.
    pub modules: Mutex<Modules>,
}
/// Which of a clone's submodules were fetched, and whether fetching failed.
#[derive(Default)]
pub struct Modules { pub fetched: Vec<String>, pub failed: bool }
impl Checkout {
    /// `fetchSubmodules`: all of them; one that doesn't come is a warning.
    pub fn with_submodules(self) -> Self { if let Some(o) = &self.origin { o.fetch_submodules(&self.root, None, true); } self }
}
/// A git source fetched, without its submodules: cloned by git, or a GitHub repo's tarball when there is no git to run.
pub fn checkout(f: &Fetcher, s: &Source, submodules: Submodules, env: &Env) -> R<Checkout> {
    let git_ref = s.git_ref.as_deref();
    if !f.stand_in() && (s.kind != Kind::Github || git::available(env)) {
        let (scratch, origin) = git::clone(&s.url, git_ref, s.subpath.as_deref(), submodules, env)?;
        return Ok(Checkout { root: scratch.0.clone(), commit: git::head(&scratch.0, env), _scratch: scratch, origin: Some(origin), modules: Mutex::default() });
    }
    let Some(repo) = s.owner_repo().filter(|r| crate::pat::repo(r)) else { bail!("Failed to clone {}: it names no GitHub repo", s.url) };
    let commit = match git_ref {
        Some(r) if crate::pat::sha(r) => r.to_lowercase(),
        r => match newest(f, "github.com", &repo, r) { Some((sha, _)) => sha.to_lowercase(), None => bail!("Failed to clone {}: GitHub gave no commit for {}. Installing git may help", s.url, r.unwrap_or("its default branch")) },
    };
    let (scratch, root) = download(f, &repo, &commit)?;
    Ok(Checkout { _scratch: scratch, root, commit: Some(commit), origin: None, modules: Mutex::default() })
}

/// A scratch folder that is removed when dropped, as the tool cleans its clone.
pub struct Scratch(pub String);
impl Scratch {
    /// A new, empty `skills-…` folder under the system's temp folder.
    pub fn new() -> R<Self> { Self::named("skills-") }
    pub fn named(prefix: &str) -> R<Self> {
        let mut tag = [0u8; 6];
        getrandom::fill(&mut tag).map_err(|e| crate::fs::Error::from(format!("no random name for a temp folder: {e}")))?;
        let dir = join!(std::env::temp_dir().to_string_lossy(), format!("{prefix}{}", tag.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        new_private_dir(&dir)?;
        Ok(Scratch(dir))
    }
}
impl Drop for Scratch { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

pub fn umask() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: umask only swaps the process's mask; it is put straight back.
        unsafe { let m = libc::umask(0o022); libc::umask(m); m as u32 }
    }
    #[cfg(not(unix))]
    { 0o022 }
}

/// More unpacked bytes than this is refused: a small tarball can expand to fill a disk.
const UNPACK_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

/// A new folder only this user can read, refused if the name is taken.
fn new_private_dir(p: &str) -> R<()> {
    #[cfg_attr(windows, allow(unused_mut))]
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(fs::exact(p)).map_err(|e| crate::fs::Error::from(format!("mkdir {p}: {e}")))
}

/// Whether writing `parts` under `dir` would pass through a link an earlier
/// entry made: a folder link, or (on a case-insensitive disk) a link whose
/// name differs only in case. The disk answers, so case folding is its own.
fn through_link(dir: &str, parts: &[String]) -> bool {
    (1..=parts.len()).any(|n| fs::symlink_metadata(join!(dir, parts[..n].join("/"))).is_ok_and(|m| m.file_type().is_symlink()))
}

/// Downloads the repo at `commit` and unpacks it. Returns the scratch folder
/// and the repo's root inside it. Paths that would leave the folder, entries
/// that would go through a link unpacked before them, a second entry at one
/// path, and anything but files, folders and symlinks, are refused or
/// skipped; modes are what a git checkout gives (`0o777` or `0o666`, less the umask).
fn download(f: &Fetcher, repo: &str, commit: &str) -> R<(Scratch, String)> {
    let url = fetch::tarball_url(repo, commit);
    let Some((status, bytes)) = f.tarball(repo, commit) else { bail!("Failed to download https://github.com/{repo} at {commit}: GitHub could not be reached") };
    if status != 200 { bail!("Failed to download https://github.com/{repo} at {commit}: GitHub answered {status}") }
    let scratch = Scratch::new()?;
    let dir = scratch.0.clone();
    let mut unpacked: u64 = 0;
    let mask = umask();
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&bytes[..]));
    let mut top: Option<String> = None;
    let entries = archive.entries().map_err(|e| crate::fs::Error::from(format!("{url}: not a tarball ({e})")))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| crate::fs::Error::from(format!("{url}: damaged tarball ({e})")))?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink()) { continue }
        let path = entry.path().map_err(|e| crate::fs::Error::from(format!("{url}: bad path ({e})")))?.into_owned();
        let parts: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if path.is_absolute() || parts.iter().any(|p| p == ".." || p.contains('\\')) { bail!("{url}: refused a path that leaves the repo: {}", path.display()) }
        let Some(first) = parts.first() else { continue };
        match &top { None => top = Some(first.clone()), Some(t) if t != first => bail!("{url}: more than one top folder"), _ => {} }
        let dest = join!(dir, parts.join("/"));
        if through_link(&dir, &parts) { bail!("{url}: refused an entry that goes through a link: {}", path.display()) }
        if kind.is_dir() { crate::fs::mkdirs(&dest)?; continue }
        crate::fs::mkdirs_for(&dest)?;
        if kind.is_symlink() {
            let Some(target) = entry.link_name().ok().flatten() else { continue };
            #[cfg(unix)]
            { let _ = std::os::unix::fs::symlink(&target, &dest); }
            #[cfg(not(unix))]
            { let _ = target; }
            continue;
        }
        let mode = entry.header().mode().unwrap_or(0o644);
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| crate::fs::Error::from(format!("{url}: damaged tarball ({e})")))?;
        unpacked += data.len() as u64;
        if unpacked > UNPACK_LIMIT { bail!("{url}: unpacks to more than {} GiB", UNPACK_LIMIT >> 30) }
        // `create_new`: never through a link, never over an earlier entry.
        let mut out = fs::OpenOptions::new().write(true).create_new(true).open(fs::exact(&dest)).map_err(|e| crate::fs::Error::from(format!("{url}: refused a second entry at {} ({e})", path.display())))?;
        std::io::Write::write_all(&mut out, &data).map_err(|e| crate::fs::Error::from(format!("write {dest}: {e}")))?;
        crate::fs::chmod(&dest, (if mode & 0o111 != 0 { 0o777 } else { 0o666 }) & !mask)?;
    }
    let Some(top) = top else { bail!("{url}: the tarball was empty") };
    let root = join!(dir, top);
    Ok((scratch, root))
}
