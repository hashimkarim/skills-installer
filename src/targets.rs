//! Which agents get the skills, in which scope, and as links or copies: what
//! the command line, the settings and what is on this machine say, and the
//! questions asked when none of them do (the pipeline chunk).

use crate::agents::{self, Agent};
use crate::config::Config;
use crate::cx::{agent_id, Cx};
use crate::discover::strip_escapes;
use crate::fs::{Error, R};
use crate::place::{default_mode, Mode, Target};
use crate::prompt::{self, Item, Locked, Search};
use crate::ui::{self, pc, Spinner};
use crate::{coded, js, locks};

type List = Vec<&'static Agent>;
const WHICH: &str = "Which agents do you want to install to?";
/// `DEFAULT_SELECTED_AGENTS`.
const USUAL: [&str; 4] = ["claude-code", "opencode", "codex", "grok"];

/// `exitInstallationCancelled`.
pub fn cancelled() -> Error {
    ui::cancel("Installation cancelled");
    if prompt::tty() { return Error::exit(0) }
    ui::err_line(&ui::format_error(&coded!(SKILLS_PROMPT_REQUIRES_TTY, "Interactive prompt required but stdin is not a TTY. Nothing was installed. Use --agent <name> (or --agent '*') and -y to run non-interactively.")));
    Error::exit(1)
}

/// `ensureUniversalAgents`.
pub fn with_universal(mut list: List) -> List {
    list.extend(agents::all().iter().filter(|a| a.in_universal_list() && a.reads_canonical_globally()));
    js::unique(&mut list);
    list
}
/// `nonInteractiveTargetAgents`.
pub fn automatic(cx: &Cx, prefer_exclusive: bool) -> List {
    if let Some(a) = cx.caller().and_then(agent_id).and_then(agents::find) { return with_universal(vec![a]) }
    let found = agents::detected(cx);
    if prefer_exclusive && let Some(a) = found.iter().find(|a| a.eve) { return vec![a] }
    if found.is_empty() { agents::all().iter().collect() } else { with_universal(found) }
}
/// `validateRequestedAgents`.
pub fn check(names: &[String], cfg: &Config) -> R<()> {
    agents::check(names)?;
    let no: Vec<&str> = names.iter().map(String::as_str).filter(|n| !cfg.allows(n)).collect();
    if no.is_empty() { Ok(()) } else { Err(coded!(SKILLS_AGENT_NOT_ALLOWED, "Not allowed by config.agents: {}", no.join(", "))) }
}
/// `skipAgentsWithoutGlobalDir`. `named`: agents asked for by name stay, to be told why.
pub fn skip_without_global(list: List, global: bool, named: &[String]) -> List {
    let keep = |a: &&Agent| a.has_global() || named.iter().any(|n| n == a.id);
    let gone: Vec<&str> = list.iter().filter(|a| !keep(a)).map(|a| a.name).collect();
    if !global || gone.is_empty() || !list.iter().any(|a| a.has_global()) { return list }
    ui::info(format!("Skipping {}: no global skills directory", gone.join(", ")));
    list.into_iter().filter(|a| keep(a)).collect()
}

/// `selectAgentsWithHistory`.
fn choose(cx: &Cx, items: Vec<Item>, fallback: &[&str], fallback_when_empty: bool, required: bool, locked: Option<Locked>) -> Option<List> {
    let at = |id: &str| items.iter().position(|i| i.value == id);
    let last: Option<Vec<usize>> = locks::last_agents(cx).ok().flatten().map(|l| l.iter().filter_map(|a| at(a)).collect());
    let initial = last.filter(|l| !fallback_when_empty || !l.is_empty()).unwrap_or_else(|| fallback.iter().filter_map(|a| at(a)).collect());
    let ids: Vec<String> = items.iter().map(|i| i.value.clone()).collect();
    let mut out: Vec<String> = locked.as_ref().map(|l| l.items.iter().map(|i| i.value.clone()).collect()).unwrap_or_default();
    let picked = prompt::search(Search { message: WHICH.into(), items, initial, required, locked, ..Search::default() })?;
    out.extend(picked.into_iter().map(|i| ids[i].clone()));
    let _ = locks::save_agents(cx, &out);
    Some(out.iter().filter_map(|id| agents::find(id)).collect())
}
/// `promptWithUniversalLocked`: the agents that read `.agents/skills` are always in.
pub fn choose_beside_universal(cx: &Cx, others: &[&'static Agent], universal: &[&'static Agent], global: bool, fallback: &[&'static Agent], fallback_when_empty: bool) -> Option<List> {
    let items = others.iter().map(|a| Item { hint: if global { a.global_dir(cx) } else { Some(a.project.into()) }, ..Item::of(a.name, a.id) }).collect();
    let shown: Vec<Item> = universal.iter().filter(|a| a.in_universal_prompt()).map(|a| Item::of(a.name, a.id)).collect();
    let hidden = universal.len() - shown.len();
    choose(cx, items, &fallback.iter().map(|a| a.id).collect::<Vec<_>>(), fallback_when_empty, false, Some(Locked { title: "Universal (.agents/skills)".into(), items: shown, hidden }))
}
/// `selectAgentsInteractive`.
fn ask(cx: &Cx, cfg: &Config, global: bool, found: &[&'static Agent]) -> Option<List> {
    let there = |a: &&Agent| cfg.allows(a.id) && (!global || a.has_global());
    let covered = |a: &&Agent| if global { a.reads_canonical_globally() } else { a.universal() };
    let others: List = agents::all().iter().filter(|a| !a.eve && there(a) && !covered(a)).collect();
    let universal: List = agents::all().iter().filter(|a| a.in_universal_list() && there(a) && covered(a)).collect();
    choose_beside_universal(cx, &others, &universal, global, found, false)
}

fn ask_scope() -> R<bool> {
    let all = [("Project", "Install in current directory (committed with your project)"), ("Global", "Install in home directory (available across all projects)")];
    prompt::select("Installation scope", &all.map(|(l, h)| Item { hint: Some(h.into()), ..Item::of(l, l) }), 0).map(|i| i == 1).ok_or_else(cancelled)
}
fn ask_mode() -> R<Mode> {
    let all = [("Symlink (Recommended)", "Single source of truth, easy updates"), ("Copy to all agents", "Independent copies for each agent")];
    prompt::select("Installation method", &all.map(|(l, h)| Item { hint: Some(h.into()), ..Item::of(l, l) }), 0).map(|i| if i == 1 { Mode::Copy } else { Mode::Symlink }).ok_or_else(cancelled)
}
/// `confirmProceed`.
pub fn proceed(yes: bool, initial: bool) -> R<()> {
    if yes || prompt::confirm("Proceed with installation?", initial) == Some(true) { Ok(()) } else { Err(cancelled()) }
}

/// What the command line says about targets.
#[derive(Default, Clone)]
pub struct Asked { pub agents: Vec<String>, pub global: Option<bool>, pub yes: bool, pub subagents: Vec<String>, pub named: Vec<String> }
/// The question for a project that belongs to one agent (Eve): None where the command doesn't ask it.
pub type Exclusive<'a> = Option<&'a dyn Fn(&Agent) -> String>;
/// The agents chosen, before their scope is settled.
pub struct Chosen { pub agents: List, scope: Option<bool>, explicit: bool, automatic: Option<bool> }
impl Chosen { pub fn explicit(&self) -> bool { self.explicit } }

fn detect(cx: &Cx, sp: &mut Spinner) -> List {
    sp.start("Loading agents…");
    let l = agents::detected(cx);
    if l.len() > 1 { sp.stop(format!("Detected {} of {} supported agents: {}", l.len(), agents::all().len(), l.iter().map(|a| a.name).collect::<Vec<_>>().join(", "))) } else { sp.clear() }
    l
}
/// `chooseTargetAgents`. `exclusive`: whether a project of Eve's own gets Eve alone, and the question that asks it.
pub fn choose_agents(cx: &Cx, cfg: &Config, o: &Asked, exclusive: Option<Exclusive>, sp: &mut Spinner) -> R<Chosen> {
    let mut scope = o.global;
    let allowed: List = agents::all().iter().filter(|a| cfg.allows(a.id)).collect();
    let made = |agents: List, scope: Option<bool>, explicit: bool, automatic: Option<bool>| Ok(Chosen { agents, scope, explicit, automatic });
    if o.agents.iter().any(|a| a == "*") { return made(allowed, scope, false, Some(true)) }
    if !o.agents.is_empty() { return made(o.agents.iter().filter_map(|a| agents::find(a)).collect(), scope, false, None) }
    let found: List = detect(cx, sp).into_iter().filter(|a| cfg.allows(a.id)).collect();
    let interactive = |mut scope: Option<bool>| -> R<Chosen> {
        if scope.is_none() { scope = Some(ask_scope()?) }
        let l = ask(cx, cfg, scope == Some(true), &found).ok_or_else(cancelled)?;
        Ok(Chosen { agents: l, scope, explicit: true, automatic: None })
    };
    if let (Some(q), Some(a)) = (exclusive.filter(|_| o.global != Some(true)), found.iter().find(|a| a.eve)) && (o.yes || q.is_some()) {
        let go = if o.yes { true } else { prompt::confirm(&q.map(|q| q(a)).unwrap_or_default(), true).ok_or_else(cancelled)? };
        if !go { return interactive(scope) }
        ui::info(format!("Installing to: {}", pc::cyan("eve agent")));
        return made(vec![a], scope, !o.yes, None);
    }
    if found.is_empty() {
        if o.yes { return made(allowed, scope, false, Some(true)) }
        ui::info("Select agents to install skills to");
        let items: Vec<Item> = allowed.iter().filter(|a| (exclusive.is_none() || !a.eve) && (scope != Some(true) || a.has_global())).map(|a| Item::of(a.name, a.id)).collect();
        let l = choose(cx, items, &USUAL, true, true, None).ok_or_else(cancelled)?;
        return made(l, scope.take(), true, None);
    }
    if found.len() == 1 || o.yes { return made(with_universal(found).into_iter().filter(|a| cfg.allows(a.id)).collect(), scope, false, Some(false)) }
    interactive(scope)
}

/// `selectSubagentTargets`.
fn subagents(cx: &Cx, o: &Asked, global: bool) -> R<Vec<Option<String>>> {
    if !o.subagents.is_empty() {
        let mut l: Vec<Option<String>> = o.subagents.iter().map(|s| (s != "root" && s != ".").then(|| s.clone())).collect();
        js::unique(&mut l);
        return Ok(l);
    }
    if global || o.yes { return Ok(vec![None]) }
    let there = agents::eve_subagents(&cx.cwd);
    if there.is_empty() { return Ok(vec![None]) }
    let mut items = vec![Item { hint: Some("agent/skills".into()), ..Item::of("Root agent", "") }];
    items.extend(there.iter().map(|n| { let safe = strip_escapes(n); Item { hint: Some(format!("agent/subagents/{safe}/skills")), ..Item::of(&safe, n) } }));
    let l = prompt::multiselect("Where should Eve skills be installed?", &items, vec![0], true).ok_or_else(cancelled)?;
    Ok(l.into_iter().map(|i| (i > 0).then(|| there[i - 1].clone())).collect())
}
/// `finalizeTargetAgents`: the scope settled, and Eve's subagents chosen.
pub struct Final { pub agents: List, pub targets: Vec<Target>, pub global: bool }
pub fn finalize(cx: &Cx, c: Chosen, o: &Asked) -> R<Final> {
    let mut list = c.agents;
    if !o.subagents.is_empty() { list.extend(agents::all().iter().filter(|a| a.eve)); js::unique(&mut list) }
    let scope = if c.scope.is_none() && !o.yes && list.iter().any(|a| a.has_global()) { Some(ask_scope()?) } else { c.scope };
    let global = scope == Some(true);
    if !c.explicit { list = skip_without_global(list, global, &o.named) }
    match c.automatic {
        Some(true) => ui::info(format!("Installing to all {} agents", list.len())),
        Some(false) => ui::info(format!("Installing to: {}", list.iter().map(|a| pc::cyan(a.name)).collect::<Vec<_>>().join(", "))),
        None => {}
    }
    let subs = if list.iter().any(|a| a.eve) { subagents(cx, o, global)? } else { vec![None] };
    let targets = build(&list, &subs);
    Ok(Final { agents: list, targets, global })
}
/// `buildInstallTargets`.
pub fn build(list: &[&'static Agent], subs: &[Option<String>]) -> Vec<Target> {
    list.iter().flat_map(|a| if a.eve { subs.iter().map(|s| Target { agent: a, sub: s.clone() }).collect() } else { vec![Target::from(*a)] }).collect()
}
/// `resolveInstallMode`: how skills are put, and whether the lock file keeps that.
pub fn mode(cx: &Cx, targets: &[Target], global: bool, flag: Option<Mode>, cfg: &Config, yes: bool) -> R<(Mode, bool)> {
    let said = flag.or(match cfg.text("mode") { Some("copy") => Some(Mode::Copy), Some("symlink") => Some(Mode::Symlink), _ => None });
    let usual = default_mode(cx, targets, global);
    let mut m = said.unwrap_or(usual);
    if said.is_none() && !yes && m == Mode::Symlink { m = ask_mode()? }
    Ok((m, m == Mode::Copy && (said == Some(Mode::Copy) || usual == Mode::Symlink)))
}
