//! What a lock entry says about where its skill came from, written as a
//! source again: to clone, to install from, to compare with `--source`.

use crate::cx::Cx;
use crate::fs::R;
use crate::js::encode_uri;
use crate::json::Json;
use crate::parse::{self, Kind, Source};
use crate::{pat, re};

/// A text field that isn't empty.
pub fn text<'a>(e: &'a Json, k: &str) -> Option<&'a str> { e.get(k).and_then(Json::as_str).filter(|s| !s.is_empty()) }
pub fn is_git(e: &Json) -> bool { matches!(text(e, "sourceType"), Some("github" | "gitlab" | "git")) }
fn generic(e: &Json) -> bool { matches!(text(e, "sourceType"), Some("git" | "gitlab")) }
/// `sourceNameOf`: its name where it comes from.
pub fn source_name<'a>(e: &'a Json, name: &'a str) -> &'a str { e.get("skillName").and_then(Json::as_str).unwrap_or(name) }
/// `sourceUrl || source`.
pub fn address(e: &Json) -> &str { text(e, "sourceUrl").or(text(e, "source")).unwrap_or("") }
/// `trackedGitSourceKey`.
pub fn key(e: &Json) -> String { format!("{}\n{}\n{}", text(e, "sourceType").unwrap_or("undefined"), address(e), text(e, "ref").unwrap_or("")) }

fn bare(s: &str) -> bool { !s.contains(':') && !s.starts_with(['.', '/']) }
/// `deriveSkillFolder`.
fn folder(path: &str) -> String {
    let p = tidy(path);
    let p = re!(r"(?i)(?:^|/)skill\.md$").replace(&p, "");
    p.strip_suffix('/').unwrap_or(&p).into()
}
/// `normalizeSkillPath`.
pub fn tidy(path: &str) -> String { re!("/+").replace_all(&path.replace('\\', "/"), "/").into() }
/// `supportsAppendedSubpath`.
fn takes_subpath(s: &str, path: &str) -> bool {
    if path.contains('#') || s.starts_with("git@") || s.starts_with("ssh://") || s.ends_with(".git") { return false }
    if s.starts_with("http://") || s.starts_with("https://") { return url::Url::parse(s).is_ok_and(|u| u.host_str() == Some("github.com")) }
    true
}
/// `normalizeGitHubSource`: `owner/repo`, lowercase, when it is on GitHub.
fn github_name(s: &str, shorthand: bool) -> Option<String> {
    let full = re!(r"(?i)^git@github\.com:").replace(s, "ssh://git@github.com/");
    let full = re!(r"(?i)^(?:www\.)?github\.com/").replace(&full, "https://github.com/");
    let path = match url::Url::parse(&full) {
        Ok(u) => {
            let host = u.host_str().unwrap_or("").to_lowercase();
            let over_https = u.scheme() == "ssh" && host == "ssh.github.com" && u.port() == Some(443);
            let usual = matches!(host.as_str(), "github.com" | "www.github.com") && matches!(u.scheme(), "http" | "https" | "ssh") && (u.port().is_none() || u.scheme() == "ssh" && u.port() == Some(22));
            if !usual && !over_https || u.query().is_some_and(|q| !q.is_empty()) || u.fragment().is_some_and(|q| !q.is_empty()) { return None }
            u.path().get(1..).unwrap_or("").to_string()
        }
        Err(_) if shorthand => s.to_string(),
        Err(_) => return None,
    };
    let name = re!(r"(?i)\.git$").replace(path.strip_suffix('/').unwrap_or(&path), "").into_owned();
    pat::api_repo(&name).then(|| name.to_lowercase())
}
/// `matchesUpdateSource`: whether `--source` means this entry.
pub fn matches(cx: &Cx, e: &Json, source: Option<&str>) -> R<bool> {
    let Some(s) = source else { return Ok(true) };
    let raw = |k: &str| e.get(k).and_then(Json::as_str);
    if raw("sourceUrl") == Some(s) || raw("sourceBaseUrl") == Some(s) { return Ok(true) }
    if !(generic(e) && bare(s)) && raw("source") == Some(s) { return Ok(true) }
    let own = address(e);
    if matches!(text(e, "sourceType"), Some("github" | "git")) && text(e, "source").is_some() && let Some(repo) = github_name(own, text(e, "sourceType") == Some("github")) { return Ok(github_name(s, true) == Some(repo)) }
    if generic(e) && re!(r"(?i)^https?://").is_match(s) {
        let p = parse::source(s, &cx.cwd, &cx.env, None)?;
        return Ok(Some(p.kind.name()) == text(e, "sourceType") && p.git_ref.is_none() && p.subpath.is_none() && p.skill.is_none() && p.url == own);
    }
    Ok(false)
}
/// `formatSourceInput`.
pub fn with_ref(s: &str, git_ref: Option<&str>) -> String { git_ref.map_or_else(|| s.into(), |r| format!("{s}#{}", encode_uri(r))) }
/// `buildGitHubCompareUrl`.
pub fn compare_url(clone: &str, was: Option<&str>, is: Option<&str>) -> Option<String> {
    let (a, b) = (was?, is?);
    if a == b || !pat::sha(a) || !pat::sha(b) { return None }
    github_name(clone, false).map(|r| format!("https://github.com/{r}/compare/{a}..{b}"))
}
/// `getLocalSource`: None when a generic Git entry only has a shorthand, which could be anywhere.
fn local_source(e: &Json) -> Option<&str> { text(e, "sourceUrl").or_else(|| if generic(e) && bare(text(e, "source").unwrap_or("")) { None } else { text(e, "source") }) }
/// `getSourceForEntry`.
fn entry_source(e: &Json, prefer_url: bool) -> Option<&str> {
    if text(e, "sourceType").is_some_and(|t| t != "github") { return local_source(e) }
    text(e, "sourceUrl").filter(|_| prefer_url).or(text(e, "source"))
}
fn with_path(s: Option<&str>, path: Option<&str>, git_ref: Option<&str>) -> Option<String> {
    let s = s?;
    let Some(p) = path.filter(|p| takes_subpath(s, p)) else { return Some(with_ref(s, git_ref)) };
    let f = folder(p);
    Some(with_ref(&if f.is_empty() { s.to_string() } else { format!("{s}/{f}") }, git_ref))
}
/// `buildLocalCloneSource`.
pub fn clone_url(e: &Json) -> Option<String> {
    let s = local_source(e)?;
    Some(if text(e, "sourceType") == Some("github") && bare(s) { format!("https://github.com/{}.git", s.strip_suffix(".git").unwrap_or(s)) } else { s.into() })
}
/// `shouldUseFullDepthForUpdate`.
pub fn full_depth(e: &Json) -> bool { text(e, "skillPath").is_some_and(|p| entry_source(e, false).is_some_and(|s| !takes_subpath(s, p))) }
/// `lockedSubpathForUpdate`.
pub fn subpath(e: &Json) -> Option<String> { text(e, "skillPath").filter(|_| full_depth(e)).map(folder).filter(|f| !f.is_empty()) }
/// `buildUpdateInstallSource`.
pub fn update_source(e: &Json) -> Option<String> { let p = text(e, "skillPath"); with_path(entry_source(e, p.is_none()), p, text(e, "ref")) }
/// `buildLocalUpdateSource`: `at` in place of the entry's own ref.
pub fn project_source(e: &Json, at: Option<&str>) -> Option<String> { with_path(local_source(e), text(e, "skillPath"), at.or(text(e, "ref"))) }

/// `shellQuote`: `value` as one word for a shell; None when it can't be written safely.
fn quoted(value: &str, windows: bool) -> Option<String> {
    if value.contains(['\t', '\r', '\n', '\u{2028}', '\u{2029}']) { return None }
    let t = crate::discover::strip_escapes(value);
    if t.is_empty() { return None }
    if re!(r"^[A-Za-z0-9_./][A-Za-z0-9_./:@+-]*$").is_match(&t) { return Some(t) }
    if !windows { return Some(format!("'{}'", t.replace('\'', r"'\''"))) }
    (re!(r"^[\p{L}\p{N}\p{M} ._:/@+#'\\-]+$").is_match(&t) && !t.ends_with('\\')).then(|| format!("\"{t}\""))
}
/// `quoteReinstallArg`: nor when it would be read as a flag or as everything.
fn word(value: &str, windows: bool) -> Option<String> { let t = crate::discover::strip_escapes(value); if t.starts_with('-') || t == "*" { None } else { quoted(value, windows) } }
/// `buildReinstallCommands`: the commands that install these skills again, and the names they leave out.
pub fn again(source: &str, skills: &[(&str, &Json)], global: bool) -> (Vec<String>, Vec<String>) { again_on(source, skills, global, cfg!(windows)) }
fn again_on(source: &str, skills: &[(&str, &Json)], global: bool, windows: bool) -> (Vec<String>, Vec<String>) {
    let Some(from) = word(source, windows) else { return (vec![], skills.iter().map(|(n, _)| n.to_string()).collect()) };
    let mut groups: Vec<(Option<&str>, Vec<(&str, &Json)>)> = Vec::new();
    for x in skills {
        let mode = text(x.1, "installMode");
        let alone = text(x.1, "skillName").is_some();
        match groups.iter_mut().find(|(m, l)| !alone && *m == mode && text(l[0].1, "skillName").is_none()) { Some(g) => g.1.push(*x), None => groups.push((mode, vec![*x])) }
    }
    let (mut commands, mut left) = (Vec::new(), Vec::new());
    for (mode, l) in groups {
        let rename = match text(l[0].1, "skillName") { Some(_) => match word(l[0].0, windows) { Some(n) => format!(" --rename {n}"), None => { left.push(l[0].0.to_string()); continue } }, None => String::new() };
        let mut names = Vec::new();
        for (n, e) in l { match word(source_name(e, n), windows) { Some(w) => names.push(w), None => left.push(n.to_string()) } }
        if names.is_empty() { continue }
        commands.push(format!("skills add {from} --skill {}{rename}{}{} -y", names.join(" "), if mode == Some("copy") { " --copy" } else { "" }, if global { " -g" } else { "" }));
    }
    (commands, left)
}

/// A repo to clone, by its address alone.
pub fn repo(e: &Json, url: &str) -> Source {
    let kind = match text(e, "sourceType") { Some("github") => Kind::Github, Some("gitlab") => Kind::Gitlab, _ => Kind::Git };
    Source { kind, url: url.into(), git_ref: text(e, "ref").map(String::from), subpath: None, skill: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obj;

    #[test]
    fn a_command_to_install_again_is_safe_to_paste() {
        let (plain, renamed, copied): (Json, Json, Json) = (obj! {}.into(), obj! { "skillName" => "theirs" }.into(), obj! { "installMode" => "copy" }.into());
        let on = |source: &str, l: &[(&str, &Json)], windows| again_on(source, l, false, windows);
        assert_eq!(on("o/r", &[("a", &plain), ("b", &renamed), ("c", &plain), ("d", &copied)], false).0, ["skills add o/r --skill a c -y", "skills add o/r --skill theirs --rename b -y", "skills add o/r --skill d --copy -y"]);
        assert_eq!(on("o/r#a b", &[("it's", &plain)], false).0, [r"skills add 'o/r#a b' --skill 'it'\''s' -y"]);
        assert_eq!(on("o/r#a b", &[("it's", &plain)], true).0, [r#"skills add "o/r#a b" --skill "it's" -y"#]);
        assert_eq!(on("o/r", &[("$(x)", &plain), ("--all", &plain), ("*", &plain)], true), (vec![], vec!["$(x)".to_string(), "--all".into(), "*".into()]));
    }
}
