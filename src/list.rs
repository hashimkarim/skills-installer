//! `skills list` (the list chunk).

use crate::args::{flag, flag_s, opt_s, Opt, Takes};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::sanitize_metadata;
use crate::fs::{Error, R};
use crate::installed::{self, Installed};
use crate::json::{Json, Obj};
use crate::output::{short, some_of, title};
use crate::place::folder_name;
use crate::ui::{self, sgr};
use crate::{agents, js, locks};

const SPEC: [Opt; 5] = [flag_s("global", 'g'), flag_s("project", 'p'), flag("json"), flag("no-config"), opt_s("agent", 'a', Takes::List("an agent name"))];

/// `getSkillListState`: what the lock says of what is there, and what it names that isn't.
pub struct State<'a> { entries: Vec<(&'a String, &'a Obj)>, pub missing: Vec<(&'a String, &'a Obj)> }
#[derive(Clone, Copy, PartialEq)]
pub enum Status { Untracked, Modified, Tracked }
impl Status { pub fn name(self) -> &'static str { match self { Status::Untracked => "untracked", Status::Modified => "modified", Status::Tracked => "tracked" } } }
impl<'a> State<'a> {
    pub fn new(there: &[Installed], locked: &'a Obj, some_agents: bool) -> Self {
        let entries: Vec<_> = locked.iter().filter_map(|(n, e)| Some((n, e.as_obj()?))).filter(|(_, e)| e.str("source").is_some() && e.str("sourceType").is_some()).collect();
        let missing = if some_agents { vec![] } else { entries.iter().filter(|(n, _)| !there.iter().any(|s| folder_name(&s.name) == folder_name(n))).copied().collect() };
        State { entries, missing }
    }
    pub fn entry(&self, name: &str) -> Option<&'a Obj> {
        self.entries.iter().find(|(n, _)| *n == name).or_else(|| self.entries.iter().rfind(|(n, _)| folder_name(n) == folder_name(name))).map(|(_, e)| *e)
    }
    pub fn status(&self, s: &Installed) -> Status {
        let Some(e) = self.entry(&s.name) else { return Status::Untracked };
        if !s.global && e.has("computedHash") && locks::state(&Json::Obj(e.clone()), &s.path) == locks::State::Modified { Status::Modified } else { Status::Tracked }
    }
}

fn renamed(e: Option<&Obj>) -> String { e.and_then(|e| e.str("skillName")).filter(|n| !n.is_empty()).map_or(String::new(), |n| format!(" {}(renamed from {}){}", dim(), sanitize_metadata(n), reset())) }
fn dim() -> String { sgr("38;5;102") }
fn reset() -> String { sgr("0") }
fn len(s: &str) -> usize { s.encode_utf16().count() }
fn pad(s: &str, to: usize) -> String { format!("{s}{}", " ".repeat(to.saturating_sub(len(s)))) }

/// `runList`.
pub fn run(cx: &Cx, args: &[String], cfg: &Config) -> R<()> {
    let p = crate::args::parse(args, &SPEC, false).check()?;
    let global = p.either("global", "project").unwrap_or(cfg.text("scope") == Some("global"));
    let only = p.list("agent").filter(|l| !l.is_empty());
    if let Some(l) = &only && let Err(e) = agents::check(l) { ui::line(&ui::format_error(&e)); return Err(Error::exit(1)) }
    let there = installed::list(cx, Some(global), only.as_deref(), &mut |_, _| {});
    let lock = match if global { locks::read_global(cx) } else { locks::read_local(&cx.cwd) } {
        Ok(l) => l,
        Err(e) if matches!(e.code, "SKILLS_INVALID_LOCAL_LOCK" | "SKILLS_INVALID_GLOBAL_LOCK") => { ui::err_line(&format!("{}Warning: {}{}", sgr("33"), ui::format_error(&e), reset())); Json::Obj(Obj::new()) }
        Err(e) => return Err(e),
    };
    let locked = locks::skills(&lock);
    let state = State::new(&there, locked, only.is_some());
    let names = |s: &Installed| s.agents.iter().map(|a| a.name.to_string()).collect::<Vec<_>>();
    if p.has("json") {
        let row = |name: &str, path: Option<&str>, agents: Vec<String>, e: Option<&Obj>, status: &str| {
            let of = |k: &str| e.and_then(|e| e.get(k)).cloned().unwrap_or(Json::Null);
            Json::Obj(Obj::new().with("name", name).with("path", path.map_or(Json::Null, Json::from)).with("scope", if global { "global" } else { "project" }).with("agents", &agents)
                .with("source", of("source")).with("sourceUrl", of("sourceUrl")).with("sourceType", of("sourceType")).with("renamedFrom", of("skillName")).with("status", status))
        };
        let mut rows: Vec<Json> = there.iter().map(|s| row(&s.name, Some(&s.path), names(s), state.entry(&s.name), state.status(s).name())).collect();
        rows.extend(state.missing.iter().map(|(n, e)| row(n, None, vec![], Some(e), "missing")));
        ui::line(&Json::Arr(rows).pretty());
        return Ok(());
    }
    let (dim, reset, bold, cyan, yellow) = (dim(), reset(), sgr("1"), sgr("36"), sgr("33"));
    if there.is_empty() && state.missing.is_empty() {
        ui::line(&format!("{dim}No {} skills found.{reset}\n{dim}Try listing {}{reset}", if global { "global" } else { "project" }, if global { "project skills without -g" } else { "global skills with -g" }));
        return Ok(());
    }
    let print = |l: &[&Installed], indent: &str| {
        let name = l.iter().map(|s| len(&sanitize_metadata(&s.name))).max().unwrap_or(0);
        let path = l.iter().map(|s| len(&short(cx, &s.path))).max().unwrap_or(0);
        for s in l {
            let e = state.entry(&s.name);
            let agents = if s.agents.is_empty() { format!("{yellow}not linked{reset}") } else { some_of(&names(s), 5) };
            let source = e.and_then(|e| e.str("source")).filter(|s| !s.is_empty()).map_or_else(|| format!("{yellow}untracked{reset}"), |x| format!("{}{}", sanitize_metadata(x), renamed(e)));
            let changed = if state.status(s) == Status::Modified { format!("  {yellow}modified{reset} {dim}(differs from the lock){reset}") } else { String::new() };
            ui::line(&format!("{indent}{cyan}{}{reset} {dim}{}{reset}\n{indent}  {dim}Agents:{reset} {agents}  {dim}Source:{reset} {source}{changed}", pad(&sanitize_metadata(&s.name), name), pad(&short(cx, &s.path), path)));
        }
        ui::line("");
    };
    ui::line(&format!("{bold}{} Skills{reset}\n", if global { "Global" } else { "Project" }));
    let plugin = |s: &Installed| state.entry(&s.name).and_then(|e| e.str("pluginName")).filter(|p| !p.is_empty());
    let mut groups: Vec<&str> = there.iter().filter_map(plugin).collect();
    groups.sort_by(|a, b| js::order(a, b));
    groups.dedup();
    for g in &groups { ui::line(&format!("{bold}{}{reset}", title(g))); print(&there.iter().filter(|s| plugin(s) == Some(g)).collect::<Vec<_>>(), "  ") }
    let rest: Vec<&Installed> = there.iter().filter(|s| plugin(s).is_none()).collect();
    if groups.is_empty() { print(&rest, "") } else if !rest.is_empty() { ui::line(&format!("{bold}General{reset}")); print(&rest, "  ") }
    if !state.missing.is_empty() {
        ui::line(&format!("{bold}Missing{reset} {dim}(in the lock file, not on disk){reset}"));
        for (n, e) in &state.missing { ui::line(&format!("  {cyan}{}{reset}  {dim}Source:{reset} {}{}", sanitize_metadata(n), sanitize_metadata(e.str("source").unwrap_or("")), renamed(Some(e)))) }
        ui::line("");
    }
    Ok(())
}
