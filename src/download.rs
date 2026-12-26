//! A skill behind a plain link: one SKILL.md, or a zip or tar of a folder
//! (`downloadSource`).

use std::time::Duration;

use crate::archive::{self, Files, Limits};
use crate::cx::Cx;
use crate::fs::R;
use crate::http::Failed;
use crate::source::Scratch;
use crate::{coded, join};

/// The most that is downloaded and unpacked, unless `SKILLS_DOWNLOAD_MAX_BYTES`, `SKILLS_EXTRACT_MAX_BYTES` and `SKILLS_EXTRACT_MAX_FILES` say otherwise.
pub struct Max { pub download: u64, pub bytes: u64, pub files: u64 }
pub const USUAL: Max = Max { download: 0xa0_0000, bytes: 26_214_400, files: 1000 };

/// What was at the link. Links in it may not leave the folder they are in.
pub struct Got { pub scratch: Scratch, pub root: String, pub is_md: bool }

fn limit(cx: &Cx, name: &str, usual: u64) -> u64 { cx.env.get(name).and_then(crate::js::parse_int).filter(|n| *n > 0).map_or(usual, |n| n as u64) }

pub fn get(cx: &Cx, url: &str, max: &Max) -> R<Got> {
    let most = limit(cx, "SKILLS_DOWNLOAD_MAX_BYTES", max.download);
    let res = cx.f.site(url, &[], Duration::from_secs(30), most).map_err(|e| match e { Failed::TooLarge => coded!(SKILLS_DOWNLOAD_TOO_LARGE, "Download is larger than {most} bytes. Set SKILLS_DOWNLOAD_MAX_BYTES to override."), e => e.said() })?;
    if !res.ok() { return Err(coded!(SKILLS_DOWNLOAD_HTTP_ERROR, "Download failed with HTTP {}", res.status)) }
    if matches!(res.status, 204 | 205) { return Err(coded!(SKILLS_DOWNLOAD_NO_BODY, "Download response has no body")) }
    if res.body.is_empty() { return Err(coded!(SKILLS_DOWNLOAD_EMPTY, "Downloaded URL is empty")) }
    let scratch = Scratch::named("skills-download-")?;
    let text = crate::fs::text_of(res.body.clone());
    if crate::yaml::parse(&text).is_ok_and(|d| d.str("name").is_some() && d.str("description").is_some()) {
        let root = join!(scratch.0, "skill");
        write(&root, &Files(vec![archive::File { path: "SKILL.md".into(), bytes: res.body, mode: 0o666 }]))?;
        return Ok(Got { scratch, root, is_md: true });
    }
    let limits = Limits { bytes: limit(cx, "SKILLS_EXTRACT_MAX_BYTES", max.bytes), files: limit(cx, "SKILLS_EXTRACT_MAX_FILES", max.files) };
    let files = if res.body.starts_with(b"PK") { archive::zip(&res.body, &limits) } else { archive::tar(&res.body, &limits) };
    let files = files.map_err(|e| if archive::is_refusal(&e) { e } else { coded!(SKILLS_DOWNLOAD_NOT_A_SKILL, "Downloaded URL is not a valid SKILL.md file or supported archive") })?;
    let all = join!(scratch.0, "extract");
    write(&all, &files)?;
    let top: Vec<_> = crate::discover::entries(&all).unwrap_or_default().into_iter().filter(|e| e.name != "__MACOSX").collect();
    let root = match &top[..] { [one] if one.is_dir => join!(all, one.name), _ => all };
    Ok(Got { scratch, root, is_md: false })
}

/// Files written under `dir`, with their modes less the umask.
pub fn write(dir: &str, files: &Files) -> R<()> {
    let mask = crate::source::umask();
    crate::fs::mkdirs(dir)?;
    for f in &files.0 {
        let to = join!(dir, f.path);
        if !crate::place::safe(dir, &to) || to == dir { continue }
        crate::fs::mkdirs_for(&to)?;
        std::fs::write(&to, &f.bytes).map_err(|e| crate::fs::said(&e, "open", &to))?;
        crate::fs::chmod(&to, f.mode & !mask)?;
    }
    Ok(())
}
