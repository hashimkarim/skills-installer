//! `skills use`: one skill as a prompt, printed or given to an agent, with nothing installed (use.mjs).

use crate::agents::{self, Agent};
use crate::args::{self, flag, opt_s, Takes};
use crate::blob::{self, NoBlob};
use crate::config::Config;
use crate::cx::Cx;
use crate::discover::{self, Skill};
use crate::fs::{exists, read_text, Error, R};
use crate::parse::{self, Kind, Source};
use crate::source::{self, Scratch};
use crate::ui;
use crate::{audit, coded, download, join, place, prompt, wellknown};

#[derive(Default)]
pub struct Options { full_depth: Option<bool>, bypass: bool, pub audit: Option<bool>, pub no_config: bool, skill: Option<String>, agent: Option<String> }
/// `parseUseOptions`: the sources, the options, and what is wrong.
pub fn parse(args: &[String]) -> (Vec<String>, Options, Vec<Error>) {
    let p = args::parse(args, &[args::flag_s("help", 'h'), flag("full-depth"), flag("no-full-depth"), flag("bypass-audit"), flag("audit"), flag("no-config"), opt_s("skill", 's', Takes::Single("a skill name")), opt_s("agent", 'a', Takes::List("an agent name"))], false);
    let named = p.list("agent").unwrap_or_default();
    let o = Options { full_depth: p.either("full-depth", "no-full-depth"), bypass: p.has("bypass-audit"), audit: p.either("audit", "bypass-audit"), no_config: p.has("no-config"), skill: p.last("skill"), agent: named.first().cloned() };
    let mut errors = p.errors;
    if named.iter().any(|a| a == "*") { errors.push(coded!(SKILLS_USE_AGENT_WILDCARD, "skills use --agent does not support '*'; specify exactly one agent.")) }
    if named.len() > 1 { errors.push(coded!(SKILLS_USE_MULTIPLE_AGENTS, "skills use --agent accepts exactly one agent.")) }
    if let Err(e) = agents::check(&named.into_iter().filter(|a| a != "*").collect::<Vec<_>>()) { errors.push(e) }
    (p.words, o, errors)
}

pub fn run(cx: &Cx, words: &[String], o: &Options, errors: &[Error], config: &Config) -> R<()> {
    if !errors.is_empty() { for e in errors { ui::warn(e) } return Err(Error::exit(1)) }
    let supported = || agents::all().iter().filter(|a| a.use_command.is_some()).map(|a| a.id).collect::<Vec<_>>().join(", ");
    let source = match words {
        [one] => one,
        [] => {
            ui::warn(&coded!(SKILLS_MISSING_ARGUMENT, "Missing required argument: source"));
            ui::err(&format!("\n{}", include_str!("text/use.txt").replace("{AGENTS}", &supported())));
            return Err(Error::exit(1));
        }
        many => return failed(&coded!(SKILLS_MULTIPLE_SOURCES, "Expected one source, received {}: {}", many.len(), many.join(", "))),
    };
    let agent = o.agent.as_deref().and_then(agents::find);
    if let Some(a) = agent.filter(|a| a.use_command.is_none()) { return failed(&coded!(SKILLS_USE_AGENT_UNSUPPORTED, "Running {} is not supported yet.", a.name).fix(format!("Supported agents for skills use --agent: {}", supported()))) }
    let done = prepare(cx, source, o, config, agent).and_then(|text| match (text, agent) {
        (None, _) => Ok(0),
        (Some(t), None) => { ui::out(&t); Ok(0) }
        (Some(t), Some(a)) => launch(a, &t),
    });
    match done { Ok(0) => Ok(()), Ok(code) => { ui::exit_with(code); Ok(()) } Err(e) => failed(&e) }
}
fn failed(e: &Error) -> R<()> { ui::warn(e); Err(Error::exit(1)) }

/// `launchAgentInteractively`: its exit code.
fn launch(a: &Agent, prompt: &str) -> R<i32> {
    let cmd = a.use_command.unwrap_or_default();
    match std::process::Command::new(cmd).arg(prompt).status() {
        Ok(s) => Ok(s.code().unwrap_or(1)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(coded!(SKILLS_USE_AGENT_COMMAND_NOT_FOUND, "Could not launch {}: command not found: {cmd}", a.name)),
        Err(e) => { let code = crate::fs::named(&e).0; Err(Error::new(code, format!("spawn {cmd} {code}"))) }
    }
}

/// The one skill meant, among the names of those there are.
fn pick(source: &str, selector: Option<&str>, names: &[String], matched: impl Fn(&str) -> Vec<usize>, none: Error) -> R<usize> {
    if names.is_empty() { return Err(none) }
    let Some(want) = selector else {
        if names.len() == 1 { return Ok(0) }
        let list: Vec<String> = names.iter().map(|n| format!("\n  - {n}")).collect();
        return Err(coded!(SKILLS_MULTIPLE_SKILLS_IN_SOURCE, "This source contains multiple skills. Specify exactly one skill:{}", list.concat()).fix(format!("Examples:\n  skills use {source}@{0}\n  skills use {source} --skill {0}", names[0])));
    };
    match matched(want)[..] {
        [one] => Ok(one),
        [] => Err(coded!(SKILLS_USE_NO_MATCHING_SKILL, "No matching skill found for: {want}").fix(crate::add::available(names))),
        _ => Err(coded!(SKILLS_AMBIGUOUS_SKILL_SELECTOR, "Skill selector \"{want}\" matched multiple skills.")),
    }
}

/// `resolveUseSkill` and `materializeUseSkill`: the prompt; None when the user said no.
fn prepare(cx: &Cx, given: &str, o: &Options, config: &Config, agent: Option<&Agent>) -> R<Option<String>> {
    let s = parse::add_source(given, &cx.cwd, &cx.env)?;
    if let (Some(a), Some(b)) = (&s.skill, &o.skill) && a.to_lowercase() != b.to_lowercase() { return Err(coded!(SKILLS_CONFLICTING_SKILL_SELECTORS, "Conflicting skill selectors: source selects \"{a}\" but --skill selects \"{b}\". Provide one selector.")) }
    let selector = o.skill.as_deref().or(s.skill.as_deref());
    let include_internal = selector.is_some() || config.flag("includeInternal") == Some(true);
    let full_depth = o.full_depth.or(config.flag("fullDepth")).unwrap_or(false);
    let look = |dir: &str, sub: Option<&str>| discover::discover(cx, dir, sub, &discover::Options { full_depth, include_internal, ..Default::default() });
    let none = || coded!(SKILLS_NO_VALID_SKILLS, "No valid skills found. Skills require a SKILL.md with name and description.");
    let one = |mut l: Vec<Skill>| -> R<Skill> {
        let names: Vec<String> = l.iter().map(|s| s.display().to_string()).collect();
        let at = pick(given, selector, &names, |w| discover::match_name(&l, w, &|s: &Skill| vec![s.name.clone(), s.display().into()]), none())?;
        Ok(l.swap_remove(at))
    };

    if s.kind == Kind::WellKnown {
        let mut all = wellknown::discover(cx, &s.url, include_internal, false)?;
        if all.is_empty() { let got = download::get(cx, &s.url, &download::USUAL)?; return write(&one(look(&got.root, None)?)?).map(Some) }
        let names: Vec<String> = all.iter().map(|s| s.install_name.clone()).collect();
        let at = pick(given, selector, &names, |w| { let w = w.to_lowercase(); (0..all.len()).filter(|i| all[*i].install_name.to_lowercase() == w || all[*i].name.to_lowercase() == w).collect() }, none())?;
        let mut site = all.swap_remove(at);
        site.load(cx)?;
        let scratch = Scratch::new()?;
        return write(&site.skill(&scratch.0)?).map(Some);
    }
    // What the skill is in, until it has been copied.
    let (mut _clone, mut _got, mut _blob) = (None, None, None);
    let skills = match s.kind {
        Kind::Download => { let g = download::get(cx, &s.url, &download::USUAL)?; let l = look(&g.root, None)?; _got = Some(g); l }
        Kind::Local => { if !exists(&s.url) { return Err(coded!(SKILLS_LOCAL_PATH_NOT_FOUND, "Local path does not exist: {}", s.url)) } look(&s.url, s.subpath.as_deref())? }
        _ => match if !full_depth && blob::owner_allowed(&s) { blob::try_install(cx, &s, selector, include_internal, None)? } else { Err(NoBlob::Other) } {
            Ok(mut b) => { let l = std::mem::take(&mut b.skills); _blob = Some(b); l.into_iter().map(|s| Skill { whole: true, ..s }).collect() }
            Err(_) => { let c = source::checkout(&cx.f, &Source { subpath: None, ..s.clone() }, cx.submodules, &cx.env)?.with_submodules(); let l = look(&c.root, s.subpath.as_deref())?; _clone = Some(c); l }
        },
    };
    let skill = one(skills)?;
    if !o.bypass && let Some((_, f)) = audit::flags(cx, &[(&s, vec![&skill])]).first() {
        let ask = |name: &str| format!("Use {name} with {} anyway?", agent.map_or("", |a| a.name));
        if !f.go_on(if agent.is_some() && prompt::tty() && cx.caller().is_none() { Some(&ask) } else { None }, false)? { ui::err_line(&format!("Skipped {}", discover::sanitize_metadata(&f.name))); return Ok(None) }
    }
    write(&skill).map(Some)
}

/// The skill's files put where the agent can read them, and the prompt that says so.
fn write(s: &Skill) -> R<String> {
    let top = Scratch::named("skills-use-")?;
    let dir = join!(top.0, place::folder_name(&s.name));
    if !place::safe(&top.0, &dir) { return Err(coded!(SKILLS_UNSAFE_SKILL_NAME, "{}", place::UNSAFE)) }
    // It stays: the prompt points at it.
    std::mem::forget(top);
    place::copy(s, &dir)?;
    let md = read_text(&join!(s.path, s.skill_md))?;
    let mut text = format!("You are being given a Skill to execute for the user's next request.\n\nUse the following SKILL.md as your instructions:\n\n<SKILL.md>\n{md}\n</SKILL.md>");
    if more_than_md(&dir, true) { text += &format!("\n\nSupporting files for this skill were downloaded to:\n{dir}\n\nWhen the SKILL.md references relative paths, read them from that directory.") }
    Ok(text + "\n")
}
/// `containsSupportingFiles`.
fn more_than_md(dir: &str, top: bool) -> bool { discover::entries(dir).unwrap_or_default().iter().any(|e| if e.is_dir { more_than_md(&join!(dir, e.name), false) } else { !(top && e.name.eq_ignore_ascii_case("skill.md")) }) }
