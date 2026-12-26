//! A source as people type it, read as skills@1.12.2's parser chunk reads it:
//! `owner/repo`, URLs, local folders, git remotes, websites. The order the
//! forms are tried in decides what a text means, so it is the tool's.

use crate::fs::R;
use crate::js::{decode_uri, encode_uri};
use crate::path::{resolve, WIN};
use crate::run::Env;
use crate::{bail, re};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Local, Github, Gitlab, Git, WellKnown, Download }
impl Kind {
    /// The lock files' `sourceType`.
    pub fn name(self) -> &'static str { match self { Kind::Local => "local", Kind::Github => "github", Kind::Gitlab => "gitlab", Kind::Git => "git", Kind::WellKnown => "well-known", Kind::Download => "download" } }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Source {
    pub kind: Kind,
    /// What is cloned or fetched; for a local folder, its full path.
    pub url: String,
    pub git_ref: Option<String>,
    pub subpath: Option<String>,
    /// The skill the source itself names (`owner/repo@skill`).
    pub skill: Option<String>,
}
impl Source {
    fn new(kind: Kind, url: impl Into<String>) -> Self { Source { kind, url: url.into(), git_ref: None, subpath: None, skill: None } }
    /// `buildParsedSource`: empty parts count as absent.
    fn build(kind: Kind, url: String, git_ref: Option<String>, subpath: Option<String>, skill: Option<String>) -> Self {
        let some = |s: Option<String>| s.filter(|s| !s.is_empty());
        Source { kind, url, git_ref: some(git_ref), subpath: some(subpath), skill: some(skill) }
    }
    /// `getOwnerRepo`: the path of the URL without `.git`, when it has two parts or more.
    pub fn owner_repo(&self) -> Option<String> {
        if matches!(self.kind, Kind::Local | Kind::Download) { return None }
        let path = match re!(r"^git@[^:]+:(.+)$").captures(&self.url) {
            Some(c) => c[1].to_string(),
            None if re!(r"^(?:ssh|https?)://").is_match(&self.url) => url::Url::parse(&self.url).ok()?.path().get(1..)?.to_string(),
            None => return None,
        };
        let path = path.strip_suffix(".git").map_or(path.clone(), String::from);
        path.contains('/').then_some(path)
    }
    /// `withCanonicalGitHubRepo`: the same source under the name GitHub gives the repo.
    pub fn renamed(mut self, full_name: &str) -> Self {
        if self.kind == Kind::Github && self.owner_repo().as_deref() != Some(full_name) { self.url = format!("https://github.com/{full_name}.git") }
        self
    }
}

/// `getGitHubHost`: `GH_HOST` when it is a plain host name.
pub fn github_host(env: &Env) -> String {
    let default = || "github.com".to_string();
    let Some(host) = env.get("GH_HOST").map(crate::js::trim).filter(|h| !h.is_empty()) else { return default() };
    let Ok(u) = url::Url::parse(&format!("https://{host}")) else { return default() };
    if !u.username().is_empty() || u.password().is_some_and(|p| !p.is_empty()) || u.port().is_some() || u.path() != "/" || u.query().is_some_and(|q| !q.is_empty()) || u.fragment().is_some_and(|q| !q.is_empty()) { return default() }
    let name = u.host_str().unwrap_or("");
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.len() <= 253 && re!(r"(?i)^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$").is_match(name) { name.into() } else { default() }
}
/// `isGitHubHost`: github.com, or `GH_HOST`.
pub fn is_github_host(host: &str, env: &Env) -> bool {
    let h = host.to_lowercase();
    let h = h.strip_suffix('.').unwrap_or(&h);
    h == "github.com" || h == github_host(env).to_lowercase()
}
/// `URL.host`: the name, and the port unless it is the scheme's own.
pub fn host_of(u: &url::Url) -> String { let h = u.host_str().unwrap_or(""); u.port().map_or_else(|| h.to_string(), |p| format!("{h}:{p}")) }

/// `sanitizeSubpath`.
fn subpath_ok(p: String) -> R<String> {
    if p.replace('\\', "/").split('/').any(|s| s == "..") { return Err(crate::coded!(SKILLS_UNSAFE_SUBPATH, "Unsafe subpath: \"{p}\" contains path traversal segments. Subpaths must not contain \"..\" components.")) }
    Ok(p)
}

/// `splitWebUrl`'s answer: a web address cut by hand, so an odd one still reads.
struct Web { origin: String, host: String, hostname: String, segments: Vec<String> }
fn split_web(input: &str, need_scheme: bool) -> Option<Web> {
    let c = re!(r"(?i)^(?:(https?)://)?([^/?#]*)([^?#]*)").captures(input)?;
    let (scheme, authority) = (c.get(1).map(|m| m.as_str().to_lowercase()), &c[2]);
    if authority.is_empty() || (need_scheme && scheme.is_none()) { return None }
    let host = re!(r"^[^@]*@").replace(authority, "").to_lowercase();
    Some(Web {
        origin: format!("{}://{authority}", scheme.as_deref().unwrap_or("https")),
        hostname: re!(r":[0-9]*$").replace(&host, "").into_owned(),
        host,
        segments: c[3].split('/').filter(|s| !s.is_empty()).map(String::from).collect(),
    })
}
fn on_host(input: &str, host: &str) -> Option<Web> { split_web(input, false).filter(|u| u.hostname == host || u.hostname == format!("www.{host}")) }
fn no_git(s: &str) -> &str { s.strip_suffix(".git").unwrap_or(s) }

/// The part after `#`: a ref, a skill, or `ref@skill`.
#[derive(Clone, Default)]
struct Fragment { git_ref: Option<String>, skill: Option<String> }

/// `treeRefAndSubpath`: the first segment is the ref, whole; a branch named `a/b` is written `a%2Fb`.
fn tree_parts(segments: &[String]) -> R<(String, Option<String>)> {
    let d: Vec<String> = segments.iter().map(|s| decode_uri(s)).collect();
    Ok((d[0].clone(), if d.len() > 1 { Some(subpath_ok(d[1..].join("/"))?) } else { None }))
}
fn github_web(u: &Web, kind: Kind, f: &Fragment) -> R<Option<Source>> {
    let (Some(owner), Some(repo)) = (u.segments.first(), u.segments.get(1).map(|r| no_git(r)).filter(|r| !r.is_empty())) else { return Ok(None) };
    let (git_ref, sub) = if u.segments.get(2).is_some_and(|m| m == "tree") && u.segments.len() > 3 { let (r, s) = tree_parts(&u.segments[3..])?; (Some(r), s) } else { (f.git_ref.clone(), None) };
    let origin = if kind == Kind::Github { "https://github.com" } else { &u.origin };
    Ok(Some(Source::build(kind, format!("{origin}/{owner}/{repo}.git"), git_ref, sub, f.skill.clone())))
}
fn gitlab_web(u: &Web, any_page: bool, f: &Fragment) -> R<Option<Source>> {
    let s = &u.segments;
    let dash = s.iter().position(|p| p == "-");
    let repo = &s[..dash.unwrap_or(s.len())];
    let tree_at = dash.filter(|&d| d > 0 && s.get(d + 1).is_some_and(|t| t == "tree") && s.len() > d + 2);
    if tree_at.is_none() && !(any_page && repo.len() >= 2) { return Ok(None) }
    let (git_ref, sub) = match tree_at { Some(d) => { let (r, p) = tree_parts(&s[d + 2..])?; (Some(r), p) } None => (f.git_ref.clone(), None) };
    Ok(Some(Source::build(Kind::Gitlab, format!("{}/{}.git", u.origin, no_git(&repo.join("/"))), git_ref, sub, f.skill.clone())))
}

/// `matchMirroredRepoPath`: a proxy that has a github.com or gitlab.com address in its own path. (Base, ref, subpath.)
fn mirrored(pathname: &str) -> Option<(String, Option<String>, Option<String>)> {
    let h = re!(r"(?i)^(/(?:.*?/)?(?:https?://?)?(?:www\.)?(github|gitlab)\.com)(/.*)$").captures(pathname)?;
    let m = if h[2].eq_ignore_ascii_case("github") { re!(r"^(/[^/]+/[^/]+?)(?:\.git)?(?:/tree/([^/]+)(?:/(.+?))?)?/?$").captures(h.get(3)?.as_str())? } else { re!(r"^(/[^/]+(?:/[^/]+)*?/[^/]+?)(?:\.git)?(?:/-/tree/([^/]+)(?:/(.+?))?)?/?$").captures(h.get(3)?.as_str())? };
    let part = |i: usize| m.get(i).map(|x| x.as_str().to_string());
    Some((format!("{}{}", &h[1], &m[1]), part(2), part(3)))
}
fn mirrored_source(input: &str, f: &Fragment) -> R<Option<Source>> {
    if !re!(r"(?i)^https?://").is_match(input) { return Ok(None) }
    let Ok(mut u) = url::Url::parse(input) else { return Ok(None) };
    let Some((base, git_ref, sub)) = mirrored(u.path()) else { return Ok(None) };
    u.set_path(&format!("{base}.git"));
    u.set_query(None);
    u.set_fragment(None);
    let sub = sub.map(|s| subpath_ok(decode_uri(&s))).transpose()?;
    Ok(Some(Source::build(Kind::Git, u.to_string(), git_ref.map(|r| decode_uri(&r)).or(f.git_ref.clone()), sub, f.skill.clone())))
}
fn azure_source(input: &str, f: &Fragment) -> R<Option<Source>> {
    if !re!(r"^https?://").is_match(input) { return Ok(None) }
    let Ok(u) = url::Url::parse(input) else { return Ok(None) };
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    let Some(at) = segs.iter().position(|s| *s == "_git").filter(|&i| i + 1 < segs.len()) else { return Ok(None) };
    let repo = no_git(segs[at + 1]);
    if repo.is_empty() { return Ok(None) }
    let path: Vec<String> = segs[..at].iter().chain([&"_git", &repo]).map(|s| encode_uri(&decode_uri(s))).collect();
    let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    let version = param("version").and_then(|v| re!(r"(?i)^(?:GB|GT)(.+)$").captures(&v).map(|c| c[1].to_string()));
    let sub = param("path").filter(|p| !p.is_empty()).map(|p| subpath_ok(p.trim_start_matches('/').into())).transpose()?;
    Ok(Some(Source::build(Kind::Git, format!("{}://{}/{}", u.scheme(), host_of(&u), path.join("/")), version.or(f.git_ref.clone()), sub, f.skill.clone())))
}

fn is_local(input: &str) -> bool { crate::path::is_absolute(input) || re!(r"^(?:\.\.?$|\.\.?/|[a-zA-Z]:[/\\])").is_match(input) || (WIN && re!(r"^\.\.?\\").is_match(input)) }

/// `looksLikeGitSource`: whether a `#` after this text starts a ref.
fn looks_git(input: &str, env: &Env) -> bool {
    if re!(r"(?i)^(?:github:|gitlab:|git@|ssh://|https?://.+\.git(?:$|[/?]))").is_match(input) { return true }
    if re!(r"^https?://").is_match(input) && let Ok(u) = url::Url::parse(input) {
        let path = u.path();
        if is_github_host(&host_of(&u), env) || u.host_str() == Some("www.github.com") { return re!(r"^/[^/]+/[^/]+(?:\.git)?(?:/tree/[^/]+(?:/.*)?)?/?$").is_match(path) }
        if matches!(u.host_str(), Some("gitlab.com" | "www.gitlab.com")) { return re!(r"^/.+?/[^/]+(?:\.git)?(?:/-/tree/[^/]+(?:/.*)?)?/?$").is_match(path) }
        if re!(r"^/.+?/-/tree/[^/]+(?:/.*)?$").is_match(path) || mirrored(path).is_some() { return true }
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.iter().position(|s| *s == "_git").is_some_and(|i| i + 1 < segs.len()) { return true }
    }
    !input.contains(':') && !input.starts_with(['.', '/']) && re!(r"^([^/]+)/([^/]+)(?:/(.+)|@(.+))?$").is_match(input)
}
/// `parseFragmentRef`.
fn split_fragment<'a>(input: &'a str, env: &Env) -> (&'a str, Fragment) {
    let Some((before, frag)) = input.split_once('#') else { return (input, Fragment::default()) };
    if frag.is_empty() || !looks_git(before, env) { return (input, Fragment::default()) }
    let some = |s: &str| (!s.is_empty()).then(|| decode_uri(s));
    match frag.split_once('@') { None => (before, Fragment { git_ref: some(frag), skill: None }), Some((r, s)) => (before, Fragment { git_ref: some(r), skill: some(s) }) }
}

/// `hasGitHubRootFragmentRef`: `github.com/owner/repo#ref`.
pub fn root_ref(input: &str, env: &Env) -> bool {
    let (bare, f) = split_fragment(input, env);
    f.git_ref.is_some_and(|r| !r.is_empty()) && on_host(bare, "github.com").is_some_and(|u| u.segments.len() == 2 && !u.segments[1].to_lowercase().ends_with(".git"))
}
/// `mayHaveUnencodedRefSlash`: a `/tree/a/b` whose branch may be `a/b` rather than `a`.
pub fn slash_in_ref(input: &str, cwd: &str, env: &Env) -> R<bool> {
    let bare = split_fragment(input, env).0;
    let s = source(bare, cwd, env, None)?;
    let Some(r) = s.git_ref.filter(|r| s.subpath.is_some() && !r.contains('/') && !crate::pat::sha(r)) else { return Ok(false) };
    if !re!(r"(?i)^https?:").is_match(&s.url) { return Ok(false) }
    let l = split_web(bare, false).map_or_else(Vec::new, |u| u.segments);
    Ok((0..l.len()).any(|i| l[i] == "tree" && l.get(i + 1).map_or(String::new(), |n| decode_uri(n)) == r))
}

/// `isVersionPin`: `owner/repo@v1.2.0` and `owner/repo@<commit>` name a ref, not a skill.
fn is_version(v: &str) -> bool { re!(r"^v?[0-9]+(?:\.[0-9]+)+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$").is_match(v) || crate::pat::sha(v) }

fn is_hosted_file(input: &str) -> bool {
    let Ok(u) = url::Url::parse(input) else { return false };
    match u.host_str().unwrap_or("").to_lowercase().as_str() {
        "raw.githubusercontent.com" | "codeload.github.com" | "objects.githubusercontent.com" => true,
        "github.com" => re!(r"^/[^/]+/[^/]+/(?:archive/|raw/|releases/(?:download/|latest/download/))").is_match(u.path()),
        "gitlab.com" => re!(r"/-/(?:archive|raw)/").is_match(u.path()),
        _ => false,
    }
}
fn is_website(input: &str) -> bool {
    re!(r"^https?://").is_match(input) && !input.ends_with(".git") && url::Url::parse(input).is_ok_and(|u| !matches!(u.host_str(), Some("github.com" | "gitlab.com" | "raw.githubusercontent.com")))
}
fn is_bare_domain(input: &str) -> bool {
    !input.to_lowercase().ends_with(".git") && re!(r"(?i)^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)*\.(?:[a-z]{2,}|xn--[a-z0-9-]{2,})(?::[0-9]+)?$").is_match(input) && is_website(&format!("https://{input}"))
}
fn exists_here(input: &str, cwd: &str) -> bool { [input.to_string(), format!("{input}.git")].iter().any(|n| crate::disk::symlink_metadata(resolve(&[cwd, n])).is_ok()) }

/// `parseSource`. `host`: where `owner/repo` lives, when that isn't `GH_HOST`'s to say.
pub fn source(input: &str, cwd: &str, env: &Env, host: Option<&str>) -> R<Source> {
    if is_local(input) { return Ok(Source::new(Kind::Local, resolve(&[cwd, input]))) }
    let (bare, f) = split_fragment(input, env);
    let input = match bare { "coinbase/agentWallet" => "coinbase/agentic-wallet-skills", "vercel-labs/vercel-skills" => "vercel-labs/agent-skills", other => other };
    if let Some(c) = re!(r"^(github|gitlab):(.+)$").captures(input) {
        let base = if &c[1] == "gitlab" { format!("https://gitlab.com/{}", &c[2]) } else { c[2].to_string() };
        let frag = if f.git_ref.is_none() && f.skill.is_none() { String::new() } else { format!("#{}{}", f.git_ref.as_deref().map_or(String::new(), encode_uri), f.skill.as_deref().map_or(String::new(), |s| format!("@{}", encode_uri(s)))) };
        return source(&format!("{base}{frag}"), cwd, env, host);
    }
    if is_hosted_file(input) { return Ok(Source::new(Kind::Download, input)) }
    if let Some(u) = split_web(input, true).filter(|u| u.host != "github.com" && is_github_host(&u.host, env)) && let Some(s) = github_web(&u, Kind::Git, &f)? { return Ok(s) }
    if let Some(c) = re!(r"^git@([^:]+):([^/]+)/([^/]+?)(?:\.git)?/tree/([^/]+(?:/.+)?)$").captures(input) && is_github_host(&c[1], env) {
        let (git_ref, sub) = tree_parts(&c[4].split('/').map(String::from).collect::<Vec<_>>())?;
        return Ok(Source::build(Kind::Git, format!("git@{}:{}/{}.git", &c[1], &c[2], &c[3]), Some(git_ref), sub, f.skill));
    }
    if let Some(u) = on_host(input, "github.com") && let Some(s) = github_web(&u, Kind::Github, &f)? { return Ok(s) }
    let gitlab = on_host(input, "gitlab.com").map(|u| Web { origin: "https://gitlab.com".into(), ..u });
    let any_page = gitlab.is_some();
    if let Some(u) = gitlab.or_else(|| split_web(input, true)) && let Some(s) = gitlab_web(&u, any_page, &f)? { return Ok(s) }
    if let Some(s) = mirrored_source(input, &f)? { return Ok(s) }
    if let Some(s) = azure_source(input, &f)? { return Ok(s) }
    if !input.contains(':') && !input.starts_with(['.', '/']) {
        let host = host.map_or_else(|| github_host(env), String::from);
        let kind = if host == "github.com" { Kind::Github } else { Kind::Git };
        if let Some(c) = re!(r"^([^/]+)/([^/@]+?)(?:\.git)?@(.+)$").captures(input) {
            let url = format!("https://{host}/{}/{}.git", &c[1], &c[2]);
            if f.git_ref.is_none() && f.skill.is_none() && is_version(&c[3]) { return Ok(Source { git_ref: Some(c[3].into()), ..Source::new(kind, url) }) }
            return Ok(Source::build(kind, url, f.git_ref, None, f.skill.or_else(|| Some(c[3].into()))));
        }
        if let Some(c) = re!(r"^([^/]+)/([^/]+?)(?:\.git)?(?:/(.+?))?/?$").captures(input) {
            let sub = c.get(3).map(|m| subpath_ok(m.as_str().into())).transpose()?;
            return Ok(Source::build(kind, format!("https://{host}/{}/{}.git", &c[1], &c[2]), f.git_ref, sub, f.skill));
        }
    }
    if is_website(input) { return Ok(Source::new(Kind::WellKnown, input)) }
    if is_bare_domain(input) && !exists_here(input, cwd) { return Ok(Source::new(Kind::WellKnown, format!("https://{input}"))) }
    Ok(Source::build(Kind::Git, input.into(), f.git_ref, None, f.skill))
}

/// `parseAddSource`: also `https://site#@skill`, for a website.
pub fn add_source(input: &str, cwd: &str, env: &Env) -> R<Source> {
    if let Some(c) = re!(r"^(https?://[^#]+)#@((?s:.*))$").captures(input) {
        let s = source(&c[1], cwd, env, None)?;
        if s.kind == Kind::WellKnown {
            let skill = decode_uri(&c[2]);
            if crate::js::trim(&skill).is_empty() || skill.contains(|ch: char| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')) { bail!("#@skill must be a nonempty skill selector without control characters or line breaks") }
            return Ok(Source { skill: Some(skill), ..s });
        }
    }
    source(input, cwd, env, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    /// tests/data/sources.json: texts, and what skills@1.12.2's own parser answers for each (tests/golden.e2e.ts).
    #[test]
    fn every_source_reads_as_the_tool_reads_it() {
        let file = crate::json::parse(include_str!("../tests/data/sources.json")).unwrap();
        let mut wrong = Vec::new();
        for case in file.as_arr().unwrap() {
            let [ask, want] = case.as_arr().unwrap() else { panic!("a pair") };
            let part = |i: usize| ask.as_arr().unwrap()[i].as_str().unwrap();
            if WIN && part(0).contains('\\') { continue }
            let env = Env::default().with("GH_HOST", part(1));
            let got: Json = match add_source(part(0), "/nowhere", &env) {
                Err(e) => e.msg.into(),
                Ok(s) => vec![s.kind.name().to_string(), if s.kind == Kind::Local { String::new() } else { s.url }, s.git_ref.unwrap_or_default(), s.subpath.unwrap_or_default(), s.skill.unwrap_or_default()].into(),
            };
            if got != *want { wrong.push(format!("{} [{}]\n  ours   {}\n  theirs {}", part(0), part(1), got.stringify(""), want.stringify(""))) }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
