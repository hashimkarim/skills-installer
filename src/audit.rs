//! What skills.sh's security audits say of a repo's skills (the audit chunk).
//! Only public repos are asked about.

use std::time::Duration;

use crate::cx::Cx;
use crate::discover::{sanitize_metadata, strip_escapes, Skill};
use crate::fs::Error;
use crate::js::encode_uri;
use crate::json::{Json, Obj};
use crate::parse::{Kind, Source};
use crate::ui::{self, pc};
use crate::{coded, js, prompt};

const LIST: &str = "https://www.skills.sh/tele/audit";
const DETAIL: &str = "https://skills.sh/api/v1/skills/audit";
/// Key, short name, name, address part.
const PROVIDERS: [(&str, &str, &str, &str); 3] = [("ath", "Gen", "Gen Agent Trust Hub", "agent-trust-hub"), ("socket", "Socket", "Socket", "socket"), ("snyk", "Snyk", "Snyk", "snyk")];

fn alerts(n: f64) -> String { format!("{} alert{}", crate::json::number(n), if n == 1.0 { "" } else { "s" }) }
fn alert_count(a: &Json) -> f64 { a.get("alerts").and_then(Json::as_num).unwrap_or(0.0) }
fn text<'a>(a: &'a Json, k: &str) -> Option<&'a str> { a.get(k).and_then(Json::as_str) }
fn risky(a: &Json) -> bool { matches!(text(a, "risk"), Some("medium" | "high" | "critical")) }
fn flagged(a: &Json) -> bool { a.truthy() && (matches!(text(a, "status"), Some("warn" | "fail")) || alert_count(a) > 0.0 || risky(a)) }
fn page(source: &str) -> String { format!("https://skills.sh/{}", source.split('/').map(encode_uri).collect::<Vec<_>>().join("/")) }

/// `isAuditEnabled`.
pub fn enabled(cx: &Cx) -> bool {
    let out = |k: &str| cx.env.some(k).is_some_and(|v| !matches!(js::trim(v).to_lowercase().as_str(), "0" | "false"));
    cx.audit.force || (cx.audit.enabled != Some(false) && !out("DISABLE_TELEMETRY") && !out("DO_NOT_TRACK"))
}
/// `isAuditExcluded`.
fn excluded(cx: &Cx, repo: &str, slug: &str) -> bool {
    let (repo, slug) = (repo.to_lowercase(), slug.to_lowercase());
    cx.audit.exclude.iter().map(|e| js::trim(e).to_lowercase()).any(|e| match e.split_once('@') { None => e == repo, Some((r, s)) => r == repo && (s == "*" || s == slug) })
}
/// `fetchAuditData`: by skill, then by provider.
pub fn fetch(cx: &Cx, source: &str, slugs: &[String]) -> Option<Json> {
    if !enabled(cx) { return None }
    let mut list: Vec<String> = slugs.to_vec();
    js::unique(&mut list);
    list.retain(|s| !excluded(cx, source, s));
    if list.is_empty() { return None }
    let ask = |url: &str| cx.f.site(url, &[], Duration::from_secs(3), 16 << 20).ok().filter(crate::http::Response::ok).and_then(|r| crate::json::parse(&r.text()));
    let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("source", source).append_pair("skills", &list.join(",")).finish();
    let mut data = ask(&format!("{LIST}?{query}")).filter(Json::truthy)?;
    let odd: Vec<String> = list.into_iter().filter(|s| data.get(s).and_then(Json::as_obj).is_some_and(|o| o.iter().any(|(_, a)| flagged(a)))).collect();
    let more = crate::ui::each_of(cx.asks(), &odd, |s| ask(&format!("{DETAIL}/{}/{}", encode_uri(source), encode_uri(s))));
    for (slug, d) in odd.iter().zip(more) {
        for a in d.as_ref().and_then(|d| d.get("audits")).and_then(Json::as_arr).unwrap_or(&[]) {
            let Some((key, ..)) = PROVIDERS.iter().find(|p| Some(p.3) == text(a, "slug")) else { continue };
            let Some(o) = data.as_obj_mut().and_then(|o| o.get_mut(slug)).and_then(Json::as_obj_mut).and_then(|o| o.get_mut(key)).and_then(Json::as_obj_mut) else { continue };
            for k in ["provider", "status", "summary", "riskLevel", "categories"] { match a.get(k) { Some(v) => o.set(k, v), None => { o.remove(k); } } }
        }
    }
    Some(data)
}

/// One provider's finding on one skill.
pub struct Finding { provider: String, short: String, label: String, status: String, severity: String, summary: String, categories: Vec<String>, url: String }
/// `extractSkillFindings`.
fn findings(audits: Option<&Json>, source: &str, slug: &str) -> Vec<Finding> {
    let Some(all) = audits else { return vec![] };
    PROVIDERS.iter().filter_map(|(key, short, name, part)| {
        let a = all.get(key).filter(|a| flagged(a))?;
        let n = alert_count(a);
        let risk = text(a, "risk").unwrap_or("");
        let or = |s: String, d: &str| if s.is_empty() { d.to_string() } else { s };
        let status = or(sanitize_metadata(&text(a, "status").unwrap_or("warn").to_lowercase()), "warn");
        let severity = or(sanitize_metadata(&text(a, "riskLevel").unwrap_or(risk).to_lowercase()), "unknown");
        let (us, uv) = (status.to_uppercase(), severity.to_uppercase());
        let detail = if *key == "socket" && n > 0.0 { alerts(n) } else if risky(a) { format!("{risk} risk") } else if n > 0.0 { alerts(n) } else { status.clone() };
        let usual = if n > 0.0 { format!("{} reported.", alerts(n)) } else { let mut c = risk.chars(); format!("{}{} risk reported.", c.next().map(|f| f.to_uppercase().to_string()).unwrap_or_default(), c.as_str()) };
        Some(Finding {
            provider: sanitize_metadata(text(a, "provider").unwrap_or(name)), short: format!("{short}: {detail}"),
            label: sanitize_metadata(&if uv == "UNKNOWN" || uv == us { us } else { format!("{us} · {uv}") }), status, severity,
            summary: sanitize_metadata(text(a, "summary").unwrap_or(&usual)),
            categories: a.get("categories").and_then(Json::as_arr).unwrap_or(&[]).iter().filter_map(Json::as_str).map(sanitize_metadata).filter(|c| !c.is_empty()).collect(),
            url: if source.is_empty() { String::new() } else { format!("{}/{}/security/{}", page(source), encode_uri(slug), encode_uri(part)) },
        })
    }).collect()
}
/// `hasFlaggedAudits`.
pub fn any_flagged(data: &Json, slugs: &[String]) -> bool { slugs.iter().any(|s| data.get(s).and_then(Json::as_obj).is_some_and(|o| o.iter().any(|(_, a)| flagged(a)))) }

fn cell(a: Option<&Json>, socket: bool) -> String {
    let Some(a) = a.filter(|a| a.truthy()) else { return pc::dim("--") };
    if socket { let n = alert_count(a); return if n > 0.0 { pc::red(alerts(n)) } else { pc::green("0 alerts") } }
    match text(a, "risk") {
        Some("critical") => pc::red(pc::bold("Critical Risk")), Some("high") => pc::red("High Risk"), Some("medium") => pc::yellow("Med Risk"), Some("low") => pc::green("Low Risk"),
        Some("safe") => pc::green("Safe"), _ => pc::dim("--"),
    }
}
fn len(s: &str) -> usize { s.encode_utf16().count() }
fn pad(s: &str, n: usize) -> String { format!("{s}{}", " ".repeat(n.saturating_sub(len(&strip_escapes(s))))) }
fn wrapped(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in strip_escapes(s).split(js::is_space).filter(|w| !w.is_empty()) { match out.last_mut() { Some(l) if len(l) + len(w) < 88 => { l.push(' '); l.push_str(w) } _ => out.push(w.into()) } }
    out
}
/// `formatFlaggedFindings`.
fn lines(name: &str, list: &[Finding]) -> Vec<String> {
    list.iter().flat_map(|f| {
        let more = if f.categories.is_empty() { String::new() } else { pc::dim(format!(" · {}", f.categories.join(", ").replace('_', " "))) };
        let mut l = vec![format!("{} {} {} {} {}{more}", pc::cyan(sanitize_metadata(name)), pc::dim("·"), f.provider, pc::dim("·"), pc::yellow(&f.label))];
        l.extend(wrapped(&f.summary).iter().map(|w| format!("  {w}")));
        if !f.url.is_empty() { l.push(format!("  {} {}", pc::dim("Review:"), pc::dim(&f.url))) }
        l
    }).collect()
}
/// `buildSecurityLines`: the table shown before an install. `skills`: slug and name.
pub fn table(data: &Json, skills: &[(String, String)], source: &str) -> Vec<String> {
    if !skills.iter().any(|(s, _)| data.get(s).and_then(Json::as_obj).is_some_and(|o| !o.is_empty())) { return vec![] }
    let names: Vec<String> = skills.iter().map(|(_, n)| sanitize_metadata(n)).collect();
    let w = names.iter().map(|n| len(n)).max().unwrap_or(0).min(36);
    let mut out = vec![format!("{}{}{}{}", pad("", w + 2), pad(&pc::dim("Gen"), 18), pad(&pc::dim("Socket"), 18), pc::dim("Snyk"))];
    for ((slug, _), n) in skills.iter().zip(&names) {
        let a = data.get(slug);
        let get = |k: &str| a.and_then(|a| a.get(k));
        let label = if len(n) > w { format!("{}…", n.chars().take(w - 1).collect::<String>()) } else { n.clone() };
        out.push(format!("{}{}{}{}", pad(&pc::cyan(label), w + 2), pad(&cell(get("ath"), false), 18), pad(&cell(get("socket"), true), 18), cell(get("snyk"), false)));
    }
    let bad: Vec<String> = skills.iter().flat_map(|(slug, n)| lines(n, &findings(data.get(slug), source, slug))).collect();
    if !bad.is_empty() { out.push(String::new()); out.push(pc::yellow(pc::bold("Review before installing:"))); out.extend(bad) }
    out.push(String::new());
    out.push(format!("{} {}", pc::dim("Details:"), pc::dim(page(source))));
    out
}
/// `buildJsonSecurity`.
pub fn json(data: Option<&Json>, slug: &str, source: Option<&str>) -> Json {
    let Some(a) = data.and_then(|d| d.get(slug)).filter(|a| a.as_obj().is_some_and(|o| !o.is_empty())) else { return Json::Null };
    let bad = findings(Some(a), source.unwrap_or(""), slug);
    let risk = |k: &str| a.get(k).filter(|x| x.truthy()).map(|x| x.get("risk").cloned().unwrap_or(Json::Null));
    let list: Vec<Json> = bad.iter().map(|f| Json::Obj(Obj::new().with("provider", &f.provider).with("status", &f.status).with("severity", &f.severity).with("summary", &f.summary).with("reviewUrl", &f.url).maybe("categories", (!f.categories.is_empty()).then_some(&f.categories)))).collect();
    Json::Obj(Obj::new().maybe("gen", risk("ath")).maybe("socket", a.get("socket").filter(|x| x.truthy()).map(|x| alerts(alert_count(x)))).maybe("snyk", risk("snyk"))
        .with("flagged", !bad.is_empty()).maybe("findings", (!bad.is_empty()).then_some(Json::Arr(list))).maybe("details", source.map(page)))
}

/// A skill an audit flags, for the commands that ask about each.
pub struct Flag { pub name: String, findings: Vec<Finding>, why: Error }
/// `findFlaggedAudits`: the flagged ones among each source's skills, by that source's place and the skill's name.
pub fn flags(cx: &Cx, sources: &[(&Source, Vec<&Skill>)]) -> Vec<(usize, Flag)> {
    let mut repos: Vec<(String, &Source, Vec<(usize, &Skill)>)> = Vec::new();
    for (i, (s, skills)) in sources.iter().enumerate() {
        let Some(repo) = s.owner_repo().filter(|_| s.kind == Kind::Github && !skills.is_empty()) else { continue };
        let mine = skills.iter().map(|x| (i, *x));
        match repos.iter_mut().find(|(r, ..)| *r == repo) { Some(g) => g.2.extend(mine), None => repos.push((repo, s, mine.collect())) }
    }
    if repos.is_empty() || !enabled(cx) { return vec![] }
    let mut out = Vec::new();
    for (repo, s, skills) in repos {
        match cx.repo(s) { Some(r) if r.private == Some(false) => {} Some(r) if r.private.is_none() => { ui::warn(&unsure(&repo)); continue } _ => continue }
        let data = fetch(cx, &repo, &skills.iter().map(|(_, x)| x.source_name().to_string()).collect::<Vec<_>>());
        for (i, x) in skills {
            let slug = x.source_name();
            let l = findings(data.as_ref().and_then(|d| d.get(slug)), &repo, slug);
            if l.is_empty() { continue }
            let url = format!("{}/{}", page(&repo), encode_uri(slug));
            let why = coded!(SKILLS_AUDIT_FLAGGED, "Security audits on skills.sh flag {}: {}", x.display(), l.iter().map(|f| f.short.as_str()).collect::<Vec<_>>().join(", ")).fix(format!("Review the findings before an agent uses it: {url}"));
            out.push((i, Flag { name: x.name.clone(), findings: l, why }));
        }
    }
    out
}
/// `SKILLS_AUDIT_SKIPPED`.
pub fn unsure(repo: &str) -> Error { coded!(SKILLS_AUDIT_SKIPPED, "Skipped security assessments for {repo}: GitHub did not confirm it is public, often because of a rate limit").fix("Set GITHUB_TOKEN or run gh auth login so GitHub can confirm it") }
impl Flag {
    /// `confirmFlaggedSkill`: said, and asked about when `ask` gives the words.
    pub fn go_on(&self, ask: Option<&dyn Fn(&str) -> String>) -> bool {
        ui::warn(&self.why);
        let l = lines(&self.name, &self.findings);
        if !l.is_empty() { ui::err_line(&l.join("\n")) }
        ask.is_none_or(|q| prompt::confirm(&q(&sanitize_metadata(&self.name)), false) == Some(true))
    }
}
