//! `skills init`: a SKILL.md to start from (init.mjs).

use crate::args;
use crate::cx::Cx;
use crate::fs::{exists, mkdirs, write, R};
use crate::path::basename;
use crate::ui::{self, sgr};
use crate::{join, yaml_write};

/// `parseInitOptions`: the name.
pub fn parse(args: &[String]) -> R<Option<String>> { Ok(args::parse(args, &[], false).check()?.words.into_iter().next()) }

pub fn run(cx: &Cx, given: Option<&str>) -> R<()> {
    let name = given.filter(|n| !n.is_empty()).map_or_else(|| basename(&cx.cwd), String::from);
    let dir = if given.is_some() { join!(cx.cwd, name) } else { cx.cwd.clone() };
    let (file, shown) = (join!(dir, "SKILL.md"), if given.is_some() { format!("{name}/SKILL.md") } else { "SKILL.md".into() });
    let (dim, text, reset) = (sgr("38;5;102"), sgr("38;5;145"), sgr("0"));
    if exists(&file) { ui::line(&format!("{text}Skill already exists at {dim}{shown}{reset}")); return Ok(()) }
    if given.is_some() { mkdirs(&dir)? }
    write(&file, &include_str!("text/skill.md").replace("{YAML}", yaml_write::stringify(&name.as_str().into()).trim_end()).replace("{NAME}", &name))?;
    ui::line(&include_str!("text/init.txt").replace("{TEXT}", &text).replace("{DIM}", &dim).replace("{RESET}", &reset).replace("{PATH}", &shown).replace("{NAME}", &name));
    Ok(())
}
