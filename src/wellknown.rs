//! Skills a website publishes in `/.well-known/agent-skills/index.json`, or
//! the older `/.well-known/skills/`: the index found and checked, and each
//! skill's files fetched whole (`WellKnownProvider`).

use std::time::Duration;

use sha2::{Digest, Sha256};
use url::Url;

use crate::archive::{self, File, Files, Limits};
use crate::ui::each;
use crate::cx::Cx;
use crate::discover::{is_internal, sanitize_metadata, Skill};
use crate::fs::{Error, R};
use crate::http::Failed;
use crate::json::Json;
use crate::{coded, join};

const SCHEMA: &str = "https://schemas.agentskills.io/discovery/0.2.0/schema.json";
const PATHS: [&str; 2] = [".well-known/agent-skills", ".well-known/skills"];
const MAX_UNPACKED: u64 = 52_428_800;
const MAX_MD: u64 = 2_097_152;
const FILE_TIME: Duration = Duration::from_secs(30);

/// One skill a site offers.
pub struct Site {
    pub name: String,
    pub description: String,
    pub content: String,
    /// The name in the index: what it is installed as.
    pub install_name: String,
    pub source_url: String,
    pub metadata: Option<Json>,
    pub files: Files,
    /// The index's own entry for it.
    pub entry: Json,
    /// Every file it lists.
    pub paths: Vec<String>,
    /// The folder the rest of its files are fetched from, when they haven't been yet.
    rest: Option<String>,
}

/// An index entry, checked.
pub struct Entry { json: Json, pub name: String, /** 0.2.0: the file or archive to fetch. Before: the skill's folder. */ url: String, pub v2: bool }
impl Entry {
    fn text(&self, k: &str) -> &str { self.json.get(k).and_then(Json::as_str).unwrap_or("") }
    pub fn digest(&self) -> &str { self.text("digest") }
    /// `wellKnownEntrySourceUrl`.
    pub fn source_url(&self) -> String { if self.v2 { self.url.clone() } else { format!("{}/SKILL.md", self.url) } }
    /// `fetchSkillByEntry`: the skill whole.
    pub fn fetch(&self, cx: &Cx) -> R<Option<Site>> { let mut s = fetch(cx, self)?; if let Some(s) = &mut s { s.load(cx)? } Ok(s) }
}
/// `fetchIndex`, asked for an update check: what the first index lists.
pub fn index(cx: &Cx, url: &str) -> R<Option<Vec<Entry>>> { Ok(candidates(cx, url, cx.max_index.unwrap_or(1_048_576), true)?.into_iter().next().map(|c| c.entries)) }
struct Candidate { base: String, entries: Vec<Entry> }

/// What `wellKnown.maxIndexSize` may be.
pub const SIZE: &str = "a positive byte size up to 64MiB (e.g. 8MiB, 512KiB, or 2097152)";
pub fn parse_size(v: &Json) -> Option<u64> {
    let ok = |n: f64| (n > 0.0 && n <= 67_108_864.0).then_some(n);
    if let Some(n) = v.as_num() { return ok(n).filter(|n| n.fract() == 0.0).map(|n| n as u64) }
    let c = re!(r"(?i)^([0-9]+(?:\.[0-9]+)?)\s*([a-z]+)?$").captures(crate::js::trim(v.as_str()?))?;
    let amount: f64 = c[1].parse().ok()?;
    let unit = match c.get(2).map(|u| u.as_str().to_lowercase()).as_deref() { None | Some("b") => 1.0, Some("kb") => 1e3, Some("kib") => 1024.0, Some("mb") => 1e6, Some("mib") => 1_048_576.0, Some("gb") => 1e9, Some("gib") => 1_073_741_824.0, _ => return None };
    if unit == 1.0 && amount.fract() != 0.0 { return None }
    ok(amount * unit).map(|n| n as u64).filter(|n| *n > 0)
}
fn size_words(n: u64) -> String { for (unit, by) in [("GiB", 1u64 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)] { if n.is_multiple_of(by) { return format!("{} {unit}", n / by) } } format!("{n} bytes") }

/// `getSkillsShPackPath`: a pack's page on skills.sh.
fn pack_path(u: &Url) -> Option<&str> { if !matches!(u.host_str(), Some("skills.sh" | "www.skills.sh")) { return None } re!(r"^/p/[^/]+").find(u.path()).map(|m| m.as_str()) }
/// `isPackUrl`.
pub fn is_pack(url: &str) -> bool { Url::parse(url).is_ok_and(|u| pack_path(&u).is_some()) }
fn origin(u: &Url) -> String { format!("{}://{}", u.scheme(), crate::parse::host_of(u)) }
/// `getSourceIdentifier`: the site's name.
pub fn site_name(url: &str) -> String { Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h).to_string())).unwrap_or_else(|| "unknown".into()) }

fn base_fields(e: &Json) -> bool {
    let name = |n: &str| re!(r"^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$").is_match(n) && !n.contains("--");
    e.get("name").and_then(Json::as_str).is_some_and(name) && e.get("description").and_then(Json::as_str).is_some_and(|d| !d.is_empty())
}
/// `normalizeIndex`: what the index lists, or None when it isn't one.
fn entries(index: &Json, index_url: &str, path: &str) -> Option<Vec<Entry>> {
    let skills = index.get("skills")?.as_arr()?;
    let name = |e: &Json| e.get("name").and_then(Json::as_str).unwrap_or("").to_string();
    match index.get("$schema") {
        Some(Json::Str(s)) if s == SCHEMA => {
            let here = Url::parse(index_url).ok()?;
            let l: Vec<Entry> = skills.iter().filter_map(|e| {
                let t = |k: &str| e.get(k).and_then(Json::as_str).filter(|v| !v.is_empty());
                if !base_fields(e) || t("description")?.encode_utf16().count() > 1024 || !matches!(t("type")?, "skill-md" | "archive") || !re!(r"^sha256:[a-f0-9]{64}$").is_match(t("digest")?) { return None }
                let at = here.join(t("url")?).ok()?;
                (at.scheme() == "https" || at.scheme() == "http" && here.scheme() == "http").then(|| Entry { json: e.clone(), name: name(e), url: at.to_string(), v2: true })
            }).collect();
            (!l.is_empty()).then_some(l)
        }
        Some(_) => None,
        None => skills.iter().map(|e| {
            let files = e.get("files").and_then(Json::as_arr)?;
            let safe = |f: &Json| f.as_str().is_some_and(|f| !f.is_empty() && !re!(r"^[\\/]|\x00|\.\.").is_match(f));
            if !base_fields(e) || files.is_empty() || !files.iter().all(safe) || !files.iter().any(|f| f.as_str().is_some_and(|f| f.to_lowercase() == "skill.md")) { return None }
            Some(Entry { json: e.clone(), name: name(e), url: format!("{}/{path}/{}", index_url.strip_suffix(&format!("/{path}/index.json"))?.trim_end_matches('/'), name(e)), v2: false })
        }).collect(),
    }
}

/// `fetchIndexCandidates`: the page's own indexes, then the site's.
fn candidates(cx: &Cx, url: &str, max: u64, checking: bool) -> R<Vec<Candidate>> {
    let Ok(u) = Url::parse(url) else { return Ok(vec![]) };
    let base = u.path().strip_suffix('/').unwrap_or(u.path()).to_string();
    let (root, here) = (origin(&u), format!("{}{base}", origin(&u)));
    let is_pack_page = pack_path(&u) == Some(base.as_str());
    let tries: Vec<(String, String, &str)> = PATHS.iter().flat_map(|p| [Some((here.clone(), *p)), (!base.is_empty()).then(|| (root.clone(), *p))]).flatten().map(|(b, p)| (format!("{b}/{p}/index.json"), b, p)).collect();
    enum Probe { Found(Vec<Entry>), Limited, TooLarge, Nothing }
    let said = each(&tries, |(at, b, path)| {
        let head: &[(&str, &str)] = if checking { &[("X-Skills-Update-Check", "1")] } else { &[] };
        match cx.f.site(at, head, Duration::from_secs(10), max) {
            Err(Failed::TooLarge) => Probe::TooLarge,
            Err(_) => Probe::Nothing,
            Ok(r) if !r.ok() => if r.status == 429 && is_pack_page && *b == here { Probe::Limited } else { Probe::Nothing },
            Ok(r) => crate::json::parse(&r.text()).and_then(|j| entries(&j, at, path)).map_or(Probe::Nothing, Probe::Found),
        }
    });
    let mut found = Vec::new();
    let (mut limited, mut large_here, mut large) = (None, None, None);
    for ((at, b, _), p) in tries.iter().zip(said) {
        let too_large = || coded!(SKILLS_WELLKNOWN_INDEX_TOO_LARGE, "Well-known skills index at {at} is larger than the {} limit.", size_words(max)).fix("Set wellKnown.maxIndexSize to a larger value (for example `skills config set wellKnown.maxIndexSize 8MiB`).");
        match p {
            Probe::Found(entries) => found.push(Candidate { base: b.clone(), entries }),
            Probe::Limited => { limited.get_or_insert_with(|| coded!(SKILLS_WELLKNOWN_INDEX_RATE_LIMITED, "Well-known skills index at {at} was rate limited (HTTP 429).").fix("Wait for the rate limit to reset, then retry.")); }
            Probe::TooLarge => { if *b == here { &mut large_here } else { &mut large }.get_or_insert_with(too_large); }
            Probe::Nothing => {}
        }
    }
    let scoped = found.iter().any(|c| c.base == here);
    if let Some(e) = large_here.filter(|_| !scoped) { return Err(e) }
    if let Some(e) = large.filter(|_| found.is_empty()) { return Err(e) }
    if let Some(e) = limited.filter(|_| !scoped) { return Err(e) }
    Ok(found)
}

fn read(content: String, e: &Entry, source_url: String, files: Files, rest: Option<String>) -> Option<Site> {
    let data = crate::yaml::parse(&content).ok()?;
    let (name, description) = (sanitize_metadata(data.str("name")?), sanitize_metadata(data.str("description")?));
    let paths = if rest.is_some() { std::iter::once("SKILL.md".to_string()).chain(listed(&e.json)).collect() } else { files.0.iter().map(|f| f.path.clone()).collect() };
    Some(Site { name, description, content, install_name: e.name.clone(), source_url, metadata: data.get("metadata").filter(|m| matches!(m, Json::Obj(_) | Json::Arr(_))).cloned(), files, entry: e.json.clone(), paths, rest })
}
/// The files an older index lists besides SKILL.md.
fn listed(entry: &Json) -> Vec<String> { entry.get("files").and_then(Json::as_arr).unwrap_or(&[]).iter().filter_map(Json::as_str).filter(|f| f.to_lowercase() != "skill.md").map(String::from).collect() }
fn text(bytes: &[u8]) -> String { let t = String::from_utf8_lossy(bytes); t.strip_prefix('\u{feff}').unwrap_or(&t).into() }

fn fetch(cx: &Cx, e: &Entry) -> R<Option<Site>> {
    if !e.v2 {
        let at = format!("{}/SKILL.md", e.url);
        let Some(res) = cx.f.site(&at, &[], FILE_TIME, MAX_MD).ok().filter(|r| r.ok()) else { return Ok(None) };
        let content = text(&res.body);
        let files = Files(vec![File { path: "SKILL.md".into(), bytes: content.clone().into_bytes(), mode: 0o666 }]);
        return Ok(read(content, e, at, files, Some(e.url.clone())));
    }
    let ask = |head: &[(&str, &str)]| cx.f.site(&e.url, head, FILE_TIME, MAX_UNPACKED).ok().filter(|r| r.ok()).map(|r| { let d = format!("sha256:{}", hex(Sha256::digest(&r.body).as_slice())); (r, d) });
    let Some((mut res, mut digest)) = ask(&[]) else { return Ok(None) };
    let want = e.text("digest");
    if digest != want {
        let again = ask(&[("Accept-Encoding", "identity")]);
        if let Some((_, d)) = &again { digest = d.clone() }
        match again { Some((r, d)) if d == want => res = r, _ => return Err(coded!(SKILLS_WELLKNOWN_DIGEST_MISMATCH, "Digest mismatch for skill '{}': expected {want}, received {digest}.", e.name)) }
    }
    let mut files = if e.text("type") == "skill-md" { Files(vec![File { path: "SKILL.md".into(), bytes: res.body, mode: 0o666 }]) } else {
        let kind = res.header("content-type").unwrap_or("").to_string();
        match unpack(&res.body, &e.url, &kind) { Ok(f) => f, Err(_) => return Ok(None) }
    };
    let Some(md) = files.0.iter_mut().find(|f| f.path == "SKILL.md") else { return Ok(None) };
    let content = text(&md.bytes);
    md.bytes = content.clone().into_bytes();
    Ok(read(content, e, e.url.clone(), files, None))
}
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
/// `extractArchive`.
fn unpack(b: &[u8], url: &str, kind: &str) -> R<Files> {
    let limits = Limits { bytes: MAX_UNPACKED, files: 1000 };
    if kind.contains("application/zip") || re!(r"(?i)\.zip$").is_match(url) || b.starts_with(b"PK") { return archive::zip(b, &limits) }
    if re!(r"application/(?:x-)?gzip").is_match(kind) || re!(r"(?i)\.(?:tar\.gz|tgz)$").is_match(url) || b.starts_with(&[31, 139]) { return archive::site_tar_gz(b, &limits) }
    Err(coded!(SKILLS_ARCHIVE_UNSUPPORTED_FORMAT, "Unsupported archive format"))
}

/// `discoverSkills`: the skills at `url`; none when it has no index.
pub fn discover(cx: &Cx, url: &str, internal: bool, checking: bool) -> R<Vec<Site>> {
    let all = candidates(cx, url, cx.max_index.unwrap_or(1_048_576), checking)?;
    let scope = Url::parse(url).ok().map(|u| (u.path().strip_suffix('/').unwrap_or(u.path()).to_string(), origin(&u))).filter(|(p, _)| !p.is_empty());
    let count = all.len();
    let scoped: Vec<Candidate> = all.into_iter().filter(|c| scope.as_ref().is_none_or(|(_, root)| c.base != *root)).collect();
    let left_out = scoped.len() < count;
    for c in &scoped {
        let got = each(&c.entries, |e| fetch(cx, e)).into_iter().collect::<R<Vec<_>>>()?;
        let l: Vec<Site> = got.into_iter().flatten().filter(|s| internal || cx.internal() || !is_internal(s.metadata.as_ref())).collect();
        if !l.is_empty() { return Ok(l) }
    }
    if let Some((path, root)) = scope.filter(|_| left_out) {
        return Err(coded!(SKILLS_WELLKNOWN_SCOPE_NOT_FOUND, "No skills found for the scoped path '{path}' on {root}. Not falling back to the root skills index because that would install every skill the host publishes. Check the URL, or run 'skills add {root}' to install from the root index."));
    }
    Ok(vec![])
}
impl Site {
    /// `load`: the rest of its files.
    pub fn load(&mut self, cx: &Cx) -> R<()> {
        let Some(base) = self.rest.take() else { return Ok(()) };
        let left = MAX_UNPACKED.saturating_sub(self.content.len() as u64);
        let others = listed(&self.entry);
        let got = each(&others, |f| {
            let res = cx.f.site(&format!("{base}/{f}"), &[], FILE_TIME, left);
            match res { Ok(r) if r.ok() => Ok(r.body), r => Err(coded!(SKILLS_WELLKNOWN_FILE_FETCH_FAILED, "Failed to download \"{}\" for skill \"{}\"{} The skill cannot be installed without all listed files.", sanitize_metadata(f), sanitize_metadata(&self.install_name), r.map_or(".".into(), |r| format!(" (HTTP {}).", r.status)))) }
        });
        for (path, body) in others.into_iter().zip(got) { let bytes = body?; self.files.0.retain(|f| f.path != path); self.files.0.push(File { path, bytes, mode: 0o666 }) }
        if self.files.0.iter().map(|f| f.bytes.len() as u64).sum::<u64>() > MAX_UNPACKED { return Err(Error::from("too many bytes")) }
        Ok(())
    }
    /// `computeWellKnownSkillDigest`.
    pub fn digest(&self) -> String {
        if let Some(d) = self.entry.get("digest").and_then(Json::as_str).filter(|d| !d.is_empty()) { return d.into() }
        let mut l: Vec<&File> = self.files.0.iter().collect();
        l.sort_by(|a, b| crate::js::order(&a.path, &b.path));
        let mut h = Sha256::new();
        for f in l { h.update(&f.path); h.update([0]); h.update(&f.bytes); h.update([0]) }
        format!("sha256:{}", hex(h.finalize().as_slice()))
    }
    /// The skill as the installer takes it, its files written under `dir`.
    pub fn skill(&self, dir: &str) -> R<Skill> {
        let path = join!(dir, "skill");
        crate::download::write(&path, &self.files)?;
        Ok(Skill { name: self.install_name.clone(), description: self.description.clone(), path, skill_md: "SKILL.md".into(), plugin_names: vec![], internal: is_internal(self.metadata.as_ref()), metadata: self.metadata.clone(), repo_path: None, link_root: None, renamed_from: None, whole: true, site: Some(Published { name: self.name.clone(), digest: self.digest(), url: self.source_url.clone() }) })
    }
}
/// What the lock files say of a website's skill.
#[derive(Clone, Debug)]
pub struct Published { /** What the site calls it, when it is installed under another name. */ pub name: String, pub digest: String, pub url: String }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_with_their_units() {
        let s = |t: &str| parse_size(&t.into());
        assert_eq!([s("8MiB"), s(" 1.5 kb "), s("2097152"), s("0.5"), s("65MiB"), s("1 tb"), parse_size(&1.5.into())], [Some(8 << 20), Some(1500), Some(2_097_152), None, None, None, None]);
        assert_eq!([size_words(1 << 20), size_words(1536), size_words(1500)], ["1 MiB", "1536 bytes", "1500 bytes"]);
    }
}
