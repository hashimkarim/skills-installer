//! Another program that has this one's commands as its own, under its name:
//! skillpedia, which also checks what a skill holds before it is installed.

use std::path::Path;
use std::sync::OnceLock;

use crate::ui;

/// That program.
pub struct Host {
    /// What people type to start it.
    pub name: &'static str,
    /// What to say of a skill `add` is about to install, from its name and the folder its files are in.
    pub check: fn(&str, &Path) -> Option<String>,
}
static HOST: OnceLock<Host> = OnceLock::new();

pub fn set(h: Host) { let _ = HOST.set(h); }
pub fn hosted() -> bool { HOST.get().is_some() }
pub fn name() -> &'static str { HOST.get().map_or("skills", |h| h.name) }

/// Text of this program's own, with the commands in it as they are typed here.
pub fn named(text: &str) -> String { match HOST.get() { Some(h) => renamed(text, h.name), None => text.into() } }
fn renamed(text: &str, to: &str) -> String {
    const WORDS: [&str; 13] = ["<command>", "add", "check", "config", "find", "init", "install", "migrate", "remove", "rm", "sync", "update", "use"];
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find("skills ") {
        let (before, after) = (&rest[..i], &rest[i + 7..]);
        let word = after.split(|c: char| !c.is_ascii_alphabetic() && c != '<' && c != '>').next().unwrap_or("");
        let ours = (WORDS.contains(&word) || after.starts_with("--help")) && !before.ends_with(|c: char| c.is_alphanumeric() || "/-_".contains(c)) && !before.ends_with("npx ");
        out += before;
        out += if ours { to } else { "skills" };
        out.push(' ');
        rest = after;
    }
    out + rest
}

/// Shows what the host has to say of the skills about to be installed.
pub fn check<'a>(skills: impl Iterator<Item = (&'a str, &'a str)>) {
    let Some(h) = HOST.get() else { return };
    let said: Vec<String> = skills.filter_map(|(name, dir)| (h.check)(name, Path::new(dir))).collect();
    if !said.is_empty() { ui::loud_note(&said.join("\n\n"), "What is inside") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_commands_take_the_hosts_name() {
        for (text, want) in [
            ("Run `skills update -g` to update them.", "Run `sp update -g` to update them."), ("Usage: skills <command> [options]", "Usage: sp <command> [options]"),
            ("npx skills add a/b, vercel-labs/skills add", "npx skills add a/b, vercel-labs/skills add"), ("2 skills have new updates in skills config set", "2 skills have new updates in sp config set"),
            ("Run skills --help for usage.", "Run sp --help for usage."), ("Installed skills ", "Installed skills "),
        ] { assert_eq!(super::renamed(text, "sp"), want) }
    }
}
