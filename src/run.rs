//! The environment, and starting other programs (`gh`). Arguments are always
//! a list, never a shell's line.

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::fs::text_of;
use crate::path::WIN;

/// An environment, by name. Windows names ignore case.
#[derive(Clone, Debug, Default)]
pub struct Env(BTreeMap<String, String>);

impl Env {
    pub fn of_process() -> Self { Env(std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect()) }
    fn key(&self, name: &str) -> String {
        if WIN { self.0.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned().unwrap_or(name.into()) } else { name.into() }
    }
    pub fn get(&self, name: &str) -> Option<&str> { self.0.get(&self.key(name)).map(String::as_str) }
    /// The value when it is set and isn't empty.
    pub fn some(&self, name: &str) -> Option<&str> { self.get(name).filter(|v| !v.is_empty()) }
    pub fn with(mut self, name: &str, value: impl Into<String>) -> Self { let k = self.key(name); self.0.insert(k, value.into()); self }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> { self.0.iter() }
    pub fn without(mut self, names: &[&str]) -> Self { for n in names { let k = self.key(n); self.0.remove(&k); } self }
}

pub struct Ran { pub code: i32, pub stdout: String, pub stderr: String }
/// Why a program gave no answer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NoRun { Missing, /** It is there and can't be started: the system's code for why. */ Refused(&'static str), TimedOut }
/// Runs a program with no stdin and keeps what it prints.
pub fn run(cmd: &str, args: &[&str], env: &Env, limit: Duration) -> Result<Ran, NoRun> {
    let mut child = Command::new(program(cmd, env)).args(args).env_clear().envs(&env.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| match crate::fs::named(&e).0 { "ENOENT" => NoRun::Missing, code => NoRun::Refused(code) })?;
    fn read(from: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut f) = from { let _ = f.read_to_end(&mut all); }
            text_of(all)
        })
    }
    let (out, err) = (read(child.stdout.take()), read(child.stderr.take()));
    let start = Instant::now();
    loop {
        if let Some(s) = child.try_wait().map_err(|_| NoRun::Missing)? { return Ok(Ran { code: s.code().unwrap_or(1), stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() }) }
        if start.elapsed() > limit { let _ = child.kill(); let _ = child.wait(); return Err(NoRun::TimedOut) }
        std::thread::sleep(Duration::from_millis(3));
    }
}
/// Whether this file may be run.
fn runs(p: &std::path::Path) -> bool {
    #[cfg(unix)]
    return std::ffi::CString::new(p.to_string_lossy().as_bytes()).is_ok_and(|c| /* SAFETY: a nul-ended path the call only reads. */ unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0);
    #[cfg(not(unix))]
    p.is_file()
}
/// `cmd` on the PATH the child will have: the parent's is searched otherwise once the environment is replaced.
/// One that may not be run is passed over, unless there is no other.
fn program(cmd: &str, env: &Env) -> String {
    if cmd.contains(['/', '\\']) { return cmd.into() }
    // As Node: never the shell script that npm leaves beside a program's `.cmd`.
    let names: &[&str] = if WIN { &[".com", ".exe"] } else { &[""] };
    let all: Vec<std::path::PathBuf> = std::env::split_paths(env.get("PATH").unwrap_or("")).flat_map(|d| names.iter().map(move |n| d.join(format!("{cmd}{n}")))).filter(|p| p.is_file()).collect();
    all.iter().find(|p| runs(p)).or(all.first()).map_or_else(|| cmd.into(), |p| p.to_string_lossy().into_owned())
}
