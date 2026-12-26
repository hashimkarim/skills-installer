//! What is asked of GitHub over HTTP: its API for a repo's record, its trees
//! and its newest commit, raw files, and tarballs. API calls that GitHub refuses (rate
//! limit, 401, 404) are retried as the skills CLI retries them: with
//! GITHUB_TOKEN or GH_TOKEN, then through `gh api`.
//! For tests, SKILLS_INSTALLER_FETCH_BASE sends the same paths to a loopback server
//! that stands in for GitHub, and SKILLS_INSTALLER_NET_BASE sends every address to
//! one that stands in for all of the web, as `/<host>/<path>`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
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
const CODELOAD: &str = "https://codeload.github.com/";
const RAW: &str = "https://raw.githubusercontent.com/";
const TIMEOUT: Duration = Duration::from_secs(10);
/// A whole repo can take longer than one file.
const TARBALL_TIMEOUT: Duration = Duration::from_secs(300);
/// More than any skill repo needs; a bigger answer is refused.
const TARBALL_LIMIT: u64 = 512 * 1024 * 1024;
const LIMIT: u64 = 256 * 1024 * 1024;

pub fn tarball_url(repo: &str, commit: &str) -> String { format!("{CODELOAD}{repo}/tar.gz/{commit}") }
/// A repo's record.
pub fn repo_end(repo: &str) -> String { format!("repos/{repo}") }
/// The newest commit, on `branch` or the default one.
pub fn commits_end(repo: &str, branch: Option<&str>) -> String { format!("repos/{repo}/commits?per_page=1{}", branch.map_or(String::new(), |b| format!("&sha={}", encode(b)))) }
/// A tree at a commit, branch, tag or `HEAD`, as the tool asks for one.
pub fn tree_end(repo: &str, git_ref: &str) -> String { format!("repos/{repo}/git/trees/{}?recursive=1", encode(git_ref)) }
/// The API's address on a host: GitHub's own, or a company's server (`GH_HOST`).
fn api_base(host: &str) -> String { if host == "github.com" { API.into() } else { format!("https://{host}/api/v3/") } }

/// Why the API gave nothing: it said no even with credentials, or it couldn't be asked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum No { Refused, Unanswered }

/// The same for one blob: the hourly limit is spent, credentials might help, or neither.
#[derive(Clone, Copy, PartialEq)]
enum Denied { Limited, Auth, Nothing }
/// `encodeGitHubPath`.
fn each_part(p: &str) -> String { p.split('/').map(encode).collect::<Vec<_>>().join("/") }
/// `parseBlobContent`.
fn blob_text(j: &Json) -> Option<String> {
    let text = j.get("content")?.as_str()?;
    if j.get("encoding").and_then(Json::as_str) != Some("base64") { return Some(text.into()) }
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for b in text.bytes() {
        let v = match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' => break, _ => continue };
        held = held << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((held >> bits) as u8); held &= (1 << bits) - 1 }
    }
    Some(crate::fs::text_of(out))
}

/// One of those origins, refused unless it is plain http on a loopback address.
fn loopback_base(name: &str, base: &str) -> R<String> {
    if let Ok(u) = Url::parse(base) {
        let empty = |s: Option<&str>| s.is_none_or(str::is_empty);
        if u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "[::1]")) && u.username().is_empty() && empty(u.password()) && u.path() == "/" && empty(u.query()) && empty(u.fragment()) {
            return Ok(u.origin().ascii_serialization());
        }
    }
    bail!("{name} must be http://127.0.0.1:<port> or http://[::1]:<port> (loopback only)")
}

/// Asks GitHub, or with SKILLS_INSTALLER_FETCH_BASE set, sends the same paths to that loopback origin.
pub struct Fetcher {
    base: Option<Url>,
    net: Option<Url>,
    /// The environment `gh` runs in, and where GITHUB_TOKEN or GH_TOKEN comes from.
    env: Env,
    /// Once GitHub says the hourly limit is spent, later API calls go straight to the token and `gh`.
    rate_limited: AtomicBool,
    gh_missing: AtomicBool,
}
impl Fetcher {
    pub fn new(env: &Env) -> R<Self> {
        let base = |name: &str| env.some(name).map(|b| loopback_base(name, b)).transpose().map(|b| b.map(|b| Url::parse(&b).expect("checked")));
        Ok(Fetcher { base: base("SKILLS_INSTALLER_FETCH_BASE")?, net: base("SKILLS_INSTALLER_NET_BASE")?, env: env.clone(), rate_limited: AtomicBool::new(false), gh_missing: AtomicBool::new(false) })
    }
    /// Whether a test's stand-in answers for GitHub: it serves tarballs, not git.
    pub fn stand_in(&self) -> bool { self.base.is_some() }
    pub fn rate_limited(&self) -> bool { self.rate_limited.load(Relaxed) }

    /// `fetchFirstGitHubApi`: the first of these endpoints of `repo` whose answer `parse` takes. One that GitHub
    /// refuses ends the anonymous round, and all are asked again with the user's credentials.
    pub fn api<T>(&self, host: &str, repo: &str, ends: &[String], parse: impl Fn(&Json, usize) -> Option<T>) -> Result<T, No> {
        if !pat::api_repo(repo) { return Err(No::Refused) }
        let read = |text: &str, i: usize| crate::json::parse(text).and_then(|j| parse(&j, i));
        if self.rate_limited() { return self.with_auth(host, ends, &read).ok_or(No::Unanswered) }
        for (i, end) in ends.iter().enumerate() {
            let Ok(res) = self.ask(&format!("{}{end}", api_base(host)), None, TIMEOUT, LIMIT) else { continue };
            if res.ok() { match read(&res.text(), i) { Some(v) => return Ok(v), None => continue } }
            if res.status == 403 && res.header("x-ratelimit-remaining") == Some("0") { self.rate_limited.store(true, Relaxed); return self.with_auth(host, ends, &read).ok_or(No::Unanswered) }
            if matches!(res.status, 401 | 404) { return self.with_auth(host, ends, &read).ok_or(No::Refused) }
        }
        Err(No::Unanswered)
    }
    /// `fetchGitHubApiWithAvailableAuth`: every endpoint with the token, then every one through `gh api`.
    fn with_auth<T>(&self, host: &str, ends: &[String], read: &dyn Fn(&str, usize) -> Option<T>) -> Option<T> {
        if let Some(token) = self.env.some("GITHUB_TOKEN").or_else(|| self.env.some("GH_TOKEN")) {
            for (i, end) in ends.iter().enumerate() {
                if let Some(v) = self.ask(&format!("{}{end}", api_base(host)), Some(token), TIMEOUT, LIMIT).ok().filter(Response::ok).and_then(|r| read(&r.text(), i)) { return Some(v) }
            }
        }
        ends.iter().enumerate().find_map(|(i, end)| read(&self.gh(host, end)?, i))
    }
    /// `gh api`, which talks to the real GitHub, so a test's loopback base never reaches it.
    fn gh(&self, host: &str, end: &str) -> Option<String> {
        if self.base.is_some() || self.net.is_some() || self.gh_missing.load(Relaxed) { return None }
        match crate::run::run("gh", &["api", end, "--method", "GET", "--hostname", host], &self.env.clone().with("GH_PROMPT_DISABLED", "1"), TIMEOUT) {
            Ok(r) if r.code == 0 => Some(r.stdout),
            Err(crate::run::NoRun::Missing) => { self.gh_missing.store(true, Relaxed); None }
            _ => None,
        }
    }
    /// The text of these blobs, by the API (`probeBlobApi` and what follows it): the first tells which credentials, if any,
    /// the rest are asked with. None from where GitHub starts to refuse.
    pub fn blobs(&self, host: &str, repo: &str, shas: &[&str], most: usize) -> Vec<Option<String>> {
        let mut out = vec![None; shas.len()];
        let Some((first, rest)) = shas.split_first().filter(|_| pat::api_repo(repo)) else { return out };
        let end = |sha: &str| format!("repos/{repo}/git/blobs/{sha}");
        let read = |t: &str| crate::json::parse(t).as_ref().and_then(blob_text);
        let ask = |sha: &str, token: Option<&str>| -> Result<String, Denied> {
            let r = self.ask(&format!("{}{}", api_base(host), end(sha)), token, TIMEOUT, LIMIT).map_err(|_| Denied::Nothing)?;
            if r.ok() { return read(&r.text()).ok_or(Denied::Nothing) }
            Err(if r.status == 403 && r.header("x-ratelimit-remaining") == Some("0") { Denied::Limited } else if matches!(r.status, 401 | 404) { Denied::Auth } else { Denied::Nothing })
        };
        let gh = |sha: &str| self.gh(host, &end(sha)).and_then(|t| read(&t));
        let token = self.env.some("GITHUB_TOKEN").or_else(|| self.env.some("GH_TOKEN"));
        let anonymous = if self.rate_limited() { Err(Denied::Limited) } else { ask(first, None) };
        let with = match anonymous {
            Ok(t) => { out[0] = Some(t); None }
            Err(Denied::Nothing) => return out,
            Err(why) => {
                if why == Denied::Limited { self.rate_limited.store(true, Relaxed) }
                match token.map(|t| ask(first, Some(t))) {
                    Some(Ok(t)) => { out[0] = Some(t); token }
                    Some(Err(Denied::Limited)) => return out,
                    _ => {
                        out[0] = gh(first);
                        if out[0].is_none() { return out }
                        for (i, sha) in rest.iter().enumerate() { let Some(t) = gh(sha) else { break }; out[i + 1] = Some(t) }
                        return out;
                    }
                }
            }
        };
        let stopped = AtomicBool::new(false);
        let l = crate::ui::each_of(most, rest, |sha| {
            if stopped.load(Relaxed) { return None }
            let why = match ask(sha, with) { Ok(t) => return Some(t), Err(why) => why };
            if why == Denied::Limited && with.is_none() { self.rate_limited.store(true, Relaxed) }
            if why != Denied::Nothing { stopped.store(true, Relaxed) }
            None
        });
        for (i, t) in l.into_iter().enumerate() { out[i + 1] = t }
        out
    }
    fn ask(&self, url: &str, token: Option<&str>, limit: Duration, max: u64) -> Result<Response, http::Failed> {
        let route = |u: &Url| self.route(u);
        http::get(url, &Ask { headers: if url.starts_with(API) || url.contains("/api/v3/repos/") { &[("accept", "application/vnd.github.v3+json")] } else { &[] }, token, limit, max, route: &route })
    }
    /// Any address, with no credentials.
    pub fn site(&self, url: &str, headers: &[(&str, &str)], limit: Duration, max: u64) -> Result<Response, http::Failed> {
        let route = |u: &Url| self.route(u);
        http::get(url, &Ask { headers, token: None, limit, max, route: &route })
    }
    /// Sends JSON and doesn't mind what comes of it.
    pub fn post(&self, url: &str, body: &str, limit: Duration) { if let Ok(u) = Url::parse(url) { http::post(self.route(&u).as_str(), body, limit) } }
    /// `url`, or its path on the loopback base.
    fn route(&self, url: &Url) -> Url {
        let Some(base) = self.base.as_ref().or(self.net.as_ref()) else { return url.clone() };
        if matches!(url.host_str(), Some("127.0.0.1" | "[::1]")) { return url.clone() }
        let mut to = base.clone();
        if self.base.is_some() { to.set_path(url.path()) } else { to.set_path(&format!("/{}{}", crate::parse::host_of(url), url.path())) }
        to.set_query(url.query());
        to
    }
    /// A tree for the update notice: one try, no credentials. With it, whether few calls are left; `Err` when there are none.
    pub fn tree_quietly(&self, host: &str, repo: &str, at: &str, limit: Duration) -> Result<(Option<Json>, bool), ()> {
        if !pat::api_repo(repo) { return Ok((None, false)) }
        let r = match self.ask(&format!("{}{}", api_base(host), tree_end(repo, at)), None, limit, LIMIT) { Ok(r) => r, Err(http::Failed::TimedOut) => return Err(()), Err(_) => return Ok((None, false)) };
        if matches!(r.status, 403 | 429) { return Err(()) }
        let low = r.header("x-ratelimit-remaining").and_then(|n| n.parse::<f64>().ok()).is_some_and(|n| n < 10.0);
        let tree = Some(&r).filter(|r| r.ok()).and_then(|r| crate::json::parse(&r.text()));
        if tree.as_ref().is_some_and(|j| j.get("truncated") == Some(&Json::Bool(true))) { return Err(()) }
        Ok((tree.filter(|j| j.get("sha").and_then(Json::as_str).is_some() && j.get("tree").and_then(Json::as_arr).is_some()), low))
    }
    /// `fetchRawContent`: a file of a public repo.
    pub fn raw(&self, repo: &str, git_ref: &str, path: &str) -> Option<String> {
        if !pat::api_repo(repo) { return None }
        self.ask(&format!("{RAW}{repo}/{}/{}", each_part(git_ref), each_part(path)), None, TIMEOUT, LIMIT).ok().filter(Response::ok).map(|r| r.text())
    }
    /// JSON from any address, with no credentials.
    pub fn json(&self, url: &str) -> Option<Json> { self.ask(url, None, TIMEOUT, LIMIT).ok().filter(Response::ok).and_then(|r| crate::json::parse(&r.text())) }
    /// A tarball's bytes and the status, with the longer limits a whole repo needs.
    pub fn tarball(&self, repo: &str, commit: &str) -> Option<(u16, Vec<u8>)> {
        if !pat::repo(repo) || !pat::commit(commit) { return None }
        self.ask(&tarball_url(repo, commit), None, TARBALL_TIMEOUT, TARBALL_LIMIT).ok().map(|r| (r.status, r.body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ref_can_never_leave_its_place_in_the_address() {
        assert_eq!(tree_end("o/r", "../../x?y"), "repos/o/r/git/trees/..%2F..%2Fx%3Fy?recursive=1");
        assert_eq!(commits_end("o/r", Some("feature/x")), "repos/o/r/commits?per_page=1&sha=feature%2Fx");
        assert_eq!(api_base("git.example.com"), "https://git.example.com/api/v3/");
    }
    #[test]
    fn a_blob_is_read_as_github_writes_it() {
        let read = |t: &str| blob_text(&crate::json::parse(t).unwrap());
        assert_eq!(read(r#"{"content":"aMOp\nbGxv\n","encoding":"base64"}"#).as_deref(), Some("h\u{e9}llo"));
        assert_eq!(read(r#"{"content":"YQ==\n","encoding":"base64"}"#).as_deref(), Some("a"));
        assert_eq!(read(r#"{"content":"a b","encoding":"utf-8"}"#).as_deref(), Some("a b"));
        assert_eq!(read(r#"{"message":"no"}"#), None);
    }
    #[test]
    fn the_base_is_loopback_only() {
        assert_eq!(loopback_base("X", "http://127.0.0.1:81").unwrap(), "http://127.0.0.1:81");
        assert_eq!(loopback_base("X", "http://[::1]:81/").unwrap(), "http://[::1]:81");
        for bad in ["https://127.0.0.1", "http://localhost:81", "http://127.0.0.1:81/x", "http://u@127.0.0.1", "http://127.0.0.1/?q", "http://example.com", "x"] {
            assert!(loopback_base("X", bad).is_err(), "{bad}");
        }
    }
}
