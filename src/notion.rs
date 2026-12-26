//! Skills and packs kept in Notion, fetched through Notion's own `ntn`
//! command, which holds the sign-in.

use std::time::Duration;

use crate::cx::Cx;
use crate::discover::{discover, sanitize_metadata, strip_escapes, Options};
use crate::download::{self, Got, Max};
use crate::fs::{Error, R};
use crate::json::{Json, Obj};
use crate::path::relative;
use crate::prompt::{self, Item, Search};
use crate::run::NoRun;
use crate::source::Scratch;
use crate::ui::{self, pc, Spinner};
use crate::{coded, join, obj, re};

const MAX: Max = Max { download: 52_428_800, bytes: 0x640_0000, files: 5000 };
const PACK: &str = "notion://packs/";
const MAX_OUTPUT: usize = 0xa0_0000;

/// What is downloaded, and from where: each folder with the address the lock files keep.
pub type Origin = Vec<(String, String)>;
pub struct Prepared { pub scratch: Scratch, pub root: String, pub from: Origin, pub packs: Option<usize> }

pub fn is_source(s: &str) -> bool { s.eq_ignore_ascii_case("notion") }
/// `isNotionPackUrl`.
pub fn is_pack_url(u: &str) -> bool { pack_id(u).is_some() }
fn pack_id(u: &str) -> Option<String> { u.strip_prefix(PACK).map(crate::js::decode_uri).filter(|s| !s.is_empty()) }
/// `parseNotionSkillUrl`: the page a notion.so address is for.
pub fn page(source: &str) -> Option<String> {
    let u = url::Url::parse(source).ok()?;
    if !matches!(u.scheme(), "http" | "https") || !re!(r"(^|\.)notion\.(so|com)$").is_match(&u.host_str()?.to_lowercase()) { return None }
    let last = crate::js::decode_uri(u.path().split('/').rfind(|s| !s.is_empty())?).to_lowercase();
    let hex = re!(r"(?:^|-)([0-9a-f]{32}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$").captures(&last)?[1].replace('-', "");
    Some(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

fn ntn(cx: &Cx, args: &[&str]) -> R<String> {
    let mut all = vec!["api"];
    all.extend(args);
    all.extend(["--notion-version", "2026-03-11"]);
    if cx.env.get("SKILLS_DEBUG") == Some("1") { ui::err_line(&format!("[notion] ntn {}", all.join(" "))) }
    match crate::run::run("ntn", &all, &cx.env, Duration::from_secs(30)) {
        Ok(r) if r.stdout.len() + r.stderr.len() > MAX_OUTPUT => Err(coded!(SKILLS_NOTION_API_OUTPUT_TOO_LARGE, "ntn api output exceeded 10 MiB")),
        Ok(r) if r.code == 0 => Ok(r.stdout),
        Ok(r) => { let said = strip_escapes(&r.stderr); let said = crate::js::trim(&said); Err(coded!(SKILLS_NOTION_API_FAILED, "ntn api failed{}", if said.is_empty() { format!(" with exit code {}", r.code) } else { format!(": {said}") })) }
        Err(NoRun::Refused(code)) => Err(coded!(SKILLS_NOTION_CLI_START_FAILED, "Unable to start ntn: spawn ntn {code}")),
        Err(NoRun::TimedOut) => Err(coded!(SKILLS_NOTION_API_TIMEOUT, "ntn api timed out after 30 seconds")),
        Err(NoRun::Missing) => Err(coded!(SKILLS_NOTION_CLI_MISSING, "Notion CLI (ntn) is required. Install it from:\nhttps://developers.notion.com/cli/get-started/overview\nThen run `ntn login`.")),
    }
}
fn ask(cx: &Cx, args: &[&str], label: &str) -> R<Json> { crate::json::parse(&ntn(cx, args)?).ok_or_else(|| coded!(SKILLS_NOTION_INVALID_JSON, "ntn returned invalid JSON for {label}")) }
fn missing(field: &str, response: &str) -> Error { coded!(SKILLS_NOTION_RESPONSE_MISSING_FIELD, "Notion Agent Plugins {response} is missing {field}") }
fn invalid(field: &str, response: &str) -> Error { coded!(SKILLS_NOTION_RESPONSE_INVALID_FIELD, "Notion Agent Plugins {response} has an invalid {field}") }
fn text(v: &Json, k: &str, field: &str) -> R<String> { v.get(k).and_then(Json::as_str).filter(|s| !s.is_empty()).map(String::from).ok_or_else(|| missing(field, "response")) }

#[derive(Clone)]
struct Pack { id: String, name: String, description: String, version: String }
fn pack(v: &Json) -> R<Option<Pack>> {
    if v.as_obj().is_none() { return Err(coded!(SKILLS_NOTION_INVALID_PACK, "Notion Agent Plugins response contains an invalid pack")) }
    let name = sanitize_metadata(v.get("name").and_then(Json::as_str).ok_or_else(|| missing("pack.name", "response"))?);
    if name.is_empty() { return Ok(None) }
    let description = match v.get("description") { None | Some(Json::Null) => String::new(), Some(Json::Str(s)) => sanitize_metadata(s), _ => return Err(invalid("pack.description", "response")) };
    Ok(Some(Pack { id: text(v, "id", "pack.id")?, name, description, version: text(v, "version_id", "pack.version_id")? }))
}
/// `fetchNotionPacks`: every page of the list.
fn packs(cx: &Cx) -> R<Vec<Pack>> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    loop {
        let at = seen.last().map(|c| format!("start_cursor=={c}"));
        let mut args = vec!["/v1/ai/plugins", "page_size==100"];
        args.extend(at.as_deref());
        let v = ask(cx, &args, "the Notion packs list")?;
        let Some(list) = v.get("results").and_then(Json::as_arr) else { return Err(coded!(SKILLS_NOTION_INVALID_LIST_RESPONSE, "Notion Agent Plugins list response is invalid")) };
        let Some(Json::Bool(more)) = v.get("has_more") else { return Err(missing("has_more", "list response")) };
        let next = match v.get("next_cursor") { Some(Json::Null) => None, Some(Json::Str(s)) => Some(s.clone()), _ => return Err(invalid("next_cursor", "list response")) };
        for p in list { out.extend(pack(p)?) }
        if !more { return Ok(out) }
        match next.filter(|n| !n.is_empty() && !seen.contains(n)) { Some(n) => seen.push(n), None => return Err(coded!(SKILLS_NOTION_INVALID_CURSOR, "Notion Agent Plugins pagination returned an invalid cursor")) }
    }
}
/// `parseDirectory`: (id, version, where to download it).
fn directory(v: &Json, label: &str) -> R<(String, String, String)> {
    let bad = || coded!(SKILLS_NOTION_INVALID_DIRECTORY_RESPONSE, "Notion {label} directory response is invalid");
    if v.as_obj().is_none() { return Err(bad()) }
    let url = text(v, "url", &format!("{label} directory url"))?;
    if !url::Url::parse(&url).is_ok_and(|u| u.scheme() == "https" || u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))) { return Err(bad()) }
    Ok((text(v, "id", &format!("{label} directory id"))?, text(v, "version_id", &format!("{label} directory version_id"))?, url))
}
fn quoted(s: &str) -> String { Json::from(s).stringify("") }
fn pack_url(cx: &Cx, p: &Pack) -> R<String> {
    let (id, version, url) = directory(&ask(cx, &[&format!("/v1/ai/plugins/{}", crate::js::encode_uri(&p.id))], &format!("Notion pack {}", quoted(&p.name)))?, "pack")?;
    if id != p.id || version != p.version { return Err(coded!(SKILLS_NOTION_PACK_CHANGED, "Notion pack {} changed while preparing installation", quoted(&p.name))) }
    Ok(url)
}
fn skill_url(cx: &Cx, page: &str) -> R<String> { Ok(directory(&ask(cx, &[&format!("/v1/ai/skills/{}", crate::js::encode_uri(page))], &format!("Notion skill {page}"))?, "skill")?.2) }
/// `fetchNotionWorkspaceName`.
fn workspace(cx: &Cx) -> String {
    let name = ntn(cx, &["/v1/users/me"]).ok().and_then(|t| crate::json::parse(&t)).and_then(|j| j.get("bot")?.get("workspace_name")?.as_str().filter(|s| !s.is_empty()).map(sanitize_metadata));
    name.filter(|n| !n.is_empty()).map_or(String::new(), |n| format!(" in workspace {}", pc::cyan(n)))
}
fn no_match(asked: &[String]) -> Error { coded!(SKILLS_NOTION_NO_MATCHING_PACKS, "No matching Notion packs found for: {}", asked.join(", ")) }

/// `downloadNotionUrl`: a locked Notion source, fetched again. None: it isn't one.
pub fn get(cx: &Cx, url: &str) -> R<Option<Got>> {
    if let Some(id) = pack_id(url) {
        let p = packs(cx)?.into_iter().find(|p| p.id == id).ok_or_else(|| no_match(&[id]))?;
        return download::get(cx, &pack_url(cx, &p)?, &MAX).map(Some);
    }
    match page(url) { Some(p) => download::get(cx, &skill_url(cx, &p)?, &MAX).map(Some), None => Ok(None) }
}

/// `prepareNotionSkillSource`.
pub fn skill(cx: &Cx, page: &str) -> R<Prepared> {
    let mut sp = Spinner::new();
    sp.start("Fetching Notion skill with ntn…");
    let got = (|| { let url = skill_url(cx, page)?; let w = workspace(cx); Ok((download::get(cx, &url, &MAX)?, w)) })();
    match got {
        Ok((g, w)) => { sp.stop(format!("Downloaded skill from Notion{w}")); Ok(Prepared { from: vec![(format!("https://www.notion.so/{}", page.replace('-', "")), g.root.clone())], scratch: g.scratch, root: g.root, packs: None }) }
        Err(e) => { sp.stop(pc::red("Failed to prepare Notion skill")); Err(e) }
    }
}
fn s(n: usize) -> &'static str { if n == 1 { "" } else { "s" } }
fn selector(v: &str) -> String { let t = re!(r"[^a-z0-9]+").replace_all(&v.to_lowercase(), "-").into_owned(); let t = t.strip_prefix('-').unwrap_or(&t); t.strip_suffix('-').unwrap_or(t).into() }

/// `prepareNotionPackSource`: the packs chosen, put in one folder as plugins. None: it only listed them, or was cancelled.
pub fn chosen_packs(cx: &Cx, list: bool, asked: Option<&[String]>, yes: bool) -> R<Option<Prepared>> {
    let mut sp = Spinner::new();
    sp.start("Fetching Notion packs with ntn…");
    let all = match packs(cx) { Ok(p) => p, Err(e) => { sp.stop(pc::red("Failed to load Notion packs")); return Err(e) } };
    sp.stop(format!("Found {} Notion pack{}{}", pc::green(all.len().to_string()), s(all.len()), workspace(cx)));
    if all.is_empty() { return Err(coded!(SKILLS_NOTION_NO_PACKS, "Notion returned no packs for the authenticated workspace")) }
    let mut sorted = all.clone();
    sorted.sort_by(|a, b| crate::js::locale_order(&a.name, &b.name));
    if list {
        ui::line("");
        ui::step(pc::bold("Available Notion packs"));
        for p in &sorted { ui::message(pc::cyan(&p.name)); if !p.description.is_empty() { ui::message(format!("  {}", pc::dim(&p.description))) } }
        ui::outro(pc::dim("Select a pack by running the command without --list."));
        return Ok(None);
    }
    let selected: Vec<Pack> = if let Some(asked) = asked.filter(|a| !a.is_empty()) {
        let want: Vec<String> = asked.iter().map(|a| selector(a)).collect();
        let l: Vec<Pack> = if asked.iter().any(|a| a == "*") { all } else { all.into_iter().filter(|p| want.contains(&selector(&p.name)) || want.contains(&p.id.to_lowercase())).collect() };
        if l.is_empty() { return Err(no_match(asked)) }
        l
    } else if yes || !prompt::tty() { all } else {
        let items = sorted.iter().map(|p| Item { label: p.name.clone(), detail: Some(if p.description.is_empty() { "Notion plugin pack".into() } else { p.description.clone() }), ..Item::default() }).collect();
        match prompt::search(Search { message: format!("Select Notion packs to install {}", pc::dim("(space to toggle)")), items, required: true, max_visible: 20, searchable: false, detail: true, summary: false, ..Search::default() }) {
            Some(picked) => picked.into_iter().map(|i| sorted[i].clone()).collect(),
            None => { ui::cancel("Selection cancelled"); return Ok(None) }
        }
    };
    ui::note(&selected.iter().map(|p| pc::cyan(&p.name)).collect::<Vec<_>>().join("\n"), &format!("Selected {} Notion pack{}", selected.len(), s(selected.len())));
    sp.start("Preparing selected Notion packs…");
    match gather(cx, &selected) {
        Ok((p, skills)) => { sp.stop(format!("Prepared {} Notion pack{} with {} skill{}", pc::green(selected.len().to_string()), s(selected.len()), pc::green(skills.to_string()), s(skills))); Ok(Some(p)) }
        Err(e) => { sp.stop(pc::red("Failed to prepare Notion packs")); Err(e) }
    }
}
fn gather(cx: &Cx, selected: &[Pack]) -> R<(Prepared, usize)> {
    let scratch = Scratch::named("skills-notion-")?;
    let (mut plugins, mut from, mut count): (Vec<Obj>, Origin, usize) = (vec![], vec![], 0);
    for (i, p) in selected.iter().enumerate() {
        let mut one = || -> R<()> {
            let got = download::get(cx, &pack_url(cx, p)?, &MAX)?;
            let skills = discover(cx, &got.root, None, &Options { include_internal: true, full_depth: true, ..Options::default() })?;
            if skills.is_empty() { return Err(coded!(SKILLS_NOTION_PACK_NO_SKILLS, "pack contains no valid skills")) }
            let name = format!("pack-{}-{}", i + 1, crate::place::folder_name(&p.name).chars().take(100).collect::<String>());
            let to = join!(scratch.0, "packs", name);
            crate::fs::copy_all(&got.root, &to)?;
            from.push((format!("{PACK}{}", crate::js::encode_uri(&p.id)), to));
            let at: Vec<String> = skills.iter().map(|k| { let r = relative(&got.root, &k.path).replace('\\', "/"); if r.is_empty() { "./.".into() } else { format!("./{r}") } }).collect();
            count += at.len();
            plugins.push(obj! { "name" => p.name.as_str(), "source" => format!("./{name}"), "skills" => at });
            Ok(())
        };
        one().map_err(|e| coded!(SKILLS_NOTION_PACK_PREPARE_FAILED, "Failed to prepare Notion pack {}: {}", quoted(&p.name), e.msg))?;
    }
    let manifest = join!(scratch.0, ".claude-plugin", "marketplace.json");
    crate::fs::mkdirs_for(&manifest)?;
    crate::fs::write(&manifest, &format!("{}\n", Json::from(obj! { "metadata" => obj! { "pluginRoot" => "./packs" }, "plugins" => plugins }).pretty()))?;
    Ok((Prepared { root: scratch.0.clone(), scratch, from, packs: Some(selected.len()) }, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notion_page_is_known_by_its_address() {
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        assert_eq!(page("https://www.notion.so/team/My-Skill-0123456789abcdef0123456789ABCDEF?pvs=4").as_deref(), Some(id));
        assert_eq!(page(&format!("https://notion.com/{id}/")).as_deref(), Some(id));
        assert_eq!([page("https://notnotion.so/0123456789abcdef0123456789abcdef"), page("https://notion.so/x"), page("notion")], [None, None, None]);
        assert_eq!(selector(" My Pack! "), "my-pack");
    }
}
