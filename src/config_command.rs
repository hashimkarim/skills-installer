//! `skills config`: shows, changes and checks the settings files (config.mjs).

use crate::args::{self, flag, flag_s};
use crate::config::{self, find, global_only, Config, Layer, KEYS, SCHEMA_URL};
use crate::cx::Cx;
use crate::discover::{sanitize_metadata, strip_escapes};
use crate::fs::{exists, mkdirs, real, said, Error, R};
use crate::json::{Json, Obj};
use crate::path::{dirname, relative};
use crate::ui::{self, pc, sgr};
use crate::yaml_doc::{Doc, Node};
use crate::{agents, coded, glob, join, locks, re, wellknown, yaml_doc, yaml_write};

struct Options { local: bool, global: bool, json: bool, force: bool }
const SHOWN: fn() -> Vec<&'static str> = || KEYS.into_iter().filter(|k| *k != "audit").collect();

fn wrong(option: &str, want: impl std::fmt::Display) -> Error { coded!(SKILLS_INVALID_OPTION_VALUE, "{option} must be {want}") }
fn needs(option: &str, what: &str) -> Error { coded!(SKILLS_OPTION_REQUIRES_VALUE, "{option} requires {what}") }
fn dim(s: &str) -> String { format!("{}{s}{}", sgr("38;5;102"), sgr("0")) }
fn bold(s: &str) -> String { format!("{}{s}{}", sgr("1"), sgr("0")) }

fn known(key: &str) -> R<()> {
    if KEYS.contains(&key) { return Ok(()) }
    let valid = KEYS.map(String::from);
    let close = agents::closest(key, &valid);
    Err(coded!(SKILLS_CONFIG_UNKNOWN_SET_KEY, "Unknown config key: {key}").fix(format!("{}Valid keys: {}", if close.is_empty() { String::new() } else { format!("Did you mean {}?\n", close.join(", ")) }, valid.join(", "))))
}

/// `parseConfigSetValue`.
fn value_of(key: &str, given: &[String]) -> R<Json> {
    if given.is_empty() { return Err(needs(key, "a value")) }
    let single = || if given.len() > 1 { Err(wrong(key, "a single value")) } else { Ok(given[0].as_str()) };
    let one_of = |all: &[&str], want: &str| { let v = single()?; if all.contains(&v) { Ok(v.into()) } else { Err(wrong(key, want)) } };
    let plain = |v: &str| crate::js::trim(v).to_lowercase();
    let some = |mut l: Vec<String>, want: &str| { crate::js::unique(&mut l); if l.is_empty() { Err(wrong(key, want)) } else { Ok(l) } };
    let words = || given.iter().flat_map(|g| g.split(',')).map(|w| crate::js::trim(w).to_string()).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    match key {
        "scope" => one_of(&["project", "global"], "'project' or 'global'"),
        "mode" => one_of(&["auto", "symlink", "copy"], "'auto', 'symlink', or 'copy'"),
        "gitignore" => match plain(single()?).as_str() { "auto" | "true" => Ok("auto".into()), "always" => Ok("always".into()), "false" | "never" => Ok(false.into()), _ => Err(wrong(key, "'auto', 'always', true, or false")) },
        "duplicates" => one_of(&["first", "error"], "'first' or 'error'"),
        "symlinks" => one_of(&["follow", "reject"], "'follow' or 'reject'"),
        "git.submodules" => one_of(&["same-host", "all"], "'same-host' or 'all'"),
        "telemetry" | "lockfile" | "fullDepth" | "includeInternal" | "audit" | "audit.enabled" => match plain(single()?).as_str() { "true" | "1" | "yes" => Ok(true.into()), "false" | "0" | "no" => Ok(false.into()), _ => Err(wrong(key, "'true' or 'false'")) },
        "audit.exclude" => some(words(), "one or more owner/repo or owner/repo@skill entries").map(Json::from),
        "exclude" => some(given.iter().flat_map(|g| glob::split(g)).collect(), "one or more skill names or glob patterns").map(Json::from),
        "wellKnown.maxIndexSize" => {
            let v = crate::js::trim(single()?);
            if wellknown::parse_size(&v.into()).is_none() { return Err(wrong(key, wellknown::SIZE)) }
            Ok(if v.bytes().all(|b| b.is_ascii_digit()) { Json::Num(v.parse().unwrap_or(f64::NAN)) } else { v.into() })
        }
        _ => { let l = some(words(), "one or more valid agent IDs")?; agents::check(&l)?; Ok(l.into()) }
    }
}

/// `withConfigLock`: `f` run on the file a symlink leads to, with nobody else writing it.
fn alone<T>(path: &str, layer: Layer, f: impl FnOnce(&str) -> R<T>) -> R<T> {
    let target = if exists(path) { real(path).unwrap_or_else(|| path.into()) } else { path.into() };
    if exists(path) && layer == Layer::Local && !config::stays_in(&relative(&config::folder_of(path), &target)) { return Err(config::unreadable(path, "local config symlink points outside the project directory")) }
    mkdirs(&dirname(&target))?;
    locks::alone(&target, locks::Which::Config, || f(&target))
}
/// `atomicWriteTarget`.
fn save(target: &str, text: &str) -> R<()> {
    let dir = dirname(target);
    let mut tag = [0u8; 8];
    let _ = getrandom::fill(&mut tag);
    let tmp = join!(dir, format!(".skills-config-{}-{}.tmp", std::process::id(), tag.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    let put = || -> R<()> {
        let mut o = crate::disk::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(crate::disk::exact(&tmp)).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())).map_err(|e| said(&e, "open", &tmp))?;
        crate::disk::rename(&tmp, target).map_err(|e| { let x = said(&e, "rename", &tmp); Error::new(x.code, format!("{} -> '{target}'", x.msg)) })
    };
    put().inspect_err(|_| { let _ = crate::disk::remove_file(&tmp); })
}
fn save_doc(target: &str, doc: &Doc) -> R<()> { save(target, &yaml_write::document(doc)?) }
/// `loadDocumentForEdit`.
fn open(path: &str) -> R<(Doc, Node)> {
    let mut doc = if exists(path) { config::open(path)? } else { yaml_doc::parse(&format!("# yaml-language-server: $schema={SCHEMA_URL}\n{{}}\n"))? };
    let root = doc.contents.take().unwrap_or_else(|| Node::of(&Json::Obj(Obj::new())));
    if !root.is_map() { return Err(config::unreadable(path, "config root must be a YAML mapping (object)")) }
    Ok((doc, root))
}
/// `audit: true` stands for `audit: { enabled: true }`.
fn plain_audit(root: &Node, path: &[&str]) -> Option<bool> { if path.len() == 2 && path[0] == "audit" && let Some(Json::Bool(b)) = root.get("audit").and_then(Node::scalar) { Some(*b) } else { None } }

fn set(path: &str, key: &str, given: &[String], layer: Layer) -> R<Json> {
    known(key)?;
    if layer == Layer::Local && global_only(key) { return Err(coded!(SKILLS_CONFIG_KEY_GLOBAL_ONLY, "\"{key}\" can only be set in global config").fix(format!("Run with --global (-g): skills config set -g {key} <value>"))) }
    let value = value_of(key, given)?;
    alone(path, layer, |target| {
        let (mut doc, mut root) = open(target)?;
        let parts: Vec<&str> = key.split('.').collect();
        if let Some(on) = plain_audit(&root, &parts) { root.set("audit", Node::of(&Json::Obj(Obj::new().with("enabled", on))))? }
        root.set_in(&parts, Node::of(&value))?;
        doc.contents = Some(root);
        save_doc(target, &doc)
    })?;
    Ok(value)
}
fn unset(path: &str, key: &str, layer: Layer) -> R<bool> {
    known(key)?;
    if !exists(path) { return Ok(false) }
    alone(path, layer, |target| {
        if !exists(target) { return Ok(false) }
        let (mut doc, mut root) = open(target)?;
        let parts: Vec<&str> = key.split('.').collect();
        if plain_audit(&root, &parts).is_some() { if parts[1] != "enabled" { return Ok(false) } root.delete("audit"); } else {
            if !root.delete_in(&parts)? { return Ok(false) }
            if parts.len() == 2 && root.get(parts[0]).is_some_and(|n| n.is_map() && n.len() == 0) { root.delete(parts[0]); }
        }
        doc.contents = Some(root);
        save_doc(target, &doc)?;
        Ok(true)
    })
}
fn start(path: &str, layer: Layer, force: bool) -> R<()> {
    let free = |p: &str| if exists(p) && !force { Err(coded!(SKILLS_CONFIG_FILE_EXISTS, "Config file already exists: {path}").fix("Edit it with `skills config edit` or pass `--force` to overwrite.")) } else { Ok(()) };
    free(path)?;
    alone(path, layer, |target| {
        free(target)?;
        save(target, &if layer == Layer::Global { include_str!("text/config-global.yaml") } else { include_str!("text/config-local.yaml") }.replace("{SCHEMA}", SCHEMA_URL))
    })
}

/// `String(value)`.
fn text(v: &Json) -> String { sanitize_metadata(&v.as_str().map_or_else(|| v.stringify(""), String::from)) }
fn shown(v: &Json) -> String { match v { Json::Arr(l) if l.is_empty() => dim("[]"), Json::Arr(l) => l.iter().map(text).collect::<Vec<_>>().join(", "), v => text(v) } }
fn one_scope(o: &Options) -> R<()> { if o.local && o.global { Err(wrong("--local / --global", "only one of --local or --global")) } else { Ok(()) } }
fn scope(o: &Options) -> Option<Layer> { if o.global { Some(Layer::Global) } else if o.local { Some(Layer::Local) } else { None } }
fn canonical(cx: &Cx, l: Layer) -> String { if l == Layer::Global { config::global_path(cx) } else { config::local_path(cx) } }
fn target(cx: &Cx, l: Layer) -> String { let c = canonical(cx, l); find(&c).map_or(c, |(p, _)| p) }

fn list(cx: &Cx, o: &Options) -> R<()> {
    one_scope(o)?;
    let keys = SHOWN();
    let wide = keys.iter().map(|k| k.len()).max().unwrap_or(0);
    if let Some(l) = scope(o) {
        let (name, at) = (l.name(), canonical(cx, l));
        let Some((path, both)) = find(&at) else {
            ui::line(&if o.json { Json::Obj(Obj::new().with("scope", name).with("path", at).with("exists", false).with("config", Obj::new())).pretty() } else { dim(&format!("No {name} config file found at {at}")) });
            return Ok(());
        };
        if let Some(w) = both.filter(|_| !o.json) { ui::warn(&w) }
        let (values, bad) = config::read_file(cx, &path, l)?;
        if o.json { ui::line(&Json::Obj(Obj::new().with("scope", name).with("path", path).with("exists", true).with("config", values)).pretty()); return Ok(()) }
        for w in &bad { ui::warn(w) }
        ui::line(&format!("{} {}", bold(&format!("{name} config")), dim(&format!("({path})"))));
        let set: Vec<_> = keys.iter().filter_map(|k| Some((k, Config::raw(&values, k)?))).collect();
        for (k, v) in &set { ui::line(&format!("  {k:wide$}  {}", shown(v))) }
        if set.is_empty() { ui::line(&format!("  {}", dim("(empty)"))) }
        return Ok(());
    }
    let c = Config::load(cx, false, !o.json)?;
    if o.json {
        let all: Obj = keys.iter().map(|k| (k.to_string(), Json::Obj(Obj::new().with("value", c.effective(k)).with("source", c.origin(k))))).collect();
        ui::line(&Json::Obj(Obj::new().with("sources", &c.sources).with("config", &c.values).with("effective", all)).pretty());
        return Ok(());
    }
    let from: Vec<String> = ["file", "local", "global"].iter().filter_map(|k| Some(format!("{k}: {}", c.sources.str(k)?))).collect();
    ui::line(&bold("Effective config"));
    if from.is_empty() { ui::line(&format!("  {}", dim("(defaults)"))) }
    for f in &from { ui::line(&format!("  {}", dim(f))) }
    ui::line("");
    let rows: Vec<(&str, &str, String, usize)> = keys.iter().map(|k| { let v = shown(&c.effective(k)); let n = strip_escapes(&v).encode_utf16().count(); (*k, c.origin(k), v, n) }).collect();
    let values = rows.iter().map(|r| r.3).max().unwrap_or(0).min(32);
    for (k, origin, value, len) in rows {
        let badge = match origin { "local" | "file" => format!("{}{origin}{}", sgr("36"), sgr("0")), "global" => pc::green(origin), "env" => format!("{}env{}", sgr("33"), sgr("0")), _ => dim("default") };
        let (key, value) = (format!("{k:wide$}"), if origin == "default" { dim(&strip_escapes(&value)) } else { value });
        ui::line(&format!("  {}  {value}{}{badge}", if origin == "default" { dim(&key) } else { bold(&key) }, " ".repeat((values + 2).saturating_sub(len).max(2))));
    }
    Ok(())
}

fn get(cx: &Cx, key: Option<&String>, o: &Options) -> R<()> {
    let key = key.filter(|k| !k.is_empty()).ok_or_else(|| needs("config get", "a key name"))?;
    known(key)?;
    one_scope(o)?;
    if let Some(l) = scope(o) {
        let value = match find(&canonical(cx, l)) { Some((p, _)) => Config::raw(&config::read_file(cx, &p, l)?.0, key), None => None };
        if o.json { ui::line(&Json::Obj(Obj::new().with("key", key).with("value", value.clone().unwrap_or(Json::Null)).with("source", value.map(|_| l.name()))).stringify("")) }
        else { match value { Some(Json::Arr(l)) => ui::line(&l.iter().map(text).collect::<Vec<_>>().join("\n")), Some(v) => ui::line(&text(&v)), None => ui::fail() } }
        return Ok(());
    }
    let c = Config::load(cx, false, !o.json)?;
    let value = c.effective(key);
    if o.json { ui::line(&Json::Obj(Obj::new().with("key", key).with("value", value).with("source", c.origin(key))).stringify("")) }
    else { match value { Json::Arr(l) => for v in &l { ui::line(&text(v)) }, v @ Json::Obj(_) => ui::line(&strip_escapes(&v.pretty())), v => ui::line(&text(&v)) } }
    Ok(())
}

fn path(cx: &Cx, o: &Options) -> R<()> {
    one_scope(o)?;
    let about = |l: Layer| { let p = target(cx, l); let there = exists(&p); (p, there) };
    let json = |(p, there): (String, bool)| Json::Obj(Obj::new().with("path", p).with("exists", there));
    if let Some(l) = scope(o) { let a = about(l); ui::line(&if o.json { json(a).stringify("") } else { a.0 }); return Ok(()) }
    if o.json { ui::line(&Json::Obj(Obj::new().with("local", json(about(Layer::Local))).with("global", json(about(Layer::Global)))).pretty()); return Ok(()) }
    for (name, l) in [("local: ", Layer::Local), ("global:", Layer::Global)] { let (p, there) = about(l); ui::line(&format!("{name} {p} {}", if there { pc::green("(exists)") } else { dim("(not created)") })) }
    Ok(())
}

fn validate(cx: &Cx, o: &Options) -> R<()> {
    one_scope(o)?;
    let (mut issues, mut checked) = (Vec::<Json>::new(), Vec::<String>::new());
    let mut said: Vec<String> = Vec::new();
    for l in scope(o).map_or_else(|| vec![Layer::Local, Layer::Global], |l| vec![l]) {
        let Some((p, both)) = find(&canonical(cx, l)) else { continue };
        checked.push(p.clone());
        let bad = match config::read_file(cx, &p, l) { Ok((_, bad)) => bad, Err(e) if e.code.starts_with("SKILLS_") => vec![e], Err(e) => return Err(e) };
        for e in both.into_iter().chain(bad) {
            issues.push(Json::Obj(Obj::new().with("scope", l.name()).with("path", &p).with("code", e.code).with("message", &e.msg)));
            said.push(format!("{}{}{}: {}", sgr("33"), e.code, sgr("0"), e.msg));
        }
    }
    let ok = issues.is_empty();
    if o.json { ui::line(&Json::Obj(Obj::new().with("valid", ok).with("checked", checked).with("issues", issues)).pretty()) }
    else if checked.is_empty() { ui::line(&dim("No config files found to validate.")) }
    else if ok { ui::line(&format!("{} ({})", pc::green("Valid"), checked.join(", "))) }
    else { for s in &said { ui::err_line(s) } }
    if !ok { ui::fail() }
    Ok(())
}

fn edit(cx: &Cx, o: &Options) -> R<()> {
    one_scope(o)?;
    let l = scope(o).unwrap_or(Layer::Local);
    let p = target(cx, l);
    if !exists(&p) { start(&p, l, false)? }
    let editor = cx.var("VISUAL").or_else(|| cx.var("EDITOR")).unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "vi" }.into());
    let words: Vec<&str> = re!(r"\s+").split(&editor).collect();
    let done = std::process::Command::new(words[0]).args(&words[1..]).arg(&p).status().map_err(|e| Error::from(format!("spawnSync {} {}", words[0], crate::fs::named(&e).0)))?;
    match done.code() { Some(c) if c != 0 => { ui::exit_with(c); Ok(()) } _ => validate(cx, &Options { local: l == Layer::Local, global: l == Layer::Global, json: false, force: false }) }
}

pub fn run(cx: &Cx, args: &[String]) -> R<()> {
    let p = args::parse(args, &[flag_s("local", 'l'), flag_s("global", 'g'), flag("json"), flag("force"), flag_s("help", 'h')], false).check()?;
    let o = Options { local: p.has("local"), global: p.has("global"), json: p.has("json"), force: p.has("force") };
    let (cmd, rest) = p.words.split_first().map_or(("list", &[][..]), |(c, r)| (c.as_str(), r));
    let layer = scope(&o).unwrap_or(Layer::Local);
    match cmd {
        "list" | "ls" => list(cx, &o),
        "get" => get(cx, rest.first(), &o),
        "set" => {
            let Some((key, given)) = rest.split_first().filter(|(k, _)| !k.is_empty()) else { return Err(needs("config set", "<key> <value>")) };
            one_scope(&o)?;
            let p = target(cx, layer);
            let v = set(&p, key, given, layer)?;
            ui::line(&format!("{} {} = {} {}", pc::green("Set"), bold(key), shown(&v), dim(&format!("({p})"))));
            Ok(())
        }
        "unset" | "rm" | "delete" => {
            let key = rest.first().filter(|k| !k.is_empty()).ok_or_else(|| needs("config unset", "a key name"))?;
            one_scope(&o)?;
            let p = target(cx, layer);
            ui::line(&if unset(&p, key, layer)? { format!("{} {} {}", pc::green("Unset"), bold(key), dim(&format!("({p})"))) } else { dim(&format!("{key} is not set in {p}")) });
            Ok(())
        }
        "edit" => edit(cx, &o),
        "path" => path(cx, &o),
        "init" => {
            one_scope(&o)?;
            let p = target(cx, layer);
            start(&p, layer, o.force)?;
            ui::line(&format!("{} {} config at {}{p}{}", pc::green("Created"), layer.name(), sgr("36"), sgr("0")));
            Ok(())
        }
        "validate" | "check" => validate(cx, &o),
        _ => Err(wrong(&format!("config {cmd}"), format!("one of: list, get, set, unset, edit, path, init, validate (or a valid key with get/set: {})", KEYS.join(", ")))),
    }
}
