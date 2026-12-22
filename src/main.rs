//! The `skill-stack` command: the skills CLI's arguments, for the parts that
//! are ported. Anything else is refused by name, never ignored.

use std::process::ExitCode;

use skill_stack::{Env, Error, R};

const USAGE: &str = "skill-stack: a Rust port of the skills CLI (work in progress)

  skill-stack add https://github.com/OWNER/REPO/tree/COMMIT -s NAME... -y [-g | -p]
  skill-stack add https://github.com/OWNER/REPO/tree/COMMIT -l
  skill-stack update NAME -g -y
  skill-stack --version

COMMIT is a full 40-character commit. For anything else, use npx skills.";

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

/// `https://github.com/OWNER/REPO/tree/COMMIT`, the one source form ported so far.
fn source(words: &[String]) -> R<(String, String)> {
    let [url] = words else { return Err(USAGE.into()) };
    let parts: Vec<&str> = url.strip_prefix("https://github.com/").unwrap_or("").split('/').collect();
    match parts[..] {
        [owner, repo, "tree", pin] if skill_stack::is_source(&format!("{owner}/{repo}"), pin) => Ok((format!("{owner}/{repo}"), pin.into())),
        _ => Err(format!("{url} isn't a source this supports yet: give https://github.com/OWNER/REPO/tree/COMMIT, or use npx skills").into()),
    }
}

fn add(args: &[String]) -> R<()> {
    let f = flags(args, true)?;
    let (repo, pin) = source(&f.words)?;
    let env = Env::of_process();
    if f.list {
        for s in skill_stack::list(&env, &repo, &pin)? { println!("{}\n  {}", s.name, s.description) }
        return Ok(());
    }
    if f.skills.is_empty() || !f.yes { return Err("choosing skills interactively isn't supported yet: name them with -s, and pass -y".into()) }
    if f.skills.iter().any(|s| s.contains(['*', '?', '[', ']', '{', '}', '(', ')', '!'])) { return Err("-s patterns aren't supported yet: give whole names".into()) }
    let project = if f.global { None } else { Some(std::env::current_dir().map_err(|e| Error::from(format!("no working folder: {e}")))?.to_string_lossy().into_owned()) };
    skill_stack::add(&home(&env)?, &env, &repo, &pin, &f.skills, project.as_deref(), true)
}

fn update(args: &[String]) -> R<()> {
    let f = flags(args, false)?;
    let [name] = &f.words[..] else { return Err("updating several skills at once isn't supported yet: give one name".into()) };
    if !f.global || !f.yes { return Err("only -g -y is supported yet; use npx skills".into()) }
    let env = Env::of_process();
    skill_stack::update(&home(&env)?, &env, name, true)
}
