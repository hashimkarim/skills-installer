//! `skills aliases`: which other names this program answers to. This project's
//! own: the real tool has no such command.

use std::path::{Path, PathBuf};

use crate::cx::Cx;
use crate::fs::{Error, R};
use crate::prompt::{self, Item};
use crate::ui;

const NAMES: [&str; 4] = ["skillpedia", "sp", "skp", "add-skill"];

/// The program, and the folder its other names go in: its own.
struct Place { exe: PathBuf, dir: PathBuf }
impl Place {
    fn find() -> R<Place> {
        let exe = std::env::current_exe().and_then(crate::disk::canonicalize).map_err(|e| Error::from(format!("Can't tell where this program is: {e}")))?;
        Ok(Place { dir: exe.parent().map(Path::to_path_buf).unwrap_or_default(), exe })
    }
    /// On Windows links need admin rights, so there it is a script that starts the program.
    fn at(&self, name: &str) -> PathBuf { self.dir.join(if cfg!(windows) { format!("{name}.cmd") } else { name.into() }) }
    fn script(&self) -> String { format!("@\"%~dp0{}\" %*\r\n", self.file()) }
    fn file(&self) -> String { self.exe.file_name().unwrap_or_default().to_string_lossy().into_owned() }
    /// Whether what has this name is ours to replace or remove.
    fn ours(&self, path: &Path) -> bool {
        if cfg!(windows) { crate::disk::read_to_string(path).is_ok_and(|t| t == self.script()) }
        else { path.is_symlink() && crate::disk::canonicalize(path).is_ok_and(|p| p == self.exe) }
    }
    /// Another program of this name, here or anywhere on PATH.
    fn other(&self, cx: &Cx, name: &str) -> Option<PathBuf> {
        let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
        let path = cx.var("PATH").unwrap_or_default();
        std::iter::once(self.dir.clone()).chain(std::env::split_paths(&path)).flat_map(|d| ends.iter().map(move |e| d.join(format!("{name}{e}")))).find(|p| p.is_file() && !self.ours(p))
    }
    fn add(&self, name: &str) -> R<()> {
        let at = self.at(name);
        if self.ours(&at) { return Ok(()) }
        if at.symlink_metadata().is_ok() { return Err(format!("{} is another program, so it was left alone.", at.display()).into()) }
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(self.file(), &at);
        #[cfg(not(unix))]
        let made = crate::disk::write(&at, self.script());
        made.map_err(|e| format!("Couldn't add {}: {e}", at.display()).into())
    }
}

/// With names, adds those. With none, asks, and removes the ones no longer wanted.
pub fn run(cx: &Cx, args: &[String]) -> R<()> {
    let place = Place::find()?;
    if let Some(no) = args.iter().find(|a| !NAMES.contains(&a.as_str())) { return Err(format!("There is no alias {no}. Choose from: {}", NAMES.join(", ")).into()) }
    let mut names: Vec<&str> = NAMES.into_iter().filter(|n| args.iter().any(|a| a == n)).collect();
    if names.is_empty() {
        if !prompt::tty() || cx.caller().is_some() { return Err(format!("Say which: skills aliases {}", NAMES.join(" ")).into()) }
        let items: Vec<Item> = NAMES.iter().map(|n| Item { hint: place.other(cx, n).map(|p| format!("already another program: {}", p.display())), ..Item::new(*n) }).collect();
        let had: Vec<usize> = (0..NAMES.len()).filter(|i| place.ours(&place.at(NAMES[*i]))).collect();
        ui::intro("Other names for skills");
        let Some(on) = prompt::multiselect("Which do you want? (space to toggle, enter for none)", &items, had.clone(), false) else { ui::cancel("Nothing changed"); return Err(Error::exit(0)) };
        for i in had.into_iter().filter(|i| !on.contains(i)) {
            let at = place.at(NAMES[i]);
            crate::disk::remove_file(&at).map_err(|e| Error::from(format!("Couldn't remove {}: {e}", at.display())))?;
            ui::success(format!("Removed {}", NAMES[i]));
        }
        names = NAMES.iter().enumerate().filter(|(i, _)| on.contains(i)).map(|(_, n)| *n).collect();
    }
    for n in &names { place.add(n)? }
    ui::outro(if names.is_empty() { "Only skills".into() } else { format!("The same as skills: {}", names.join(", ")) });
    Ok(())
}
