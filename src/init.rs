//! `skills init`: a SKILL.md to start from (init.mjs).

use crate::args;
use crate::cx::Cx;
use crate::fs::{exists, mkdirs, write, R};
use crate::path::{basename, is_absolute, relative, resolve, SEP};
use crate::ui::{self, sgr};
use crate::{coded, join, yaml_write};

/// `parseInitOptions`: the name.
pub fn parse(args: &[String]) -> R<Option<String>> { Ok(args::parse(args, &[], false).check()?.words.into_iter().next()) }

pub fn run(cx: &Cx, given: Option<&str>) -> R<()> {
    let dir = resolve(&[&cx.cwd, given.unwrap_or("")]);
    let name = basename(&dir);
    if name.is_empty() { return Err(coded!(SKILLS_INVALID_OPTION_VALUE, "name must be a directory path with a skill name")) }
    let file = join!(dir, "SKILL.md");
    let from = relative(&cx.cwd, &file);
    let inside = from != ".." && !from.starts_with(&format!("..{SEP}")) && !is_absolute(&from);
    let shown = if inside { from.replace(SEP, "/") } else { file.clone() };
    let url = if inside { shown.clone() } else { format!("{name}/SKILL.md") };
    let (dim, text, reset) = (sgr("38;5;102"), sgr("38;5;145"), sgr("0"));
    if exists(&file) { ui::line(&format!("{text}Skill already exists at {dim}{shown}{reset}")); return Ok(()) }
    if given.is_some_and(|n| !n.is_empty()) { mkdirs(&dir)? }
    write(&file, &include_str!("text/skill.md").replace("{YAML}", yaml_write::stringify(&name.as_str().into()).trim_end()).replace("{NAME}", &name))?;
    // In one go, as a name may itself hold a placeholder.
    ui::line(&crate::re!(r"\{(TEXT|DIM|RESET|URL|PATH|NAME)\}").replace_all(include_str!("text/init.txt"), |c: &regex::Captures| match &c[1] { "TEXT" => &text, "DIM" => &dim, "RESET" => &reset, "URL" => &url, "PATH" => &shown, _ => &name }.clone()));
    Ok(())
}
