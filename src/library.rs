//! The calls other programs make: what `skills add`, `skills add -l` and
//! `skills update` do, asking nothing. They read no config file and don't
//! ask skills.sh for security audits.

use crate::add as adding;
use crate::config::Config;
use crate::cx::Cx;
use crate::fs::{Error, R};
use crate::parse;
use crate::resolve::{resolve, site, Want};
use crate::run::Env;
use crate::ui::{self, Spinner};
use crate::{discover, output, update as updating};

/// A skill a source offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed { pub name: String, pub description: String }

fn cwd() -> String { std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| ".".into()) }
fn tree_url(repo: &str, pin: &str) -> String { format!("https://github.com/{repo}/tree/{pin}") }

/// Runs a command. What it prints is shown here, or else is the error's when it fails.
fn call(shown: bool, f: impl FnOnce() -> R<()>) -> R<()> {
    let run = || (f(), ui::exit_code());
    let ((r, code), said) = if shown { (run(), String::new()) } else { let ((r, _), said, code) = ui::keep(run); ((r, code), said) };
    let said = ui::strip(&said);
    match r {
        Ok(()) if code == 0 => Ok(()),
        Err(e) if e.exits() == Some(0) => Ok(()),
        Err(e) if e.exits().is_none() => Err(if said.is_empty() { e } else { let msg = format!("{}\n{said}", e.msg); Error { msg, ..e } }),
        _ => Err(if said.is_empty() { "it failed, for the reasons printed above".into() } else { said.into() }),
    }
}

/// `add OWNER/REPO/tree/COMMIT -l`.
pub fn list(env: &Env, repo: &str, pin: &str) -> R<Vec<Listed>> { list_from(env, &tree_url(repo, pin), &[]) }
/// `add <source> -l`: the skills a source holds, in the order the tool prints them.
pub fn list_from(env: &Env, from: &str, names: &[String]) -> R<Vec<Listed>> {
    let cx = Cx::new("", &cwd(), env)?;
    let s = parse::add_source(from, &cx.cwd, env)?;
    let names: Vec<String> = names.iter().chain(s.skill.as_ref().filter(|n| !names.contains(n))).cloned().collect();
    let internal = !names.is_empty();
    let own = if s.kind == parse::Kind::WellKnown { site(&cx, &s.url, internal)? } else { None };
    let found = match own { Some(f) => f, None => resolve(&cx, &s, &Want { names: &names, patterns: true, internal, ..Want::default() }, &mut Spinner::silent())? };
    if found.skills.is_empty() { return Err("No valid skills found. Skills require a SKILL.md with name and description.".into()) }
    let (plugins, rest) = output::by_plugin(&found.skills, |s: &discover::Skill| s.plugin_names.clone());
    // One that several plugins list is in each group, but once here.
    let mut l: Vec<&discover::Skill> = Vec::new();
    for s in plugins.into_iter().flat_map(|(_, l)| l).chain(rest) { if !l.iter().any(|x| std::ptr::eq(*x, s)) { l.push(s) } }
    Ok(l.into_iter().map(|s| Listed { name: s.name.clone(), description: s.description.clone() }).collect())
}

/// `add OWNER/REPO/tree/COMMIT -g|-p -s NAME… -y`. `project`: the project folder for `-p`.
pub fn add(home: &str, env: &Env, repo: &str, pin: &str, names: &[String], project: Option<&str>, shown: bool) -> R<()> { add_from(home, env, &tree_url(repo, pin), names, project, shown) }
/// `add <source> -g|-p [-s NAME…] -y`: with no name, every skill it holds.
pub fn add_from(home: &str, env: &Env, from: &str, names: &[String], project: Option<&str>, shown: bool) -> R<()> {
    let cx = Cx::new(home, project.unwrap_or(&cwd()), env)?;
    let o = adding::Options { global: Some(project.is_none()), yes: true, skill: (!names.is_empty()).then(|| names.to_vec()), bypass_audit: true, no_config: true, ..adding::Options::default() };
    call(shown, || adding::run(&cx, Some(from), o, &Config::default()))
}

/// `update NAME -g -y`: a tracked skill reinstalled when its folder changed upstream or went missing.
pub fn update(home: &str, env: &Env, name: &str, shown: bool) -> R<()> {
    let cx = Cx::new(home, &cwd(), env)?;
    let o = updating::Options { global: true, yes: true, no_audit: true, skills: Some(vec![name.into()]), ..updating::Options::default() };
    call(shown, || updating::run(&cx, o, &Config::default()))
}
