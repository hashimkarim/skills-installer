//! Files the way `node:fs` reads and writes them: paths and text as strings
//! (bytes that aren't UTF-8 become the replacement character), folders
//! listed in byte order, and errors in Node's words.

use std::fs;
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

fn err(e: &io::Error, call: &str, p: &str) -> Error {
    let (code, words) = named(e);
    let at = if p.is_empty() { String::new() } else { format!(" '{p}'") };
    Error::new(code, format!("{code}: {words}, {call}{at}"))
}
trait Says<T> { fn says(self, call: &str, p: &str) -> R<T>; }
impl<T> Says<T> for io::Result<T> { fn says(self, call: &str, p: &str) -> R<T> { self.map_err(|e| err(&e, call, p)) } }

pub fn text_of(bytes: Vec<u8>) -> String { String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()) }

/// `realpath`: links resolved, in the plain form (Rust's own answer on Windows starts `\\\\?\\`).
pub fn real(p: &str) -> Option<String> {
    let r = fs::canonicalize(p).ok()?.to_string_lossy().into_owned();
    if !WIN { return Some(r) }
    Some(match r.strip_prefix(r"\\?\UNC\") { Some(share) => format!(r"\\{share}"), None => r.strip_prefix(r"\\?\").map_or(r.clone(), String::from) })
}

pub fn mkdirs(p: &str) -> R<()> { fs::create_dir_all(p).says("mkdir", p) }

pub fn write(p: &str, text: &str) -> R<()> { fs::write(p, text).says("open", p) }
#[cfg(unix)]
pub fn mode(p: &str) -> Option<u32> { std::os::unix::fs::PermissionsExt::mode(&fs::metadata(p).ok()?.permissions()).into() }
#[cfg(not(unix))]
pub fn mode(_: &str) -> Option<u32> { None }
#[cfg(unix)]
pub fn chmod(p: &str, mode: u32) -> R<()> { fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).says("chmod", p) }
#[cfg(not(unix))]
pub fn chmod(_: &str, _: u32) -> R<()> { Ok(()) }

pub fn mkdirs_for(p: &str) -> R<()> { mkdirs(&dirname(p)) }
