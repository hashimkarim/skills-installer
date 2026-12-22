//! Putting a skill where each agent reads it, as skills@1.11.0's installer
//! chunk does: the real folder in `.agents/skills/<name>`, the other agents
//! linked to it (relative symlinks; junctions on Windows) or given copies.

use std::fs;

use crate::fs::R;
use crate::path::{dirname, relative, resolve};
use crate::{bail, join};

use crate::agents::{Agent, Ctx};
use crate::discover::find_skill_md;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Copy, Symlink }

/// `sanitizeName`.
pub fn folder_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let lower: String = name.to_lowercase().nfc().collect();
    let mut s = String::new();
    let mut run = false;
    for ch in lower.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '.' || ch == '_' { s.push(ch); run = false } else if !run { s.push('-'); run = true }
    }
    let s = s.trim_matches(|c| c == '.' || c == '-').to_string();
    if s.chars().any(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) { return s.chars().take(255).collect() }
    let fallback = non_ascii_name(&lower);
    if !fallback.is_empty() { return fallback }
    let s: String = s.chars().take(255).collect();
    if s.is_empty() { "unnamed-skill".into() } else { s }
}
/// `sanitizeNonAsciiName`: letters, marks and numbers joined by `-`, at most 255 bytes.
fn non_ascii_name(lower: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let keep = |c: char| c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c);
    let mut cleaned = String::new();
    let mut run = false;
    for ch in lower.chars() { if keep(ch) { cleaned.push(ch); run = false } else if !run { cleaned.push('-'); run = true } }
    // `(^|-)[\p{M}-]+` → the separator alone: drop marks and dashes that follow the start or a dash.
    let mut tidy = String::new();
    let mut after_sep = true;
    for ch in cleaned.chars() {
        let mark_or_dash = ch == '-' || unicode_normalization::char::is_combining_mark(ch);
        if after_sep && mark_or_dash { if ch == '-' && !tidy.is_empty() && !tidy.ends_with('-') { tidy.push('-') } continue }
        after_sep = ch == '-';
        tidy.push(ch);
    }
    let mut out = String::new();
    for g in tidy.graphemes(true) { if out.len() + g.len() > 255 { break } out.push_str(g) }
    out.trim_end_matches('-').into()
}

/// `getCanonicalSkillsDir`: `.agents/skills` under HOME (global) or the project.
pub fn canonical_root(base: &str) -> String { join!(base, ".agents", "skills") }

/// `getAgentBaseDir`.
pub fn agent_base(a: &Agent, global: bool, base: &str, ctx: &Ctx) -> String {
    if if global { a.reads_canonical_globally() } else { a.universal() } { return canonical_root(base) }
    if global { return a.global_dir(ctx).unwrap_or_else(|| join!(base, a.project)) }
    join!(base, a.project)
}

/// `defaultInstallMode`.
pub fn default_mode(targets: &[&Agent], global: bool, base: &str, ctx: &Ctx) -> Mode {
    let mut bases: Vec<String> = targets.iter().map(|a| agent_base(a, global, base, ctx)).collect();
    bases.sort();
    bases.dedup();
    if bases.len() <= 1 || targets.iter().all(|a| a.owns_canonical) { Mode::Copy } else { Mode::Symlink }
}

/// `shouldSkipProjectAgentDir`.
fn skips_agent_dir(a: &Agent, global: bool, cwd: &str) -> bool {
    if global || a.universal() || a.create_project_dir { return false }
    if let Some(f) = a.detect_project { return !f(cwd) }
    let root = a.project.split('/').next().unwrap_or("");
    fs::metadata(join!(cwd, root)).is_err()
}

fn real(p: &str) -> Option<String> { fs::canonicalize(p).ok().map(|p| p.to_string_lossy().into_owned()) }
fn safe(base: &str, target: &str) -> bool {
    let (b, t) = (crate::path::normalize(&resolve(&[base])), crate::path::normalize(&resolve(&[target])));
    t == b || t.starts_with(&format!("{b}{}", std::path::MAIN_SEPARATOR))
}

/// `assertNotCategoryDir`: a real folder with no SKILL.md whose children have one is a category, never replaced.
fn not_category(path: &str) -> R<()> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) || fs::metadata(join!(path, "SKILL.md")).is_ok() { return Ok(()) }
    let mut skills: Vec<String> = fs::read_dir(path).map(|r| r.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| fs::metadata(join!(path, n, "SKILL.md")).is_ok()).collect()).unwrap_or_default();
    if skills.is_empty() { return Ok(()) }
    skills.sort();
    bail!("{path} holds other skills ({}); it is a category folder, not a skill, and was left alone", skills.join(", "))
}

/// Files and folders the tool never copies.
fn excluded(name: &str, is_dir: bool) -> bool { name == "metadata.json" || (is_dir && matches!(name, ".git" | "__pycache__" | "__pypackages__")) }

/// `isAllowedLinkTarget`: inside the repo and not under any `.git`.
pub fn allowed_link(root: &str, target: &str) -> bool {
    if target != root && !target.starts_with(&format!("{root}{}", std::path::MAIN_SEPARATOR)) { return false }
    !relative(root, target).split(std::path::MAIN_SEPARATOR).any(|p| p.eq_ignore_ascii_case(".git"))
}

/// `replaceWithSkillCopy`: a fresh copy of the skill folder at `dest`.
fn write_copy(src: &str, dest: &str, root: &str, warn: &mut Vec<String>) -> R<()> {
    let md = find_skill_md(src).unwrap_or_else(|| join!(src, "SKILL.md"));
    match fs::symlink_metadata(&md) {
        Err(_) => bail!("SKILL.md is missing in {src}"),
        Ok(m) if m.is_symlink() => match real(&md) {
            None => bail!("SKILL.md is a broken symlink in {src}"),
            Some(t) if !allowed_link(root, &t) => bail!("SKILL.md in {src} is a symlink outside the skill directory"),
            _ => {}
        },
        _ => {}
    }
    not_category(dest)?;
    let _ = remove(dest);
    crate::fs::mkdirs(dest)?;
    copy_dir(src, dest, root, &mut Vec::new(), warn)
}
fn remove(p: &str) -> std::io::Result<()> {
    match fs::symlink_metadata(p) { Ok(m) if m.is_dir() => fs::remove_dir_all(p), Ok(_) => fs::remove_file(p).or_else(|_| fs::remove_dir(p)), Err(e) => Err(e) }
}

/// `copyDirectory`: links inside the repo are followed, others skipped with a warning; modes kept.
fn copy_dir(src: &str, dest: &str, root: &str, ancestors: &mut Vec<String>, warn: &mut Vec<String>) -> R<()> {
    let real_src = real(src).unwrap_or_else(|| src.into());
    if ancestors.contains(&real_src) { warn.push(format!("skipped a symlink cycle at {src}")); return Ok(()) }
    ancestors.push(real_src);
    crate::fs::mkdirs(dest)?;
    for e in crate::discover::entries(src).unwrap_or_default() {
        if excluded(&e.name, e.is_dir) { continue }
        let (s, d) = (join!(src, e.name), join!(dest, e.name));
        let mut is_dir = e.is_dir;
        if e.is_link {
            match real(&s) {
                None => { warn.push(format!("skipped broken symlink {s}")); continue }
                Some(t) if !allowed_link(root, &t) => { warn.push(format!("skipped symlink {s}: it points outside the skill")); continue }
                Some(t) => { is_dir = fs::metadata(&t).is_ok_and(|m| m.is_dir()); if is_dir && excluded(&e.name, true) { continue } }
            }
        }
        if is_dir { copy_dir(&s, &d, root, ancestors, warn)?; continue }
        fs::copy(&s, &d).map_err(|err| crate::fs::Error::from(format!("copy {s}: {err}")))?;
        let mode = crate::fs::mode(&s).unwrap_or(0o644) & 0o777;
        crate::fs::chmod(&d, mode)?;
    }
    ancestors.pop();
    Ok(())
}

/// A link that loops back on itself.
fn eloop(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    { e.raw_os_error() == Some(libc::ELOOP) }
    #[cfg(not(unix))]
    { let _ = e; false }
}

/// `createSymlink`: false when a link couldn't be made (the caller copies instead).
fn link(target: &str, at: &str) -> R<bool> {
    let (rt, ra) = (real(target).unwrap_or_else(|| resolve(&[target])), real(at).unwrap_or_else(|| resolve(&[at])));
    if rt == ra { return Ok(true) }
    let parent_real = |p: &str| { let r = resolve(&[p]); real(&dirname(&r)).map_or(r.clone(), |d| join!(d, crate::path::basename(&r))) };
    if parent_real(target) == parent_real(at) { return Ok(true) }
    match fs::symlink_metadata(at) {
        Ok(m) => { if m.is_dir() { not_category(at)? } let _ = remove(at); }
        Err(e) if eloop(&e) => { let _ = fs::remove_file(at); }
        Err(_) => {}
    }
    let dir = dirname(at);
    if crate::fs::mkdirs(&dir).is_err() { return Ok(false) }
    let real_dir = real(&dir).unwrap_or(dir);
    #[cfg(windows)]
    let made = { let _ = &real_dir; junction::create(resolve(&[target]), at).is_ok() };
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(relative(&real_dir, target), at).is_ok();
    Ok(made)
}

/// The outcome for one agent.
pub enum Placed { Done, Skipped(String) }

/// `installForAgent` for a skill folder from the downloaded repo.
#[allow(clippy::too_many_arguments)]
pub fn install_for(name: &str, src: &str, root: &str, a: &Agent, global: bool, base: &str, ctx: &Ctx, mode: Mode, canonical_ready: bool, warn: &mut Vec<String>) -> R<Placed> {
    if global && a.global_dir(ctx).is_none() { bail!("{} does not support global skill installation", a.id) }
    let folder = folder_name(name);
    let agent_base = agent_base(a, global, base, ctx);
    let agent_dir = join!(agent_base, folder);
    let canon_base = if a.owns_canonical && mode == Mode::Symlink { agent_base.clone() } else { canonical_root(base) };
    let canonical = join!(canon_base, folder);
    if !safe(&canon_base, &canonical) || !safe(&agent_base, &agent_dir) { bail!("Invalid skill name: potential path traversal detected") }
    let skip = skips_agent_dir(a, global, ctx.cwd);
    if mode == Mode::Copy {
        if skip { return Ok(Placed::Skipped(agent_dir)) }
        write_copy(src, &agent_dir, root, warn)?;
        return Ok(Placed::Done);
    }
    let reads_canonical = global && a.reads_canonical_globally();
    if !canonical_ready { not_category(&canonical)? }
    if !reads_canonical && !skip { not_category(&agent_dir)? }
    if !canonical_ready { write_copy(src, &canonical, root, warn)? }
    if reads_canonical { return Ok(Placed::Done) }
    if skip { return Ok(Placed::Skipped(agent_dir)) }
    if link(&canonical, &agent_dir)? { return Ok(Placed::Done) }
    write_copy(src, &agent_dir, root, warn)?;
    warn.push(format!("Symlinks failed for: {}", a.id));
    Ok(Placed::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_follow_the_tool() {
        assert_eq!(folder_name("stitch::generate-design"), "stitch-generate-design");
        assert_eq!(folder_name("..My Skill.."), "my-skill");
        assert_eq!(folder_name("Ünïcode"), "n-code");
        assert_eq!(folder_name("日本語"), "日本語");
        assert_eq!(folder_name("!!!"), "unnamed-skill");
    }
}
