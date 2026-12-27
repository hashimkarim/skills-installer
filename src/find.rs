//! `skills find`: a search on skills.sh, printed, or typed and picked from (find.mjs).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::args::{self, flag, opt, Takes};
use crate::config::Config;
use crate::cx::Cx;
use crate::fs::{Error, R};
use crate::js::encode_uri;
use crate::parse::{self, Kind};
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

fn find(cx: &Cx, query: &str, owner: Option<&str>) -> R<(Vec<Hit>, usize)> { search::ranked(query, &|q| search::exact(cx, q, owner)) }
/// `formatInstallArg`.
fn install_arg(cx: &Cx, h: &Hit) -> String {
    let from = if h.source.is_empty() { &h.slug } else { &h.source };
    match parse::source(from, &cx.cwd, &cx.env, None) { Ok(s) if s.kind == Kind::WellKnown => format!("{}#@{}", s.url.split('#').next().unwrap_or(""), encode_uri(&h.name)), _ => format!("{from}@{}", h.name) }
}

pub fn run(cx: &Cx, o: &Options, errors: &[Error], cfg: &Config) -> R<()> {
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
        let (hits, exact) = match find(cx, q, owner) { Ok(f) => f, Err(e) => { ui::err_line(&ui::format_error(&search::failure(&e))); ui::fail(); return Ok(()) } };
        if hits.is_empty() { ui::line(&dim(&format!("No skills found for \"{q}\"{}", owner.map_or(String::new(), |o| format!(" from owner \"{o}\""))))); return Ok(()) }
        ui::line(&format!("{} skills add <source>\n", dim("Install with")));
        for (i, h) in hits.iter().enumerate() {
            if i == exact { ui::line(&format!("{}\n", dim(&if exact == 0 { format!("No skills matched every term in \"{q}\". Partial matches:") } else { format!("Partial matches (some terms of \"{q}\"):") }))) }
            ui::line(&format!("{}{}\n{}\n", text(&install_arg(cx, h)), badge(h.installs.unwrap_or(0.0)), dim(&format!("└ {base}/{}", h.slug))));
        }
        return Ok(());
    }
    if !prompt::tty() || cx.caller().is_some() {
        ui::line(&["Tip: if running in a coding agent, follow these steps:", "  1) skills find [query] [--owner <owner>]", "  2) skills add <owner/repo@skill>", "", "Usage: skills find <query> [--owner <owner>]"].map(|l| if l.is_empty() { String::new() } else { dim(&crate::host::named(l)) }).join("\n"));
        return Ok(());
    }
    let Some(h) = pick(cx, owner) else { ui::line(&format!("{}\n", dim("Search cancelled"))); return Ok(()) };
    let from = if h.source.is_empty() { &h.slug } else { &h.source };
    ui::line(&format!("\n{}Installing {}{}{} from {}…\n", sgr("38;5;145"), sgr("1"), h.name, sgr("0"), dim(from)));
    let (words, options, _) = add::parse(&[from.clone(), "--skill".into(), h.name.clone()]);
    add::run(cx, words.first().map(String::as_str), options, cfg)?;
    // `owner/repo`, with or without `@skill`.
    let repo = from.rfind('@').filter(|i| *i > 0).map_or(from.as_str(), |i| &from[..i]);
    let public = repo.split('/').filter(|p| !p.is_empty()).count() == 2 && repo.matches('/').count() == 1
        && parse::source(repo, &cx.cwd, &cx.env, None).ok().and_then(|s| cx.repo(&s)).is_some_and(|r| r.private == Some(false));
    let (words, link) = if public { ("View the skill at", format!("{base}/{}", h.slug)) } else { ("Discover more skills at", base) };
    ui::line(&format!("\n{} {}\n", dim(words), text(&link)));
    Ok(())
}

/// `runSearchPrompt`: searched for as it is typed.
#[derive(Default)]
struct Search { query: Vec<char>, hits: Vec<Hit>, at: usize, busy: bool, failed: Option<String>, drawn: usize }
impl Search {
    fn draw(&mut self) {
        let mut l = vec![format!("{} {}{}_{}", text("Search skills:"), self.query.iter().collect::<String>(), sgr("1"), sgr("0")), String::new()];
        if self.query.len() < 2 { l.push(dim("Start typing to search (min 2 chars)")) }
        else if let Some(why) = &self.failed { l.push(why.clone()) }
        else if self.hits.is_empty() { l.push(dim(if self.busy { "Searching…" } else { "No skills found" })) }
        else {
            let start = (self.at + 1).saturating_sub(8);
            let shown = &self.hits[start..self.hits.len().min(start + 8)];
            let long = |s: &str| s.encode_utf16().count();
            let widest = |f: &dyn Fn(&Hit) -> usize| shown.iter().map(f).max().unwrap_or(0).min(32);
            let (names, sources) = (widest(&|h| long(&h.name)), widest(&|h| long(&h.source)));
            let pad = |to: usize, s: &str| " ".repeat(to.saturating_sub(long(s)));
            for (i, h) in shown.iter().enumerate() {
                let on = start + i == self.at;
                let name = format!("{}{}{}{}", sgr(if on { "1" } else { "38;5;145" }), h.name, sgr("0"), pad(names, &h.name));
                let from = if sources > 0 { format!("  {}{}", dim(&h.source), pad(sources, &h.source)) } else { String::new() };
                let count = badge(h.installs.unwrap_or(0.0));
                l.push(format!("  {} {name}{from}{}{count}{}", if on { format!("{}❯{}", sgr("36"), sgr("0")) } else { " ".into() }, if count.is_empty() { "" } else { " " }, if self.busy && i == 0 { format!(" {}", dim("…")) } else { String::new() }));
            }
            let after = self.hits.len() - start - shown.len();
            let more: Vec<String> = [("↑", start), ("↓", after)].iter().filter(|(_, n)| *n > 0).map(|(sign, n)| format!("{sign} {n} more")).collect();
            if !more.is_empty() { l.push(format!("    {}", dim(&more.join("  ")))) }
        }
        l.extend([String::new(), dim("↑↓ navigate · enter select · esc cancel")]);
        ui::out(&format!("{}\x1b[J{}\n", if self.drawn > 0 { format!("\x1b[{}A\x1b[1G", self.drawn) } else { String::new() }, l.join("\n")));
        self.drawn = l.len();
    }
}
fn pick(cx: &Cx, owner: Option<&str>) -> Option<Hit> {
    let mut keys = Keys::new(Duration::from_millis(500));
    let mut p = Search::default();
    // Which query an answer is for: one that comes after another key is of no use.
    let (mut turn, mut due): (usize, Option<Instant>) = (0, None);
    ui::out("\x1b[?25l");
    p.draw();
    let picked = std::thread::scope(|s| {
        let (tell, told) = mpsc::channel();
        loop {
            let mut change = false;
            match keys.within(Duration::from_millis(20)) {
                None | Some(Event::Resized) => {}
                Some(Event::End) => return None,
                Some(Event::Key(k)) => match k.name.as_str() {
                    "escape" => return None,
                    "c" if k.ctrl => return None,
                    "return" => if !p.busy { return p.hits.get(p.at).cloned() },
                    n if n == "up" || (k.ctrl && n == "p") => { p.at = p.at.saturating_sub(1); p.draw() }
                    n if n == "down" || (k.ctrl && n == "n") => { p.at = (p.at + 1).min(p.hits.len().saturating_sub(1)); p.draw() }
                    "backspace" => change = p.query.pop().is_some(),
                    _ => if !k.ctrl && !k.meta && !k.seq.is_empty() && !k.seq.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) { p.query.extend(k.seq.chars()); change = true },
                },
            }
            if change {
                turn += 1;
                p.failed = None;
                p.busy = p.query.len() >= 2;
                due = p.busy.then(|| Instant::now() + Duration::from_millis(350u64.saturating_sub(p.query.len() as u64 * 50).max(150)));
                if !p.busy { p.hits.clear(); p.at = 0 }
                p.draw();
            }
            if due.is_some_and(|d| d <= Instant::now()) {
                due = None;
                let (tell, query): (_, String) = (tell.clone(), p.query.iter().collect());
                s.spawn(move || tell.send((turn, find(cx, &query, owner))));
            }
            if let Ok((of, got)) = told.try_recv() && of == turn {
                match got { Ok((l, _)) => { p.hits = l; p.at = 0 } Err(e) => { p.failed = Some(ui::format_error(&search::failure(&e))); p.hits.clear() } }
                p.busy = false;
                p.draw();
            }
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
