//! A Rust port of the skills CLI (vercel-labs/skills). What the npm package
//! exports is here under Rust's spelling of its names ([`install_skills`] is
//! `installSkills`); its `version` is [`MATCHES`], and its `diagnostics` are
//! the codes in [`Error`]. How sameness is decided, and what differs, is in
//! docs/parity.md.

mod add;
mod agents;
mod aliases;
mod api;
mod archive;
mod args;
mod audit;
mod batch;
mod blob;
mod cli;
mod config;
mod config_command;
mod cx;
mod discover;
mod disk;
mod download;
mod existing;
mod fetch;
mod find;
mod fs;
mod git;
mod gitignore;
mod glob;
mod host;
mod http;
mod init;
mod install;
mod installed;
mod js;
mod json;
mod library;
mod lineage;
mod list;
mod locks;
mod migrate;
mod notion;
mod output;
mod parse;
#[macro_use]
mod pat;
mod path;
mod place;
mod prompt;
mod prune;
mod record;
mod remove;
mod resolve;
mod run;
mod search;
mod shipped;
mod source;
mod sync;
mod targets;
mod telemetry;
mod term;
mod ui;
mod update;
mod use_command;
mod wellknown;
mod yaml;
mod yaml_doc;
mod yaml_write;

pub use api::*;
#[doc(hidden)]
pub use cli::{run as cli, run_for as cli_for};
#[doc(hidden)]
pub use host::Host;
pub use fs::{Error, R};
pub use json::{Json, Map, Obj};
pub use library::{add, add_from, list, list_from, update, Listed};
pub use run::Env;

/// Whether `repo` is `owner/name` and `pin` a full commit: what `add` and `list` take.
pub fn is_source(repo: &str, pin: &str) -> bool { pat::repo(repo) && pat::commit(pin) }

/// The release of the skills CLI this version matches.
pub const MATCHES: &str = "1.12.2";
