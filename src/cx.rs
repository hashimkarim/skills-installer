//! What every command shares: the folders and environment it was started
//! with, what GitHub has already said, and the agent that is calling.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::fetch::{self, Fetcher, No};
use crate::fs::R;
use crate::git::Submodules;
use crate::json::Json;
use crate::join;
use crate::parse::{Kind, Source};
use crate::run::Env;

/// Whether skills.sh's audits are asked for, and for which skills not (`setAuditPolicy`).
#[derive(Clone, Default)]
pub struct Audit { pub enabled: Option<bool>, pub force: bool, pub exclude: Vec<String> }

/// What GitHub says of a repo. `private`: None when it didn't say.
#[derive(Clone)]
pub struct Repo { pub full_name: Option<String>, pub private: Option<bool> }

pub struct Cx {
    pub env: Env,
    pub home: String,
    pub cwd: String,
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    pub config_home: String,
    pub f: Fetcher,
    pub audit: Audit,
    pub counts: crate::telemetry::Counts,
    pub submodules: Submodules,
    /// `wellKnown.maxIndexSize`, in bytes.
    pub max_index: Option<u64>,
    repos: Mutex<HashMap<String, Repo>>,
    caller: OnceLock<Option<String>>,
}

impl Cx {
    pub fn new(home: &str, cwd: &str, env: &Env) -> R<Self> {
        let config_home = trimmed(env, "XDG_CONFIG_HOME").unwrap_or_else(|| join!(home, ".config"));
        Ok(Cx { env: env.clone(), home: home.into(), cwd: cwd.into(), config_home, f: Fetcher::new(env)?, audit: Audit::default(), counts: Default::default(), submodules: Submodules::default(), max_index: None, repos: Mutex::default(), caller: OnceLock::new() })
    }
    /// The variable, trimmed, when that leaves anything.
    pub fn var(&self, name: &str) -> Option<String> { trimmed(&self.env, name) }
    /// Where a scope starts: HOME, or the project.
    pub fn base(&self, global: bool) -> &str { if global { &self.home } else { &self.cwd } }
    pub fn at(&self, path: &str) -> String { crate::path::resolve(&[&self.cwd, path]) }

    /// `lookupGitHubRepo`. None: it isn't on GitHub, or GitHub shows no such repo.
    pub fn repo(&self, s: &Source) -> Option<Repo> {
        if s.kind != Kind::Github { return None }
        let slug = s.owner_repo().filter(|r| crate::pat::api_repo(r))?;
        let key = slug.to_lowercase();
        if let Some(r) = self.repos.lock().ok().and_then(|m| m.get(&key).cloned()) { return Some(r) }
        let r = match self.f.api("github.com", &slug, &[fetch::repo_end(&slug)], |j, _| Some(Repo { private: Some(j.get("private") == Some(&Json::Bool(true))), full_name: j.get("full_name").and_then(Json::as_str).filter(|n| crate::pat::api_repo(n)).map(String::from) })) {
            Ok(r) => r,
            Err(No::Refused) => return None,
            Err(No::Unanswered) => return Some(Repo { full_name: None, private: None }),
        };
        if let Ok(mut m) = self.repos.lock() { m.insert(key, r.clone()); }
        Some(r)
    }
    /// The source under the name GitHub gives the repo now.
    pub fn canonical(&self, s: Source) -> Source { match self.repo(&s).and_then(|r| r.full_name) { Some(n) => s.renamed(&n), None => s } }

    /// How many sources are fetched at once (`fetchConcurrency`), and how many addresses are asked (`httpConcurrency`).
    pub fn fetches(&self) -> usize { self.at_once(4) }
    pub fn asks(&self) -> usize { self.at_once(10) }
    fn at_once(&self, usual: usize) -> usize { self.env.get("SKILLS_CLONE_CONCURRENCY").and_then(crate::js::parse_int).and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0).unwrap_or(usual) }

    /// `INSTALL_INTERNAL_SKILLS`.
    pub fn internal(&self) -> bool { matches!(self.env.get("INSTALL_INTERNAL_SKILLS"), Some("1" | "true")) }

    /// `isCI`.
    pub fn ci(&self) -> bool { ["CI", "GITHUB_ACTIONS", "GITLAB_CI", "CIRCLECI", "TRAVIS", "BUILDKITE", "JENKINS_URL", "TEAMCITY_VERSION"].iter().any(|k| self.env.some(k).is_some()) }

    /// `detectAgent`: the agent running this, by the name it goes under.
    pub fn caller(&self) -> Option<&str> { self.caller.get_or_init(|| caller(&self.env)).as_deref() }
}

fn trimmed(env: &Env, name: &str) -> Option<String> { env.get(name).map(crate::js::trim).filter(|s| !s.is_empty()).map(String::from) }

fn caller(env: &Env) -> Option<String> {
    let on = |k: &str| env.some(k).is_some();
    let cursor = env.get("CURSOR_AGENT").is_some_and(|v| !crate::js::trim(v).is_empty()) || env.get("CURSOR_EXTENSION_HOST_ROLE") == Some("agent-exec");
    let name = if let Some(n) = trimmed(env, "AI_AGENT") { if n == "github-copilot-cli" { "github-copilot".into() } else { n } } else {
        let n = if on("CURSOR_TRACE_ID") { "cursor" }
            else if on("CURSOR_AGENT") || env.get("CURSOR_EXTENSION_HOST_ROLE") == Some("agent-exec") { "cursor-cli" }
            else if on("GEMINI_CLI") { "gemini" }
            else if on("CODEX_SANDBOX") || on("CODEX_CI") || on("CODEX_THREAD_ID") { "codex" }
            else if on("ANTIGRAVITY_AGENT") { "antigravity" }
            else if on("AUGMENT_AGENT") { "augment-cli" }
            else if env.get("OPENCODE") == Some("1") || on("OPENCODE_CLIENT") { "opencode" }
            else if on("CLAUDECODE") || on("CLAUDE_CODE") { if on("CLAUDE_CODE_IS_COWORK") { "cowork" } else { "claude" } }
            else if on("REPL_ID") { "replit" }
            else if on("COPILOT_MODEL") || on("COPILOT_ALLOW_ALL") || on("COPILOT_GITHUB_TOKEN") { "github-copilot" }
            else if std::fs::metadata("/opt/.devin").is_ok() { "devin" }
            else { return None };
        n.into()
    };
    // Cursor's own terminal sets a trace id for people too.
    if name == "cursor" || name == "cursor-cli" { return cursor.then(|| "cursor-cli".into()) }
    Some(name)
}
/// `getAgentType`: which of the table's agents that is.
pub fn agent_id(caller: &str) -> Option<&'static str> {
    let find = |n: &str| Some(match n {
        "cursor" | "cursor-cli" => "cursor",
        "claude" | "claude-code" | "cowork" => "claude-code",
        "devin" => "universal",
        "gemini" => "gemini-cli",
        "augment-cli" => "augment",
        "replit" => "replit",
        "codex" => "codex",
        "antigravity" => "antigravity",
        "opencode" => "opencode",
        "github-copilot" => "github-copilot",
        _ => return None,
    });
    find(caller).or_else(|| find(caller.split('_').next().unwrap_or("")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calling_agent_is_named_as_the_tool_names_it() {
        for (vars, want) in [
            (vec![("AI_AGENT", " claude-code_2_agent ")], Some("claude-code")), (vec![("CLAUDECODE", "1"), ("CLAUDE_CODE_IS_COWORK", "1")], Some("claude-code")),
            (vec![("CURSOR_TRACE_ID", "x")], None), (vec![("CURSOR_TRACE_ID", "x"), ("CURSOR_AGENT", "1")], Some("cursor")), (vec![("CURSOR_AGENT", " ")], None),
            (vec![("GEMINI_CLI", "1"), ("CODEX_CI", "1")], Some("gemini-cli")), (vec![("OPENCODE", "0")], None), (vec![("AI_AGENT", "v0")], None),
        ] {
            let env = vars.iter().fold(Env::default(), |e, (k, v)| e.with(k, *v));
            assert_eq!(caller(&env).as_deref().and_then(agent_id), want, "{vars:?}");
        }
    }
}
