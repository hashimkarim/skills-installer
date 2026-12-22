//! A Rust port of the skills CLI (vercel-labs/skills). What is ported, and
//! what isn't yet, is in docs/parity.md.

mod agents;
mod discover;
mod fetch;
mod fs;
mod js;
mod json;
mod locks;
mod ops;
mod pat;
mod path;
mod place;
mod run;
mod source;
mod yaml;

pub use fs::{Error, R};
pub use ops::{add, list, update, Listed};
pub use run::Env;

/// Whether `repo` is `owner/name` and `pin` a full commit: what `add` and `list` take.
pub fn is_source(repo: &str, pin: &str) -> bool { pat::repo(repo) && pat::commit(pin) }

/// The release of the skills CLI this version matches.
pub const MATCHES: &str = "1.11.0";
