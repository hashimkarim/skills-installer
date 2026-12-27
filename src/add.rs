//! `skills add` (the add chunk): a source's skills chosen, shown, installed
//! and recorded.

use std::cell::RefCell;

use crate::agents::{self, Agent};
use crate::args::{flag, flag_s, opt, opt_s, Opt, Takes};
use crate::config::Config;
use crate::cx::{agent_id, Cx};
use crate::discover::{self, normalize_name, Skill};
use crate::fs::{exists, Error, R};
use crate::json::{Json, Obj};
use crate::output::{self, Listed, Planned};
use crate::parse::{self, Kind, Source};
use crate::place::{self, Mode, Placement};
use crate::prompt::{self, Item, Search};
use crate::record::{self, Extra, Put};
use crate::resolve::{on_disk, resolve, Want};
use crate::targets::{self, cancelled, Asked};
use crate::ui::{self, pc, Spinner};
use crate::wellknown::{self, Site};
use crate::{audit, batch, coded, gitignore, glob, host, js, locks, notion, obj, telemetry};

const SPEC: [Opt; 26] = [
    flag_s("global", 'g'), flag_s("project", 'p'), flag_s("yes", 'y'), flag_s("list", 'l'), flag("all"),
    opt_s("agent", 'a', Takes::List("an agent name")), opt_s("skill", 's', Takes::List("a skill name")), opt("exclude", Takes::List("a skill name or pattern")),
    opt("metadata", Takes::One("a JSON value")), flag("full-depth"), flag("no-full-depth"), flag("include-internal"), flag("no-include-internal"),
    flag("no-lockfile"), flag("no-telemetry"), flag("no-config"), flag("json"), flag_s("quiet", 'q'), flag("copy"), flag("symlink"),
    opt("subagent", Takes::List("a subagent name")), opt("rename", Takes::One("a skill name")), flag("bypass-audit"), flag("audit"), flag("gitignore"), flag("no-gitignore"),
];

/// What the command line asks for.
#[derive(Clone, Default)]
pub struct Options {
    pub global: Option<bool>, pub yes: bool, pub list: bool, pub all: bool, pub agent: Option<Vec<String>>, pub skill: Option<Vec<String>>, pub exclude: Vec<String>,
    pub full_depth: Option<bool>, pub internal: Option<bool>, pub no_lock: bool, pub json: bool, pub quiet: bool, pub copy: bool, pub symlink: bool, pub subagent: Vec<String>,
    pub rename: Option<String>, pub bypass_audit: bool, pub audit: Option<bool>, pub gitignore: Option<bool>, pub no_telemetry: bool, pub no_config: bool,
    /// Whether `yes` was the person's own word, when it isn't what `yes` says (`explicitYes`).
    pub explicit_yes: Option<bool>,
}

/// `validateRename`.
pub fn check_rename(name: &str, option: &str) -> R<()> {
    if !name.is_empty() && place::folder_name(name) == name { return Ok(()) }
    Err(coded!(SKILLS_INVALID_OPTION_VALUE, "{option} must be a skill name of lowercase letters, digits, \".\", \"_\" and \"-\" (e.g. {})", place::folder_name(name)))
}
/// `parseAddOptions`: the sources named, the options, and what is wrong with them.
pub fn parse(args: &[String]) -> (Vec<String>, Options, Vec<Error>) {
    let p = crate::args::parse(args, &SPEC, false);
    let gitignore = args.iter().take_while(|a| *a != "--").filter_map(|a| match a.as_str() { "--gitignore" => Some(true), "--no-gitignore" => Some(false), _ => None }).last();
    let mut o = Options {
        global: p.either("global", "project"), yes: p.has("yes"), list: p.has("list"), all: p.has("all"), agent: p.list("agent"), skill: p.list("skill"),
        exclude: p.list("exclude").unwrap_or_default().iter().flat_map(|e| glob::split(e)).collect(), full_depth: p.either("full-depth", "no-full-depth"), internal: p.either("include-internal", "no-include-internal"),
        no_lock: p.has("no-lockfile"), json: p.has("json"), quiet: p.has("quiet"), copy: p.has("copy"), symlink: p.has("symlink"), subagent: p.list("subagent").unwrap_or_default(), rename: None,
        bypass_audit: p.has("bypass-audit"), audit: p.either("audit", "bypass-audit"), gitignore, no_telemetry: p.has("no-telemetry"), no_config: p.has("no-config"), explicit_yes: None,
    };
    let excludes = p.list("exclude").is_some();
    let (rename, metadata) = (p.last("rename"), p.last("metadata"));
    let mut errors = p.errors;
    if excludes && o.exclude.is_empty() { errors.push(coded!(SKILLS_INVALID_OPTION_VALUE, "--exclude must be at least one skill name or pattern")) }
    if let Some(n) = rename { match check_rename(&n, "--rename") { Ok(()) => o.rename = Some(n), Err(e) => errors.push(e) } }
    // Only sent with the tool's usage counts, which this port doesn't send; checked all the same.
    if metadata.is_some_and(|m| crate::json::parse(&m).is_none()) { errors.push(coded!(SKILLS_INVALID_OPTION_VALUE, "--metadata must be valid JSON")) }
    (p.words, o, errors)
}

/// `runAdd`. The exit code is in the error when it isn't an ordinary one.
pub fn run(cx: &Cx, source: Option<&str>, o: Options, cfg: &Config) -> R<()> {
    if o.quiet && !ui::quiet() { return ui::quietly(|| run(cx, source, o, cfg)) }
    if !ui::in_flow() { return ui::flow(|| run(cx, source, o, cfg)) }
    let json = o.json;
    let o = Options { explicit_yes: Some(o.explicit_yes.unwrap_or(o.yes)), ..o };
    let mut a = Add { cx, cfg, o, results: vec![], tip: false };
    ui::aside(json);
    let r = a.run(source);
    ui::aside(false);
    if json { ui::line(&Json::Arr(a.results).pretty()) }
    r
}

/// A skill's name, description and the group it is shown in.
fn listed(s: &Skill) -> Listed { Listed { label: s.display().into(), description: s.description.clone(), extra: None, plugins: s.plugin_names.clone() } }
fn plural(n: usize) -> &'static str { if n == 1 { "" } else { "s" } }
/// `includesNamedInternalSkills`.
pub fn names_internal(l: Option<&[String]>) -> bool { l.is_some_and(|l| !l.iter().any(|n| n == "*") && l.iter().any(|n| !glob::is_pattern(n))) }
pub fn no_match(asked: &[String], there: &[String]) -> Error {
    coded!(SKILLS_NO_MATCHING_SKILLS, "No matching skills found for: {}", asked.join(", ")).fix(available(there))
}
/// `availableSkills`.
pub fn available(names: &[String]) -> String { if names.is_empty() { String::new() } else { format!("Available skills:\n{}", names.iter().map(|n| format!("  - {n}")).collect::<Vec<_>>().join("\n")) } }
fn no_agents() -> Error { coded!(SKILLS_NO_TARGET_AGENTS, "No allowed agents to target.").fix("Name agents that config.agents allows, or widen config.agents.include.") }
/// `gitCloneDiagnostics.is`.
pub fn from_clone(e: &Error) -> bool { matches!(e.code, "SKILLS_UNSUPPORTED_GIT_TRANSPORT" | "SKILLS_GIT_CLONE_TIMEOUT" | "SKILLS_GIT_AUTH_FAILED" | "SKILLS_GIT_SAML_SSO_BLOCKED" | "SKILLS_GIT_CLONE_FAILED") }

/// `selectAddSkills`: what is left after `--exclude`, what of that was asked for, and the names that gave nothing.
#[derive(Clone, Default)]
struct Selection { available: Vec<Skill>, selected: Vec<Skill>, /** Whether it was `--exclude` that took them. */ skipped: Vec<(String, bool)> }
fn select(cx: &Cx, all: &[Skill], asked: &[String], exclude: &[String]) -> Selection {
    let own = |s: &Skill| vec![s.display().to_string()];
    let out = discover::excluded(all, exclude, &own);
    let mut picked: Vec<usize> = Vec::new();
    let mut skipped = Vec::new();
    for name in asked {
        let hits = discover::match_for_add(cx, all, name, &own, &|s| s.internal);
        let kept: Vec<usize> = hits.iter().copied().filter(|i| !out.contains(i)).collect();
        if kept.is_empty() { skipped.push((name.clone(), !hits.is_empty())) }
        picked.extend(kept);
    }
    let of = |keep: &dyn Fn(usize) -> bool| all.iter().enumerate().filter(|(i, _)| !out.contains(i) && keep(*i)).map(|(_, s)| s.clone()).collect::<Vec<_>>();
    Selection { available: of(&|_| true), selected: of(&|i| asked.is_empty() || picked.contains(&i)), skipped }
}

struct Add<'a> { cx: &'a Cx, cfg: &'a Config, o: Options, results: Vec<Json>, tip: bool }
/// Which agents were asked for by name, so they get their folders.
type Named = Vec<String>;

impl Add<'_> {
    /// `exitJson`.
    fn exit(&mut self, code: i32, why: Option<String>) -> Error {
        if let (true, Some(w)) = (self.o.json, why) { ui::err_line(&w); self.results.push(Json::Obj(obj! { "status" => "failed", "error" => w })) }
        Error::exit(code)
    }
    /// `failAndExit`.
    fn fail(&mut self, e: Error, outro: bool) -> Error {
        if outro { ui::error_outro(pc::red(ui::format_error(&e))) } else { ui::error(ui::format_error(&e)) }
        self.exit(1, Some(e.msg))
    }
    fn say_tip(&mut self) { if !self.tip { ui::message(pc::dim("Tip: use the --yes (-y) and --global (-g) flags to install without prompts.")); self.tip = true } }

    fn run(&mut self, source: Option<&str>) -> R<()> {
        let (cx, cfg) = (self.cx, self.cfg);
        let Some(source) = source.filter(|s| !s.is_empty()) else {
            if self.o.quiet {
                let why = "Missing required argument: source".to_string();
                let t = ui::format_error(&coded!(SKILLS_MISSING_ARGUMENT, "{why}"));
                if !self.o.json { ui::error(&t) }
                return Err(self.exit(1, Some(t)));
            }
            let words = [pc::bg_red(pc::white(pc::bold(" ERROR "))), pc::red("Missing required argument: source")].join(" ");
            for l in ["", &words, "", &pc::dim("  Usage:"), &format!("    {} {} {}", pc::cyan(host::named("skills add ").trim_end()), pc::yellow("<source>"), pc::dim("[options]")), "", &pc::dim("  Example:"), &format!("    {} {}", pc::cyan(host::named("skills add ").trim_end()), pc::yellow("vercel-labs/agent-skills")), ""] { ui::info_line(l) }
            return Err(self.exit(1, Some("Missing required argument: source".into())));
        };
        let o = &mut self.o;
        if o.global.is_none() { o.global = cfg.text("scope").map(|s| s == "global") }
        if o.full_depth.is_none() { o.full_depth = cfg.flag("fullDepth") }
        let mut exclude = cfg.list("exclude").unwrap_or_default();
        exclude.append(&mut o.exclude);
        js::unique(&mut exclude);
        o.exclude = exclude;
        let mut named: Named = if (o.global == Some(true) && o.all) || o.agent.as_ref().is_some_and(|a| a.iter().any(|a| a == "*")) { vec![] } else { o.agent.clone().unwrap_or_default() };
        if !o.subagent.is_empty() { named.extend(agents::all().iter().filter(|a| a.eve).map(|a| a.id.to_string())) }
        if o.all { o.skill = Some(vec!["*".into()]); o.agent = Some(vec!["*".into()]); o.yes = true }
        if let (None, Some(d)) = (&o.agent, cfg.list("agents.default").filter(|d| !d.is_empty())) {
            let d: Vec<String> = d.into_iter().filter(|a| cfg.allows(a)).collect();
            if d.is_empty() { return Err(self.fail(no_agents(), false)) }
            named.extend(d.iter().cloned());
            self.o.agent = Some(d);
        }
        let o = &mut self.o;
        if let Some(caller) = cx.caller() {
            o.yes = true;
            if o.agent.as_ref().is_none_or(Vec::is_empty) && let Some(a) = agent_id(caller).and_then(agents::find) {
                o.agent = Some(targets::with_universal(vec![a]).iter().filter(|a| cfg.allows(a.id)).map(|a| a.id.to_string()).collect());
            }
        }
        if o.quiet && (o.json || o.list) {
            let t = ui::format_error(&coded!(SKILLS_INVALID_OPTION_VALUE, "--quiet must be used without {}", if o.json { "--json" } else { "--list" }));
            if !o.json { ui::error(&t) }
            return Err(self.exit(1, Some(t)));
        }
        if o.json && !o.yes { return Err(self.exit(1, Some("The --json flag requires --yes (or --all) to run non-interactively.".into()))) }
        if o.json && o.list { return Err(self.exit(1, Some("The --json flag cannot be combined with --list.".into()))) }
        ui::info_line("");
        match cx.caller() {
            Some(name) => detected(name, "installing"),
            None => { ui::intro(pc::bg_cyan(pc::black(format!(" {} ", host::name())))); if !prompt::tty() { self.say_tip() } }
        }
        if let Some(l) = self.o.agent.clone().filter(|l| !l.iter().any(|a| a == "*")) && let Err(e) = targets::check(&l, cfg) { return Err(self.fail(e, false)) }
        let mut sp = if self.o.json { Spinner::silent() } else { Spinner::new() };
        let Err(e) = self.install(source, named, &mut sp) else { return Ok(()) };
        let hint = self.ref_hint(&e, source);
        if e.exits().is_none() {
            if from_clone(&e) {
                ui::error(pc::red("Failed to clone repository"));
                let said = ui::format_error(&e);
                ui::detail(said.split('\n').chain(hint).map(|l| pc::dim(l)).collect::<Vec<_>>().join("\n"));
            } else { ui::error(ui::format_error(&e)) }
            self.say_tip();
            ui::outro(pc::red("Installation failed"));
        }
        let e = if e.exits().is_some() { e } else { let why = if from_clone(&e) { format!("Failed to clone repository\n{}{}", e.msg, hint.map_or(String::new(), |h| format!("\n{h}"))) } else { e.msg }; self.exit(1, Some(why)) };
        if e.exits() == Some(1) { sp.canceled() }
        Err(e)
    }

    /// What an address may have meant instead, when its repo has no such branch.
    fn ref_hint(&self, e: &Error, source: &str) -> Option<&'static str> {
        if e.code != "SKILLS_GIT_CLONE_FAILED" || !crate::git::missing_ref(&e.msg) { return None }
        if parse::root_ref(source, &self.cx.env) { return Some("The URL fragment was treated as a Git ref. If you copied a README link, remove the #... part.") }
        parse::slash_in_ref(source, &self.cx.cwd, &self.cx.env).unwrap_or(false).then_some("Only the first path segment after /tree/ was treated as the Git ref. If the branch or tag name contains slashes, write each one as %2F, for example /tree/feature%2Flogin.")
    }
    /// Whether what is installed is locked.
    fn locks(&self) -> bool { !self.o.no_lock && self.cfg.flag("lockfile") != Some(false) }
    /// `checkInstallNames`: no two of the skills go in the same folder, nor over another one the lock knows.
    fn names_free(&self, names: &[&str], global: bool) -> R<()> {
        let lock = if !self.locks() { Json::Null } else if global { locks::read_global(self.cx)? } else { locks::read_local(&self.cx.cwd)? };
        let known: Vec<&str> = lock.get("skills").and_then(Json::as_obj).map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
        place::check_names(names.iter().copied(), known)
    }

    fn install(&mut self, source: &str, mut named: Named, sp: &mut Spinner) -> R<()> {
        let (cx, cfg, json) = (self.cx, self.cfg, self.o.json);
        let page = notion::page(source);
        let mut from_notion = None;
        if notion::is_source(source) || page.is_some() {
            let got = match &page { Some(p) => Some(notion::skill(cx, p)?), None => notion::chosen_packs(cx, self.o.list, self.o.skill.as_deref(), self.o.yes)? };
            let Some(got) = got else { return Ok(()) };
            self.o.skill = Some(vec!["*".into()]);
            from_notion = Some(got);
        }
        sp.start("Parsing source…");
        let mut src = parse::add_source(from_notion.as_ref().map_or(source, |n| &n.root), &cx.cwd, &cx.env)?;
        let mut direct = src.kind == Kind::Download || from_notion.is_some();
        let label = match &from_notion {
            Some(n) => n.packs.map_or("Notion page".into(), |n| format!("{n} selected Notion pack{}", plural(n))),
            None => format!("{}{}{}{}", src.url, src.git_ref.as_ref().map_or(String::new(), |r| format!(" @ {}", pc::yellow(r))), src.subpath.as_ref().map_or(String::new(), |s| format!(" ({s})")), src.skill.as_ref().map_or(String::new(), |s| format!(" {}{}", pc::dim("@"), pc::cyan(s)))),
        };
        sp.stop(format!("Source: {label}"));
        if let Some(s) = &src.skill { let l = self.o.skill.get_or_insert_default(); if !l.contains(s) { l.push(s.clone()) } }
        if src.kind == Kind::WellKnown {
            if json { return Err(self.exit(1, Some("--json is not yet supported for well-known skill sources.".into()))) }
            if let Some(agents) = self.website(&src.url, sp, &named)? { return self.offer_find_skills(&agents) }
            direct = true;
        }
        let internal = self.o.internal.unwrap_or(names_internal(self.o.skill.as_deref()) || cx.internal() || cfg.flag("includeInternal") == Some(true));
        if src.kind == Kind::Local {
            sp.start("Validating local path…");
            if !exists(&src.url) { sp.stop(pc::red("Path not found")); return Err(self.fail(coded!(SKILLS_LOCAL_PATH_NOT_FOUND, "Local path does not exist: {}", src.url), true)) }
            sp.stop("Local path validated");
        }
        let every = self.o.skill.as_ref().is_some_and(|l| l.iter().any(|n| n == "*"));
        let asked: Vec<String> = if every { vec![] } else { self.o.skill.clone().unwrap_or_default() };
        let (list, exclude) = (self.o.list, self.o.exclude.clone());
        let choose = |all: &[Skill]| select(cx, all, if list { &[] } else { &asked }, &exclude);
        let mut early: Option<Selection> = None;
        let mut found = {
            let pick = RefCell::new(|all: &[Skill]| { let s = choose(all); let l = if list { vec![] } else { s.selected.clone() }; early = Some(s); Some(l) });
            resolve(cx, &src, &Want { internal, full_depth: self.o.full_depth, names: self.o.skill.as_deref().unwrap_or(&[]), patterns: true, say_limited: true, select: (!exclude.is_empty()).then_some(&pick as _), ..Want::default() }, sp)?
        };
        if let Some(n) = from_notion { found.downloads = Some(n.from); found.kept.push(std::sync::Arc::new(n.scratch)) }
        let early = early.filter(|_| found.blob.is_some());
        if found.skills.is_empty() && early.is_none() {
            sp.stop(pc::red("No skills found"));
            return Err(self.fail(coded!(SKILLS_NO_VALID_SKILLS, "No valid skills found. Skills require a SKILL.md with name and description."), true));
        }
        let was_early = early.is_some();
        let Selection { available, mut selected, skipped } = early.unwrap_or_else(|| choose(&found.skills));
        if available.is_empty() && (list || asked.is_empty()) {
            sp.stop("All discovered skills were excluded");
            ui::outro("All discovered skills were excluded; nothing was installed.");
            return Err(Error::exit(0));
        }
        if found.blob.is_none() || was_early { sp.stop(format!("Found {} skill{}", pc::green(available.len().to_string()), if available.len() > 1 { "s" } else { "" })) }
        let info = cx.repo(&src);
        if let Some(now) = info.as_ref().and_then(|i| i.full_name.clone()) {
            let before = src.owner_repo().unwrap_or_default();
            if !before.eq_ignore_ascii_case(&now) { ui::info(format!("{} has moved to {}", pc::cyan(&before), pc::cyan(&now))) }
            src = src.renamed(&now);
        }
        if list {
            output::list(&available.iter().map(listed).collect::<Vec<_>>(), "Use --skill <name> to install specific skills");
            return Err(Error::exit(0));
        }
        if was_early { selected = found.skills.clone() }
        if !asked.is_empty() {
            if json { for (name, out) in &skipped { self.results.push(Json::Obj(obj! { "name" => name, "status" => "skipped", "reason" => if *out { "Excluded by --exclude" } else { "No matching skill found in source" } })) } }
            if selected.is_empty() {
                let missing: Vec<String> = skipped.iter().filter(|s| !s.1).map(|s| s.0.clone()).collect();
                if missing.is_empty() { ui::outro("All requested skills were excluded; nothing was installed."); return Err(Error::exit(0)) }
                ui::error(ui::format_error(&no_match(&missing, &available.iter().map(|s| s.display().to_string()).collect::<Vec<_>>())));
                return Err(Error::exit(1));
            }
            ui::info(format!("Selected {} skill{}: {}", selected.len(), plural(selected.len()), selected.iter().map(|s| pc::cyan(s.display())).collect::<Vec<_>>().join(", ")));
        } else if every || selected.len() == 1 || self.o.yes { output::chosen(&selected.iter().map(listed).collect::<Vec<_>>()) } else { selected = ask_skills(selected)? }

        let repo = src.owner_repo();
        let slugs: Vec<String> = selected.iter().map(|s| s.source_name().to_string()).collect();
        let audits = !self.o.bypass_audit && audit::enabled(cx) && repo.is_some();
        if let Some(n) = &self.o.rename {
            if selected.len() != 1 { let e = too_many(selected.len()); return Err(self.fail(e, false)) }
            let s = selected.remove(0).renamed(n);
            selected.push(s);
        }
        let asks = self.asked(&named);
        let question = |a: &Agent| {
            let names: Vec<String> = selected.iter().map(|s| pc::cyan(s.display())).collect();
            let l = output::some_of(&names, 3);
            let subject = if discover::strip_escapes(&l).encode_utf16().count() <= 80 { l } else { format!("{} selected skills", selected.len()) };
            format!("Detected an {} project. Install {subject} for your {} agent to use?", a.id, a.id)
        };
        let chosen = targets::choose_agents(cx, cfg, &asks, Some(if cx.caller().is_none() { Some(&question) } else { None }), sp)?;
        if chosen.agents.is_empty() && self.o.subagent.is_empty() { return Err(self.fail(no_agents(), false)) }
        let explicit = chosen.explicit();
        let to = targets::finalize(cx, chosen, &asks)?;
        if explicit { named = to.agents.iter().map(|a| a.id.to_string()).collect() }
        let keep_lock = self.locks();
        self.names_free(&selected.iter().map(Skill::display).collect::<Vec<_>>(), to.global)?;
        let notice = if json { None } else { output::notice(cx, to.global, &selected.iter().map(|s| s.name.clone()).collect::<Vec<_>>()) };
        let (mode, keep_mode) = targets::mode(cx, &to.targets, to.global, self.mode_flag(), cfg, self.o.yes)?;
        let planned: Vec<Planned> = selected.iter().map(|s| Planned { name: s.name.clone(), plugin: s.plugin(), extra: vec![] }).collect();
        let plan = output::plan(cx, &planned, &to.targets, mode, to.global, !self.o.yes, true);
        let private = info.as_ref().map(|i| i.private);
        let data = repo.as_ref().filter(|_| audits && private == Some(Some(false))).and_then(|r| audit::fetch(cx, r, &slugs));
        if audits && private == Some(None) { ui::warning(ui::format_error(&audit::unsure(repo.as_deref().unwrap_or("")))) }
        let mut risky = false;
        if let (Some(d), Some(r)) = (&data, &repo) {
            risky = audit::any_flagged(d, &slugs);
            let l = audit::table(d, &selected.iter().map(|s| (s.source_name().to_string(), s.display().to_string())).collect::<Vec<_>>(), r);
            if !l.is_empty() { ui::loud_note(&l.join("\n"), "Security Risk Assessments") }
        }
        let critical: Vec<&Skill> = selected.iter().filter(|s| data.as_ref().is_some_and(|d| audit::any_critical(d, &[s.source_name().to_string()]))).collect();
        if let (false, Some(r), false) = (critical.is_empty(), &repo, !self.o.yes && prompt::tty() || self.o.explicit_yes == Some(true)) {
            let url = if let [one] = critical[..] { audit::skill_page(r, one.source_name()) } else { audit::page(r) };
            let e = audit::blocked(&critical.iter().map(|s| s.display().to_string()).collect::<Vec<_>>(), &url);
            return Err(self.fail(e, false));
        }
        host::check(selected.iter().map(|s| (s.display(), s.path.as_str())));
        targets::proceed(self.o.yes, !risky, &plan.question(risky))?;

        sp.start("Installing skills…");
        let has_root = |a: &Agent| named.iter().any(|n| n == a.id);
        let done = place::install(cx, &selected, &Placement { global: to.global, targets: to.targets.clone(), mode, creates_root: &has_root, skip: &|s, t| plan.blocks(&s.name, t) })?;
        sp.stop("Installation complete");
        let landed: Vec<Skill> = selected.iter().filter(|s| done.iter().any(|r| r.ok() && r.skill == s.display())).cloned().collect();
        let hashes: Vec<(String, String)> = if json || !to.global { landed.iter().filter_map(|s| Some((s.name.clone(), record::hash(s, None).ok()?))).collect() } else { vec![] };
        let kept_mode = keep_mode.then_some("copy");
        let source_repo = repo.clone().filter(|_| !direct);
        if keep_lock && !landed.is_empty() {
            if to.global {
                if source_repo.is_some() || src.kind == Kind::Local || found.downloads.is_some() { record::global(cx, &src, &found, &landed, kept_mode, true) }
            } else {
                let put: Vec<Put> = landed.iter().filter_map(|s| Some(Put { hash: hashes.iter().find(|(n, _)| *n == s.name)?.1.clone(), subagents: record::subagents(&done, &s.name), skill: s.clone() })).collect();
                record::project_or_say(cx, &src, &found, &put, Extra { via: None, mode: kept_mode });
            }
        }
        if src.kind == Kind::Github && let Some(r) = &repo {
            for s in &landed { telemetry::count(cx, "install", r, s.source_name(), done.iter().filter(|d| d.ok() && !d.skipped && d.skill == s.display()).map(|d| d.target.agent.id.to_string()).collect()) }
        }
        if self.ignores() && !landed.is_empty() && !to.global { output::ignore(cx, &done) }
        if json {
            let mut bad = done.iter().any(|r| !r.ok()) || skipped.iter().any(|s| !s.1);
            for s in &selected {
                let mine: Vec<&place::Placed> = done.iter().filter(|r| r.skill == s.display()).collect();
                let name = s.display();
                if mine.is_empty() { bad = true; self.results.push(Json::Obj(obj! { "name" => name, "status" => "skipped", "reason" => "Conflicts with a category directory" })); continue }
                if let Some(e) = mine.iter().find_map(|r| r.error.as_ref()) { self.results.push(Json::Obj(obj! { "name" => name, "status" => "failed", "error" => e })); continue }
                let first = mine.iter().find(|r| !r.no_dir).unwrap_or(&mine[0]);
                self.results.push(Json::Obj(Obj::new().with("name", name).with("status", "installed").with("source", source_repo.as_deref().unwrap_or(&src.url)).with("ref", src.git_ref.as_deref())
                    .with("hash", hashes.iter().find(|(n, _)| *n == s.name).map(|(_, h)| h.as_str())).with("path", first.canonical.as_ref().unwrap_or(&first.path)).with("scope", if to.global { "global" } else { "project" })
                    .with("agents", mine.iter().filter(|r| !r.skipped).map(|r| r.agent()).collect::<Vec<_>>()).with("mode", first.mode.name()).with("security", audit::json(data.as_ref(), s.source_name(), repo.as_deref()))
                    .maybe("fallback", found.fallback.map(|w| Json::Obj(obj! { "reason" => w })))));
            }
            if bad { ui::fail() }
            return Ok(());
        }
        output::finish(cx, &done, &to.agents, to.global, &plan, notice);
        self.offer_find_skills(&to.agents)
    }

    fn asked(&self, named: &Named) -> Asked { Asked { agents: self.o.agent.clone().unwrap_or_default(), global: self.o.global, yes: self.o.yes, subagents: self.o.subagent.clone(), named: named.clone() } }
    fn mode_flag(&self) -> Option<Mode> { if self.o.copy { Some(Mode::Copy) } else { self.o.symlink.then_some(Mode::Symlink) } }
    /// Whether `.gitignore` gets what is installed.
    fn ignores(&self) -> bool { self.o.gitignore.unwrap_or(self.cfg.text("gitignore") == Some("always")) }

    /// `handleWellKnownSkills`: the skills a website publishes. None: it publishes none, so its address may be a file.
    fn website(&mut self, url: &str, sp: &mut Spinner, named: &Named) -> R<Option<Vec<&'static Agent>>> {
        let (cx, yes) = (self.cx, self.o.yes);
        let fail = |sp: &mut Spinner, e: Error, label: &str| { if !label.is_empty() { sp.stop(pc::red(label)) } ui::error(ui::format_error(&e)); Error::exit(1) };
        sp.start("Discovering skills from well-known endpoint...");
        let all = match wellknown::discover(cx, url, names_internal(self.o.skill.as_deref()), false) {
            Ok(l) => l,
            Err(e) => {
                let label = match e.code { "SKILLS_WELLKNOWN_DIGEST_MISMATCH" => "Integrity check failed", "SKILLS_WELLKNOWN_SCOPE_NOT_FOUND" => "No matching skills", "SKILLS_WELLKNOWN_INDEX_RATE_LIMITED" => "Well-known index rate limited", "SKILLS_WELLKNOWN_INDEX_TOO_LARGE" => "Well-known index too large", _ => "" };
                if !label.is_empty() { return Err(fail(sp, e, label)) }
                vec![]
            }
        };
        if all.is_empty() { sp.stop(pc::dim("No well-known skills found; trying direct download...")); return Ok(None) }
        let names = |s: &Site| vec![s.name.clone(), s.install_name.clone()];
        let out = discover::excluded(&all, &self.o.exclude, &names);
        let asked = self.o.skill.clone().unwrap_or_default();
        let every = asked.iter().any(|n| n == "*");
        let asked: Vec<String> = if every { vec![] } else { asked };
        // Which of the asked-for selectors give what.
        let hits = |all: &[Site], want: &str| -> Vec<usize> {
            let low = want.to_lowercase();
            let exact: Vec<usize> = (0..all.len()).filter(|i| all[*i].install_name.to_lowercase() == low || all[*i].name.to_lowercase() == low).collect();
            if !exact.is_empty() || !glob::is_pattern(want) { return exact }
            discover::match_for_add(cx, all, want, &names, &|s: &Site| discover::is_internal(s.metadata.as_ref()))
        };
        let picked: Vec<usize> = asked.iter().flat_map(|w| hits(&all, w)).collect();
        let missing: Vec<String> = asked.iter().filter(|w| hits(&all, w).is_empty()).cloned().collect();
        let mut left: Vec<(usize, Site)> = all.into_iter().enumerate().filter(|(i, _)| !out.contains(i)).collect();
        if left.is_empty() && (self.o.list || asked.is_empty()) {
            sp.stop("All discovered skills were excluded");
            ui::outro("All discovered skills were excluded; nothing was installed.");
            return Err(Error::exit(0));
        }
        sp.stop(format!("Found {} skill{}", pc::green(left.len().to_string()), if left.len() > 1 { "s" } else { "" }));
        let show = |s: &Site| Listed { label: s.install_name.clone(), description: s.description.clone(), extra: (s.paths.len() > 1).then(|| format!("Files: {}", s.paths.len())), plugins: vec![] };
        if self.o.list { output::list(&left.iter().map(|(_, s)| show(s)).collect::<Vec<_>>(), "Run without --list to install"); return Err(Error::exit(0)) }
        let pack = wellknown::is_pack(url);
        if !asked.is_empty() {
            let there: Vec<String> = left.iter().map(|(_, s)| s.install_name.clone()).collect();
            left.retain(|(i, _)| picked.contains(i));
            if left.is_empty() {
                if missing.is_empty() { ui::outro("All requested skills were excluded; nothing was installed."); return Err(Error::exit(0)) }
                return Err(fail(sp, no_match(&missing, &there), ""));
            }
        } else if every || left.len() == 1 || yes { output::chosen(&left.iter().map(|(_, s)| Listed { extra: None, ..show(s) }).collect::<Vec<_>>()) } else {
            let hint = |d: &str| { let u: Vec<u16> = d.encode_utf16().collect(); if u.len() > 60 { format!("{}…", String::from_utf16_lossy(&u[..57])) } else { d.into() } };
            let items = left.iter().map(|(_, s)| Item { hint: Some(hint(&s.description)), ..Item::of(&s.install_name, "[object Object]") }).collect();
            let on = prompt::search(Search { message: "Select skills to install".into(), items, initial: if pack { (0..left.len()).collect() } else { vec![] }, required: true, max_visible: 20, select_all: true, ..Search::default() }).ok_or_else(cancelled)?;
            let mut all: Vec<Option<(usize, Site)>> = left.into_iter().map(Some).collect();
            left = on.into_iter().filter_map(|i| all[i].take()).collect();
        }
        sp.start("Downloading skill files...");
        for (_, s) in &mut left { if let Err(e) = s.load(cx) { return Err(if e.is("SKILLS_WELLKNOWN_FILE_FETCH_FAILED") { fail(sp, e, "Failed to download skill files") } else { e }) } }
        sp.stop("Downloaded skill files");
        let mut sites: Vec<Site> = left.into_iter().map(|(_, s)| s).collect();
        if self.o.rename.is_some() && sites.len() != 1 { return Err(fail(sp, too_many(sites.len()), "")) }
        let mut found = on_disk(&sites)?;
        if let Some(n) = &self.o.rename { found.skills = found.skills.into_iter().map(|s| s.renamed(n)).collect() }
        let renamed = found.skills.iter().any(|s| s.renamed_from.is_some());

        let asks = self.asked(named);
        let chosen = targets::choose_agents(cx, self.cfg, &asks, None, sp)?;
        if chosen.agents.is_empty() && self.o.subagent.is_empty() { return Err(fail(sp, no_agents(), "")) }
        let explicit = chosen.explicit();
        let to = targets::finalize(cx, chosen, &asks)?;
        self.names_free(&found.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), to.global)?;
        let notice = output::notice(cx, to.global, &sites.iter().flat_map(|s| [s.name.clone(), self.o.rename.clone().unwrap_or_else(|| s.install_name.clone())]).collect::<Vec<_>>());
        let (mode, keep_mode) = targets::mode(cx, &to.targets, to.global, self.mode_flag(), self.cfg, yes)?;
        let planned: Vec<Planned> = found.skills.iter().zip(&sites).map(|(k, s)| {
            let mut extra = Vec::new();
            if let Some(p) = Pinned::of(s).filter(|_| pack) { extra.push(format!("  {} {}", pc::dim("source:"), p.repo)) }
            if s.files.0.len() > 1 { extra.push(format!("  {} {}", pc::dim("files:"), s.files.0.len())) }
            Planned { name: k.name.clone(), plugin: None, extra }
        }).collect();
        let plan = output::plan(cx, &planned, &to.targets, mode, to.global, !yes, false);
        host::check(found.skills.iter().map(|s| (s.display(), s.path.as_str())));
        targets::proceed(yes, true, &plan.question(false))?;
        let has_root = |a: &Agent| explicit || named.iter().any(|n| n == a.id);
        if pack && !renamed {
            let placement = Placement { global: to.global, targets: to.targets.clone(), mode, creates_root: &has_root, skip: &place::no_skip };
            let from_source = self.pinned(&sites, &placement);
            if self.ignores() && !to.global && !from_source.is_empty() {
                let mut paths = Vec::new();
                for i in &from_source { let n = &sites[*i].install_name; paths.push(place::canonical(cx, false, n)?); for t in &to.targets { paths.push(t.path(cx, false, n)?) } }
                js::unique(&mut paths);
                gitignore::add(&cx.cwd, &paths);
            }
            let mut i = 0;
            found.skills.retain(|_| { i += 1; !from_source.contains(&(i - 1)) });
            i = 0;
            sites.retain(|_| { i += 1; !from_source.contains(&(i - 1)) });
            if found.skills.is_empty() { output::print_done(notice); return Ok(Some(to.agents)) }
        }
        sp.start("Installing skills…");
        let done = place::install(cx, &found.skills, &Placement { global: to.global, targets: to.targets.clone(), mode, creates_root: &has_root, skip: &|s, t| plan.blocks(&s.name, t) })?;
        sp.stop("Installation complete");
        ui::info_line("");
        let src = Source { kind: Kind::WellKnown, url: url.into(), git_ref: None, subpath: None, skill: None };
        let kept = keep_mode.then_some("copy");
        let landed: Vec<Skill> = found.skills.iter().filter(|s| done.iter().any(|r| r.ok() && r.skill == s.name)).cloned().collect();
        if !landed.is_empty() {
            if !self.locks() {} else if to.global { record::global(cx, &src, &found, &landed, kept, true) } else {
                let wrote: Vec<place::Placed> = done.iter().filter(|r| r.ok() && (!r.skipped || r.canonical.is_some())).cloned().collect();
                record::project_or_say(cx, &src, &found, &record::installed(&found.skills, &wrote)?, Extra { via: None, mode: kept });
            }
            if self.ignores() && !to.global { output::ignore(cx, &done) }
        }
        output::finish(cx, &done, &to.agents, to.global, &plan, notice);
        Ok(Some(to.agents))
    }

    /// `installPackPointerSkills`: a pack's skills taken from the repos it names, where they are still what the pack pinned. Which were.
    fn pinned(&self, sites: &[Site], p: &Placement) -> Vec<usize> {
        let cx = self.cx;
        let mut repos: Vec<(String, Vec<(usize, Pinned)>)> = Vec::new();
        for (i, s) in sites.iter().enumerate() {
            let Some(at) = Pinned::of(s) else { continue };
            let key = at.repo.to_lowercase();
            match repos.iter_mut().find(|(r, _)| *r == key) { Some((_, l)) => l.push((i, at)), None => repos.push((key, vec![(i, at)])) }
        }
        let asks: Vec<batch::Ask> = repos.iter().filter_map(|(r, l)| Some(batch::Ask::new(parse::source(r, &cx.cwd, &cx.env, None).ok()?, l.iter().map(|(_, p)| p.skill.clone()).collect()))).collect();
        let (mut out, mut said) = (Vec::new(), Vec::new());
        for (f, (repo, l)) in batch::fetch_all(cx, &asks).iter().zip(&repos) {
            let same = |all: Vec<Skill>| Ok(all.into_iter().filter(|s| {
                let ok = l.iter().rfind(|(_, p)| slug(&p.skill) == slug(&s.name)).is_some_and(|(_, p)| pack_hash(&s.path) == p.hash);
                if !ok { ui::message(pc::dim(format!("  {} changed in {repo} since this pack pinned it; using the pack's copy", s.display()))) }
                ok
            }).collect());
            let r = batch::install(cx, f, &l.iter().map(|(_, p)| p.skill.clone()).collect::<Vec<_>>(), p, Some(&same));
            let Ok(found) = &f.got else { continue };
            if r.installed.is_empty() { continue }
            out.extend(l.iter().filter(|(_, p)| r.installed.iter().any(|x| slug(&x.skill.name) == slug(&p.skill))).map(|(i, _)| *i));
            said.extend(r.installed.iter().map(|x| format!("{} {} {}", pc::green("✓"), x.skill.name, pc::dim(format!("from {repo}")))));
            if p.global { record::global(cx, &f.source, found, &r.installed.iter().map(|x| x.skill.clone()).collect::<Vec<_>>(), None, false) } else { let _ = record::project(cx, &f.source, found, &r.installed, Extra::default()); }
        }
        if !said.is_empty() { ui::info_line(""); ui::note(&said.join("\n"), &pc::green("Installed from source")) }
        out
    }

    /// `promptForFindSkills`: asked once.
    fn offer_find_skills(&self, agents: &[&'static Agent]) -> R<()> {
        const ASKED: &str = "findSkillsPrompt";
        let cx = self.cx;
        if !prompt::tty() || self.o.yes || locks::dismissed(cx, ASKED).unwrap_or(true) { return Ok(()) }
        let universal = agents::find("universal").expect("in the table");
        if std::iter::once(&universal).chain(agents).any(|a| place::Target::from(*a).installed(cx, true, "find-skills")) { let _ = locks::dismiss(cx, ASKED); return Ok(()) }
        ui::info_line("");
        ui::message(pc::dim("One-time prompt - you won't be asked again if you dismiss."));
        let yes = prompt::confirm(&format!("Install the {} skill? It helps your agent discover and suggest skills.", pc::cyan("find-skills")), true);
        if locks::dismiss(cx, ASKED).is_err() { return Ok(()) }
        match yes {
            None => {}
            Some(false) => ui::message(pc::dim(host::named("You can install it later with: skills add vercel-labs/skills@find-skills"))),
            Some(true) => {
                let to: Vec<String> = agents.iter().filter(|a| a.id != "replit").map(|a| a.id.to_string()).collect();
                if to.is_empty() { return Ok(()) }
                ui::info_line("");
                ui::step("Installing find-skills skill…");
                let o = Options { skill: Some(vec!["find-skills".into()]), global: Some(true), yes: true, explicit_yes: Some(false), bypass_audit: self.o.bypass_audit, agent: Some(to), ..Options::default() };
                run(cx, Some("vercel-labs/skills"), o, &Config::default())?;
            }
        }
        Ok(())
    }
}

/// `agentDetectedNote`.
pub fn detected(name: &str, doing: &str) { ui::info(format!("{} Agent detected — {doing} non-interactively", pc::bg_cyan(pc::black(pc::bold(format!(" {name} ")))))) }
fn too_many(n: usize) -> Error { coded!(SKILLS_RENAME_MULTIPLE_SKILLS, "--rename installs one skill under a new name, but {n} skills were selected.").fix("Pick one skill with --skill <name> or <source>@<skill>.") }

/// A skill in several plugins is under each of them.
fn ask_skills(l: Vec<Skill>) -> R<Vec<Skill>> {
    let mut rows: Vec<(usize, &str)> = l.iter().enumerate().flat_map(|(i, s)| if s.plugin_names.is_empty() { vec![(i, "")] } else { s.plugin_names.iter().map(|p| (i, p.as_str())).collect() }).collect();
    rows.sort_by(|a, b| a.1.is_empty().cmp(&b.1.is_empty()).then_with(|| js::locale_order(a.1, b.1)).then_with(|| js::locale_order(l[a.0].display(), l[b.0].display())));
    let groups = rows.iter().any(|r| !r.1.is_empty());
    let items = rows.iter().map(|(i, p)| Item { detail: Some(l[*i].description.clone()), group: groups.then(|| if p.is_empty() { "Other".into() } else { output::title(p) }), ..Item::of(l[*i].display(), "[object Object]") }).collect();
    let on = prompt::search(Search { message: "Select skills to install".into(), items, same: rows.iter().map(|r| r.0).collect(), required: true, max_visible: 20, detail: true, summary: false, groups, select_all: true, ..Search::default() }).ok_or_else(cancelled)?;
    Ok(on.into_iter().map(|i| l[i].clone()).collect())
}

/// `normalizeSkillName`, the pack's own.
fn slug(n: &str) -> String { normalize_name(n) }
/// `getPackSkillPointer`: where a pack says a skill comes from, and its hash there.
struct Pinned { repo: String, skill: String, hash: String }
impl Pinned {
    fn of(s: &Site) -> Option<Pinned> {
        let at = s.entry.get("source")?;
        let text = |k: &str| at.get(k).and_then(Json::as_str).map(String::from);
        let p = Pinned { repo: text("repo")?, skill: text("skill")?, hash: text("treeHash")? };
        let ok = crate::re!(r"^[0-9a-f]{64}$").is_match(&p.hash) && !p.repo.contains("..") && !p.skill.contains("..") && crate::re!(r"^[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9._-]+$").is_match(&p.repo) && crate::re!(r"(?i)^[a-z0-9][a-z0-9._-]*$").is_match(&p.skill);
        ok.then_some(p)
    }
}
/// `computeSkillsShTreeHash` over `collectSkillsShFiles`: the text files, by path.
fn pack_hash(dir: &str) -> String {
    use sha2::{Digest, Sha256};
    const BINARY: [&str; 32] = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".pdf", ".zip", ".gz", ".tgz", ".mp4", ".mov", ".mp3", ".wav", ".woff", ".woff2", ".ttf", ".otf", ".wasm", ".parquet", ".arrow", ".pickle", ".pkl", ".npy", ".npz", ".model", ".onnx", ".pt", ".pth", ".h5", ".hdf5", ".safetensors"];
    fn walk(dir: &str, at: &str, out: &mut Vec<(String, String)>) {
        for e in discover::entries(dir).unwrap_or_default() {
            let (full, rel) = (crate::join!(dir, e.name), format!("{at}{}", e.name));
            if e.is_dir { if ![".git", "node_modules", ".next", "dist", "build", "__pycache__", ".venv", "venv"].contains(&e.name.as_str()) { walk(&full, &format!("{rel}/"), out) } continue }
            let low = e.name.to_lowercase();
            if !e.is_file || low.rfind('.').is_some_and(|i| BINARY.contains(&&low[i..])) { continue }
            if let Ok(b) = crate::disk::read(&full) { out.push((rel, crate::fs::text_of(b))) }
        }
    }
    let mut l = Vec::new();
    walk(dir, "", &mut l);
    l.sort_by(|a, b| js::order(&a.0, &b.0));
    let mut h = Sha256::new();
    h.update(format!("skills-sh-tree-v2\n{}\n", l.len()));
    for (p, t) in &l { h.update(format!("{}\n{p}{}\n{t}", p.len(), t.len())) }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
