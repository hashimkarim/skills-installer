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
    pub fn without(mut self, names: &[&str]) -> Self { for n in names { let k = self.key(n); self.0.remove(&k); } self }
}

pub struct Ran { pub code: i32, pub stdout: String }
/// Runs a program with no stdin and keeps what it prints on stdout. None: it
/// couldn't start, or ran past `limit`.
pub fn run(cmd: &str, args: &[&str], env: &Env, limit: Duration) -> Option<Ran> {
    let mut child = Command::new(cmd).args(args).env_clear().envs(&env.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut from = child.stdout.take()?;
    let out = std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = from.read_to_end(&mut all);
        text_of(all)
    });
    let start = Instant::now();
    loop {
        if let Some(s) = child.try_wait().ok()? { return Some(Ran { code: s.code().unwrap_or(1), stdout: out.join().unwrap_or_default() }) }
        if start.elapsed() > limit { let _ = child.kill(); let _ = child.wait(); return None }
        std::thread::sleep(Duration::from_millis(3));
    }
}
