//! Settings: `skills.config.yaml` in the project over `config.yaml` in the
//! home folder, checked key by key as the tool does. A wrong key or value is
//! said and passed over; a file that isn't YAML ends the command.

use crate::agents;
use crate::cx::{Audit, Cx};
use crate::discover::sanitize_metadata;
use crate::fs::{exists, read_text, real, Error, R};
use crate::git::Submodules;
use crate::json::{Json, Obj};
use crate::path::{dirname, relative, resolve, SEP};
use crate::{coded, join, re, ui, wellknown, yaml_doc};

pub const SCHEMA_URL: &str = "https://skills.sh/schemas/config.json";
const MAX_BYTES: u64 = 262_144;
const MAX_ALIASES: usize = 50;
const TOP: [&str; 14] = ["scope", "telemetry", "mode", "lockfile", "gitignore", "audit", "fullDepth", "includeInternal", "exclude", "duplicates", "symlinks", "git", "agents", "wellKnown"];
const GLOBAL_ONLY: [&str; 4] = ["scope", "telemetry", "audit", "git"];
/// `CONFIG_KEY_PATHS`: what `config get` and `config set` take.
pub const KEYS: [&str; 18] = ["scope", "telemetry", "mode", "lockfile", "gitignore", "audit", "audit.enabled", "audit.exclude", "fullDepth", "includeInternal", "exclude", "duplicates", "symlinks", "git.submodules", "agents.include", "agents.exclude", "agents.default", "wellKnown.maxIndexSize"];
/// `isGlobalOnlyKeyPath`.
pub fn global_only(key: &str) -> bool { GLOBAL_ONLY.contains(&key.split('.').next().unwrap_or("")) }

/// Whose file it is: an explicit one (`SKILLS_CONFIG`) may hold every key.
#[derive(Clone, Copy, PartialEq)]
pub enum Layer { Global, Local, File }
impl Layer { pub fn name(self) -> &'static str { match self { Layer::Global => "global", Layer::Local => "local", Layer::File => "file" } } }

/// Where settings are looked for.
pub struct Places<'a> { pub files: bool, pub local: bool, pub global: bool, /** This file alone. */ pub path: Option<&'a str>, pub env: bool }
impl Default for Places<'_> { fn default() -> Self { Places { files: true, local: true, global: true, path: None, env: true } } }

/// What the settings come to, and where each came from.
#[derive(Clone, Default)]
pub struct Config { pub values: Obj, pub sources: Obj, origins: Vec<(String, &'static str)> }

impl Config {
    /// The value at `a` or `a.b`, when it was set.
    pub fn at(&self, key: &str) -> Option<&Json> { at(&self.values, key) }
    pub fn text(&self, key: &str) -> Option<&str> { self.at(key)?.as_str() }
    pub fn flag(&self, key: &str) -> Option<bool> { if let Some(Json::Bool(b)) = self.at(key) { Some(*b) } else { None } }
    pub fn list(&self, key: &str) -> Option<Vec<String>> { self.at(key)?.as_arr().map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect()) }
    pub fn origin(&self, key: &str) -> &'static str { self.origins.iter().find(|(k, _)| k == key).map_or("default", |(_, o)| o) }
    fn from(&mut self, key: &str, layer: &'static str) { self.origins.retain(|(k, _)| k != key); self.origins.push((key.into(), layer)) }

    /// `isAgentAllowed`.
    pub fn allows(&self, id: &str) -> bool {
        self.list("agents.include").is_none_or(|l| l.iter().any(|a| a == id)) && !self.list("agents.exclude").is_some_and(|l| l.iter().any(|a| a == id))
    }
    /// Whether `agents` is set at all.
    pub fn has_agent_rules(&self) -> bool { self.values.has("agents") }

    /// `mergeLayerInto`.
    fn merge(&mut self, new: &Obj, layer: &'static str) {
        for (k, v) in new.iter() {
            if k == "audit" {
                let (mut enabled, mut exclude) = audit_fields(self.values.get("audit"));
                let next = audit_fields(Some(v));
                if next.0.is_some() { enabled = next.0; self.from("audit.enabled", layer); self.from("audit", layer) }
                if next.1.is_some() { exclude = next.1; self.from("audit.exclude", layer); self.from("audit", layer) }
                self.values.set("audit", match (enabled, exclude) { (Some(e), None) => Json::Bool(e), (e, x) => Json::Obj(Obj::new().maybe("enabled", e).maybe("exclude", x)) });
            } else if let (Json::Obj(sub), "git" | "agents" | "wellKnown") = (v, k.as_str()) {
                let mut all = self.values.get(k).and_then(Json::as_obj).cloned().unwrap_or_default();
                for (s, x) in sub.iter() { all.set(s.clone(), x); self.from(&format!("{k}.{s}"), layer) }
                self.values.set(k.clone(), all);
            } else { self.values.set(k.clone(), v); self.from(k, layer) }
        }
    }

    /// `loadConfigLayers`. `say`: whether what is wrong with a file is printed.
    pub fn load(cx: &Cx, no_files: bool, say: bool) -> R<Config> { Self::load_from(cx, &Places { files: !no_files, ..Places::default() }, say) }
    pub fn load_from(cx: &Cx, from: &Places, say: bool) -> R<Config> {
        let mut c = Config::default();
        let off = |v: Option<&str>| v.is_some_and(|v| matches!(crate::js::trim(v).to_lowercase().as_str(), "1" | "true"));
        let mut read = |path: &str, layer: Layer| -> R<()> {
            let (new, wrong) = read_file(cx, path, layer)?;
            if say { for w in &wrong { ui::warn(w) } }
            c.merge(&new, layer.name());
            c.sources.set(layer.name(), path);
            Ok(())
        };
        if from.files && !(from.env && off(cx.env.get("SKILLS_NO_CONFIG"))) {
            if let Some(p) = from.path.map(String::from).or_else(|| cx.var("SKILLS_CONFIG").filter(|_| from.env)) {
                let p = cx.at(&p);
                if !exists(&p) { return Err(coded!(SKILLS_LOCAL_PATH_NOT_FOUND, "Local path does not exist: {p}")) }
                read(&p, Layer::File)?;
            } else {
                for (at, layer) in [(global_path(cx), Layer::Global), (local_path(cx), Layer::Local)] {
                    if !(if layer == Layer::Global { from.global } else { from.local }) { continue }
                    let Some((p, both)) = find(&at) else { continue };
                    if let Some(w) = both.filter(|_| say) { ui::warn(&w) }
                    read(&p, layer)?;
                }
            }
        }
        if from.env { c.env(cx) }
        c.values = TOP.iter().filter_map(|k| Some((k.to_string(), c.values.get(k)?.clone()))).collect();
        Ok(c)
    }
    /// `applyCuratedEnvOverrides`.
    fn env(&mut self, cx: &Cx) {
        let opted_out = |v: Option<&str>| v.is_some_and(|v| !v.is_empty() && !matches!(crate::js::trim(v).to_lowercase().as_str(), "0" | "false"));
        if opted_out(cx.env.get("DISABLE_TELEMETRY")) || opted_out(cx.env.get("DO_NOT_TRACK")) { self.values.set("telemetry", false); self.from("telemetry", "env") }
        match cx.env.get("INSTALL_INTERNAL_SKILLS") {
            Some("1" | "true") => { self.values.set("includeInternal", true); self.from("includeInternal", "env") }
            Some("0" | "false") => { self.values.set("includeInternal", false); self.from("includeInternal", "env") }
            _ => {}
        }
    }

    /// `applyRuntimeConfig`. `audit`: what `--audit` or `--bypass-audit` says.
    pub fn apply(&self, cx: &mut Cx, no_telemetry: bool, audit: Option<bool>) {
        let (enabled, exclude) = audit_fields(self.at("audit"));
        let set = |on: Option<bool>, force: bool| Audit { enabled: on, force, exclude: exclude.clone().unwrap_or_default() };
        cx.counts.on = !no_telemetry && self.flag("telemetry") != Some(false);
        cx.audit = match audit {
            Some(true) => set(Some(true), true),
            Some(false) => set(Some(false), false),
            None if enabled.is_some() || exclude.is_some() => set(Some(enabled.unwrap_or(true)), false),
            None if self.flag("telemetry") == Some(false) || no_telemetry => Audit { enabled: Some(true), ..Audit::default() },
            None => Audit::default(),
        };
        cx.submodules = if self.text("git.submodules") == Some("all") { Submodules::All } else { Submodules::SameHost };
        cx.max_index = self.at("wellKnown.maxIndexSize").and_then(wellknown::parse_size);
    }

    /// `getRawConfigValue`.
    pub fn raw(values: &Obj, key: &str) -> Option<Json> {
        match key {
            "audit.enabled" => audit_fields(values.get("audit")).0.map(Json::from),
            "audit.exclude" => audit_fields(values.get("audit")).1.map(Json::from),
            _ => at(values, key).cloned(),
        }
    }
    /// `getEffectiveConfigValue`: with the defaults.
    pub fn effective(&self, key: &str) -> Json {
        let set = Self::raw(&self.values, key);
        match key {
            "audit" => match audit_fields(self.at("audit")) { (e, Some(x)) if !x.is_empty() => Json::Obj(Obj::new().with("enabled", e.unwrap_or(true)).with("exclude", x)), (e, _) => Json::Bool(e.unwrap_or(true)) },
            _ => set.unwrap_or_else(|| match key {
                "scope" => "project".into(),
                "telemetry" | "lockfile" | "audit.enabled" => true.into(),
                "mode" | "gitignore" => "auto".into(),
                "fullDepth" | "includeInternal" => false.into(),
                "duplicates" => "first".into(),
                "symlinks" => "follow".into(),
                "git.submodules" => "same-host".into(),
                "wellKnown.maxIndexSize" => "1MiB".into(),
                _ => Json::Arr(vec![]),
            }),
        }
    }
}

fn at<'a>(values: &'a Obj, key: &str) -> Option<&'a Json> { match key.split_once('.') { Some((a, b)) => values.get(a)?.get(b), None => values.get(key) } }
/// `normalizeAuditFields`: whether audits are on, and the skills left out of them.
fn audit_fields(v: Option<&Json>) -> (Option<bool>, Option<Vec<String>>) {
    match v {
        Some(Json::Bool(b)) => (Some(*b), None),
        Some(o) => (if let Some(Json::Bool(b)) = o.get("enabled") { Some(*b) } else { None }, o.get("exclude").and_then(Json::as_arr).map(|l| l.iter().filter_map(Json::as_str).map(String::from).collect())),
        None => (None, None),
    }
}

pub fn global_path(cx: &Cx) -> String { join!(cx.config_home, "skills", "config.yaml") }
pub fn local_path(cx: &Cx) -> String { join!(cx.cwd, "skills.config.yaml") }
/// `discoverConfigFile`: the file, under `.yaml` or `.yml`, and what to say when there are both.
pub fn find(yaml: &str) -> Option<(String, Option<Error>)> {
    let yml = format!("{}.yml", yaml.strip_suffix(".yaml").unwrap_or(yaml));
    match (exists(yaml), exists(&yml)) {
        (true, true) => Some((yaml.into(), Some(coded!(SKILLS_CONFIG_DUPLICATE_FILE, "Found both {yaml} and {yml}; using {yaml}").fix(format!("Remove {yml} so only one config file exists in that directory."))))),
        (true, false) => Some((yaml.into(), None)),
        (false, true) => Some((yml, None)),
        _ => None,
    }
}
/// The YAML in a file.
pub fn open(path: &str) -> R<yaml_doc::Doc> { yaml_doc::parse(&read_text(path)?).map_err(|e| unreadable(path, crate::js::trim(&re!(r"\s+").replace_all(&e, " ")))) }
/// `SKILLS_CONFIG_PARSE_ERROR`.
pub fn unreadable(path: &str, why: &str) -> Error {
    coded!(SKILLS_CONFIG_PARSE_ERROR, "Invalid YAML in {path}: {why}").fix("Fix the YAML syntax error or run `skills config validate` to inspect the file.")
}
/// Whether a path from a folder stays in it.
pub fn stays_in(rel: &str) -> bool { rel.is_empty() || !(rel.starts_with("..") || rel.contains(&format!("{SEP}..{SEP}"))) }

/// `readConfigFile`: its settings, and what is wrong with it.
pub fn read_file(cx: &Cx, path: &str, layer: Layer) -> R<(Obj, Vec<Error>)> {
    if layer == Layer::Local && !real(path).is_some_and(|t| stays_in(&relative(&real(&cx.cwd).unwrap_or_else(|| resolve(&[&cx.cwd])), &t))) {
        return Err(unreadable(path, "local config symlink points outside the project directory"));
    }
    if crate::disk::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) { return Err(unreadable(path, &format!("config file exceeds maximum size of {MAX_BYTES} bytes"))) }
    match open(path)?.data(MAX_ALIASES).map_err(|e| unreadable(path, &e))? {
        Json::Null => Ok((Obj::new(), vec![])),
        Json::Obj(o) => Ok(check(&o, path, layer)),
        _ => Err(unreadable(path, "config root must be a YAML mapping (object)")),
    }
}
/// The folder a config file is in, links to it followed.
pub fn folder_of(path: &str) -> String { let d = dirname(path); real(&d).unwrap_or(d) }

/// `validateRawConfig`.
fn check(raw: &Obj, path: &str, layer: Layer) -> (Obj, Vec<Error>) {
    let (mut c, mut wrong) = (Obj::new(), Vec::new());
    let bad = |key: &str, want: &str| coded!(SKILLS_CONFIG_INVALID_VALUE, "Invalid value for \"{key}\" in {path}: expected {want} (ignored)");
    let unknown = |key: String, valid: &[String]| {
        let close = agents::closest(&key, valid);
        coded!(SKILLS_CONFIG_UNKNOWN_KEY, "Unknown config key \"{key}\" in {path} (ignored)").fix(if close.is_empty() { String::new() } else { format!("Did you mean {}?", close.join(", ")) })
    };
    let texts = |v: &Json, key: &str, wrong: &mut Vec<Error>| -> Option<Vec<String>> {
        let l: Option<Vec<String>> = v.as_arr().and_then(|l| l.iter().map(|x| x.as_str().map(|s| crate::js::trim(s).to_string()).filter(|s| !s.is_empty())).collect());
        if l.is_none() { wrong.push(bad(key, "an array of non-empty strings")) }
        l
    };
    const BOOL: &str = "a boolean (true or false)";
    for (key, v) in raw.iter() {
        let k = key.as_str();
        if !TOP.contains(&k) { wrong.push(unknown(sanitize_metadata(k), &TOP.map(String::from))); continue }
        if layer == Layer::Local && GLOBAL_ONLY.contains(&k) {
            wrong.push(coded!(SKILLS_CONFIG_LOCAL_KEY_IGNORED, "Config key \"{k}\" in {path} is global-only and was ignored").fix(format!("Set it in your global config instead: skills config set -g {k} <value>")));
            continue;
        }
        if *v == Json::Null { wrong.push(bad(k, "a non-null value (omit the key to use the default)")); continue }
        let one_of = |all: &[&str]| v.as_str().is_some_and(|s| all.contains(&s));
        let is_bool = matches!(v, Json::Bool(_));
        // The keys inside a key: known ones go to `take`.
        let inside = |names: &[&str], wrong: &mut Vec<Error>, take: &mut dyn FnMut(&str, &Json, &mut Vec<Error>) -> Option<Json>| -> Option<Obj> {
            let mut out = Obj::new();
            for (s, x) in v.as_obj()?.iter() {
                if !names.contains(&s.as_str()) { wrong.push(unknown(format!("{k}.{}", sanitize_metadata(s)), &names.iter().map(|n| format!("{k}.{n}")).collect::<Vec<_>>())); continue }
                if let Some(x) = take(s, x, wrong) { out.set(s.clone(), x) }
            }
            Some(out).filter(|o| !o.is_empty())
        };
        let ok: Option<Json> = match k {
            "scope" => if one_of(&["project", "global"]) { Some(v.clone()) } else { wrong.push(bad(k, "'project' or 'global'")); None },
            "telemetry" | "lockfile" | "fullDepth" | "includeInternal" => if is_bool { Some(v.clone()) } else { wrong.push(bad(k, BOOL)); None },
            "mode" => if one_of(&["auto", "symlink", "copy"]) { Some(v.clone()) } else { wrong.push(bad(k, "'auto', 'symlink', or 'copy'")); None },
            "gitignore" => if one_of(&["auto"]) || *v == Json::Bool(true) { Some("auto".into()) } else if one_of(&["always"]) || is_bool { Some(v.clone()) } else { wrong.push(bad(k, "'auto', 'always', true, or false")); None },
            "duplicates" => if one_of(&["first", "error"]) { Some(v.clone()) } else { wrong.push(bad(k, "'first' or 'error'")); None },
            "symlinks" => if one_of(&["follow", "reject"]) { Some(v.clone()) } else { wrong.push(bad(k, "'follow' or 'reject'")); None },
            "exclude" => texts(v, k, &mut wrong).map(Json::from),
            "audit" if is_bool => Some(v.clone()),
            "audit" if v.as_obj().is_some() => inside(&["enabled", "exclude"], &mut wrong, &mut |s, x, wrong| match (s, x) { ("exclude", _) => texts(x, "audit.exclude", wrong).map(Json::from), (_, Json::Bool(_)) => Some(x.clone()), _ => { wrong.push(bad("audit.enabled", BOOL)); None } }).map(Json::Obj),
            "audit" => { wrong.push(bad(k, "a boolean or { enabled?: boolean, exclude?: string[] }")); None }
            "git" if v.as_obj().is_some() => inside(&["submodules"], &mut wrong, &mut |_, x, wrong| if matches!(x.as_str(), Some("same-host" | "all")) { Some(x.clone()) } else { wrong.push(bad("git.submodules", "'same-host' or 'all'")); None }).map(Json::Obj),
            "git" => { wrong.push(bad(k, "a mapping with git settings (e.g. { submodules: 'same-host' | 'all' })")); None }
            "agents" if v.as_obj().is_some() => inside(&["include", "exclude", "default"], &mut wrong, &mut |s, x, wrong| {
                let key = format!("agents.{s}");
                let mut l = texts(x, &key, wrong)?;
                let odd: Vec<String> = l.iter().filter(|id| agents::find(id).is_none()).map(|id| sanitize_metadata(id)).collect();
                if !odd.is_empty() { wrong.push(coded!(SKILLS_CONFIG_INVALID_AGENTS, "Unknown agent(s) in \"{key}\" ({path}): {} (ignored)", odd.join(", ")).fix(agents::meant(&odd))); return None }
                crate::js::unique(&mut l);
                Some(l.into())
            }).map(Json::Obj),
            "agents" => { wrong.push(bad(k, "a mapping with include, exclude, and/or default agent lists")); None }
            _ if v.as_obj().is_some() => inside(&["maxIndexSize"], &mut wrong, &mut |_, x, wrong| if wellknown::parse_size(x).is_some() { Some(x.as_str().map_or_else(|| x.clone(), |s| crate::js::trim(s).into())) } else { wrong.push(bad("wellKnown.maxIndexSize", wellknown::SIZE)); None }).map(Json::Obj),
            _ => { wrong.push(bad(k, "a mapping with wellKnown settings (e.g. { maxIndexSize: \"8MiB\" })")); None }
        };
        if let Some(x) = ok { c.set(k, x) }
    }
    (c, wrong)
}
