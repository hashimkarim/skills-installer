//! `skills list` (the list chunk).

use crate::args::{flag, flag_s, opt_s, Opt, Takes};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::{sanitize_metadata, strip_escapes};
use crate::fs::{Error, R};
use crate::installed::{self, Installed};
use crate::json::{Json, Obj};
use crate::output::{display, some_of, title};
use crate::path::dirname;
use crate::place::{canonical_root, folder_name};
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
        let row = |name: &str, path: Option<&str>, agents: &[&'static agents::Agent], e: Option<&Obj>, status: &str| {
            let of = |k: &str| e.and_then(|e| e.get(k)).cloned().unwrap_or(Json::Null);
            Json::Obj(Obj::new().with("name", name).with("path", path.map_or(Json::Null, Json::from)).with("scope", if global { "global" } else { "project" }).with("agents", agents.iter().map(|a| a.name.to_string()).collect::<Vec<_>>()).with("agentIds", agents.iter().map(|a| a.id.to_string()).collect::<Vec<_>>())
                .with("source", of("source")).with("sourceUrl", of("sourceUrl")).with("sourceType", of("sourceType")).with("renamedFrom", of("skillName")).with("status", status))
        };
        let mut rows: Vec<Json> = there.iter().map(|s| row(&s.name, Some(&s.path), &s.agents, state.entry(&s.name), state.status(s).name())).collect();
        rows.extend(state.missing.iter().map(|(n, e)| row(n, None, &[], Some(e), "missing")));
        ui::line(&Json::Arr(rows).pretty());
        return Ok(());
    }
    let (dim, reset, bold, cyan, yellow) = (dim(), reset(), sgr("1"), sgr("36"), sgr("33"));
    if there.is_empty() && state.missing.is_empty() {
        ui::line(&format!("{dim}No {} skills found.{reset}\n{dim}Try listing {}{reset}", if global { "global" } else { "project" }, if global { "project skills without -g" } else { "global skills with -g" }));
        return Ok(());
    }
    let home = canonical_root(cx.base(global));
    let at_home = |s: &Installed| dirname(&s.path) == home;
    let print = |l: &[&Installed], indent: &str| {
        let rows: Vec<(String, bool)> = l.iter().map(|s| {
            let e = state.entry(&s.name);
            let agents = if s.agents.is_empty() { format!("{yellow}not linked{reset}") } else { some_of(&names(s), 3) };
            let source = e.and_then(|e| e.str("source")).filter(|s| !s.is_empty()).map_or_else(|| format!("{yellow}untracked{reset}"), |x| format!("{}{}", sanitize_metadata(x), renamed(e)));
            let changed = if state.status(s) == Status::Modified { format!("  {yellow}modified{reset}") } else { String::new() };
            let path = if at_home(s) { String::new() } else { format!("  {dim}{}{reset}", display(cx, &s.path)) };
            let (agents, source) = (format!("{indent}  {dim}Agents:{reset} {agents}"), format!("{dim}Source:{reset} {source}"));
            let one = format!("{agents}  {dim}·{reset}  {source}");
            let long = len(&strip_escapes(&one)) > 88;
            (format!("{indent}{cyan}{}{reset}{changed}{path}\n{}", sanitize_metadata(&s.name), if long { format!("{agents}\n{indent}  {source}") } else { one }), long)
        }).collect();
        let apart = rows.iter().any(|r| r.1);
        for (i, (text, _)) in rows.iter().enumerate() { if apart && i > 0 { ui::line("") } ui::line(text) }
        ui::line("");
    };
    let at = if there.iter().any(at_home) { format!("  {dim}{}{reset}", display(cx, &home)) } else { String::new() };
    ui::line(&format!("{bold}{} Skills{reset}{at}\n", if global { "Global" } else { "Project" }));
    let plugin = |s: &Installed| state.entry(&s.name).and_then(|e| e.str("pluginName")).filter(|p| !p.is_empty());
    let mut groups: Vec<&str> = there.iter().filter_map(plugin).collect();
    groups.sort_by(|a, b| js::order(a, b));
    groups.dedup();
    for g in &groups { ui::line(&format!("{bold}{}{reset}", title(g))); print(&there.iter().filter(|s| plugin(s) == Some(g)).collect::<Vec<_>>(), "  ") }
    let rest: Vec<&Installed> = there.iter().filter(|s| plugin(s).is_none()).collect();
    if groups.is_empty() { print(&rest, "") } else if !rest.is_empty() { ui::line(&format!("{bold}General{reset}")); print(&rest, "  ") }
    if !state.missing.is_empty() {
        ui::line(&format!("{bold}Missing{reset} {dim}(not on disk){reset}"));
        for (n, e) in &state.missing { ui::line(&format!("  {cyan}{}{reset}  {dim}Source:{reset} {}{}", sanitize_metadata(n), sanitize_metadata(e.str("source").unwrap_or("")), renamed(Some(e)))) }
        ui::line("");
    }
    Ok(())
}
