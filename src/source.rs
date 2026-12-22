//! A repo at a commit, from GitHub's tarball instead of a git clone, and the
//! GitHub API answers the skills CLI also asks for (the repo's own name, a
//! tree, the newest commit on a branch).

use std::fs;
use std::io::Read;

use crate::fetch::{self, Fetcher};
use crate::fs::R;
use crate::json::Json;
use crate::{bail, join};

/// `repos/O/R`'s `full_name`, when GitHub answers: the casing the tool records.
pub fn full_name(f: &Fetcher, repo: &str) -> Option<String> {
    let r = f.get(&fetch::repo_url(repo)).filter(|r| r.status == 200)?;
    crate::json::parse(&r.text)?.get("full_name")?.as_str().filter(|n| crate::pat::repo(n)).map(String::from)
}

/// `fetchRepoTree`: the tree at `git_ref`, else at `HEAD`, `main`, `master`. With the ref that answered.
pub fn tree(f: &Fetcher, repo: &str, git_ref: Option<&str>) -> Option<(Json, String)> {
    let refs: Vec<&str> = git_ref.map_or_else(|| vec!["HEAD", "main", "master"], |r| vec![r]);
    refs.into_iter().find_map(|r| {
        let url = if crate::pat::commit(r) { fetch::tree_url(repo, r) } else { fetch::tree_at_url(repo, r) };
        let res = f.get(&url).filter(|x| x.status == 200)?;
        let j = crate::json::parse(&res.text)?;
        (j.get("sha").and_then(Json::as_str).is_some() && j.get("tree").and_then(Json::as_arr).is_some()).then(|| (j, r.to_string()))
    })
}

/// `fetchTreeCommit`: the newest commit on the branch the tree came from, if it is that tree's.
pub fn commit_of(f: &Fetcher, repo: &str, tree: &Json, branch: &str) -> Option<String> {
    let res = f.get(&fetch::commits_url(repo, (branch != "HEAD").then_some(branch))).filter(|x| x.status == 200)?;
    let latest = crate::json::parse(&res.text)?.as_arr()?.first()?.clone();
    let sha = latest.get("sha")?.as_str()?.to_lowercase();
    if !crate::pat::commit(&sha) { return None }
    let tree_sha = tree.get("sha")?.as_str()?;
    (sha == tree_sha || latest.get("commit").and_then(|c| c.get("tree")).and_then(|t| t.get("sha")).and_then(Json::as_str) == Some(tree_sha)).then_some(sha)
}

/// A scratch folder that is removed when dropped, as the tool cleans its clone.
pub struct Scratch(pub String);
impl Drop for Scratch { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

fn umask() -> u32 {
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
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p).map_err(|e| crate::fs::Error::from(format!("mkdir {p}: {e}")))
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
pub fn download(f: &Fetcher, repo: &str, commit: &str) -> R<(Scratch, String)> {
    let url = fetch::tarball_url(repo, commit);
    let Some((status, bytes)) = f.get_bytes(&url) else { bail!("Failed to download https://github.com/{repo} at {commit}: GitHub could not be reached") };
    if status != 200 { bail!("Failed to download https://github.com/{repo} at {commit}: GitHub answered {status}") }
    let base = std::env::temp_dir();
    let mut tag = [0u8; 6];
    getrandom::fill(&mut tag).map_err(|e| crate::fs::Error::from(format!("no random name for a temp folder: {e}")))?;
    let dir = join!(base.to_string_lossy(), format!("skills-{}", tag.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    new_private_dir(&dir)?;
    let scratch = Scratch(dir.clone());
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
        let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&dest).map_err(|e| crate::fs::Error::from(format!("{url}: refused a second entry at {} ({e})", path.display())))?;
        std::io::Write::write_all(&mut out, &data).map_err(|e| crate::fs::Error::from(format!("write {dest}: {e}")))?;
        crate::fs::chmod(&dest, (if mode & 0o111 != 0 { 0o777 } else { 0o666 }) & !mask)?;
    }
    let Some(top) = top else { bail!("{url}: the tarball was empty") };
    let root = join!(dir, top);
    Ok((scratch, root))
}
