//! The `skill-stack` command: the skills CLI's arguments, for the parts that
//! are ported. Anything else is refused by name, never ignored.

use std::process::ExitCode;

use skill_stack::{Env, Error, R};

const USAGE: &str = "skill-stack: a Rust port of the skills CLI (work in progress)

  skill-stack add SOURCE [-s NAME...] -y [-g | -p]
  skill-stack add SOURCE -l
  skill-stack update NAME -g -y
  skill-stack --version

SOURCE is a GitHub repo: owner/repo, owner/repo@skill, owner/repo/path/to/skill,
any of them with #branch-or-tag, or a github.com URL. For anything else, use
npx skills.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
    }
}

fn dispatch(args: &[String]) -> R<()> {
    let Some((cmd, rest)) = args.split_first() else { println!("{USAGE}"); return Ok(()) };
    match cmd.as_str() {
        "-h" | "--help" | "help" => println!("{USAGE}"),
        "-v" | "--version" => println!("{} (matches skills {})", env!("CARGO_PKG_VERSION"), skill_stack::MATCHES),
        "add" | "a" => add(rest)?,
        "update" | "upgrade" => update(rest)?,
        other => return Err(format!("{other} isn't supported yet; use npx skills {other}").into()),
    }
    Ok(())
}

/// The flags both commands read, and the words between them.
#[derive(Default)]
struct Flags { global: bool, project: bool, yes: bool, list: bool, skills: Vec<String>, words: Vec<String> }

fn flags(args: &[String], add: bool) -> R<Flags> {
    let mut f = Flags::default();
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-g" | "--global" => f.global = true,
            "-p" | "--project" => f.project = true,
            "-y" | "--yes" => f.yes = true,
            "-l" | "--list" if add => f.list = true,
            "-s" | "--skill" if add => while let Some(n) = it.next_if(|n| !n.starts_with('-')) { f.skills.push(n.clone()) },
            flag if flag.starts_with('-') => return Err(format!("{flag} isn't supported yet; use npx skills").into()),
            word => f.words.push(word.into()),
        }
    }
    if f.global && f.project { return Err("choose one of -g and -p".into()) }
    Ok(f)
}

fn home(env: &Env) -> R<String> {
    env.some(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(String::from).ok_or_else(|| Error::from("no home folder is set"))
}

fn add(args: &[String]) -> R<()> {
    let f = flags(args, true)?;
    // The tool reads the first source and passes over the rest.
    let Some(from) = f.words.first() else { return Err(format!("Missing required argument: source\n\n{USAGE}").into()) };
    let env = Env::of_process();
    if f.list {
        for s in skill_stack::list_from(&env, from, &f.skills)? { println!("{}\n  {}", s.name, s.description) }
        return Ok(());
    }
    if !f.yes { return Err("choosing skills interactively isn't supported yet: pass -y, and name skills with -s".into()) }
    let project = if f.global { None } else { Some(std::env::current_dir().map_err(|e| Error::from(format!("no working folder: {e}")))?.to_string_lossy().into_owned()) };
    skill_stack::add_from(&home(&env)?, &env, from, &f.skills, project.as_deref(), true)
}

fn update(args: &[String]) -> R<()> {
    let f = flags(args, false)?;
    let [name] = &f.words[..] else { return Err("updating several skills at once isn't supported yet: give one name".into()) };
    if !f.global || !f.yes { return Err("only -g -y is supported yet; use npx skills".into()) }
    let env = Env::of_process();
    skill_stack::update(&home(&env)?, &env, name, true)
}
