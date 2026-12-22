//! What is asked of GitHub over HTTP: its API for a repo's record, its trees
//! and its newest commit, raw files, and tarballs. Each URL is checked against
//! those shapes before a socket opens. API calls that GitHub refuses (rate
//! limit, 401, 404) are retried as the skills CLI retries them: with
//! GITHUB_TOKEN or GH_TOKEN, then through `gh api`.
//! SKILL_STACK_FETCH_BASE sends the same paths to a loopback server, for tests.

use std::cell::Cell;
use std::time::Duration;

use url::Url;

use crate::fs::R;
use crate::http::{self, Ask, Response};
use crate::json::Json;
use crate::js::encode_uri as encode;
use crate::pat;
use crate::run::Env;
use crate::bail;

const API: &str = "https://api.github.com/";
const TREES: &str = "https://api.github.com/repos/";
const CODELOAD: &str = "https://codeload.github.com/";
const RAW: &str = "https://raw.githubusercontent.com/";
const TIMEOUT: Duration = Duration::from_secs(10);
/// A whole repo can take longer than one file.
const TARBALL_TIMEOUT: Duration = Duration::from_secs(300);
/// More than any skill repo needs; a bigger answer is refused.
const TARBALL_LIMIT: u64 = 512 * 1024 * 1024;
const LIMIT: u64 = 256 * 1024 * 1024;

pub fn tarball_url(repo: &str, commit: &str) -> String { format!("{CODELOAD}{repo}/tar.gz/{commit}") }
pub fn repo_url(repo: &str) -> String { format!("{TREES}{repo}") }
/// The newest commit, on `branch` or the default one.
pub fn commits_url(repo: &str, branch: Option<&str>) -> String { format!("{TREES}{repo}/commits?per_page=1{}", branch.map_or(String::new(), |b| format!("&sha={}", encode(b)))) }
/// A tree at a commit, branch, tag or `HEAD`, as the tool asks for one.
pub fn tree_url(repo: &str, git_ref: &str) -> String { format!("{TREES}{repo}/git/trees/{}?recursive=1", encode(git_ref)) }
/// A git ref as sent: unreserved characters and percent escapes, never `.` or `..`.
fn ref_ok(r: &str) -> bool { !r.is_empty() && r != "." && r != ".." && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-%*~!'()".contains(&b)) }

/// Whether `url` is a tarball at a commit, a repo's record, its newest
/// commit, or a tree at a commit, branch or tag.
pub fn allowed(url: &str) -> bool {
    let repo_ok = |o: &str, n: &str| pat::repo(&format!("{o}/{n}"));
    if let Some(rest) = url.strip_prefix(CODELOAD) {
        let p: Vec<&str> = rest.split('/').collect();
        return p.len() == 4 && repo_ok(p[0], p[1]) && p[2] == "tar.gz" && pat::commit(p[3]);
    }
    let Some(rest) = url.strip_prefix(TREES) else { return false };
    if let Some((path, query)) = rest.split_once('?') {
        let p: Vec<&str> = path.split('/').collect();
        if p.len() == 5 && p[2] == "git" && p[3] == "trees" && query == "recursive=1" { return repo_ok(p[0], p[1]) && ref_ok(p[4]) }
        let branch_ok = |q: &str| q == "per_page=1" || q.strip_prefix("per_page=1&sha=").is_some_and(ref_ok);
        return p.len() == 3 && p[2] == "commits" && repo_ok(p[0], p[1]) && branch_ok(query);
    }
    let p: Vec<&str> = rest.split('/').collect();
    p.len() == 2 && repo_ok(p[0], p[1])
}

/// The SKILL_STACK_FETCH_BASE origin, refused unless it is plain http on a loopback address.
fn loopback_base(base: &str) -> R<String> {
    if let Ok(u) = Url::parse(base) {
        let empty = |s: Option<&str>| s.is_none_or(str::is_empty);
        if u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "[::1]")) && u.username().is_empty() && empty(u.password()) && u.path() == "/" && empty(u.query()) && empty(u.fragment()) {
            return Ok(u.origin().ascii_serialization());
        }
    }
    bail!("SKILL_STACK_FETCH_BASE must be http://127.0.0.1:<port> or http://[::1]:<port> (loopback only)")
}

/// Asks GitHub, or with SKILL_STACK_FETCH_BASE set, sends the same paths to that loopback origin.
pub struct Fetcher {
    base: Option<Url>,
    /// The environment `gh` runs in, and where GITHUB_TOKEN or GH_TOKEN comes from.
    env: Env,
    /// Once GitHub says the hourly limit is spent, later API calls go straight to the token and `gh`.
    rate_limited: Cell<bool>,
    gh_missing: Cell<bool>,
}
impl Fetcher {
    pub fn new(env: &Env) -> R<Self> {
        let base = env.some("SKILL_STACK_FETCH_BASE").map(loopback_base).transpose()?.map(|b| Url::parse(&b).expect("checked"));
        Ok(Fetcher { base, env: env.clone(), rate_limited: Cell::new(false), gh_missing: Cell::new(false) })
    }
    /// Whether a test's stand-in answers for GitHub: it serves tarballs, not git.
    pub fn stand_in(&self) -> bool { self.base.is_some() }
    pub fn rate_limited(&self) -> bool { self.rate_limited.get() }

    /// `fetchFirstGitHubApi`: the first of these URLs whose answer `parse` takes. One that GitHub refuses ends
    /// the anonymous round, and all are asked again with the user's credentials.
    pub fn api<T>(&self, urls: &[String], parse: impl Fn(&Json, usize) -> Option<T>) -> Option<T> {
        if !urls.iter().all(|u| allowed(u) && pat::api_repo(&u[TREES.len()..].split('?').next().unwrap_or("").splitn(3, '/').take(2).collect::<Vec<_>>().join("/"))) { return None }
        let read = |text: &str, i: usize| crate::json::parse(text).and_then(|j| parse(&j, i));
        if self.rate_limited.get() { return self.with_auth(urls, &read) }
        for (i, url) in urls.iter().enumerate() {
            let Ok(res) = self.ask(url, None, TIMEOUT, LIMIT) else { continue };
            if res.ok() { match read(&res.text(), i) { Some(v) => return Some(v), None => continue } }
            if res.status == 403 && res.header("x-ratelimit-remaining") == Some("0") { self.rate_limited.set(true); return self.with_auth(urls, &read) }
            if matches!(res.status, 401 | 404) { return self.with_auth(urls, &read) }
        }
        None
    }
    /// `fetchGitHubApiWithAvailableAuth`: every URL with the token, then every one through `gh api`.
    fn with_auth<T>(&self, urls: &[String], read: &dyn Fn(&str, usize) -> Option<T>) -> Option<T> {
        if let Some(token) = self.env.some("GITHUB_TOKEN").or_else(|| self.env.some("GH_TOKEN")) {
            for (i, url) in urls.iter().enumerate() {
                if let Some(v) = self.ask(url, Some(token), TIMEOUT, LIMIT).ok().filter(Response::ok).and_then(|r| read(&r.text(), i)) { return Some(v) }
            }
        }
        // `gh` talks to the real GitHub, so a test's loopback base never reaches it.
        if self.base.is_some() || self.gh_missing.get() { return None }
        let env = self.env.clone().with("GH_PROMPT_DISABLED", "1");
        for (i, url) in urls.iter().enumerate() {
            match crate::run::run("gh", &["api", &url[API.len()..], "--method", "GET", "--hostname", "github.com"], &env, TIMEOUT) {
                Ok(r) if r.code == 0 => if let Some(v) = read(&r.stdout, i) { return Some(v) },
                Err(crate::run::NoRun::Missing) => { self.gh_missing.set(true); return None }
                _ => {}
            }
        }
        None
    }
    fn ask(&self, url: &str, token: Option<&str>, limit: Duration, max: u64) -> Result<Response, http::Failed> {
        let route = |u: &Url| self.route(u);
        http::get(url, &Ask { accept: if url.starts_with(API) { "application/vnd.github.v3+json" } else { "*/*" }, token, limit, max, route: &route })
    }
    /// `url`, or its path on the loopback base.
    fn route(&self, url: &Url) -> Url {
        let Some(base) = &self.base else { return url.clone() };
        if matches!(url.host_str(), Some("127.0.0.1" | "[::1]")) { return url.clone() }
        let mut to = base.clone();
        to.set_path(url.path());
        to.set_query(url.query());
        to
    }
    /// `fetchRawContent`: a file of a public repo.
    pub fn raw(&self, repo: &str, git_ref: &str, path: &str) -> Option<String> {
        if !pat::api_repo(repo) { return None }
        self.ask(&format!("{RAW}{repo}/{git_ref}/{path}"), None, TIMEOUT, LIMIT).ok().filter(Response::ok).map(|r| r.text())
    }
    /// JSON from any address, with no credentials.
    pub fn json(&self, url: &str) -> Option<Json> { self.ask(url, None, TIMEOUT, LIMIT).ok().filter(Response::ok).and_then(|r| crate::json::parse(&r.text())) }
    /// A tarball's bytes and the status, with the longer limits a whole repo needs.
    pub fn tarball(&self, repo: &str, commit: &str) -> Option<(u16, Vec<u8>)> {
        let url = tarball_url(repo, commit);
        if !allowed(&url) { return None }
        self.ask(&url, None, TARBALL_TIMEOUT, TARBALL_LIMIT).ok().map(|r| (r.status, r.body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_shapes_of_url_are_fetched() {
        let c = "a".repeat(40);
        for good in [tarball_url("o/r", &c), tree_url("o/r", &c), repo_url("o/r"), commits_url("o/r", None), commits_url("o/r", Some("feature/x")), tree_url("o/r", "HEAD"), tree_url("o/r", "release/1.0")] {
            assert!(allowed(&good), "{good}")
        }
        for bad in [
            tarball_url("o/r", "main"), tarball_url("../r", &c), tree_url("o/..", &c), format!("{CODELOAD}o/r/zip/{c}"), format!("{TREES}o/r/commits?per_page=2"), tree_url("o/r", ".."),
            format!("{TREES}o/r/git/trees/{c}"), format!("{TREES}o/r/x"), format!("{TREES}o"), format!("https://example.com/o/r/tar.gz/{c}"),
        ] { assert!(!allowed(&bad), "{bad}") }
    }
    #[test]
    fn the_base_is_loopback_only() {
        assert_eq!(loopback_base("http://127.0.0.1:81").unwrap(), "http://127.0.0.1:81");
        assert_eq!(loopback_base("http://[::1]:81/").unwrap(), "http://[::1]:81");
        for bad in ["https://127.0.0.1", "http://localhost:81", "http://127.0.0.1:81/x", "http://u@127.0.0.1", "http://127.0.0.1/?q", "http://example.com", "x"] {
            assert!(loopback_base(bad).is_err(), "{bad}");
        }
    }
}
