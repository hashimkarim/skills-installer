//! The `skills` command: what each word starts (cli.mjs).

use crate::config::Config;
use crate::cx::Cx;
use crate::fs::{Error, R};
use crate::prompt::NobodyThere;
use crate::run::Env;
use crate::ui::{self, sgr};
use crate::{add, aliases, coded, config_command, find, host, init, install, list, migrate, remove, sync, telemetry, update, use_command};

fn painted(text: &str) -> String {
    let mut t = host::named(text);
    for (k, code) in [("BOLD", "1"), ("CYAN", "36"), ("YELLOW", "33"), ("DIM", "38;5;102"), ("TEXT", "38;5;145"), ("RESET", "0"), ("G0", "38;5;250"), ("G1", "38;5;248"), ("G2", "38;5;245"), ("G3", "38;5;243"), ("G4", "38;5;240"), ("G5", "38;5;238")] { t = t.replace(&format!("{{{k}}}"), &sgr(code)) }
    t
}
fn logo() { if !host::hosted() { ui::out(&painted(include_str!("text/logo.txt"))) } }
pub fn config_help() { ui::out(&painted(include_str!("text/config.txt"))) }
fn help() { ui::out(&painted(include_str!("text/help.txt"))) }

/// The same for another program, which has these commands as its own.
pub fn run_for(h: host::Host) -> i32 { host::set(h); run() }
/// Runs a command line in this process; the exit code.
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let env = Env::of_process();
    #[cfg(windows)]
    crate::term::follow_escapes();
    ui::init(&env, &args);
    let done = std::panic::catch_unwind(|| start(&args, &env)).unwrap_or_else(|why| if why.is::<NobodyThere>() { Ok(()) } else { std::panic::resume_unwind(why) });
    match done {
        Ok(()) => ui::exit_code(),
        Err(e) => e.exits().unwrap_or_else(|| { ui::err_line(&format!("Error: {}", ui::format_error(&e))); 1 }),
    }
}
fn start(args: &[String], env: &Env) -> R<()> {
    let home = env.some(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok_or_else(|| Error::from("no home folder is set"))?;
    let cwd = std::env::current_dir().map_err(|e| Error::from(format!("no working folder: {e}")))?;
    let mut cx = Cx::new(home, &cwd.to_string_lossy(), env)?;
    let done = dispatch(&mut cx, args);
    telemetry::send(&cx);
    done
}

/// `loadCliConfig`.
fn config(cx: &mut Cx, args: &[String], no_config: bool, no_telemetry: bool, audit: Option<bool>) -> R<Config> {
    let has = |f: &str| args.iter().any(|a| a == f);
    let c = Config::load(cx, no_config || has("--no-config"), true)?;
    c.apply(cx, no_telemetry || has("--no-telemetry"), audit);
    Ok(c)
}

fn dispatch(cx: &mut Cx, args: &[String]) -> R<()> {
    let Some((cmd, rest)) = args.split_first() else {
        if cx.caller().is_none() { logo(); ui::out(&painted(include_str!("text/banner.txt"))) }
        return Ok(());
    };
    let cmd = cmd.as_str();
    match cmd {
        "--version" | "-v" => { ui::line(&format!("{} (matches skills {})", env!("CARGO_PKG_VERSION"), crate::MATCHES)); return Ok(()) }
        "--help" | "-h" => { help(); return Ok(()) }
        _ => {}
    }
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        match cmd { "remove" | "rm" | "r" => ui::out(&painted(include_str!("text/remove.txt"))), "config" => config_help(), _ => help() }
        return Ok(());
    }
    let person = cx.caller().is_none();
    match cmd {
        "list" | "ls" => { let c = config(cx, rest, false, false, None)?; list::run(cx, rest, &c) }
        "i" | "install" | "a" | "add" => {
            let (words, o, errors) = add::parse(rest);
            if matches!(cmd, "i" | "install") && words.is_empty() { return restore(cx, rest) }
            if !errors.is_empty() {
                for e in &errors { ui::err_line(&format!("Error: {}", ui::format_error(e))) }
                if o.json { ui::line("[]") }
                return Err(Error::exit(1));
            }
            if person && !o.json && !o.quiet { logo() }
            let c = config(cx, rest, o.no_config, o.no_telemetry, o.audit)?;
            add::run(cx, words.first().map(String::as_str), o, &c)
        }
        "remove" | "rm" | "r" => { let (names, o) = remove::parse(rest)?; let c = config(cx, rest, o.no_config, o.no_telemetry, None)?; remove::run(cx, names, o, &c) }
        "config" => config_command::run(cx, rest),
        "aliases" if !host::hosted() => aliases::run(cx, rest),
        "find" | "search" | "f" | "s" => {
            let (o, errors) = find::parse(rest);
            let c = if errors.is_empty() { config(cx, rest, false, false, None)? } else { Config::default() };
            if errors.is_empty() && person { logo(); ui::line("") }
            find::run(cx, &o, &errors, &c)
        }
        "init" => {
            let name = init::parse(rest)?;
            if person { logo() }
            ui::line("");
            init::run(cx, name.as_deref())
        }
        "use" => {
            let (words, o, errors) = use_command::parse(rest);
            let c = config(cx, rest, o.no_config, false, o.audit)?;
            use_command::run(cx, &words, &o, &errors, &c)
        }
        "experimental_install" => restore(cx, rest),
        "sync" | "experimental_sync" => {
            let mut o = sync::parse(rest)?;
            let c = config(cx, rest, o.no_config, o.no_telemetry, None)?;
            if person { logo() }
            sync::run(cx, &mut o, &c)
        }
        "migrate" => { let c = config(cx, rest, false, false, None)?; migrate::run(cx, rest, &c) }
        "check" | "update" | "upgrade" => {
            let has = |f: &str| rest.iter().any(|a| a == f);
            let audit = if has("--audit") { Some(true) } else if has("--bypass-audit") { Some(false) } else { None };
            let c = config(cx, rest, false, false, audit)?;
            update::run(cx, update::Options { check: cmd == "check", ..update::parse(rest)? }, &c)
        }
        _ => { ui::line(&ui::format_error(&coded!(SKILLS_UNKNOWN_COMMAND, "Unknown command: {cmd}").fix("Run skills --help for usage."))); Err(Error::exit(1)) }
    }
}
/// `install` with nothing named: what skills-lock.json says.
fn restore(cx: &mut Cx, args: &[String]) -> R<()> {
    let o = install::parse(args)?;
    let c = config(cx, args, o.no_config, o.no_telemetry, None)?;
    if cx.caller().is_none() { logo() }
    install::run(cx, &o, &c)
}
