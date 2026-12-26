//! skills.sh's search (the search chunk).

use std::time::Duration;

use crate::cx::Cx;
use crate::discover::sanitize_metadata;
use crate::fs::R;
use crate::json::Json;
use crate::{coded, js, ui};

/// The longest a search may take: the tool itself waits for as long as it lasts.
const TIME: Duration = Duration::from_secs(300);

const NOT_JSON: &str = "NOT_JSON";
/// `formatSearchFailure`.
pub fn failure(e: &crate::fs::Error) -> crate::fs::Error { if e.is("SKILLS_SEARCH_FAILED") { e.clone() } else { coded!(SKILLS_SEARCH_FAILED, "Could not search for skills: {}", if e.is(NOT_JSON) { "Invalid search response" } else { "Search request failed" }) } }

/// A skill skills.sh knows.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit { pub name: String, /** Its page: the address after skills.sh/. */ pub slug: String, /** The repo or site it is in; may be empty. */ pub source: String, /** None: skills.sh didn't say. */ pub installs: Option<f64> }

/// `getSearchApiBase`.
pub fn base(cx: &Cx) -> String { let b = sanitize_metadata(cx.env.get("SKILLS_API_URL").unwrap_or("")); let b = b.trim_end_matches('/'); if b.is_empty() { "https://skills.sh".into() } else { b.into() } }
/// `normalizeSearchOwner`.
pub fn owner(v: &str) -> Option<String> { Some(js::trim(v).to_lowercase()).filter(|o| crate::re!(r"^[a-z0-9][a-z0-9-]{0,38}$").is_match(o)) }

/// Where a skill is: what skills.sh said, or else its page without the last part.
fn site(slug: String, source: String) -> Hit { let source = if source.is_empty() { slug.rsplit_once('/').map_or("", |x| x.0).into() } else { source }; Hit { name: String::new(), slug, source, installs: None } }

/// `fetchSearchMatches`.
pub fn exact(cx: &Cx, query: &str, owner: Option<&str>) -> R<Vec<Hit>> {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("q", query);
    if let Some(o) = owner { q.append_pair("owner", o); }
    let res = cx.f.site(&format!("{}/api/search?{}", base(cx), q.finish()), &[], TIME, 64 << 20).map_err(|e| e.said())?;
    if !res.ok() { return Err(coded!(SKILLS_SEARCH_FAILED, "Could not search for skills: HTTP {}", res.status)) }
    let odd = || crate::fs::Error::from("skills.sh's answer can't be read");
    let body = crate::json::parse(&res.text()).ok_or_else(|| crate::fs::Error::new(NOT_JSON, "skills.sh's answer isn't JSON"))?;
    let text = |s: &Json, k: &str| s.get(k).and_then(Json::as_str).map(sanitize_metadata);
    body.get("skills").and_then(Json::as_arr).ok_or_else(odd)?.iter().map(|s| Ok(Hit { name: text(s, "name").ok_or_else(odd)?, installs: s.get("installs").and_then(Json::as_num), ..site(text(s, "id").ok_or_else(odd)?, text(s, "source").unwrap_or_default()) })).collect()
}

/// `searchRankedSkills`: the skills that match every word, how many those are, and after them the ones that
/// match all words but one, when there are few. `ask` answers one query.
pub fn ranked(query: &str, ask: &(dyn Fn(&str) -> R<Vec<Hit>> + Sync)) -> R<(Vec<Hit>, usize)> {
    let mut all = ask(query)?;
    let count = all.len();
    let mut terms: Vec<String> = query.split(js::is_space).filter(|t| !t.is_empty()).map(String::from).collect();
    js::unique(&mut terms);
    if count >= 10 || terms.len() < 2 || terms.len() > 6 { return Ok((all, count)) }
    let less: Vec<String> = (0..terms.len()).map(|i| terms.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" ")).collect();
    let mut more: Vec<(Hit, usize, usize)> = Vec::new();
    for list in ui::each(&less, |q| ask(q).unwrap_or_default()) {
        for (rank, hit) in list.into_iter().enumerate() {
            if all.iter().any(|h| h.slug == hit.slug) { continue }
            match more.iter_mut().find(|(h, ..)| h.slug == hit.slug) { Some(m) => { m.1 += 1; m.2 = m.2.min(rank) } None => more.push((hit, 1, rank)) }
        }
    }
    more.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(b.0.installs.unwrap_or(0.0).total_cmp(&a.0.installs.unwrap_or(0.0))));
    all.extend(more.into_iter().take(25usize.saturating_sub(count)).map(|m| m.0));
    Ok((all, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_that_miss_one_word_come_after_and_by_how_often_they_are_found() {
        let hit = |slug: &str, installs: f64| Hit { name: slug.into(), slug: slug.into(), source: String::new(), installs: Some(installs) };
        let ask = |q: &str| -> R<Vec<Hit>> { Ok(match q { "a b c" => vec![hit("all", 1.0)], "b c" => vec![hit("all", 1.0), hit("once", 9.0), hit("twice", 0.0)], "a c" => vec![hit("twice", 0.0)], _ => return Err("down".into()) }) };
        let (l, exact) = ranked("a b c", &ask).unwrap();
        assert_eq!((l.iter().map(|h| h.slug.as_str()).collect::<Vec<_>>(), exact), (vec!["all", "twice", "once"], 1));
        assert!(ranked("down", &ask).is_err());
    }
}
