//! Repositories cloned as skills@1.12.2 clones them: git itself, shallow,
//! with no repo-supplied program ever run. GitHub and GitLab over https are
//! given the environment's token; a GitHub repo that still needs credentials is
//! retried through `gh`, then over SSH. Submodules are fetched when asked for.

use crate::disk as fs;
use std::time::Duration;

use crate::fs::R;
use crate::json::Map;
use crate::parse::is_github_host;
use crate::path::{is_absolute, resolve, SEP, WIN};
use crate::run::{run, Env, NoRun, Ran};
use crate::source::Scratch;
use crate::{coded, join, pat, re};

const NULL: &str = if WIN { "\\\\.\\nul" } else { "/dev/null" };
const NETWORK: &str = "https:http:ssh:git";
const TOP_LEVEL: &str = "https:http:ssh:git:file";
/// No LFS downloads, no long-path failures, and nothing the repo asks to run.
fn overrides() -> Vec<String> {
    ["filter.lfs.required=false", "filter.lfs.smudge=", "filter.lfs.clean=", "filter.lfs.process=", "core.longpaths=true", "submodule.recurse=false"].iter().map(|s| s.to_string()).chain(no_repo_programs()).collect()
}
fn no_repo_programs() -> [String; 2] { [format!("core.hooksPath={NULL}"), "core.fsmonitor=false".into()] }

/// Which submodules are fetched (`git.submodules` in the config).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Submodules { #[default] SameHost, All }

fn timeout_ms(env: &Env) -> u64 { env.get("SKILLS_CLONE_TIMEOUT_MS").and_then(crate::js::limit).unwrap_or(300_000) }

/// Variables that would point git at the caller's own repo.
const REPO_LOCAL: [&str; 13] = ["GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_CONFIG", "GIT_DIR", "GIT_GRAFT_FILE", "GIT_IMPLICIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_NO_REPLACE_OBJECTS", "GIT_OBJECT_DIRECTORY", "GIT_PREFIX", "GIT_REPLACE_REF_BASE", "GIT_SHALLOW_FILE", "GIT_WORK_TREE"];
const PATH_VARS: [&str; 4] = ["GIT_EXEC_PATH", "GIT_TEMPLATE_DIR", "GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"];
/// `isCallerPathConfigKey`.
fn path_key(key: &str) -> bool { let k = key.to_lowercase(); k == "init.templatedir" || k == "include.path" || (k.starts_with("includeif.") && k.ends_with(".path") && k.len() > 15) }
fn from_here(v: &str) -> String { if v.is_empty() || v.starts_with('~') || is_absolute(v) { v.into() } else { resolve(&[v]) } }

/// `readSingleQuotedToken`: one word of `GIT_CONFIG_PARAMETERS`, and what follows it.
fn quoted(raw: &str, before_equals: bool) -> Option<(String, &str)> {
    let mut rest = raw.strip_prefix('\'')?;
    let mut value = String::new();
    loop {
        let end = rest.find('\'')?;
        value.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        if rest.is_empty() || rest.starts_with([' ', '\t', '\n', '\r']) || (before_equals && rest.starts_with('=')) { return Some((value, rest)) }
        let c = if rest.starts_with("\\''") { '\'' } else if rest.starts_with("\\!'") { '!' } else { return None };
        value.push(c);
        rest = &rest[3..];
    }
}
/// `parseGitConfigParameters`.
fn config_parameters(raw: &str) -> Option<Vec<(String, Option<String>)>> {
    let mut out = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let (first, after) = quoted(rest, true)?;
        rest = after;
        if let Some(after) = rest.strip_prefix('=') {
            if first.is_empty() { return None }
            rest = after;
            if rest.is_empty() || rest.starts_with([' ', '\t', '\n', '\r']) { out.push((first, None)) } else { let (v, after) = quoted(rest, false)?; rest = after; out.push((first, Some(v))) }
        } else {
            match first.split_once('=') { None if first.is_empty() => return None, None => out.push((first, None)), Some(("", _)) => return None, Some((k, v)) => out.push((k.into(), Some(v.into()))) }
        }
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
    }
    Some(out)
}

/// `gitEnvForOtherRepo`: the caller's environment without its repo, its relative paths made absolute.
fn env_for_other_repo(env: &Env) -> Env {
    let local: Vec<String> = match run("git", &["rev-parse", "--local-env-vars"], env, Duration::from_secs(10)) {
        Ok(r) if r.code == 0 => r.stdout.split_whitespace().filter(|n| !matches!(*n, "GIT_CONFIG_PARAMETERS" | "GIT_CONFIG_COUNT")).map(String::from).collect(),
        _ => REPO_LOCAL.iter().map(|s| s.to_string()).collect(),
    };
    let mut out = env.clone().without(&local.iter().map(String::as_str).collect::<Vec<_>>());
    if let Some(raw) = env.some("GIT_CONFIG_PARAMETERS") {
        let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''").replace('!', "'\\!'"));
        out = match config_parameters(raw) {
            None => out.without(&["GIT_CONFIG_PARAMETERS"]),
            Some(list) => out.with("GIT_CONFIG_PARAMETERS", list.iter().map(|(k, v)| match v { None => format!("{}=", quote(k)), Some(v) => format!("{}={}", quote(k), quote(&if path_key(k) { from_here(v) } else { v.clone() })) }).collect::<Vec<_>>().join(" ")),
        };
    }
    for v in PATH_VARS { if let Some(p) = env.some(v).filter(|p| !is_absolute(p)) { out = out.with(v, resolve(&[p])) } }
    let count: usize = env.get("GIT_CONFIG_COUNT").and_then(|c| c.trim().parse().ok()).unwrap_or(0);
    for i in 0..count.min(1000) {
        let v = format!("GIT_CONFIG_VALUE_{i}");
        if let (Some(k), Some(at)) = (env.some(&format!("GIT_CONFIG_KEY_{i}")), env.some(&v)) && path_key(k) { out = out.with(&v, from_here(at)) }
    }
    out
}
/// `hasExplicitFileProtocolOptIn`: the caller set `protocol.file.allow` to `always`.
fn allows_file(env: &Env) -> bool {
    let always = |k: &str, v: &str| k.eq_ignore_ascii_case("protocol.file.allow") && v.eq_ignore_ascii_case("always");
    let count: usize = env.get("GIT_CONFIG_COUNT").and_then(|c| c.trim().parse().ok()).unwrap_or(0);
    (0..count.min(1000)).any(|i| always(env.get(&format!("GIT_CONFIG_KEY_{i}")).unwrap_or(""), env.get(&format!("GIT_CONFIG_VALUE_{i}")).unwrap_or("")))
        || env.get("GIT_CONFIG_PARAMETERS").and_then(config_parameters).is_some_and(|l| l.iter().any(|(k, v)| always(k, v.as_deref().unwrap_or(""))))
}

/// Characters that would let two readers see two different addresses.
fn ambiguous(s: &str) -> bool { s.contains(|c: char| c == '\\' || crate::js::is_space(c) || c <= '\u{1f}' || c == '\u{7f}') }

/// `resolveTokenAuth`: the environment's token as a header for one https origin, and what must never be printed.
struct Token { secrets: [String; 2], extra: Extra }
type Extra = Vec<(String, String)>;
fn token_for(url: &str, env: &Env) -> Option<Token> {
    if ambiguous(url) { return None }
    let bare = |u: &url::Url| u.scheme() == "https" && u.username().is_empty() && u.password().is_none_or(str::is_empty);
    let u = url::Url::parse(url).ok().filter(bare)?;
    let var = |k: &str| env.get(k).map(crate::js::trim).filter(|v| !v.is_empty());
    let hub = format!("https://{}", crate::parse::github_host(env).to_lowercase());
    let origin = u.origin().ascii_serialization();
    let (user, token) = if origin == hub { ("x-access-token", var("GITHUB_TOKEN").or_else(|| var("GH_TOKEN"))?) } else {
        let lab = match var("CI_SERVER_URL") {
            None => "https://gitlab.com".to_string(),
            Some(raw) if ambiguous(raw) => return None,
            Some(raw) => url::Url::parse(raw).ok().filter(|u| bare(u) && u.query().is_none_or(str::is_empty) && u.fragment().is_none_or(str::is_empty))?.origin().ascii_serialization(),
        };
        if origin != lab { return None }
        match var("GITLAB_TOKEN") { Some(t) => ("oauth2", t), None => ("gitlab-ci-token", var("CI_JOB_TOKEN")?) }
    };
    let count = env.get("GIT_CONFIG_COUNT").unwrap_or("");
    let count: usize = if count.is_empty() && env.get("GIT_CONFIG_COUNT").is_none() { 0 } else { Some(count).filter(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()? };
    // A header the caller set for the same place is left as it is.
    let theirs = |k: &str| { let k = k.to_lowercase(); k == "http.extraheader" || k == format!("http.{origin}/.extraheader") || k == format!("http.{origin}.extraheader") };
    if (0..count.min(1000)).any(|i| env.get(&format!("GIT_CONFIG_KEY_{i}")).is_some_and(theirs)) || env.some("GIT_CONFIG_PARAMETERS").and_then(config_parameters).is_some_and(|l| l.iter().any(|(k, _)| theirs(k))) { return None }
    let encoded = base64(format!("{user}:{token}").as_bytes());
    let extra = vec![("GIT_CONFIG_COUNT".into(), (count + 1).to_string()), (format!("GIT_CONFIG_KEY_{count}"), format!("http.{origin}/.extraheader")), (format!("GIT_CONFIG_VALUE_{count}"), format!("AUTHORIZATION: basic {encoded}"))];
    Some(Token { secrets: [encoded, token.into()], extra })
}
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    bytes.chunks(3).flat_map(|c| {
        let n = c.iter().chain([0, 0].iter()).take(3).fold(0u32, |n, b| n << 8 | u32::from(*b));
        (0..4).map(move |i| if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
    }).collect()
}

/// Whether git can be started at all.
pub fn available(env: &Env) -> bool { run("git", &["--version"], env, Duration::from_secs(10)).is_ok_and(|r| r.code == 0) }

/// git with the tool's settings, for one environment.
struct Git { env: Env, limit: Duration }
impl Git {
    fn new(base: &Env, protocols: &str, extra: &[(String, String)], limit: Duration) -> Self {
        let mut env = base.clone().with("GIT_TERMINAL_PROMPT", "0").with("GIT_ALLOW_PROTOCOL", protocols).with("GIT_LFS_SKIP_SMUDGE", "1").with("LC_ALL", "C");
        for (k, v) in extra { env = env.with(k, v) }
        Git { env, limit }
    }
    /// stdout, or what git said went wrong.
    fn go(&self, dir: Option<&str>, args: &[&str]) -> Result<String, String> {
        let set = overrides();
        let mut all: Vec<&str> = set.iter().flat_map(|s| ["-c", s.as_str()]).collect();
        if let Some(d) = dir { all.extend(["-C", d]) }
        all.extend(args);
        ended(run("git", &all, &self.env, self.limit))
    }
    fn clone(&self, url: &str, dir: &str, git_ref: Option<&str>) -> Result<(), String> {
        let mut args = vec!["clone", "--depth", "1"];
        if let Some(r) = git_ref { args.extend(["--branch", r]) }
        args.extend(["--", url, dir]);
        self.go(None, &args).map(drop)
    }
    /// `cloneAtSha`: one commit, by name.
    fn clone_sha(&self, url: &str, dir: &str, sha: &str) -> Result<(), String> {
        self.go(Some(dir), &["init"])?;
        self.go(Some(dir), &["remote", "add", "--", "origin", url])?;
        self.go(Some(dir), &["fetch", "--depth", "1", "origin", sha])?;
        self.go(Some(dir), &["checkout", "FETCH_HEAD"]).map(drop)
    }
}
const TIMED_OUT: &str = "timed out";
const NO_GIT: &str = "spawn git ENOENT";
fn ended(r: Result<Ran, NoRun>) -> Result<String, String> {
    match r {
        Ok(r) if r.code == 0 => Ok(r.stdout),
        Ok(r) => Err(if r.stderr.trim().is_empty() { r.stdout } else { r.stderr }),
        Err(NoRun::TimedOut) => Err(TIMED_OUT.into()),
        Err(NoRun::Missing) => Err(NO_GIT.into()),
        Err(NoRun::Refused(code)) => Err(format!("spawn git {code}")),
    }
}

pub fn missing_ref(m: &str) -> bool { re!(r"(?i)Remote branch .* not found in upstream origin|couldn't find remote ref|upload-pack: not our ref").is_match(m) }
fn sso(m: &str) -> bool { re!(r"(?i)saml sso|enforced sso|enabled or enforced saml|re-authorize the oauth application").is_match(m) }
fn auth_failure(m: &str) -> bool { re!(r"Authentication failed|could not read Username|Permission denied|Repository not found|requested URL returned error: 403").is_match(m) || sso(m) }

/// `assertSafeGitArg`: nothing git could read as an option.
fn safe_arg(v: &str, what: &str, url: &str) -> R<()> {
    if v.is_empty() || v.starts_with('-') || v.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') { return Err(coded!(SKILLS_GIT_CLONE_FAILED, "Failed to clone {url}: Refusing unsafe git {what}")) }
    Ok(())
}

/// `parseGitHubRepoUrl`: the host, `owner/repo`, and its SSH address.
struct Hub { host: String, slug: String, ssh: String }
fn hub(url: &str, env: &Env) -> Option<Hub> {
    let make = |host: &str, owner: &str, repo: &str| (re!(r"^[A-Za-z0-9][A-Za-z0-9-]*$").is_match(owner) && pat::repo(&format!("o/{repo}"))).then(|| Hub { host: host.into(), slug: format!("{owner}/{repo}"), ssh: format!("git@{host}:{owner}/{repo}.git") });
    if let Some(c) = re!(r"(?i)^git@([^:]+):([^/]+)/([^/]+?)(?:\.git)?$").captures(url) && is_github_host(&c[1], env) { return make(&c[1], &c[2], &c[3]) }
    let u = url::Url::parse(url).ok()?;
    let host = crate::parse::host_of(&u);
    if !is_github_host(&host, env) { return None }
    let c = re!(r"^/([^/]+)/([^/]+?)(?:\.git)?/?$").captures(u.path())?;
    make(&host, &c[1], &c[2])
}

/// `tryGhClone`: whether `gh` is signed in and cloned it.
fn gh_clone(repo: &Hub, dir: &str, git_ref: Option<&str>, base: &Env, limit: Duration) -> bool {
    let env = base.clone().with("GIT_TERMINAL_PROMPT", "0");
    let Ok(status) = run("gh", &["auth", "status", "-h", &repo.host], &env, Duration::from_secs(5)) else { return false };
    if status.code != 0 { return false }
    let target = if re!(r"(?i)Git operations protocol:\s+ssh").is_match(&format!("{}{}", status.stdout, status.stderr)) { &repo.ssh } else { &repo.slug };
    let mut args = vec!["repo", "clone", target, dir, "--", "--depth=1"];
    if let Some(r) = git_ref { args.extend(["--branch", r]) }
    let quoted: Vec<String> = no_repo_programs().iter().map(|e| format!("'{e}'")).collect();
    let params: Vec<&str> = base.some("GIT_CONFIG_PARAMETERS").into_iter().chain(quoted.iter().map(String::as_str)).collect();
    run("gh", &args, &env.with("GIT_ALLOW_PROTOCOL", NETWORK).with("GIT_CONFIG_PARAMETERS", params.join(" ")), limit).is_ok_and(|r| r.code == 0)
}

/// `normalizeSparseSubpath`.
fn sparse_path(sub: Option<&str>) -> Option<&str> {
    let t = sub.filter(|s| s.len() <= 4096)?.trim_matches('/');
    let odd = t.is_empty() || t.contains('\\') || t.starts_with('-') || t.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') || t.split('/').any(|s| matches!(s, "" | "." | ".."));
    (!odd).then_some(t)
}
/// `trySparseClone`: only the folder asked for, unless links there might need the rest.
fn sparse_clone(git: &Git, url: &str, dir: &str, sub: &str, git_ref: Option<&str>) -> Result<(), String> {
    let mut args = vec!["clone", "--depth", "1", "--filter=blob:none", "--sparse", "--no-checkout"];
    if let Some(r) = git_ref { args.extend(["--branch", r]) }
    args.extend(["--", url, dir]);
    git.go(None, &args)?;
    let above: Vec<&str> = sub.match_indices('/').map(|(i, _)| &sub[..i]).collect();
    let ls = |recurse: &[&str], paths: &[&str]| { let args = [&["--literal-pathspecs", "ls-tree"], recurse, &["-z", "HEAD", "--"], paths].concat(); git.go(Some(dir), &args) };
    let linked = !above.is_empty() && ls(&[], &above)?.split('\0').any(|e| e.starts_with("120000 ") && e.split_once('\t').is_some_and(|(_, p)| above.contains(&p)))
        || ls(&["-r"], &[sub])?.split('\0').any(|e| e.starts_with("120000 "));
    let narrow = ["sparse-checkout", "set", "--cone", "--", sub];
    git.go(Some(dir), if linked { &["sparse-checkout", "disable"] } else { &narrow })?;
    git.go(Some(dir), &["checkout"]).map(drop)
}

/// `gitRemoteHost`: the host a remote is on; empty for this machine; None when it can't be told.
fn remote_host(url: &str) -> Option<String> {
    let bare = |h: &str| { let h = h.to_lowercase(); h.strip_suffix('.').map_or(h.clone(), String::from) };
    if url.trim().is_empty() { return None }
    if re!(r"(?i)^[a-z][a-z0-9+.-]*://").is_match(url) {
        if ambiguous(url) { return None }
        let u = url::Url::parse(url).ok()?;
        let host = u.host_str().unwrap_or("");
        if u.scheme() == "file" { return host.is_empty().then(String::new) }
        return Some(bare(host)).filter(|h| !h.is_empty());
    }
    if re!(r"(?i)^(?:/|\.{1,2}(?:[\\/]|$)|[a-z]:[\\/])").is_match(url) { return Some(String::new()) }
    if re!(r"(?i)^[a-z0-9._+-]+::").is_match(url) { return None }
    if let Some(c) = re!(r"^(?:[^@/]+@)?(\[[^\]/]+\]|[^:/]+):").captures(url) {
        let host = &c[1];
        if url.starts_with('-') || ambiguous(&c[0]) || host.contains('@') || url.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') { return None }
        if host.starts_with('[') { return url::Url::parse(&format!("http://{host}")).ok().and_then(|u| u.host_str().map(String::from)) }
        return Some(bare(host));
    }
    Some(String::new())
}
/// `redactUrlUserinfo`: no user name or password is ever printed.
fn redacted(url: &str) -> String {
    if let Some((helper, rest)) = url.split_once("::") && re!(r"^[A-Za-z0-9._+-]+$").is_match(helper) { return format!("{helper}::{}", redacted(rest)) }
    if let Some((scheme, rest)) = url.split_once("://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        return match rest[..end].rfind('@') { Some(at) => format!("{scheme}://{}", &rest[at + 1..]), None => url.into() };
    }
    if re!(r"^(?:/|\.{1,2}(?:[\\/]|$)|[A-Za-z]:[\\/])").is_match(url) { return url.into() }
    let head = &url[..url.find('/').unwrap_or(url.len())];
    match head.rfind(':').and_then(|c| head[..c].rfind('@')) { Some(at) => url[at + 1..].into(), None => url.into() }
}

/// `formatSubmoduleWarningUrl`: that, on one line and not endless.
fn shown_url(url: &str) -> String {
    let r = redacted(url);
    let units: Vec<u16> = r.encode_utf16().collect();
    let clean = |s: &str| redacted(&crate::discover::sanitize_metadata(s));
    if units.len() <= 512 { return clean(&r) }
    let end = if (0xd800..0xdc00).contains(&units[511]) { 511 } else { 512 };
    format!("{}...", clean(&String::from_utf16_lossy(&units[..end])))
}

/// `readSubmoduleConfig`: `submodule.<name>.<field>`, by name.
fn submodule_config(git: &Git, dir: &str, from: &[&str], field: &str) -> Map<String> {
    let pattern = format!(r"^submodule\..*\.{field}$");
    let mut args = vec!["config"];
    args.extend(from);
    args.extend(["-z", "--get-regexp", &pattern]);
    let out = git.go(Some(dir), &args).unwrap_or_default();
    out.split('\0').filter_map(|e| { let (k, v) = e.split_once('\n')?; Some((k.strip_prefix("submodule.")?.strip_suffix(&format!(".{field}"))?.to_string(), v.to_string())) }).collect()
}
/// More paths than this are given to git in several calls.
const BATCH: usize = 100;
/// `updateSameHostSubmodules`. `only`: the paths asked for, else all.
fn same_host_submodules(git: &Git, dir: &str, host: Option<&str>, depth: usize, only: Option<&[String]>) -> Result<(), String> {
    if depth > 8 || fs::metadata(join!(dir, ".gitmodules")).is_err() { return Ok(()) }
    match only {
        Some(l) => for l in l.chunks(BATCH) { git.go(Some(dir), &["submodule", "init", "--"].into_iter().chain(l.iter().map(String::as_str)).collect::<Vec<_>>())?; },
        None => drop(git.go(Some(dir), &["submodule", "init"])?),
    }
    let urls = submodule_config(git, dir, &["--local"], "url");
    if urls.is_empty() { return Ok(()) }
    let paths = submodule_config(git, dir, &["-f", ".gitmodules"], "path");
    let mut take: Vec<&str> = Vec::new();
    for (name, url) in urls.iter() {
        let path = paths.get(name).filter(|p| !p.is_empty());
        if only.is_some_and(|l| path.is_none_or(|p| !l.contains(p))) { continue }
        if let Some(p) = path && host.is_some() && remote_host(url).as_deref() == host { take.push(p); continue }
        git.go(Some(dir), &["config", "--local", "--remove-section", &format!("submodule.{name}")])?;
        git.go(Some(dir), &["config", "--local", &format!("submodule.{name}.active"), "false"])?;
        if path.is_some() {
            let declared = submodule_config(git, dir, &["-f", ".gitmodules"], "url");
            let shown = shown_url(declared.get(name).unwrap_or(url));
            crate::ui::warn(&coded!(SKILLS_SUBMODULE_OTHER_HOST, "Skipping Git submodule on a different host than the repository: {shown}").fix("Run `skills config set -g git.submodules all` if you trust this repository"));
        }
    }
    for l in take.chunks(BATCH) { git.go(Some(dir), &[&["submodule", "update", "--depth", "1", "--"], l].concat())?; }
    let inside = format!("{}{SEP}", resolve(&[dir]));
    for p in take { let at = resolve(&[dir, p]); if at.starts_with(&inside) { same_host_submodules(git, &at, host, depth + 1, None)? } }
    Ok(())
}

/// How a clone was made, for what is fetched into it later: where from, with what, and which submodules are wanted.
pub struct Origin { env: Env, url: Option<String>, extra: Extra, policy: Submodules }
impl Origin {
    fn git(&self) -> Git { Git::new(&env_for_other_repo(&self.env), NETWORK, &[], Duration::from_millis(timeout_ms(&self.env))) }
    /// `fetchSubmodules`: `only` those paths, or all; whether they came. Failing is a warning at most.
    pub fn fetch_submodules(&self, dir: &str, only: Option<&[String]>, warn: bool) -> bool {
        if only.is_some_and(<[String]>::is_empty) || fs::metadata(join!(dir, ".git")).is_ok() && fs::metadata(join!(dir, ".gitmodules")).is_err() { return true }
        let mut set = self.extra.clone();
        set.push(("GIT_LITERAL_PATHSPECS".into(), "1".into()));
        let all = self.extra.iter().fold(self.env.clone(), |e, (k, v)| e.with(k, v));
        let git = Git::new(&self.git().env, if allows_file(&all) { TOP_LEVEL } else { NETWORK }, &set, Duration::from_millis(timeout_ms(&self.env)));
        let done = match self.policy {
            Submodules::All => {
                let update = |l: &[String]| git.go(Some(dir), &["submodule", "update", "--init", "--recursive", "--depth", "1"].into_iter().chain((!l.is_empty()).then_some("--")).chain(l.iter().map(String::as_str)).collect::<Vec<_>>()).map(drop);
                match only { Some(l) => l.chunks(BATCH).try_for_each(update), None => update(&[]) }
            }
            Submodules::SameHost => {
                let url = self.url.clone().unwrap_or_else(|| git.go(Some(dir), &["config", "--local", "--get", "remote.origin.url"]).unwrap_or_default().trim().into());
                same_host_submodules(&git, dir, (!url.is_empty()).then(|| remote_host(&url)).flatten().as_deref(), 0, only)
            }
        };
        if done.is_err() && warn { crate::ui::err_line("Warning: failed to initialize Git submodules; installed skills may be incomplete.") }
        done.is_ok()
    }
    /// `listCloneLinks`: the commit's submodules and its symlinks.
    pub fn links(&self, dir: &str) -> Option<(Vec<String>, Vec<String>)> {
        let tree = self.git().go(Some(dir), &["ls-tree", "-r", "-z", "--full-tree", "HEAD"]).ok()?;
        let of = |mode: &str| tree.split('\0').filter(|e| e.starts_with(mode)).filter_map(|e| Some(e.split_once('\t')?.1.to_string())).collect();
        Some((of("160000 "), of("120000 ")))
    }
    /// `listMappedSubmodulePaths`: those `.gitmodules` says something of.
    pub fn mapped(&self, dir: &str) -> Vec<String> { submodule_config(&self.git(), dir, &["--file", ".gitmodules"], "path").iter().map(|(_, p)| p.clone()).collect() }
}

/// A clone in a temp folder, removed when dropped.
struct Cloner<'a> { env: &'a Env, base: Env, limit: Duration }
impl Cloner<'_> {
    fn emptied(dir: &str) { let _ = fs::remove_dir_all(dir); let _ = fs::create_dir_all(dir); }
    /// `cloneOrFetchSha`.
    fn clone_or_sha(&self, url: &str, dir: &str, git_ref: Option<&str>, protocols: &str, extra: &Extra) -> Result<(), String> {
        Self::emptied(dir);
        let said = match Git::new(&self.base, protocols, extra, self.limit).clone(url, dir, git_ref) { Ok(()) => return Ok(()), Err(m) => m };
        let Some(sha) = git_ref.filter(|r| pat::sha(r) && missing_ref(&said)) else { return Err(said) };
        Self::emptied(dir);
        Git::new(&self.base, TOP_LEVEL, extra, self.limit).clone_sha(url, dir, sha)
    }

    /// `cloneIntoTempDir`: where it came from in the end, and what git was given for it.
    fn fill(&self, dir: &str, url: &str, git_ref: Option<&str>, sub: Option<&str>) -> R<(String, Extra)> {
        let token = token_for(url, self.env);
        let extra = token.as_ref().map(|t| t.extra.clone()).unwrap_or_default();
        let hidden = |m: String| token.as_ref().map_or(m.clone(), |t| t.secrets.iter().fold(m, |m, s| m.replace(s.as_str(), "[REDACTED]")));
        if let Some(p) = sparse_path(sub).filter(|_| re!(r"(?i)^(?:https?://|ssh://|git@)").is_match(url))
            && sparse_clone(&Git::new(&self.base, TOP_LEVEL, &extra, self.limit), url, dir, p, git_ref).is_ok() { return Ok((url.into(), extra)) }
        let said = match self.clone_or_sha(url, dir, git_ref, TOP_LEVEL, &extra) { Ok(()) => return Ok((url.into(), extra)), Err(m) => hidden(m) };
        if said.contains(TIMED_OUT) {
            return Err(coded!(SKILLS_GIT_CLONE_TIMEOUT, "Clone timed out after {}s. Common causes:\n  - Large repository: raise the timeout with SKILLS_CLONE_TIMEOUT_MS=600000 (10m)\n  - Slow network: retry, or clone manually and pass the local path to 'skills add'\n  - Private repo without credentials: ensure auth is configured\n      - For SSH: ssh-add -l (to check loaded keys)\n      - For HTTPS: gh auth status (if using GitHub CLI)", (self.limit.as_millis() as f64 / 1000.0).round()))
        }
        let repo = hub(url, self.env);
        if said == NO_GIT { return Err(coded!(SKILLS_GIT_CLONE_FAILED, "Failed to clone {url}: Git was not found.\nInstall Git or add it to your PATH, then run `git --version` to verify.")) }
        if !auth_failure(&said) { return Err(coded!(SKILLS_GIT_CLONE_FAILED, "Failed to clone {url}: {said}")) }
        if token.is_some() && self.clone_or_sha(url, dir, git_ref, TOP_LEVEL, &vec![]).is_ok() { return Ok((url.into(), vec![])) }
        if let Some(repo) = &repo && url::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && is_github_host(&crate::parse::host_of(&u), self.env)) {
            Self::emptied(dir);
            if gh_clone(repo, dir, git_ref, &self.base, self.limit) { return Ok((url.into(), vec![])) }
            let ssh = vec![("GIT_SSH_COMMAND".to_string(), self.env.get("GIT_SSH_COMMAND").unwrap_or("ssh -o BatchMode=yes").to_string())];
            if self.clone_or_sha(&repo.ssh, dir, git_ref, NETWORK, &ssh).is_ok() { return Ok((repo.ssh.clone(), ssh)) }
        }
        let host = repo.as_ref().map_or("github.com", |r| r.host.as_str());
        match &repo {
            Some(r) if sso(&said) => return Err(coded!(SKILLS_GIT_SAML_SSO_BLOCKED, "GitHub blocked HTTPS access to {url} because the organization enforces SAML SSO.\n  skills tried your existing git credentials and available fallbacks, but none succeeded.\n  - Re-authorize your GitHub credentials/app for that org's SSO policy\n  - Or rerun with SSH: skills add {}\n  - Verify access with: gh auth status -h {host} or ssh -T git@{host}", r.ssh)),
            Some(r) => return Err(coded!(SKILLS_GIT_AUTH_FAILED, "Could not access {url}.\n  - Check the repository URL. The repository may have been renamed or deleted.\n  - For private repos, ensure you have access\n  - Retry with SSH: skills add {}\n  - Check access with: gh auth status -h {host} or ssh -T git@{host}", r.ssh)),
            None => return Err(coded!(SKILLS_GIT_AUTH_FAILED, "Could not access {url}.\n  - Check the repository URL. The repository may have been renamed or deleted.\n  - For private repos, ensure you have access\n  - For SSH: Check your keys with 'ssh -T git@github.com'\n  - For HTTPS: Run 'gh auth login' or configure git credentials")),
        }
    }
}

/// `cloneRepo`: `url` at a branch, a tag or a full commit, in a new temp
/// folder. `sub`: the only folder that is needed.
pub fn clone(url: &str, git_ref: Option<&str>, sub: Option<&str>, policy: Submodules, env: &Env) -> R<(Scratch, Origin)> {
    if re!(r"(?i)^ext::").is_match(url) { return Err(coded!(SKILLS_UNSUPPORTED_GIT_TRANSPORT, "Unsupported Git transport: ext")) }
    safe_arg(url, "URL", url)?;
    if let Some(r) = git_ref { safe_arg(r, "ref", url)? }
    let scratch = Scratch::new()?;
    let (from, extra) = Cloner { env, base: env_for_other_repo(env), limit: Duration::from_millis(timeout_ms(env)) }.fill(&scratch.0, url, git_ref, sub)?;
    Ok((scratch, Origin { env: env.clone(), url: Some(from), extra, policy }))
}

/// `rev-parse --verify`, a full lowercase id or nothing.
fn rev(dir: &str, what: &str, env: &Env) -> Option<String> {
    let env = env_for_other_repo(env).with("GIT_OPTIONAL_LOCKS", "0").with("GIT_TERMINAL_PROMPT", "0");
    let r = run("git", &["-C", dir, "rev-parse", "--verify", "--end-of-options", what], &env, Duration::from_secs(300)).ok().filter(|r| r.code == 0)?;
    Some(r.stdout.trim().to_lowercase()).filter(|h| pat::commit(h))
}
/// `getHeadCommit`.
pub fn head(dir: &str, env: &Env) -> Option<String> { rev(dir, "HEAD^{commit}", env) }
/// `getRemoteHeadCommit`: where a branch or tag (else HEAD) is on the remote; None when a branch and a tag of that name differ.
pub fn remote_head(url: &str, git_ref: Option<&str>, env: &Env) -> Option<String> {
    let git_ref = git_ref.filter(|r| !r.is_empty());
    if re!(r"(?i)^ext::").is_match(url) || safe_arg(url, "URL", url).is_err() || git_ref.is_some_and(|r| safe_arg(r, "ref", url).is_err() || r.contains(['*', '?', '[', ']'])) { return None }
    let wants = match git_ref { Some(r) => vec![format!("refs/heads/{r}"), format!("refs/tags/{r}"), format!("refs/tags/{r}^{{}}")], None => vec!["HEAD".to_string()] };
    let mut args = vec!["ls-remote", "--", url];
    args.extend(wants.iter().map(String::as_str));
    let base = token_for(url, env).into_iter().flat_map(|t| t.extra).fold(env_for_other_repo(env), |e, (k, v)| e.with(&k, v));
    let env2 = base.with("GIT_TERMINAL_PROMPT", "0").with("GIT_ALLOW_PROTOCOL", TOP_LEVEL).with("LC_ALL", "C");
    let r = run("git", &args, &env2, Duration::from_millis(timeout_ms(env).min(15_000))).ok().filter(|r| r.code == 0)?;
    let at = |name: &str| r.stdout.lines().find_map(|l| { let mut w = l.split_whitespace(); let (sha, n) = (w.next()?, w.next()?); (n == name && pat::sha(sha)).then(|| sha.to_lowercase()) });
    let Some(r) = git_ref else { return at("HEAD") };
    let (branch, tag) = (at(&format!("refs/heads/{r}")), at(&format!("refs/tags/{r}^{{}}")).or_else(|| at(&format!("refs/tags/{r}"))));
    if let (Some(b), Some(t)) = (&branch, &tag) && b != t { return None }
    branch.or(tag)
}
/// `listTreePaths`: what a commit holds at these paths: mode, id, path. Every folder on the way to `path` is asked about too.
fn at_path(dir: &str, commit: &str, path: &str, only_folders: bool, env: &Env) -> Option<Vec<(String, String, String)>> {
    let env = env_for_other_repo(env).with("GIT_OPTIONAL_LOCKS", "0");
    let mut args = vec!["-C", dir, "--literal-pathspecs", "ls-tree", "-z", "--full-tree"];
    if only_folders { args.push("-d") }
    args.extend([commit, "--"]);
    args.extend(path.match_indices('/').map(|(i, _)| &path[..i]).chain([path]));
    let r = run("git", &args, &env, Duration::from_millis(timeout_ms(&env))).ok().filter(|r| r.code == 0)?;
    Some(r.stdout.split('\0').filter_map(|e| { let (head, at) = e.split_once('\t')?; let mut w = head.split(' '); Some((w.next()?.into(), w.nth(1)?.into(), at.into())) }).collect())
}
/// `isGitPathMissing`: whether the commit checked out has neither the path nor anything but a folder on the way to it.
pub fn path_missing(dir: &str, path: &str, env: &Env) -> bool {
    at_path(dir, "HEAD", path, false, env).is_some_and(|l| l.iter().all(|(mode, _, at)| at != path && !(matches!(mode.as_str(), "160000" | "120000") && path.starts_with(&format!("{at}/")))))
}
/// `getGitTreeHash`: the tree of the folder that holds a repo's `SKILL.md`, through the submodules on the way to it.
pub fn tree_hash(dir: &str, skill_path: &str, env: &Env) -> Option<String> {
    let p = skill_path.replace('\\', "/");
    let mut folder = p.rsplit_once('/').map_or("", |(f, _)| f).to_string();
    if !folder.is_empty() && folder.split('/').any(|s| matches!(s, "" | "." | "..")) || p.starts_with('/') { return None }
    let (mut dir, mut commit) = (dir.to_string(), "HEAD".to_string());
    for _ in 0..=9 {
        if folder.is_empty() { return rev(&dir, &format!("{commit}^{{tree}}"), env) }
        let list = at_path(&dir, &commit, &folder, true, env)?;
        if let Some((_, sha, _)) = list.iter().find(|(mode, _, at)| mode == "040000" && *at == folder) { return Some(sha.clone()) }
        let Some((_, sha, at)) = list.into_iter().find(|(mode, _, at)| mode == "160000" && (folder == *at || folder.starts_with(&format!("{at}/")))) else { return rev(&dir, &format!("{commit}:{folder}"), env) };
        dir = join!(dir, at);
        if fs::metadata(join!(dir, ".git")).is_err() || head(&dir, env).as_deref() != Some(&sha) { return None }
        folder = folder[at.len()..].trim_start_matches('/').into();
        commit = sha;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submodule_hosts_compare_by_where_they_are() {
        for (url, want) in [("https://GitHub.com./o/r", Some("github.com")), ("git@github.com:o/r", Some("github.com")), ("../x", Some("")), ("ext::sh", None), ("https://a b/", None), ("-x:y", None), ("file:///x", Some("")), ("file://host/x", None)] {
            assert_eq!(remote_host(url).as_deref(), want, "{url}");
        }
    }
    #[test]
    fn credentials_never_reach_the_screen() {
        assert_eq!([redacted("https://u:p@h/x@y"), redacted("u:p@h:x/y"), redacted("/a@b:c"), redacted("git@h:o/r")], ["https://h/x@y", "h:x/y", "/a@b:c", "h:o/r"]);
    }
    #[test]
    fn a_token_goes_only_to_the_origin_it_is_for() {
        let env = |l: &[(&str, &str)]| l.iter().fold(Env::default(), |e, (k, v)| e.with(k, *v));
        let hub = env(&[("GITHUB_TOKEN", " t "), ("GITLAB_TOKEN", "g")]);
        let t = token_for("https://github.com/o/r", &hub).unwrap();
        assert_eq!(t.extra, [("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "http.https://github.com/.extraheader"), ("GIT_CONFIG_VALUE_0", "AUTHORIZATION: basic eC1hY2Nlc3MtdG9rZW46dA==")].map(|(k, v)| (k.to_string(), v.to_string())));
        for bad in ["http://github.com/o/r", "https://u@github.com/o/r", "https://github.com.evil/o/r", "https://github.com:444/o/r", "https://example.com/o/r", "git@github.com:o/r", "https://github.com\\@x/o"] { assert!(token_for(bad, &hub).is_none(), "{bad}") }
        assert!(token_for("https://gitlab.com/o/r", &hub).is_some());
        let own = env(&[("CI_JOB_TOKEN", "j"), ("CI_SERVER_URL", "https://git.example.com/"), ("GIT_CONFIG_COUNT", "2")]);
        assert_eq!(token_for("https://git.example.com/o/r", &own).unwrap().extra[1].0, "GIT_CONFIG_KEY_2");
        assert!(token_for("https://gitlab.com/o/r", &own).is_none());
        assert!(token_for("https://github.com/o/r", &env(&[("GH_TOKEN", "t"), ("GIT_CONFIG_PARAMETERS", "'http.extraHeader'='x'")])).is_none());
    }
    #[test]
    fn git_reads_no_option_from_a_ref_or_url() {
        for bad in ["-x", "", "a\nb", "\u{7f}"] { assert!(safe_arg(bad, "ref", "u").is_err()) }
        assert_eq!([sparse_path(Some("/a/b/")), sparse_path(Some("a//b")), sparse_path(Some("-a")), sparse_path(Some("./a")), sparse_path(None)], [Some("a/b"), None, None, None, None]);
    }
    #[test]
    fn the_callers_repo_never_reaches_a_clone() {
        let e = env_for_other_repo(&Env::of_process().with("GIT_DIR", "/x").with("GIT_CONFIG_GLOBAL", "cfg").with("GIT_CONFIG_PARAMETERS", "'user.name=a'\\''b' 'include.path'='inc' 'x.y'="));
        assert_eq!(e.get("GIT_DIR"), None);
        assert_eq!(e.get("GIT_CONFIG_GLOBAL"), Some(resolve(&["cfg"]).as_str()));
        assert_eq!(e.get("GIT_CONFIG_PARAMETERS").unwrap(), format!("'user.name'='a'\\''b' 'include.path'='{}' 'x.y'=", resolve(&["inc"])));
        assert_eq!(config_parameters("'a.b"), None);
    }
}
