//! Files the way `node:fs` reads and writes them: paths and text as strings
//! (bytes that aren't UTF-8 become the replacement character), folders
//! listed in byte order, and errors in Node's words.

use crate::disk as fs;
use std::io;

use crate::path::{dirname, WIN};

/// Why something couldn't be done, in words. `code` is the tool's name for it (`SKILLS_…`) or the system's
/// (`EXDEV`), when it has one; `fix` is what to do about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Error { pub code: &'static str, pub msg: String, pub fix: String }
pub type R<T> = Result<T, Error>;
impl Error {
    pub(crate) fn new(code: &'static str, msg: impl Into<String>) -> Self { Error { code, msg: msg.into(), fix: String::new() } }
    pub(crate) fn fix(mut self, fix: impl Into<String>) -> Self { self.fix = fix.into(); self }
    pub(crate) fn is(&self, code: &str) -> bool { self.code == code }
    /// The end of a command that has already said why, with this exit code.
    pub(crate) fn exit(code: i32) -> Self { Error::new(if code == 0 { "EXIT0" } else { "EXIT1" }, "") }
    /// The exit code a command ends with, when it said the rest itself.
    pub fn exits(&self) -> Option<i32> { match self.code { "EXIT0" => Some(0), "EXIT1" => Some(1), _ => None } }
}
impl From<String> for Error { fn from(msg: String) -> Self { Error::new("", msg) } }
impl From<&str> for Error { fn from(msg: &str) -> Self { msg.to_string().into() } }
impl std::fmt::Display for Error { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.msg) } }
/// `throw diagnostics.SKILLS_…`: the tool's name for an error, then its words.
#[macro_export]
macro_rules! coded { ($code:ident, $($t:tt)*) => { $crate::fs::Error::new(stringify!($code), format!($($t)*)) } }
/// `throw new Error(…)`.
#[macro_export]
macro_rules! bail { ($($t:tt)*) => { return Err(format!($($t)*).into()) } }

/// A system error's code and libuv's words for it.
pub fn named(e: &io::Error) -> (&'static str, &'static str) {
    use io::ErrorKind as K;
    #[cfg(unix)]
    match e.raw_os_error() {
        Some(libc::ELOOP) => return ("ELOOP", "too many symbolic links encountered"),
        Some(libc::EPERM) => return ("EPERM", "operation not permitted"),
        Some(libc::ENAMETOOLONG) => return ("ENAMETOOLONG", "name too long"),
        Some(libc::EMFILE) => return ("EMFILE", "too many open files"),
        Some(libc::EIO) => return ("EIO", "i/o error"),
        Some(libc::E2BIG) => return ("E2BIG", "argument list too long"),
        Some(libc::ENOEXEC) => return ("ENOEXEC", "exec format error"),
        _ => {}
    }
    // As libuv reads Windows' numbers: ERROR_INVALID_NAME, ERROR_BAD_EXE_FORMAT, ERROR_DIRECTORY.
    #[cfg(windows)]
    match e.raw_os_error() {
        Some(123 | 267) => return ("ENOENT", "no such file or directory"),
        Some(193) => return ("EFTYPE", "inappropriate file type or format"),
        _ => {}
    }
    match e.kind() {
        K::NotFound => ("ENOENT", "no such file or directory"),
        K::PermissionDenied if WIN => ("EPERM", "operation not permitted"),
        K::PermissionDenied => ("EACCES", "permission denied"),
        K::AlreadyExists => ("EEXIST", "file already exists"),
        K::NotADirectory => ("ENOTDIR", "not a directory"),
        K::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        K::DirectoryNotEmpty => ("ENOTEMPTY", "directory not empty"),
        K::CrossesDevices => ("EXDEV", "cross-device link not permitted"),
        K::StorageFull => ("ENOSPC", "no space left on device"),
        K::ReadOnlyFilesystem => ("EROFS", "read-only file system"),
        K::ResourceBusy => ("EBUSY", "resource busy or locked"),
        K::InvalidInput => ("EINVAL", "invalid argument"),
        K::ExecutableFileBusy => ("ETXTBSY", "text file is busy"),
        _ => ("UNKNOWN", "unknown error"),
    }
}

/// The system's error as Node words it.
pub fn said(e: &io::Error, call: &str, p: &str) -> Error {
    let (code, words) = named(e);
    let at = if p.is_empty() { String::new() } else { format!(" '{p}'") };
    Error::new(code, format!("{code}: {words}, {call}{at}"))
}
trait Says<T> { fn says(self, call: &str, p: &str) -> R<T>; }
impl<T> Says<T> for io::Result<T> { fn says(self, call: &str, p: &str) -> R<T> { self.map_err(|e| said(&e, call, p)) } }

pub fn text_of(bytes: Vec<u8>) -> String { String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()) }

/// `realpath`: links resolved, in the plain form (Rust's own answer on Windows starts `\\\\?\\`).
pub fn real(p: &str) -> Option<String> {
    let r = fs::canonicalize(p).ok()?.to_string_lossy().into_owned();
    if !WIN { return Some(r) }
    Some(match r.strip_prefix(r"\\?\UNC\") { Some(share) => format!(r"\\{share}"), None => r.strip_prefix(r"\\?\").map_or(r.clone(), String::from) })
}

pub fn exists(p: &str) -> bool { fs::metadata(p).is_ok() }
/// `mkdir(p, { recursive: true })`. A folder that may not be made is named itself, not the one wanted inside it.
pub fn mkdirs(p: &str) -> R<()> {
    fs::create_dir_all(p).map_err(|e| {
        let mut at = p.to_string();
        if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) { loop { let up = dirname(&at); if up == at || exists(&up) { break } at = up } }
        said(&e, "mkdir", &at)
    })
}
/// `rm(p, { recursive: true, force: true })`: a folder that may not be taken away keeps what is in it.
pub fn remove(p: &str) -> R<()> { remove_at(p.as_ref()) }
fn remove_at(p: &std::path::Path) -> R<()> {
    let gone = |r: io::Result<()>, call: &str| match r { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(said(&e, call, &p.to_string_lossy())), _ => Ok(()) };
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            match fs::remove_dir(p) { Err(e) if matches!(e.kind(), io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::AlreadyExists) => {} r => return gone(r, "rmdir") }
            for e in fs::read_dir(p).says("scandir", &p.to_string_lossy())?.filter_map(Result::ok) { remove_at(&e.path())? }
            gone(fs::remove_dir(p), "rmdir")
        }
        // A junction is a folder to Windows.
        Ok(_) => gone(fs::remove_file(p).or_else(|e| fs::remove_dir(p).map_err(|_| e)), "unlink"),
        Err(e) => gone(Err(e), "lstat"),
    }
}

pub fn read_text(p: &str) -> R<String> { fs::metadata(p).and_then(|m| if m.is_dir() { Err(io::ErrorKind::IsADirectory.into()) } else { fs::read(p) }).map(text_of).map_err(|e| { let mut x = said(&e, "open", p); if x.is("EISDIR") { x.msg = "EISDIR: illegal operation on a directory, read".into() } x }) }

pub fn write(p: &str, text: &str) -> R<()> { fs::write(p, text).says("open", p) }
#[cfg(unix)]
pub fn mode(p: &str) -> Option<u32> { std::os::unix::fs::PermissionsExt::mode(&fs::metadata(p).ok()?.permissions()).into() }
#[cfg(not(unix))]
pub fn mode(_: &str) -> Option<u32> { None }
#[cfg(unix)]
pub fn chmod(p: &str, mode: u32) -> R<()> { fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).says("chmod", p) }
#[cfg(not(unix))]
pub fn chmod(_: &str, _: u32) -> R<()> { Ok(()) }

/// `writeFileAtomic`: written beside the file (or what it links to) and renamed over it. `mode`: for a new file.
pub fn write_atomic(p: &str, text: &str, mode: Option<u32>) -> R<()> {
    match fs::metadata(p) {
        Ok(_) if !writable(p) => return Err(Error::new("EACCES", format!("EACCES: permission denied, access '{p}'"))),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(said(&e, "access", p)),
        _ => {}
    }
    let target = real(p).unwrap_or_else(|| p.into());
    let mut tag = [0u8; 6];
    let _ = getrandom::fill(&mut tag);
    let tmp = format!("{target}.{}.{}.tmp", std::process::id(), tag.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let put = || -> R<()> {
        write(&tmp, text)?;
        if let Some(m) = mode { chmod(&tmp, m)? }
        let mut tries = 1;
        loop {
            match fs::rename(&tmp, &target) {
                Ok(()) => return Ok(()),
                Err(e) if WIN && tries < 5 && matches!(named(&e).0, "EPERM" | "EBUSY") => { std::thread::sleep(std::time::Duration::from_millis(tries * 15)); tries += 1 }
                Err(e) => { let x = said(&e, "rename", &tmp); return Err(Error::new(x.code, format!("{} -> '{target}'", x.msg))) }
            }
        }
    };
    put().inspect_err(|_| { let _ = fs::remove_file(&tmp); })
}
#[cfg(unix)]
fn writable(p: &str) -> bool { std::ffi::CString::new(p).is_ok_and(|c| /* SAFETY: a nul-ended path the call only reads. */ unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0) }
#[cfg(not(unix))]
fn writable(p: &str) -> bool { fs::metadata(p).is_ok_and(|m| !m.permissions().readonly()) }

/// `access(path, W_OK)`.
pub fn can_write(p: &str) -> R<()> { fs::metadata(p).map_err(|e| said(&e, "access", p))?; if writable(p) { Ok(()) } else { Err(Error::new("EACCES", format!("EACCES: permission denied, access '{p}'"))) } }

pub fn mkdirs_for(p: &str) -> R<()> { mkdirs(&dirname(p)) }

/// `cp(from, to, { recursive: true })`: links kept as they are.
pub fn copy_all(from: &str, to: &str) -> R<()> {
    let m = fs::symlink_metadata(from).says("lstat", from)?;
    if m.is_symlink() {
        let target = fs::read_link(from).says("readlink", from)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(&target, to).says("symlink", to);
        #[cfg(not(unix))]
        return if fs::metadata(from).is_ok_and(|m| m.is_dir()) { std::os::windows::fs::symlink_dir(&target, fs::exact(to)) } else { std::os::windows::fs::symlink_file(&target, fs::exact(to)) }.says("symlink", to);
    }
    if !m.is_dir() { return fs::copy(from, to).says("copyfile", from).map(|_| ()) }
    mkdirs(to)?;
    for e in crate::discover::entries(from).unwrap_or_default() { copy_all(&crate::join!(from, e.name), &crate::join!(to, e.name))? }
    Ok(())
}
