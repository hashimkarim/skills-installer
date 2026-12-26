//! What the npm package exports (its index.mjs), for Rust programs: the same
//! steps, results, warnings and error codes, asking nothing and printing
//! nothing. A config file is read only by [`load_config`]. No telemetry is
//! sent, so what those functions take only for it isn't here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::agents::{self, Agent};
use crate::batch::{self, Ask, Fetched};
use crate::config::{self, Config, Places};
use crate::cx::Cx;
use crate::discover::{self, Skill};
use crate::fs::{exists, Error, R};
use crate::git::Submodules as Fetching;
use crate::json::{Json, Obj};
use crate::parse::{self, Kind, Source};
use crate::path::{relative, resolve};
use crate::place::{self, folder_name, Mode, Placement, Target};
use crate::record::{self, Extra};
use crate::run::Env;
use crate::{add, coded, installed, js, list, locks, output, remove, search, targets, ui, wellknown};

/// Where skills go: the project (`cwd`) or the user's home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope { Project, Global }
impl Scope {
    pub fn name(self) -> &'static str { if self.global() { "global" } else { "project" } }
    fn global(self) -> bool { self == Scope::Global }
    fn of(global: bool) -> Self { if global { Scope::Global } else { Scope::Project } }
}
/// How skills reach the agents' folders. `Auto` links to one shared copy when they go to several, and copies otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode { Auto, Symlink, Copy }
impl InstallMode { pub fn name(self) -> &'static str { match self { InstallMode::Auto => "auto", InstallMode::Symlink => "symlink", InstallMode::Copy => "copy" } } }
/// Whether a project's `.gitignore` gets what is installed. [`install_skills`] writes it only for `Always`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gitignore { Auto, Always, Never }
/// What to do when a source has several skills of one name: take the first, or fail with `SKILLS_DUPLICATE_SKILL_NAME`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Duplicates { First, Error }
/// What to do about links inside a skill: copy what they point to, or fail with `SKILLS_SKILL_CONTAINS_SYMLINKS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symlinks { Follow, Reject }
/// Which git submodules are cloned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submodules { SameHost, All }
/// `wellKnown.maxIndexSize`: `"8MiB"`, or a number of bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexSize { Text(String), Bytes(u64) }
/// `audit`. The commands heed it; these functions ask skills.sh for no audits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditConfig { pub enabled: Option<bool>, pub exclude: Option<Vec<String>> }

/// Settings a config file can hold and a call can override. What is None isn't set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstallSettings {
    pub scope: Option<Scope>,
    pub mode: Option<InstallMode>,
    /// Whether installs and removals are recorded in the lock file (default: yes).
    pub lockfile: Option<bool>,
    pub gitignore: Option<Gitignore>,
    pub audit: Option<AuditConfig>,
    /// Look for skills in every folder of the source, not only the usual ones.
    pub full_depth: Option<bool>,
    /// Include skills marked `metadata.internal`.
    pub include_internal: Option<bool>,
    /// Names or patterns of skills to leave out. A call's are added to the config's.
    pub exclude: Option<Vec<String>>,
    pub duplicates: Option<Duplicates>,
    pub symlinks: Option<Symlinks>,
    pub submodules: Option<Submodules>,
    pub max_index_size: Option<IndexSize>,
}
/// Which agents may be given skills, and which are when a call names none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentsConfig { pub include: Option<Vec<String>>, pub exclude: Option<Vec<String>>, pub default: Option<Vec<String>> }
impl AgentsConfig {
    fn allows(&self, id: &str) -> bool { let has = |l: &Vec<String>| l.iter().any(|a| a == id); self.include.as_ref().is_none_or(has) && !self.exclude.as_ref().is_some_and(has) }
}
/// What `skills.config.yaml` and `~/.config/skills/config.yaml` hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillsConfig {
    pub settings: InstallSettings,
    pub agents: AgentsConfig,
    /// Read from the files, and heeded by the commands' audit rules. None is ever sent.
    pub telemetry: Option<bool>,
}

/// Something that happened while a call ran.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress { ResolveStart { source: String }, ResolveDone { source: SourceInfo, skills: usize }, InstallStart { skills: usize, agents: usize }, InstallDone { installed: usize, failed: usize } }

/// What every call takes.
#[derive(Clone, Default)]
pub struct BaseOptions {
    /// The project's folder; by default this process's.
    pub cwd: Option<String>,
    /// The environment, HOME included; by default this process's.
    pub env: Option<Env>,
    /// Settings the call's own options override.
    pub config: Option<SkillsConfig>,
    /// Set it to stop the call at its next step, with the error code `ABORT_ERR`.
    pub stop: Option<Arc<AtomicBool>>,
    pub on_progress: Option<Arc<dyn Fn(&Progress) + Send + Sync>>,
    /// Told what a command would only warn of. It may be called from other threads.
    pub on_warning: Option<Arc<dyn Fn(&Error) + Send + Sync>>,
}
impl BaseOptions {
    fn cx(&self) -> R<Cx> {
        let env = self.env.clone().unwrap_or_else(Env::of_process);
        let home = env.some(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok_or_else(|| Error::from("no home folder is set"))?.to_string();
        let here = std::env::current_dir().map_err(|e| Error::from(format!("no working folder: {e}")))?;
        let here = here.to_string_lossy();
        Cx::new(&home, &self.cwd.as_ref().map_or_else(|| here.to_string(), |d| resolve(&[&here, d])), &env)
    }
    fn go_on(&self) -> R<()> { if self.stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed)) { Err(Error::new("ABORT_ERR", "This operation was aborted")) } else { Ok(()) } }
    fn say(&self, p: Progress) { if let Some(f) = &self.on_progress { f(&p) } }
    /// Runs `f` with nothing printed and its warnings passed on.
    fn heard<T>(&self, f: impl FnOnce() -> T) -> T { ui::heard(self.on_warning.clone().unwrap_or_else(|| Arc::new(|_| {})), f) }
}

fn wrong(option: &str, want: &str) -> Error { coded!(SKILLS_INVALID_OPTION_VALUE, "{option} must be {want}") }

/// `resolveConfig`: the options over the config over the defaults.
struct Settled { scope: Scope, mode: InstallMode, lockfile: bool, gitignore: bool, full_depth: bool, internal: bool, exclude: Vec<String>, max_index: Option<u64>, duplicates: Duplicates, symlinks: Symlinks, submodules: Submodules, agents: AgentsConfig }
fn settle(base: &BaseOptions, own: &InstallSettings) -> R<Settled> {
    let conf = base.config.clone().unwrap_or_default();
    let c = &conf.settings;
    let mut exclude = Vec::new();
    for e in [&c.exclude, &own.exclude].into_iter().flatten().flatten() { let t = js::trim(e); if t.is_empty() { return Err(wrong("exclude", "an array of non-empty strings")) } exclude.push(t.to_string()) }
    js::unique(&mut exclude);
    if own.audit.as_ref().or(c.audit.as_ref()).and_then(|a| a.exclude.as_ref()).is_some_and(|l| l.iter().any(|x| js::trim(x).is_empty())) { return Err(wrong("audit.exclude", "an array of non-empty strings")) }
    let max_index = match own.max_index_size.as_ref().or(c.max_index_size.as_ref()) {
        Some(s) => Some(wellknown::parse_size(&match s { IndexSize::Text(t) => t.into(), IndexSize::Bytes(n) => (*n).into() }).ok_or_else(|| wrong("wellKnown.maxIndexSize", wellknown::SIZE))?),
        None => None,
    };
    for l in [&conf.agents.include, &conf.agents.exclude, &conf.agents.default].into_iter().flatten() { agents::check(l)? }
    Ok(Settled {
        scope: own.scope.or(c.scope).unwrap_or(Scope::Project), mode: own.mode.or(c.mode).unwrap_or(InstallMode::Auto), lockfile: own.lockfile.or(c.lockfile).unwrap_or(true), gitignore: own.gitignore.or(c.gitignore) == Some(Gitignore::Always),
        full_depth: own.full_depth.or(c.full_depth).unwrap_or(false), internal: own.include_internal.or(c.include_internal).unwrap_or(false), exclude, max_index,
        duplicates: own.duplicates.or(c.duplicates).unwrap_or(Duplicates::First), symlinks: own.symlinks.or(c.symlinks).unwrap_or(Symlinks::Follow), submodules: own.submodules.or(c.submodules).unwrap_or(Submodules::SameHost), agents: conf.agents,
    })
}

/// An agent skills can be installed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInfo {
    /// What `agents` options take, like `claude-code`.
    pub id: String,
    pub name: String,
    /// Its skills folder, from the project's.
    pub project_skills_dir: String,
    /// Its skills folder for the user, when it has one.
    pub global_skills_dir: Option<String>,
    /// Whether it reads the shared `.agents/skills`.
    pub universal: bool,
}
fn info(cx: &Cx, a: &Agent) -> AgentInfo { AgentInfo { id: a.id.into(), name: a.name.into(), project_skills_dir: a.project.into(), global_skills_dir: a.global_dir(cx), universal: a.universal() } }
/// `getSupportedAgents`.
pub fn get_supported_agents(o: &BaseOptions) -> R<Vec<AgentInfo>> { let cx = o.cx()?; Ok(agents::all().iter().map(|a| info(&cx, a)).collect()) }
/// `detectAgents`: the agents found on this machine that the config allows.
pub fn detect_agents(o: &BaseOptions) -> R<Vec<AgentInfo>> {
    let s = settle(o, &InstallSettings::default())?;
    o.go_on()?;
    let cx = o.cx()?;
    Ok(agents::detected(&cx).into_iter().filter(|a| s.agents.allows(a.id)).map(|a| info(&cx, a)).collect())
}

/// What [`load_config`] takes. By default it reads what the commands read.
#[derive(Clone)]
pub struct LoadConfigOptions {
    pub cwd: Option<String>,
    pub env: Option<Env>,
    /// Read the project's `skills.config.yaml`.
    pub local: bool,
    /// Read the user's `config.yaml`.
    pub global: bool,
    /// Read this file and no other.
    pub path: Option<String>,
    /// Heed `DISABLE_TELEMETRY`, `DO_NOT_TRACK`, `INSTALL_INTERNAL_SKILLS`, `SKILLS_CONFIG` and `SKILLS_NO_CONFIG`.
    pub use_env: bool,
    pub on_warning: Option<Arc<dyn Fn(&Error) + Send + Sync>>,
}
impl Default for LoadConfigOptions { fn default() -> Self { LoadConfigOptions { cwd: None, env: None, local: true, global: true, path: None, use_env: true, on_warning: None } } }
/// The settings found. `sources`: the files read, each under `local`, `global` or `file`.
/// `origins`: for each key, which of those it is from, or `env` or `default`.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedConfig { pub config: SkillsConfig, pub sources: Vec<(String, String)>, pub origins: Vec<(String, String)> }
/// `loadConfig`.
pub fn load_config(o: &LoadConfigOptions) -> R<LoadedConfig> {
    let base = BaseOptions { cwd: o.cwd.clone(), env: o.env.clone(), on_warning: o.on_warning.clone(), ..BaseOptions::default() };
    base.heard(|| {
        let c = Config::load_from(&base.cx()?, &Places { files: true, local: o.local, global: o.global, path: o.path.as_deref(), env: o.use_env }, true)?;
        Ok(LoadedConfig { config: typed(&c), sources: c.sources.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect(), origins: config::KEYS.iter().map(|k| (k.to_string(), c.origin(k).to_string())).collect() })
    })
}
/// Checked settings, which hold no other values than these.
fn typed(c: &Config) -> SkillsConfig {
    let is = |k: &str, v: &str| c.text(k).map(|t| t == v);
    let raw = |k: &str| Config::raw(&c.values, k);
    let texts = |v: Json| v.as_arr().map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect::<Vec<_>>());
    SkillsConfig {
        settings: InstallSettings {
            scope: is("scope", "global").map(Scope::of),
            mode: c.text("mode").map(|m| match m { "copy" => InstallMode::Copy, "symlink" => InstallMode::Symlink, _ => InstallMode::Auto }),
            lockfile: c.flag("lockfile"),
            gitignore: c.at("gitignore").map(|g| match g { Json::Bool(false) => Gitignore::Never, g if g.as_str() == Some("always") => Gitignore::Always, _ => Gitignore::Auto }),
            audit: c.at("audit").map(|_| AuditConfig { enabled: raw("audit.enabled").map(|b| b.truthy()), exclude: raw("audit.exclude").and_then(texts) }),
            full_depth: c.flag("fullDepth"),
            include_internal: c.flag("includeInternal"),
            exclude: c.list("exclude"),
            duplicates: is("duplicates", "error").map(|e| if e { Duplicates::Error } else { Duplicates::First }),
            symlinks: is("symlinks", "reject").map(|r| if r { Symlinks::Reject } else { Symlinks::Follow }),
            submodules: is("git.submodules", "all").map(|a| if a { Submodules::All } else { Submodules::SameHost }),
            max_index_size: c.at("wellKnown.maxIndexSize").map(|v| v.as_str().map_or_else(|| IndexSize::Bytes(v.as_num().unwrap_or(0.0) as u64), |t| IndexSize::Text(t.into()))),
        },
        agents: AgentsConfig { include: c.list("agents.include"), exclude: c.list("agents.exclude"), default: c.list("agents.default") },
        telemetry: c.flag("telemetry"),
    }
}

/// A source, once read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    /// As it was given.
    pub input: String,
    /// `github`, `gitlab`, `git`, `local`, `well-known` or `download`.
    pub kind: &'static str,
    /// The repo's or download's address, or a local folder's full path.
    pub url: String,
    pub git_ref: Option<String>,
    /// What was checked out, when the repo was cloned.
    pub commit: Option<String>,
    pub subpath: Option<String>,
}
/// A skill a source holds.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// Its folder from the source's top, `.` for the top itself. None for a website's.
    pub path: Option<String>,
    /// Other folders with a skill of this name, which are passed over.
    pub duplicates: Vec<String>,
    pub plugin_name: Option<String>,
    pub metadata: Option<Obj>,
}
/// A fetched source. Its temporary files go when it is dropped.
pub struct SkillSource { pub source: SourceInfo, pub skills: Vec<SkillInfo>, fetched: Fetched }
/// What [`resolve_source`] takes.
#[derive(Clone, Default)]
pub struct ResolveOptions {
    pub base: BaseOptions,
    /// The branch, tag or full commit, for a git source; it wins over the source's own `#ref`.
    pub git_ref: Option<String>,
    pub full_depth: Option<bool>,
    pub include_internal: Option<bool>,
    pub submodules: Option<Submodules>,
    pub max_index_size: Option<IndexSize>,
}
/// `resolveSource`: fetches a source and finds its skills.
pub fn resolve_source(source: &str, o: &ResolveOptions) -> R<SkillSource> {
    let s = settle(&o.base, &InstallSettings { full_depth: o.full_depth, include_internal: o.include_internal, submodules: o.submodules, max_index_size: o.max_index_size.clone(), ..InstallSettings::default() })?;
    o.base.heard(|| open(&context(&o.base, &s)?, source, o.git_ref.as_deref(), &s, &[], &o.base))
}
fn context(base: &BaseOptions, s: &Settled) -> R<Cx> {
    let mut cx = base.cx()?;
    cx.submodules = if s.submodules == Submodules::All { Fetching::All } else { Fetching::SameHost };
    cx.max_index = s.max_index;
    Ok(cx)
}
/// `getSkillPath`.
fn path_of(f: &Fetched, s: &Skill) -> Option<String> {
    if let Some(p) = &s.repo_path { return Some(p.rsplit_once('/').map_or(".", |x| x.0).into()) }
    let rel = relative(f.got.as_ref().ok()?.root.as_ref()?, &s.path);
    Some(if rel.is_empty() { ".".into() } else { rel.replace(crate::path::SEP, "/") })
}
fn is_git(s: &Source) -> bool { matches!(s.kind, Kind::Github | Kind::Gitlab | Kind::Git) }
/// `openSource`.
fn open(cx: &Cx, input: &str, git_ref: Option<&str>, s: &Settled, asked: &[String], o: &BaseOptions) -> R<SkillSource> {
    if js::trim(input).is_empty() { return Err(wrong("source", "a non-empty string")) }
    let mut src = parse::source(input, &cx.cwd, &cx.env, None)?;
    if let Some(r) = git_ref {
        if js::trim(r).is_empty() { return Err(wrong("ref", "a non-empty string")) }
        if !is_git(&src) { return Err(wrong("ref", "used only with git sources")) }
        src.git_ref = Some(r.into());
    }
    o.go_on()?;
    if src.kind == Kind::Local && !exists(&src.url) { return Err(coded!(SKILLS_LOCAL_PATH_NOT_FOUND, "Local path does not exist: {}", src.url)) }
    let names = if asked.is_empty() { src.skill.iter().cloned().collect() } else { asked.to_vec() };
    o.say(Progress::ResolveStart { source: input.into() });
    let internal = s.internal || !names.is_empty();
    let mut f = batch::fetch(cx, &Ask { full_depth: Some(s.full_depth), internal: Some(internal), duplicates: true, ..Ask::new(src.clone(), names) }, None, false);
    if let Err(e) = &f.got { return Err(if e.code.starts_with("SKILLS_") { e.clone() } else { coded!(SKILLS_SOURCE_FETCH_FAILED, "Could not fetch {input}: {}", e.msg) }) }
    f.source = cx.canonical(src);
    let mut skills: Vec<SkillInfo> = Vec::new();
    let mut kept: Vec<Skill> = Vec::new();
    let got = f.got.as_mut().expect("checked above");
    let (all, commit) = (std::mem::take(&mut got.skills), got.commit.clone().filter(|_| is_git(&f.source) && got.blob.is_none()));
    for k in all {
        let path = path_of(&f, &k);
        match skills.iter_mut().find(|x| x.name == k.display()) {
            Some(first) => first.duplicates.extend(path),
            None => { skills.push(SkillInfo { name: k.display().into(), description: k.description.clone(), path, duplicates: vec![], plugin_name: k.plugin_names.first().filter(|p| !p.is_empty()).cloned(), metadata: k.metadata.as_ref().filter(|_| k.site.is_none()).and_then(Json::as_obj).cloned() }); kept.push(k) }
        }
    }
    if let Ok(g) = &mut f.got { g.skills = kept }
    let source = SourceInfo { input: input.into(), kind: f.source.kind.name(), url: f.source.url.clone(), git_ref: f.source.git_ref.clone(), commit, subpath: f.source.subpath.clone() };
    o.go_on()?;
    if skills.is_empty() { return Err(coded!(SKILLS_NO_VALID_SKILLS, "No valid skills found. Skills require a SKILL.md with name and description.")) }
    o.say(Progress::ResolveDone { source: source.clone(), skills: skills.len() });
    Ok(SkillSource { source, skills, fetched: f })
}

/// What [`install_skills`] installs from: a source as people type it, or one already fetched.
#[derive(Clone, Copy)]
pub enum InstallFrom<'a> { Text(&'a str), Source(&'a SkillSource) }
impl<'a> From<&'a str> for InstallFrom<'a> { fn from(s: &'a str) -> Self { InstallFrom::Text(s) } }
impl<'a> From<&'a String> for InstallFrom<'a> { fn from(s: &'a String) -> Self { InstallFrom::Text(s) } }
impl<'a> From<&'a SkillSource> for InstallFrom<'a> { fn from(s: &'a SkillSource) -> Self { InstallFrom::Source(s) } }
/// What [`install_skills`] takes.
#[derive(Clone, Default)]
pub struct InstallOptions {
    pub base: BaseOptions,
    /// These win over the config's, but `exclude` is added to it.
    pub settings: InstallSettings,
    /// As [`ResolveOptions::git_ref`], when the source is text.
    pub git_ref: Option<String>,
    /// Names of the skills to install; by default all of them.
    pub skills: Option<Vec<String>>,
    /// New names for skills, as (its name in the source, its new one).
    pub rename: Vec<(String, String)>,
    /// Which agents to install for; by default the config's, else those `skills add -y` picks.
    pub agents: Option<Vec<String>>,
}
/// A skill in one agent's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledSkillTarget {
    pub skill: String,
    pub agent: String,
    pub scope: Scope,
    /// `Symlink` or `Copy`.
    pub mode: InstallMode,
    /// Where the agent reads it.
    pub path: String,
    /// The shared copy that links lead to, when there is one.
    pub canonical_path: Option<String>,
}
/// A skill not given to an agent the project shows no sign of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedSkillTarget { pub skill: String, pub agent: String, /** `missing-agent-directory`. */ pub reason: &'static str }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallFailure { pub skill: String, pub agent: String, pub code: &'static str, pub message: String }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallResult { pub source: SourceInfo, pub installed: Vec<InstalledSkillTarget>, pub skipped: Vec<SkippedSkillTarget>, pub failed: Vec<InstallFailure> }

fn full(l: Option<&Vec<String>>, option: &str) -> R<()> { if l.is_some_and(|l| l.iter().any(String::is_empty)) { Err(wrong(option, "an array of non-empty strings")) } else { Ok(()) } }
fn quoted(s: &str) -> String { Json::from(s).pretty() }

/// `installSkills`. An agent that can't be given a skill is in the result's `failed`; an error means nothing was installed, or
/// with `SKILLS_LOCK_WRITE_FAILED` that it wasn't recorded.
pub fn install_skills<'a>(source: impl Into<InstallFrom<'a>>, o: &InstallOptions) -> R<InstallResult> {
    let s = settle(&o.base, &o.settings)?;
    full(o.skills.as_ref(), "skills")?;
    full(o.agents.as_ref(), "agents")?;
    if let Some(l) = &o.agents { agents::check(l)? }
    for (from, to) in &o.rename { add::check_rename(to, &format!("rename[{}]", quoted(from)))? }
    let source = source.into();
    if matches!(source, InstallFrom::Source(_)) && o.git_ref.is_some() { return Err(wrong("ref", "used with a source string; pass it to resolveSource() instead")) }
    o.base.heard(|| {
        let cx = context(&o.base, &s)?;
        let lock = if !s.lockfile { Json::Obj(Obj::new()) } else if s.scope.global() { locks::read_global(&cx)? } else { locks::read_local(&cx.cwd)? };
        let locked: Vec<&str> = locks::skills(&lock).keys().map(String::as_str).collect();
        o.base.go_on()?;
        match source {
            InstallFrom::Text(t) => install(&cx, &open(&cx, t, o.git_ref.as_deref(), &s, o.skills.as_deref().unwrap_or(&[]), &o.base)?, &s, &locked, o),
            InstallFrom::Source(f) => install(&cx, f, &s, &locked, o),
        }
    })
}
fn install(cx: &Cx, from: &SkillSource, s: &Settled, locked: &[&str], o: &InstallOptions) -> R<InstallResult> {
    let f = &from.fetched;
    let found = f.got.as_ref().map_err(Clone::clone)?;
    let all = &found.skills;
    let shown = |l: &[Skill]| l.iter().map(|k| k.display().to_string()).collect::<Vec<_>>();
    let asked = o.skills.clone().or_else(|| f.source.skill.clone().map(|k| vec![k])).filter(|l| !l.is_empty() && !l.iter().any(|n| n == "*"));
    let out = discover::excluded(all, &s.exclude, &|k: &Skill| [Some(k.name.clone()), k.site.as_ref().map(|p| p.name.clone())].into_iter().flatten().collect());
    let left = |l: Vec<&Skill>| -> Vec<Skill> { l.into_iter().filter(|k| !all.iter().position(|a| std::ptr::eq(a, *k)).is_some_and(|i| out.contains(&i))).cloned().collect() };
    let hits = |l: &[Skill], n: &String| discover::select(l, std::slice::from_ref(n)).len();
    let ambiguous = |n: &String| coded!(SKILLS_AMBIGUOUS_SKILL_SELECTOR, "Skill selector \"{n}\" matched multiple skills.");
    let selected = match &asked {
        Some(names) => {
            if let Some(n) = names.iter().find(|n| hits(all, n) > 1) { return Err(ambiguous(n)) }
            let missing: Vec<String> = names.iter().filter(|n| hits(all, n) == 0).cloned().collect();
            if !missing.is_empty() { return Err(add::no_match(&missing, &shown(&left(all.iter().collect())))) }
            left(discover::select(all, names))
        }
        None => left(all.iter().collect()),
    };
    let mut skills = selected.clone();
    for (old, new) in &o.rename {
        let hit = match discover::select(&selected, std::slice::from_ref(old))[..] { [] => return Err(add::no_match(std::slice::from_ref(old), &shown(&selected))), [k] => k, _ => return Err(ambiguous(old)) };
        for (k, was) in skills.iter_mut().zip(&selected) { if std::ptr::eq(was, hit) { *k = hit.clone().renamed(new) } }
    }
    if !o.rename.is_empty() {
        let mut taken: Vec<(String, bool)> = Vec::new();
        for k in &skills {
            let (n, renamed) = (folder_name(&k.name), k.renamed_from.is_some());
            match taken.iter_mut().find(|(x, _)| *x == n) { Some((_, was)) => { if renamed || *was { return Err(wrong("rename", &format!("a map to distinct names, but two skills would be installed as {n}"))) } } None => taken.push((n, renamed)) }
        }
    }
    let mut result = InstallResult { source: from.source.clone(), installed: vec![], skipped: vec![], failed: vec![] };
    if skills.is_empty() { o.base.go_on()?; o.base.say(Progress::InstallStart { skills: 0, agents: 0 }); o.base.go_on()?; o.base.say(Progress::InstallDone { installed: 0, failed: 0 }); return Ok(result) }
    if s.duplicates == Duplicates::Error {
        let l: Vec<String> = from.skills.iter().filter(|i| !i.duplicates.is_empty() && selected.iter().any(|k| k.name == i.name)).map(|i| format!("\n  - {}: {}", i.name, std::iter::once(i.path.as_deref().unwrap_or("?")).chain(i.duplicates.iter().map(String::as_str)).collect::<Vec<_>>().join(", "))).collect();
        if !l.is_empty() { return Err(coded!(SKILLS_DUPLICATE_SKILL_NAME, "Several folders declare the same skill name:{}", l.concat()).fix("Select another skill, or install with duplicates: 'first'.")) }
    }
    if s.symlinks == Symlinks::Reject {
        let mut l = String::new();
        for k in &skills { for at in links(f, k)? { l += &format!("\n  - {}: {at}", k.display()) } }
        if !l.is_empty() { return Err(coded!(SKILLS_SKILL_CONTAINS_SYMLINKS, "Skills contain symlinks:{l}").fix("Remove the symlinks from the source, or install with symlinks: 'follow'.")) }
    }
    place::check_names(skills.iter().map(Skill::display), locked.iter().copied())?;
    let global = s.scope.global();
    let named = o.agents.as_ref().or(s.agents.default.as_ref());
    let mut candidates: Vec<&'static Agent> = match named { Some(l) => l.iter().filter_map(|n| agents::find(n)).collect(), None => targets::automatic(cx, !global, &Config::default()) };
    js::unique(&mut candidates);
    let mut to: Vec<Target> = Vec::new();
    for a in candidates {
        let e = if !s.agents.allows(a.id) { coded!(SKILLS_AGENT_NOT_ALLOWED, "Not allowed by config.agents: {}", a.id) } else if global && !a.has_global() { coded!(SKILLS_GLOBAL_INSTALL_UNSUPPORTED, "{} does not support global skill installation", a.name) } else { to.push(a.into()); continue };
        if named.is_some() { result.failed.extend(skills.iter().map(|k| InstallFailure { skill: k.display().into(), agent: a.id.into(), code: e.code, message: e.msg.clone() })) }
    }
    if to.is_empty() { return Err(remove::no_agents()) }
    o.base.go_on()?;
    o.base.say(Progress::InstallStart { skills: skills.len(), agents: to.len() });
    o.base.go_on()?;
    let mode = match s.mode { InstallMode::Auto => place::default_mode(cx, &to, global), InstallMode::Copy => Mode::Copy, InstallMode::Symlink => Mode::Symlink };
    let creates_root = |a: &Agent| named.is_some_and(|l| l.iter().any(|n| n == a.id));
    let done = place::install(cx, &skills, &Placement { global, targets: to, mode, creates_root: &creates_root, skip: &place::no_skip })?;
    for r in &done {
        let (skill, agent) = (r.skill.clone(), r.target.agent.id.to_string());
        if let Some(e) = &r.error { result.failed.push(InstallFailure { message: format!("Failed to install {skill} for {agent}: {e}"), skill, agent, code: "SKILLS_INSTALL_FAILED" }) }
        else if r.no_dir { result.skipped.push(SkippedSkillTarget { skill, agent, reason: "missing-agent-directory" }) }
        else { result.installed.push(InstalledSkillTarget { skill, agent, scope: s.scope, mode: if r.mode == Mode::Copy || r.unlinked { InstallMode::Copy } else { InstallMode::Symlink }, path: r.path.clone(), canonical_path: r.canonical.clone() }) }
    }
    o.base.say(Progress::InstallDone { installed: result.installed.len(), failed: result.failed.len() });
    let put = record::installed(&skills, &done)?;
    if s.lockfile && !put.is_empty() {
        let mode = (s.mode == InstallMode::Copy).then_some("copy");
        let r = if global { record::global_or(cx, &f.source, found, &put.iter().map(|p| p.skill.clone()).collect::<Vec<_>>(), mode, &|_, e| Err(e)) } else { record::project(cx, &f.source, found, &put, Extra { via: None, mode }) };
        r.map_err(|e| coded!(SKILLS_LOCK_WRITE_FAILED, "Skills were installed but the lock file could not be updated: {}", e.msg))?;
    }
    if !global && s.gitignore && !put.is_empty() { output::ignore(cx, &done) }
    Ok(result)
}
/// `findSymlinksInSkill`.
fn links(f: &Fetched, s: &Skill) -> R<Vec<String>> {
    if let (Some(p), Ok(got)) = (&s.repo_path, &f.got) {
        let within = p.rsplit_once('/').map_or(String::new(), |(d, _)| format!("{d}/"));
        let tree = got.blob.as_ref().and_then(|t| t.json.get("tree")).and_then(Json::as_arr).unwrap_or(&[]);
        return Ok(tree.iter().filter(|e| e.get("mode").and_then(Json::as_str) == Some("120000")).filter_map(|e| e.get("path")?.as_str()?.strip_prefix(&within)).map(String::from).collect());
    }
    if s.site.is_some() { return Ok(vec![]) }
    if crate::disk::symlink_metadata(&s.path).is_ok_and(|m| m.is_symlink()) { return Ok(vec![".".into()]) }
    fn walk(dir: &str, from: &str, out: &mut Vec<String>) -> R<()> {
        if let Err(e) = crate::disk::read_dir(dir) { return Err(crate::fs::said(&e, "scandir", dir)) }
        for e in discover::entries(dir).unwrap_or_default() {
            let rel = format!("{from}{}", e.name);
            if e.is_link { out.push(rel) } else if e.is_dir && e.name != ".git" { walk(&crate::join!(dir, e.name), &format!("{rel}/"), out)? }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(&s.path, "", &mut out)?;
    Ok(out)
}

/// What [`list_skills`] takes. `scope`: None for both.
#[derive(Clone, Default)]
pub struct ListOptions { pub base: BaseOptions, pub scope: Option<Scope>, /** Only the skills these agents have. */ pub agents: Option<Vec<String>> }
/// What the lock says of a skill, and whether what is installed is still that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillStatus { Tracked, Modified, Untracked, Missing }
impl SkillStatus { pub fn name(self) -> &'static str { match self { SkillStatus::Tracked => "tracked", SkillStatus::Modified => "modified", SkillStatus::Untracked => "untracked", SkillStatus::Missing => "missing" } } }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockInfo { pub source_type: String, pub git_ref: Option<String>, pub commit: Option<String> }
/// A skill that is installed, or that a lock file names.
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledSkillInfo {
    pub name: String,
    pub description: String,
    pub scope: Scope,
    /// Its folder, or where it would be when it is missing.
    pub path: String,
    /// The agents found that have it.
    pub agents: Vec<String>,
    pub status: SkillStatus,
    /// Each place an agent reads it.
    pub targets: Vec<InstalledSkillTarget>,
    pub metadata: Option<Obj>,
    /// Where it came from, when a lock file says so.
    pub source: Option<String>,
    /// Its name there, when it was installed under another.
    pub renamed_from: Option<String>,
    pub lock: Option<LockInfo>,
}
/// The lock files' paths are given whether or not they are there.
#[derive(Clone, Debug, PartialEq)]
pub struct ListResult { pub skills: Vec<InstalledSkillInfo>, pub project_lock: String, pub global_lock: String }
/// `listSkills`.
pub fn list_skills(o: &ListOptions) -> R<ListResult> {
    o.base.heard(|| {
        settle(&o.base, &InstallSettings::default())?;
        if let Some(l) = &o.agents { agents::check(l)? }
        o.base.go_on()?;
        let cx = o.base.cx()?;
        let found = installed::list(&cx, o.scope.map(Scope::global), o.agents.as_deref(), &mut |_, _| {});
        let mut skills = Vec::new();
        for scope in o.scope.map_or(vec![Scope::Project, Scope::Global], |s| vec![s]) {
            o.base.go_on()?;
            let there: Vec<installed::Installed> = found.iter().filter(|s| s.global == scope.global()).cloned().collect();
            let lock = (if scope.global() { locks::read_global(&cx) } else { locks::read_local(&cx.cwd) }).unwrap_or(Json::Obj(Obj::new()));
            let state = list::State::new(&there, locks::skills(&lock), o.agents.is_some());
            let of = |name: String, description: String, path: String, e: Option<&Obj>| {
                let text = |k: &str| e.and_then(|e| e.str(k)).map(String::from);
                InstalledSkillInfo { name, description, scope, path, agents: vec![], status: SkillStatus::Missing, targets: vec![], metadata: None, source: text("source"), renamed_from: text("skillName").filter(|n| !n.is_empty()), lock: text("sourceType").map(|source_type| LockInfo { source_type, git_ref: text("ref"), commit: text("commit") }) }
            };
            for s in &there {
                skills.push(InstalledSkillInfo {
                    agents: s.agents.iter().map(|a| a.id.to_string()).collect(),
                    status: match state.status(s) { list::Status::Tracked => SkillStatus::Tracked, list::Status::Modified => SkillStatus::Modified, list::Status::Untracked => SkillStatus::Untracked },
                    targets: s.reads.iter().map(|r| InstalledSkillTarget { skill: s.name.clone(), agent: r.agent.id.into(), scope, mode: if r.linked { InstallMode::Symlink } else { InstallMode::Copy }, path: r.path.clone(), canonical_path: r.canonical.clone() }).collect(),
                    metadata: s.metadata.clone(),
                    ..of(s.name.clone(), s.description.clone(), s.path.clone(), state.entry(&s.name))
                });
            }
            for (n, e) in &state.missing { skills.push(of(n.to_string(), String::new(), crate::join!(place::canonical_root(cx.base(scope.global())), folder_name(n)), Some(e))) }
        }
        Ok(ListResult { skills, project_lock: resolve(&[&locks::project_path(&cx.cwd)]), global_lock: resolve(&[&locks::global_path(&cx)]) })
    })
}

/// What [`remove_skills`] takes.
#[derive(Clone, Default)]
pub struct RemoveOptions { pub base: BaseOptions, pub scope: Option<Scope>, /** Take it from these agents only. */ pub agents: Option<Vec<String>>, pub lockfile: Option<bool> }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveFailure { pub skill: String, pub code: &'static str, pub message: String }
/// `not_found`: names nothing installed or recorded goes by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoveResult { pub removed: Vec<String>, pub not_found: Vec<String>, pub failed: Vec<RemoveFailure> }
/// `removeSkills`. A name may be a source, for every skill from it, or `*` for every skill the lock file names.
pub fn remove_skills(names: &[String], o: &RemoveOptions) -> R<RemoveResult> {
    o.base.heard(|| {
        let s = settle(&o.base, &InstallSettings { scope: o.scope, lockfile: o.lockfile, ..InstallSettings::default() })?;
        if names.iter().any(String::is_empty) { return Err(wrong("names", "an array of non-empty strings")) }
        if let Some(l) = &o.agents {
            agents::check(l)?;
            let no: Vec<&str> = l.iter().map(String::as_str).filter(|a| !s.agents.allows(a)).collect();
            if !no.is_empty() { return Err(coded!(SKILLS_AGENT_NOT_ALLOWED, "Not allowed by config.agents: {}", no.join(", "))) }
        }
        let to: Vec<&'static Agent> = match &o.agents { Some(l) => l.iter().filter_map(|n| agents::find(n)).collect(), None => agents::all().iter().filter(|a| s.agents.allows(a.id)).collect() };
        if to.is_empty() { return Err(remove::no_agents()) }
        o.base.go_on()?;
        let (cx, global) = (o.base.cx()?, s.scope.global());
        let there = remove::scan(&cx, global, &mut |_| {});
        let lock = if global { locks::read_global(&cx)? } else { locks::read_local(&cx.cwd)? };
        let locked = locks::skills(&lock);
        let mut out = RemoveResult::default();
        let keys: Vec<String> = locked.keys().cloned().collect();
        let every = names.iter().any(|n| n == "*");
        let mut selected = if every {
            remove::meant(&keys, &there, locked, true)
        } else {
            out.not_found = names.iter().filter(|n| remove::meant(std::slice::from_ref(n), &there, locked, true).is_empty()).cloned().collect();
            remove::meant(names, &there, locked, true)
        };
        place::check_names(selected.iter().map(String::as_str), keys.iter().map(String::as_str))?;
        remove::other_scope(&cx, &selected, global)?;
        if every && let Some(w) = remove::untracked(&there, &keys) { ui::warn(&w) }
        if !global {
            let l = remove::tracked_globally(&cx, &selected)?;
            selected.retain(|k| !l.contains(k));
            out.failed = l.into_iter().map(|skill| RemoveFailure { message: format!("Tracked in the global lock: {skill}"), skill, code: "SKILLS_REMOVE_GLOBALLY_TRACKED" }).collect();
        }
        o.base.go_on()?;
        for r in remove::remove(&cx, &selected, &to, global, s.lockfile, false, &mut |_| {})? {
            match r.error { None => out.removed.push(r.skill), Some(e) => out.failed.push(RemoveFailure { message: format!("Failed to remove {}: {e}", r.skill), skill: r.skill, code: "SKILLS_REMOVE_FAILED" }) }
        }
        Ok(out)
    })
}

/// What [`search_skills`] takes.
#[derive(Clone, Default)]
pub struct SearchOptions { pub base: BaseOptions, /** Only repos of this GitHub owner. */ pub owner: Option<String>, /** The most to give; 10 when None. */ pub limit: Option<usize> }
/// A skill found on skills.sh.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillSearchHit {
    pub name: String,
    /// `owner/repo@skill`, which [`install_skills`] takes.
    pub source: String,
    /// Whether it matched every word; those come first.
    pub exact: bool,
    pub installs: Option<f64>,
    /// Its page on skills.sh.
    pub url: Option<String>,
}
/// `searchSkills`.
pub fn search_skills(query: &str, o: &SearchOptions) -> R<Vec<SkillSearchHit>> {
    o.base.go_on()?;
    let query = js::trim(query);
    if query.is_empty() { return Err(wrong("query", "a non-empty string")) }
    let owner = match &o.owner { Some(w) => Some(search::owner(w).ok_or_else(|| wrong("owner", "a valid GitHub owner"))?), None => None };
    let limit = o.limit.unwrap_or(10);
    if limit == 0 { return Err(wrong("limit", "a positive integer")) }
    let cx = o.base.cx()?;
    let (l, exact) = o.base.heard(|| search::ranked(query, &|q| search::exact(&cx, q, owner.as_deref()))).map_err(|e| if e.is("SKILLS_SEARCH_FAILED") { e } else { coded!(SKILLS_SEARCH_FAILED, "Could not search for skills: {}", e.msg) })?;
    o.base.go_on()?;
    Ok(l.into_iter().take(limit).enumerate().map(|(i, h)| {
        SkillSearchHit { source: format!("{}@{}", h.source, h.name), exact: i < exact, installs: h.installs, url: (!h.slug.is_empty()).then(|| format!("https://skills.sh/{}", h.slug)), name: h.name }
    }).collect())
}
