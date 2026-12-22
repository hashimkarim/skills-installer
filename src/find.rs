//! `skills find`: a search on skills.sh, printed, or typed and picked from (find.mjs).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::args::{self, flag, opt, Takes};
use crate::config::Config;
use crate::cx::Cx;
use crate::fs::{Error, R};
use crate::parse::{self};
use crate::search::{self, Hit};
use crate::term::{Event, Keys};
use crate::ui::{self, sgr};
use crate::{add, coded, prompt};

pub struct Options { query: String, owner: Option<String> }
/// `parseFindOptions`.
pub fn parse(args: &[String]) -> (Options, Vec<Error>) {
    let p = args::parse(args, &[opt("owner", Takes::One("a GitHub owner")), flag("no-config"), flag("no-telemetry")], false);
    let given = p.last("owner");
    let owner = given.as_deref().and_then(search::owner);
    let mut errors = p.errors;
    if given.is_some() && owner.is_none() { errors.push(coded!(SKILLS_INVALID_OPTION_VALUE, "--owner must be a valid GitHub owner")) }
    (Options { query: p.words.join(" "), owner }, errors)
}

/// `formatInstalls`.
fn installs(n: f64) -> String {
    // `toFixed(1)`: a tie goes up.
    let short = |x: f64| { let t = if x.fract() == 0.25 || x.fract() == 0.75 { format!("{:.1}", x + 0.05) } else { format!("{x:.1}") }; t.strip_suffix(".0").map(String::from).unwrap_or(t) };
    if n.is_nan() || n <= 0.0 { String::new() } else if n >= 1e6 { format!("{}M installs", short(n / 1e6)) } else if n >= 1e3 { format!("{}K installs", short(n / 1e3)) } else { format!("{} install{}", crate::json::number(n), if n == 1.0 { "" } else { "s" }) }
}
fn dim(s: &str) -> String { format!("{}{s}{}", sgr("38;5;102"), sgr("0")) }
fn text(s: &str) -> String { format!("{}{s}{}", sgr("38;5;145"), sgr("0")) }
fn badge(n: f64) -> String { let i = installs(n); if i.is_empty() { i } else { format!(" {}{i}{}", sgr("36"), sgr("0")) } }

fn find(cx: &Cx, query: &str, owner: Option<&str>) -> (Vec<Hit>, usize) { search::ranked(query, &|q| Ok(search::exact(cx, q, owner).unwrap_or_default())).unwrap_or_default() }

pub fn run(cx: &Cx, o: &Options, errors: &[Error]) -> R<()> {
    let owner = o.owner.as_deref();
    if !errors.is_empty() {
        for e in errors { ui::warn(e) }
        ui::err_line("Usage: skills find <query> [--owner <owner>]");
        ui::fail();
        return Ok(());
    }
    let base = search::base(cx);
    if !o.query.is_empty() {
        let q = &o.query;
        let (hits, exact) = find(cx, q, owner);
        if hits.is_empty() { ui::line(&dim(&format!("No skills found for \"{q}\"{}", owner.map_or(String::new(), |o| format!(" from owner \"{o}\""))))); return Ok(()) }
        ui::line(&format!("{} skills add <owner/repo@skill>\n", dim("Install with")));
        for (i, h) in hits.iter().enumerate() {
            if i == exact { ui::line(&format!("{}\n", dim(&if exact == 0 { format!("No skills matched every term in \"{q}\". Partial matches:") } else { format!("Partial matches (some terms of \"{q}\"):") }))) }
            ui::line(&format!("{}{}\n{}\n", text(&format!("{}@{}", if h.source.is_empty() { &h.slug } else { &h.source }, h.name)), badge(h.installs.unwrap_or(0.0)), dim(&format!("└ {base}/{}", h.slug))));
        }
        return Ok(());
    }
    if !prompt::tty() || cx.caller().is_some() {
        ui::line(&["Tip: if running in a coding agent, follow these steps:", "  1) skills find [query] [--owner <owner>]", "  2) skills add <owner/repo@skill>", "", "Usage: skills find <query> [--owner <owner>]"].map(|l| if l.is_empty() { String::new() } else { dim(l) }).join("\n"));
        return Ok(());
    }
    let Some(h) = pick(cx, owner) else { ui::line(&format!("{}\n", dim("Search cancelled"))); return Ok(()) };
    let from = if h.source.is_empty() { &h.slug } else { &h.source };
    ui::line(&format!("\n{}Installing {}{}{} from {}…\n", sgr("38;5;145"), sgr("1"), h.name, sgr("0"), dim(from)));
    let (words, options, _) = add::parse(&[from.clone(), "--skill".into(), h.name.clone()]);
    add::run(cx, words.first().map(String::as_str), options, &Config::default())?;
    // `owner/repo`, with or without `@skill`.
    let repo = from.rfind('@').filter(|i| *i > 0).map_or(from.as_str(), |i| &from[..i]);
    let public = repo.split('/').filter(|p| !p.is_empty()).count() == 2 && repo.matches('/').count() == 1
        && parse::source(repo, &cx.cwd, &cx.env, None).ok().and_then(|s| cx.repo(&s)).is_some_and(|r| r.private == Some(false));
    let (words, link) = if public { ("View the skill at", format!("{base}/{}", h.slug)) } else { ("Discover more skills at", base) };
    ui::line(&format!("\n{} {}\n", dim(words), text(&link)));
    Ok(())
}

/// `runSearchPrompt`: searched for as it is typed.
fn pick(cx: &Cx, owner: Option<&str>) -> Option<Hit> {
    let mut keys = Keys::new(Duration::from_millis(500));
    let (mut hits, mut at, mut query, mut busy, mut drawn): (Vec<Hit>, usize, String, bool, usize) = (vec![], 0, String::new(), false, 0);
    let mut due: Option<Instant> = None;
    ui::out("\x1b[?25l");
    let mut draw = |hits: &[Hit], at: usize, query: &str, busy: bool| {
        let mut l = vec![format!("{} {query}{}_{}", text("Search skills:"), sgr("1"), sgr("0")), String::new()];
        if query.len() < 2 { l.push(dim("Start typing to search (min 2 chars)")) } else if hits.is_empty() { l.push(dim(if busy { "Searching…" } else { "No skills found" })) }
        else {
            for (i, h) in hits.iter().take(8).enumerate() {
                let on = i == at;
                l.push(format!("  {} {}{}{}{}{}{}", if on { format!("{}>{}", sgr("1"), sgr("0")) } else { " ".into() }, if on { sgr("1") } else { sgr("38;5;145") }, h.name, sgr("0"), if h.source.is_empty() { String::new() } else { format!(" {}", dim(&h.source)) }, badge(h.installs.unwrap_or(0.0)), if busy && i == 0 { format!(" {}", dim("…")) } else { String::new() }));
            }
        }
        l.extend([String::new(), dim("up/down navigate | enter select | esc cancel")]);
        ui::out(&format!("{}\x1b[J{}\n", if drawn > 0 { format!("\x1b[{drawn}A\x1b[1G") } else { String::new() }, l.join("\n")));
        drawn = l.len();
    };
    draw(&hits, at, &query, busy);
    let picked = std::thread::scope(|s| {
        let (tell, told) = mpsc::channel();
        loop {
            let mut change = None;
            match keys.within(Duration::from_millis(20)) {
                None => {}
                Some(Event::Resized) => {}
                Some(Event::End) => return None,
                Some(Event::Key(k)) => match k.name.as_str() {
                    "escape" => return None,
                    "c" if k.ctrl => return None,
                    "return" => return hits.get(at).cloned(),
                    n if n == "up" || (k.ctrl && n == "p") => { at = at.saturating_sub(1); draw(&hits, at, &query, busy) }
                    n if n == "down" || (k.ctrl && n == "n") => { at = (at + 1).min(hits.len().saturating_sub(1)); draw(&hits, at, &query, busy) }
                    "backspace" => if query.pop().is_some() { change = Some(()) },
                    _ => if let (1, false, false, Some(c @ ' '..='~')) = (k.seq.len(), k.ctrl, k.meta, k.seq.chars().next()) { query.push(c); change = Some(()) },
                },
            }
            if change.is_some() {
                busy = query.len() >= 2;
                due = busy.then(|| Instant::now() + Duration::from_millis(350u64.saturating_sub(query.len() as u64 * 50).max(150)));
                if !busy { hits.clear(); at = 0 }
                draw(&hits, at, &query, busy);
            }
            if due.is_some_and(|d| d <= Instant::now()) {
                due = None;
                let (tell, query) = (tell.clone(), query.clone());
                s.spawn(move || tell.send(find(cx, &query, owner).0));
            }
            if let Ok(got) = told.try_recv() { hits = got; at = 0; busy = false; due = None; draw(&hits, at, &query, busy) }
        }
    });
    drop(keys);
    ui::out("\x1b[?25h");
    picked
}

#[cfg(test)]
mod tests {
    #[test]
    fn installs_are_shortened_as_the_tool_shortens_them() {
        assert_eq!([0.0, 1.0, 999.0, 1000.0, 1250.0, 1150.0, 1999.0, 999_999.0, 1_050_000.0, 2e6].map(super::installs), ["", "1 install", "999 installs", "1K installs", "1.3K installs", "1.1K installs", "2K installs", "1000K installs", "1.1M installs", "2M installs"]);
    }
}
