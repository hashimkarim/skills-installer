//! Counts of installs, updates and removals of public skills: on unless turned
//! off. This is the installer's own; the skills CLI's isn't sent. docs/telemetry.md
//! says what goes and what doesn't, and must be changed with this.

use std::io::IsTerminal;
use std::sync::Mutex;
use std::time::Duration;

use crate::cx::Cx;
use crate::fs;
use crate::js;
use crate::json::Json;
use crate::parse::{Kind, Source};
use crate::{join, obj, ui};

/// Where it goes. None: there is no server yet, so nothing is sent, kept or said.
const SERVER: Option<&str> = None;
const LIMIT: Duration = Duration::from_secs(2);
const NOTICE: &str = "\
skills-installer counts installs of public skills to show which ones are popular.
It sends the skill, its repo, the agents and this tool's version. Nothing about you.
Turn it off: DISABLE_TELEMETRY=1, or skills config set telemetry false --global.
Nothing was sent this time.";

struct Event { what: &'static str, skill: String, repo: String, agents: Vec<String> }
/// What this run did, until it ends.
#[derive(Default)]
pub struct Counts { /** Whether settings and options allow it. */ pub on: bool, seen: Mutex<Vec<Event>> }

/// Remembers one skill of a GitHub repo. `skill`: its name there, not one the user gave it.
pub fn count(cx: &Cx, what: &'static str, repo: &str, skill: &str, agents: Vec<String>) {
    if let Ok(mut l) = cx.counts.seen.lock() { l.push(Event { what, skill: skill.into(), repo: repo.into(), agents }) }
}
/// The same for a skill in a lock file, if it came from GitHub.
pub fn count_locked(cx: &Cx, what: &'static str, entry: &Json, name: &str, agents: Vec<String>) {
    let text = |k: &str| entry.get(k).and_then(Json::as_str);
    if text("sourceType") == Some("github") && let Some(repo) = text("source") { count(cx, what, repo, crate::lineage::source_name(entry, name), agents) }
}

/// Sends what was counted, at the end of a run. The first time, only says that it will.
pub fn send(cx: &Cx) {
    // A test's server, which can only be on this machine: every address is sent there.
    let Some(to) = cx.env.some("SKILLS_INSTALLER_TELEMETRY").filter(|_| cx.f.all_stands_in()).or(SERVER) else { return };
    let out = |k: &str| cx.env.some(k).is_some_and(|v| !matches!(js::trim(v).to_lowercase().as_str(), "0" | "false"));
    let seen = cx.counts.seen.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    if seen.is_empty() || !cx.counts.on || out("DISABLE_TELEMETRY") || out("DO_NOT_TRACK") { return }
    // Only where the notice can be read, and by a person.
    if cx.ci() || cx.caller().is_some() || !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() { return }
    let state = cx.var("XDG_STATE_HOME").unwrap_or_else(|| join!(cx.home, ".local", "state"));
    let told = join!(state, "skills-installer", "telemetry-notice");
    if std::fs::metadata(&told).is_err() {
        if !ui::quiet() && fs::mkdirs_for(&told).and_then(|()| fs::write(&told, "shown\n")).is_ok() { ui::err_line(&format!("\n{NOTICE}")) }
        return;
    }
    let public = |repo: &str| cx.repo(&Source { kind: Kind::Github, url: format!("https://github.com/{repo}.git"), git_ref: None, subpath: None, skill: None }).is_some_and(|r| r.private == Some(false));
    let list: Vec<Json> = seen.into_iter().filter(|e| public(&e.repo))
        .map(|e| Json::Obj(obj! { "event" => e.what, "skill" => e.skill, "repo" => e.repo, "agents" => e.agents, "version" => env!("CARGO_PKG_VERSION") })).collect();
    if !list.is_empty() { cx.f.post(to, &Json::Arr(list).stringify(""), LIMIT) }
}
