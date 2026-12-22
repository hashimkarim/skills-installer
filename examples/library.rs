//! Calls the library with JSON, for tests/library.e2e.ts to compare with the
//! npm package: `library '{ "call": "installSkills", "args": [source, options] }'`
//! prints what came of it, with the options and results spelled as there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use skills_installer::*;

fn texts(v: Option<&Json>) -> Option<Vec<String>> { Some(v?.as_arr()?.iter().filter_map(Json::as_str).map(String::from).collect()) }
fn text(o: &Json, k: &str) -> Option<String> { o.get(k)?.as_str().map(String::from) }
fn flag(o: &Json, k: &str) -> Option<bool> { if let Json::Bool(b) = o.get(k)? { Some(*b) } else { None } }
fn scope(o: &Json) -> Option<Scope> { match o.get("scope")?.as_str()? { "global" => Some(Scope::Global), "project" => Some(Scope::Project), _ => None } }
fn submodules(o: &Json) -> Option<Submodules> { o.get("git")?.get("submodules")?.as_str().map(|s| if s == "all" { Submodules::All } else { Submodules::SameHost }) }
fn size(o: &Json) -> Option<IndexSize> { let v = o.get("wellKnown")?.get("maxIndexSize")?; Some(v.as_str().map_or_else(|| IndexSize::Bytes(v.as_num().unwrap_or(0.0) as u64), |t| IndexSize::Text(t.into()))) }
fn settings(o: &Json) -> InstallSettings {
    InstallSettings {
        scope: scope(o), lockfile: flag(o, "lockfile"), full_depth: flag(o, "fullDepth"), include_internal: flag(o, "includeInternal"), exclude: texts(o.get("exclude")), submodules: submodules(o), max_index_size: size(o),
        mode: text(o, "mode").map(|m| match m.as_str() { "copy" => InstallMode::Copy, "symlink" => InstallMode::Symlink, _ => InstallMode::Auto }),
        gitignore: o.get("gitignore").map(|g| if g.as_str() == Some("always") { Gitignore::Always } else if *g == Json::Bool(false) { Gitignore::Never } else { Gitignore::Auto }),
        audit: o.get("audit").map(|a| if let Json::Bool(b) = a { AuditConfig { enabled: Some(*b), exclude: None } } else { AuditConfig { enabled: flag(a, "enabled"), exclude: texts(a.get("exclude")) } }),
        duplicates: text(o, "duplicates").map(|d| if d == "error" { Duplicates::Error } else { Duplicates::First }),
        symlinks: text(o, "symlinks").map(|d| if d == "reject" { Symlinks::Reject } else { Symlinks::Follow }),
    }
}
fn config(o: &Json) -> SkillsConfig {
    let agents = |k: &str| texts(o.get("agents").and_then(|a| a.get(k)));
    SkillsConfig { settings: settings(o), agents: AgentsConfig { include: agents("include"), exclude: agents("exclude"), default: agents("default") }, telemetry: flag(o, "telemetry") }
}

fn obj<const N: usize>(l: [(&str, Json); N]) -> Json { Json::Obj(l.into_iter().filter(|(_, v)| *v != Json::Null).map(|(k, v)| (k.to_string(), v)).collect()) }
fn list<T>(l: &[T], f: impl Fn(&T) -> Json) -> Json { Json::Arr(l.iter().map(f).collect()) }
fn error(e: &Error) -> Json { obj([("code", e.code.into()), ("message", e.msg.as_str().into()), ("fix", Some(e.fix.as_str()).filter(|f| !f.is_empty()).into())]) }
fn settings_json(c: &SkillsConfig) -> Json {
    let s = &c.settings;
    let group = |v: Json| if v == Json::Obj(Obj::new()) { Json::Null } else { v };
    obj([
        ("scope", s.scope.map(Scope::name).into()), ("telemetry", c.telemetry.into()), ("mode", s.mode.map(InstallMode::name).into()), ("lockfile", s.lockfile.into()),
        ("gitignore", match s.gitignore { None => Json::Null, Some(Gitignore::Auto) => "auto".into(), Some(Gitignore::Always) => "always".into(), Some(Gitignore::Never) => false.into() }),
        ("audit", match &s.audit { None => Json::Null, Some(AuditConfig { enabled: Some(b), exclude: None }) => (*b).into(), Some(a) => obj([("enabled", a.enabled.into()), ("exclude", a.exclude.clone().into())]) }),
        ("fullDepth", s.full_depth.into()), ("includeInternal", s.include_internal.into()), ("exclude", s.exclude.clone().into()),
        ("duplicates", s.duplicates.map(|d| if d == Duplicates::Error { "error" } else { "first" }).into()), ("symlinks", s.symlinks.map(|d| if d == Symlinks::Reject { "reject" } else { "follow" }).into()),
        ("git", group(obj([("submodules", s.submodules.map(|d| if d == Submodules::All { "all" } else { "same-host" }).into())]))),
        ("agents", group(obj([("include", c.agents.include.clone().into()), ("exclude", c.agents.exclude.clone().into()), ("default", c.agents.default.clone().into())]))),
        ("wellKnown", group(obj([("maxIndexSize", match &s.max_index_size { None => Json::Null, Some(IndexSize::Text(t)) => t.into(), Some(IndexSize::Bytes(n)) => (*n).into() })]))),
    ])
}
fn agent(a: &AgentInfo) -> Json { let Json::Obj(o) = obj([("id", (&a.id).into()), ("name", (&a.name).into()), ("projectSkillsDir", (&a.project_skills_dir).into())]) else { unreachable!() }; Json::Obj(o.with("globalSkillsDir", a.global_skills_dir.clone()).with("universal", a.universal)) }
fn source(s: &SourceInfo) -> Json { obj([("input", (&s.input).into()), ("type", s.kind.into()), ("url", (&s.url).into()), ("ref", s.git_ref.clone().into()), ("commit", s.commit.clone().into()), ("subpath", s.subpath.clone().into())]) }
fn skill(s: &SkillInfo) -> Json { obj([("name", (&s.name).into()), ("description", (&s.description).into()), ("path", s.path.clone().into()), ("duplicates", Some(s.duplicates.clone()).filter(|d| !d.is_empty()).into()), ("pluginName", s.plugin_name.clone().into()), ("metadata", s.metadata.clone().into())]) }
fn target(t: &InstalledSkillTarget) -> Json { obj([("skill", (&t.skill).into()), ("agent", (&t.agent).into()), ("scope", t.scope.name().into()), ("mode", t.mode.name().into()), ("path", (&t.path).into()), ("canonicalPath", t.canonical_path.clone().into())]) }
fn installed(r: &InstallResult) -> Json {
    obj([("source", source(&r.source)), ("installed", list(&r.installed, target)), ("skipped", list(&r.skipped, |s| obj([("skill", (&s.skill).into()), ("agent", (&s.agent).into()), ("reason", s.reason.into())]))),
        ("failed", list(&r.failed, |f| obj([("skill", (&f.skill).into()), ("agent", (&f.agent).into()), ("code", f.code.into()), ("message", (&f.message).into())])))])
}
fn listed(s: &InstalledSkillInfo) -> Json {
    obj([("name", (&s.name).into()), ("description", (&s.description).into()), ("scope", s.scope.name().into()), ("path", (&s.path).into()), ("agents", (&s.agents).into()), ("status", s.status.name().into()), ("targets", list(&s.targets, target)),
        ("metadata", s.metadata.clone().into()), ("source", s.source.clone().into()), ("renamedFrom", s.renamed_from.clone().into()), ("lock", s.lock.as_ref().map(|l| obj([("sourceType", (&l.source_type).into()), ("ref", l.git_ref.clone().into()), ("commit", l.commit.clone().into())])).into())])
}

fn main() {
    let ask = std::env::args().nth(1).and_then(|t| Json::parse(&t)).expect("what to call, as JSON");
    let none = Json::Null;
    let arg = |i: usize| ask.get("args").and_then(Json::as_arr).and_then(|a| a.get(i)).unwrap_or(&none);
    let (warned, seen) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let hears = { let l = warned.clone(); Arc::new(move |e: &Error| l.lock().unwrap().push(error(e))) };
    let stop = Arc::new(AtomicBool::new(ask.get("stop").and_then(Json::as_str) == Some("start")));
    let at = text(&ask, "stop");
    let sees = {
        let (l, stop) = (seen.clone(), stop.clone());
        Arc::new(move |p: &Progress| {
            let v = match p {
                Progress::ResolveStart { source } => obj([("type", "resolve:start".into()), ("source", source.into())]),
                Progress::ResolveDone { source: s, skills } => obj([("type", "resolve:done".into()), ("source", source(s)), ("skills", (*skills).into())]),
                Progress::InstallStart { skills, agents } => obj([("type", "install:start".into()), ("skills", (*skills).into()), ("agents", (*agents).into())]),
                Progress::InstallDone { installed, failed } => obj([("type", "install:done".into()), ("installed", (*installed).into()), ("failed", (*failed).into())]),
            };
            if at.is_some() && text(&v, "type") == at { stop.store(true, Ordering::Relaxed) }
            l.lock().unwrap().push(v);
        })
    };
    let base = |o: &Json| BaseOptions { cwd: text(o, "cwd"), env: None, config: o.get("config").map(config), stop: Some(stop.clone()), on_progress: Some(sees.clone()), on_warning: Some(hears.clone()) };
    let resolving = |o: &Json| ResolveOptions { base: base(o), git_ref: text(o, "ref"), full_depth: flag(o, "fullDepth"), include_internal: flag(o, "includeInternal"), submodules: submodules(o), max_index_size: size(o) };
    let installing = |o: &Json| InstallOptions { base: base(o), settings: settings(o), git_ref: text(o, "ref"), skills: texts(o.get("skills")), agents: texts(o.get("agents")), rename: o.get("rename").and_then(Json::as_obj).map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default() };
    let from = arg(0).as_str().unwrap_or("");
    let done: R<Json> = match ask.get("call").and_then(Json::as_str).expect("a call") {
        "version" => Ok(MATCHES.into()),
        "getSupportedAgents" => get_supported_agents(&base(&none)).map(|l| list(&l, agent)),
        "detectAgents" => detect_agents(&base(arg(0))).map(|l| obj([("agents", list(&l, agent))])),
        "loadConfig" => {
            let o = arg(0);
            load_config(&LoadConfigOptions { cwd: text(o, "cwd"), local: flag(o, "local").unwrap_or(true), global: flag(o, "global").unwrap_or(true), path: text(o, "path"), use_env: flag(o, "env").unwrap_or(true), on_warning: Some(hears.clone()), ..LoadConfigOptions::default() }).map(|c| {
                let map = |l: &[(String, String)]| Json::Obj(l.iter().map(|(k, v)| (k.clone(), v.into())).collect());
                obj([("config", settings_json(&c.config)), ("sources", map(&c.sources)), ("origins", map(&c.origins))])
            })
        }
        "resolveSource" => resolve_source(from, &resolving(arg(1))).map(|s| obj([("source", source(&s.source)), ("skills", list(&s.skills, skill))])),
        "installSkills" => install_skills(from, &installing(arg(1))).map(|r| installed(&r)),
        // `resolveSource`, then its answer installed once for each of the other arguments.
        "both" => resolve_source(from, &resolving(arg(1))).and_then(|s| ask.get("args").and_then(Json::as_arr).unwrap_or(&[])[2..].iter().map(|o| install_skills(&s, &installing(o)).map(|r| installed(&r))).collect::<R<Vec<_>>>().map(Json::Arr)),
        "listSkills" => { let o = arg(0); list_skills(&ListOptions { base: base(o), scope: scope(o), agents: texts(o.get("agents")) }).map(|r| obj([("skills", list(&r.skills, listed)), ("lockFiles", obj([("project", (&r.project_lock).into()), ("global", (&r.global_lock).into())]))])) }
        "removeSkills" => { let o = arg(1); remove_skills(&texts(Some(arg(0))).unwrap_or_default(), &RemoveOptions { base: base(o), scope: scope(o), agents: texts(o.get("agents")), lockfile: flag(o, "lockfile") }).map(|r| obj([("removed", r.removed.into()), ("notFound", r.not_found.into()), ("failed", list(&r.failed, |f| obj([("skill", (&f.skill).into()), ("code", f.code.into()), ("message", (&f.message).into())])))])) }
        "searchSkills" => { let o = arg(1); search_skills(from, &SearchOptions { base: base(o), owner: text(o, "owner"), limit: o.get("limit").and_then(Json::as_num).map(|n| n as usize) }).map(|l| obj([("skills", list(&l, |h| obj([("name", (&h.name).into()), ("source", (&h.source).into()), ("match", if h.exact { "exact" } else { "partial" }.into()), ("installs", h.installs.into()), ("url", h.url.clone().into())])))])) }
        c => panic!("no call named {c}"),
    };
    let (warned, seen) = (warned.lock().unwrap().clone(), seen.lock().unwrap().clone());
    let (k, v) = match done { Ok(v) => ("result", v), Err(e) => ("error", error(&e)) };
    println!("{}", obj([(k, v), ("warnings", Json::Arr(warned)), ("progress", Json::Arr(seen))]).pretty());
}
