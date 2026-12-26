//! The agents skills@1.12.2 knows (`AGENT_SPECS` in its discovery chunk), in
//! its order: where each keeps skills in a project and for the user, and how
//! it is detected. Order matters: targets and their folders follow it.

use crate::fs::exists;
use std::sync::LazyLock;

use crate::join;
use crate::cx::Cx;
use crate::path::resolve;
use crate::fs::R;

impl Cx {
    /// `envHome`: the variable, trimmed, when set; else `~/<fallback>`.
    fn env_home(&self, var: &str, fallback: &str) -> String { self.var(var).unwrap_or_else(|| join!(self.home, fallback)) }
    fn reasonix_home(&self) -> String {
        if let Some(v) = self.var("REASONIX_HOME") { return v }
        if cfg!(windows) { join!(self.var("APPDATA").unwrap_or_else(|| join!(self.home, "AppData", "Roaming")), "reasonix") } else { join!(self.home, ".reasonix") }
    }
    /// `expandHomePrefix`: `~` at the start as the home folder.
    fn from_home(v: &str, home: &str) -> String {
        if v == "~" { return home.into() }
        match v.strip_prefix("~/").or_else(|| v.strip_prefix("~\\")) { Some(rest) => join!(home, rest.replace('\\', "/")), None => v.into() }
    }
    fn qwen_home(&self) -> String { self.env.some("QWEN_HOME").map_or_else(|| join!(self.home, ".qwen"), |v| resolve(&[&Self::from_home(v, &self.home)])) }
    /// `getHermesHome`: the variables in HERMES_HOME filled in, those that are set.
    fn hermes_home(&self) -> String {
        if let Some(v) = self.var("HERMES_HOME") {
            let fill = |c: &regex::Captures| self.env.get(c.get(1).or(c.get(2)).map_or("", |m| m.as_str())).unwrap_or(&c[0]).to_string();
            let mut v = crate::re!(r"\$(?:\{([^}]+)\}|([A-Za-z0-9_]+))").replace_all(&v, fill).into_owned();
            if cfg!(windows) { v = crate::re!(r"%([^%]+)%()").replace_all(&v, fill).into_owned() }
            return Self::from_home(&v, &self.home);
        }
        let suffix = self.env.get("HERMES_DATA_DIR_SUFFIX").unwrap_or("");
        if cfg!(windows) { join!(self.var("LOCALAPPDATA").unwrap_or_else(|| join!(self.home, "AppData", "Local")), format!("hermes{suffix}")) } else { join!(self.home, format!(".hermes{suffix}")) }
    }
    /// The folder of `getOpenClawGlobalSkillsDir`.
    fn openclaw_home(&self) -> String {
        let home = self.var("OPENCLAW_HOME").filter(|v| v != "undefined" && v != "null").map_or_else(|| self.home.clone(), |v| resolve(&[&Self::from_home(&v, &self.home)]));
        if let Some(v) = self.var("OPENCLAW_STATE_DIR") { return resolve(&[&Self::from_home(&v, &home)]) }
        join!(home, [".openclaw", ".clawdbot", ".moltbot"].into_iter().find(|d| exists(&join!(home, d))).unwrap_or(".openclaw"))
    }
    fn at_home(&self, rel: &str) -> bool { exists(&join!(self.home, rel)) }
    fn at_cwd(&self, rel: &str) -> bool { exists(&join!(self.cwd, rel)) }
}

pub enum Global {
    /// Under HOME.
    Home(&'static str),
    /// Under XDG_CONFIG_HOME (else ~/.config).
    Config(&'static str),
    /// `$VAR` (else `~/.<dir>`), then `skills`.
    EnvHome(&'static str, &'static str),
    /// The folder an agent's own variables say, then `skills`.
    Own(fn(&Cx) -> String),
    /// No global folder.
    None,
}

pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    pub project: &'static str,
    pub global: Global,
    detect: fn(&Cx) -> bool,
    /// `showInUniversalList` (default true).
    universal_list: bool,
    /// `showInUniversalPrompt` (default true).
    universal_prompt: bool,
    /// Where it kept skills before (`legacySkillsDirs`, `legacyGlobalSkillsDirs`): still looked in, and moved by `migrate`.
    legacy: &'static [&'static str],
    legacy_global: Vec<Global>,
    /// The program `use --agent` starts.
    pub use_command: Option<&'static str>,
    /// `globalReadsCanonical` (default true).
    reads_canonical: bool,
    /// `createProjectSkillsDirByDefault`.
    pub create_project_dir: bool,
    /// Eve: it keeps its own real copy, has subagents, takes a project for itself, and reads less frontmatter
    /// (`ownsCanonicalDir`, `subagents`, `projectExclusive`, `transformSkillMd`).
    pub eve: bool,
    /// `detectProject`, when it has one.
    pub detect_project: Option<fn(&str) -> bool>,
}

impl PartialEq for Agent { fn eq(&self, o: &Self) -> bool { self.id == o.id } }
impl std::fmt::Debug for Agent { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.id) } }
impl Agent {
    /// `getVisibleUniversalAgents` membership.
    pub fn in_universal_prompt(&self) -> bool { self.in_universal_list() && self.universal_prompt }
    /// `supportsGlobalInstall`.
    pub fn has_global(&self) -> bool { !matches!(self.global, Global::None) }
    /// `transformSkillMd`: a SKILL.md as this agent wants it.
    pub fn skill_md(&self, text: &str) -> R<String> { if self.eve { eve_frontmatter(text) } else { Ok(text.into()) } }
    pub fn detected(&self, cx: &Cx) -> bool { (self.detect)(cx) }
    pub fn universal(&self) -> bool { self.project == ".agents/skills" }
    /// `getUniversalAgents` membership, then `readsCanonicalGlobally`.
    pub fn in_universal_list(&self) -> bool { self.universal() && self.universal_list }
    pub fn reads_canonical_globally(&self) -> bool { self.reads_canonical && self.has_global() && (self.universal() || matches!(self.global, Global::Home(SHARED))) }
    pub fn global_dir(&self, cx: &Cx) -> Option<String> { self.global.at(cx) }
}
impl Global {
    fn at(&self, cx: &Cx) -> Option<String> {
        Some(match self {
            Global::Home(rel) => join!(cx.home, rel),
            Global::Config(rel) => join!(cx.config_home, rel),
            Global::EnvHome(var, dir) => join!(cx.env_home(var, dir), "skills"),
            Global::Own(dir) => join!(dir(cx), "skills"),
            Global::None => return None,
        })
    }
}

/// The folder agents share, in a project and at home.
const SHARED: &str = ".agents/skills";
fn agent(id: &'static str, name: &'static str, project: &'static str, global: Global, detect: fn(&Cx) -> bool) -> Agent {
    Agent { id, name, project, global, detect, legacy: &[], legacy_global: vec![], universal_list: true, universal_prompt: true, use_command: None, reads_canonical: true, create_project_dir: false, eve: false, detect_project: None }
}

/// One that reads the shared folders, and is listed among those that do.
fn shared(id: &'static str, name: &'static str, legacy: &'static [&'static str], legacy_global: Vec<Global>, detect: fn(&Cx) -> bool) -> Agent { Agent { legacy, legacy_global, ..agent(id, name, SHARED, Global::Home(SHARED), detect) } }
/// One that does too, and isn't listed.
fn moved(id: &'static str, name: &'static str, legacy: &'static [&'static str], legacy_global: Vec<Global>, detect: fn(&Cx) -> bool) -> Agent { Agent { universal_prompt: false, ..shared(id, name, legacy, legacy_global, detect) } }

/// A detection that is one path under HOME, as the tool's string `detect`.
macro_rules! home { ($rel:literal) => { |c: &Cx| c.at_home($rel) } }

fn astrbot_project(cwd: &str) -> bool { exists(&join!(cwd, "astrbot")) || exists(&join!(cwd, "data", "plugins")) }
fn eve_project(cwd: &str) -> bool {
    let dep = || crate::disk::read_to_string(join!(cwd, "package.json")).ok().and_then(|t| crate::json::parse(&t)).is_some_and(|j| {
        let has = |k: &str| j.get(k).and_then(|d| d.get("eve")).is_some_and(crate::json::Json::truthy);
        has("dependencies") || has("devDependencies")
    });
    exists(&join!(cwd, "agent")) && dep()
}
fn zed(c: &Cx) -> bool {
    let var = |k: &str| c.var(k);
    exists(&join!(c.config_home, "zed")) || var("APPDATA").is_some_and(|d| exists(&join!(d, "Zed"))) || var("FLATPAK_XDG_CONFIG_HOME").is_some_and(|d| exists(&join!(d, "zed")))
}

/// Every agent, in the table's order.
pub fn all() -> &'static [Agent] { static ALL: LazyLock<Vec<Agent>> = LazyLock::new(table); &ALL }
fn table() -> Vec<Agent> {
    use Global::*;
    vec![
        agent("aider-desk", "AiderDesk", ".aider-desk/skills", Home(".aider-desk/skills"), home!(".aider-desk")),
        shared("amp", "Amp", &[], vec![Config("agents/skills")], |c| exists(&join!(c.config_home, "amp"))),
        Agent { universal_prompt: false, reads_canonical: false, ..agent("antigravity", "Antigravity", SHARED, Home(".gemini/config/skills"), |c| [".gemini/antigravity", ".gemini/antigravity-ide", ".gemini/config/skills", ".gemini/config/config.json"].iter().any(|p| c.at_home(p))) },
        moved("antigravity-cli", "Antigravity CLI", &[], vec![Home(".gemini/config/skills")], home!(".gemini/antigravity-cli")),
        Agent { detect_project: Some(astrbot_project), ..agent("astrbot", "AstrBot", "data/skills", Home(".astrbot/data/skills"), |c| c.at_home(".astrbot") || c.var("ASTRBOT_ROOT").is_some() || astrbot_project(&c.cwd)) },
        moved("autohand-code", "Autohand Code CLI", &[".autohand/skills"], vec![EnvHome("AUTOHAND_HOME", ".autohand")], |c| exists(&c.env_home("AUTOHAND_HOME", ".autohand"))),
        moved("augment", "Augment", &[".augment/skills"], vec![Home(".augment/skills")], home!(".augment")),
        agent("bob", "IBM Bob", ".bob/skills", Home(".bob/skills"), home!(".bob")),
        Agent { use_command: Some("claude"), create_project_dir: true, ..agent("claude-code", "Claude Code", ".claude/skills", EnvHome("CLAUDE_CONFIG_DIR", ".claude"), |c| exists(&c.env_home("CLAUDE_CONFIG_DIR", ".claude"))) },
        Agent { universal_prompt: false, reads_canonical: false, ..agent("openclaw", "OpenClaw", SHARED, Own(Cx::openclaw_home), |c| exists(&c.openclaw_home())) },
        shared("cline", "Cline", &[".cline/skills"], vec![Home(".cline/skills")], home!(".cline")),
        agent("codearts-agent", "CodeArts Agent", ".codeartsdoer/skills", Home(".codeartsdoer/skills"), home!(".codeartsdoer")),
        agent("codebuddy", "CodeBuddy", ".codebuddy/skills", Home(".codebuddy/skills"), |c| c.at_cwd(".codebuddy") || c.at_home(".codebuddy")),
        agent("codemaker", "Codemaker", ".codemaker/skills", Home(".codemaker/skills"), home!(".codemaker")),
        moved("codestudio", "Code Studio", &[".codestudio/skills"], vec![Home(".codestudio/skills")], home!(".codestudio")),
        Agent { use_command: Some("codex"), ..shared("codex", "Codex", &[".codex/skills"], vec![EnvHome("CODEX_HOME", ".codex")], |c| exists(&c.env_home("CODEX_HOME", ".codex")) || exists("/etc/codex")) },
        moved("command-code", "Command Code", &[".commandcode/skills"], vec![Home(".commandcode/skills")], home!(".commandcode")),
        agent("continue", "Continue", ".continue/skills", Home(".continue/skills"), |c| c.at_cwd(".continue") || c.at_home(".continue")),
        Agent { universal_prompt: false, reads_canonical: false, legacy: &[".cortex/skills"], ..agent("cortex", "Cortex Code", SHARED, Home(".snowflake/cortex/skills"), home!(".snowflake/cortex")) },
        moved("crush", "Crush", &[".crush/skills"], vec![Home(".config/crush/skills")], home!(".config/crush")),
        shared("cursor", "Cursor", &[], vec![Home(".cursor/skills")], home!(".cursor")),
        moved("deepagents", "Deep Agents", &[], vec![Home(".deepagents/agent/skills")], home!(".deepagents")),
        moved("devin", "Devin for Terminal", &[".devin/skills"], vec![Config("devin/skills")], |c| exists(&join!(c.config_home, "devin"))),
        moved("dexto", "Dexto", &[], vec![], home!(".dexto")),
        shared("droid", "Droid", &[".factory/skills"], vec![Home(".factory/skills")], home!(".factory")),
        Agent { eve: true, detect_project: Some(eve_project), ..agent("eve", "Eve", "agent/skills", None, |c| eve_project(&c.cwd)) },
        moved("firebender", "Firebender", &[], vec![Home(".firebender/skills")], home!(".firebender")),
        Agent { legacy_global: vec![Home(".forge/skills")], ..agent("forgecode", "ForgeCode", ".forge/skills", Home(SHARED), home!(".forge")) },
        shared("fx", "fx", &[], vec![], home!(".fx")),
        shared("gemini-cli", "Gemini CLI", &[], vec![Home(".gemini/skills")], home!(".gemini")),
        shared("github-copilot", "GitHub Copilot", &[".github/skills"], vec![Home(".copilot/skills")], home!(".copilot")),
        shared("goose", "Goose", &[".goose/skills"], vec![Config("goose/skills")], |c| exists(&join!(c.config_home, "goose"))),
        moved("grok", "Grok Build", &[".grok/skills"], vec![EnvHome("GROK_HOME", ".grok")], |c| exists(&c.env_home("GROK_HOME", ".grok"))),
        Agent { universal_prompt: false, reads_canonical: false, legacy: &[".hermes/skills"], ..agent("hermes-agent", "Hermes Agent", SHARED, Own(Cx::hermes_home), |c| exists(&c.hermes_home())) },
        agent("inference-sh", "inference.sh", ".inferencesh/skills", Home(".inferencesh/skills"), home!(".inferencesh")),
        Agent { legacy_global: vec![Home(".jazz/skills")], ..agent("jazz", "Jazz", ".jazz/skills", Home(SHARED), |c| c.at_home(".jazz") || c.at_cwd(".jazz")) },
        moved("junie", "Junie", &[".junie/skills"], vec![Home(".junie/skills")], home!(".junie")),
        shared("kilo", "Kilo Code", &[".kilo/skills", ".kilocode/skills"], vec![Home(".kilo/skills"), Home(".kilocode/skills")], |c| c.at_home(".kilo") || c.at_home(".kilocode")),
        moved("kimchi", "Kimchi", &[".kimchi/skills"], vec![Home(".config/kimchi/harness/skills")], home!(".config/kimchi")),
        shared("kimi-code-cli", "Kimi Code CLI", &[], vec![], |c| c.at_home(".kimi-code") || c.at_home(".kimi")),
        moved("kiro-cli", "Kiro CLI", &[".kiro/skills"], vec![Home(".kiro/skills")], home!(".kiro")),
        agent("kode", "Kode", ".kode/skills", Home(".kode/skills"), home!(".kode")),
        agent("lingma", "Lingma", ".lingma/skills", Home(".lingma/skills"), home!(".lingma")),
        moved("loaf", "Loaf", &[], vec![], home!(".loaf")),
        moved("mcpjam", "MCPJam", &[".mcpjam/skills"], vec![Home(".mcpjam/skills")], home!(".mcpjam")),
        moved("minimax-code", "MiniMax Code", &[".minimax/skills"], vec![Home(".minimax/skills")], |c| c.at_home(".minimax") || exists("/Applications/MiniMax Code.app")),
        moved("mistral-vibe", "Mistral Vibe", &[".vibe/skills"], vec![EnvHome("VIBE_HOME", ".vibe")], |c| exists(&c.env_home("VIBE_HOME", ".vibe"))),
        agent("moxby", "Moxby", ".moxby/skills", Home(".moxby/skills"), home!(".moxby")),
        moved("mux", "Mux", &[".mux/skills"], vec![Home(".mux/skills")], home!(".mux")),
        shared("opencode", "OpenCode", &[".opencode/skills"], vec![Config("opencode/skills")], |c| exists(&join!(c.config_home, "opencode"))),
        moved("openhands", "OpenHands", &[".openhands/skills"], vec![Home(".openhands/skills")], home!(".openhands")),
        Agent { universal_prompt: false, reads_canonical: false, legacy: &[".ona/skills"], ..agent("ona", "Ona", SHARED, Home(".ona/skills"), home!(".ona")) },
        shared("pi", "Pi", &[".pi/skills"], vec![Home(".pi/agent/skills")], home!(".pi/agent")),
        moved("posit-assistant", "Posit Assistant", &[".posit/assistant/skills"], vec![Home(".posit/assistant/skills")], |c| c.at_home(".posit/assistant") || c.at_home(".positai")),
        moved("qoder", "Qoder", &[".qoder/skills"], vec![Home(".qoder/skills")], home!(".qoder")),
        moved("qoder-cn", "Qoder CN", &[".qoder/skills"], vec![Home(".qoder-cn/skills")], home!(".qoder-cn")),
        moved("qwen-code", "Qwen Code", &[".qwen/skills"], vec![Own(Cx::qwen_home)], |c| exists(&c.qwen_home())),
        Agent { universal_prompt: false, universal_list: false, legacy_global: vec![Config("agents/skills")], ..agent("replit", "Replit", SHARED, None, |c| c.at_cwd(".replit")) },
        moved("reasonix", "Reasonix", &[".reasonix/skills"], vec![Own(Cx::reasonix_home)], |c| exists(&c.reasonix_home())),
        moved("rovodev", "Rovo Dev", &[".rovodev/skills"], vec![Home(".rovodev/skills")], |c| c.at_home(".rovo") || c.at_home(".rovodev")),
        moved("roo", "Roo Code", &[".roo/skills"], vec![Home(".roo/skills")], home!(".roo")),
        Agent { use_command: Some("sarvam-code"), ..moved("sarvam-code", "Sarvam Code", &[], vec![], |c| exists(&c.env_home("SARVAM_HOME", ".sarvam"))) },
        moved("tabnine-cli", "Tabnine CLI", &[".tabnine/agent/skills"], vec![Home(".tabnine/agent/skills")], home!(".tabnine")),
        agent("terramind", "Terramind", ".terramind/skills", Home(".terramind/skills"), home!(".terramind")),
        agent("tinycloud", "Tinycloud", ".tinycloud/skills", Home(".tinycloud/skills"), home!(".tinycloud")),
        agent("trae", "Trae", ".trae/skills", Home(".trae/skills"), home!(".trae")),
        agent("trae-cn", "Trae CN", ".trae/skills", Home(".trae-cn/skills"), home!(".trae-cn")),
        shared("warp", "Warp", &[], vec![], home!(".warp")),
        moved("windsurf", "Windsurf", &[".windsurf/skills"], vec![Home(".codeium/windsurf/skills")], home!(".codeium/windsurf")),
        shared("zed", "Zed", &[], vec![], zed),
        moved("zcode", "ZCode", &[".zcode/skills"], vec![Home(".zcode/skills")], |c| c.at_home(".zcode") || exists("/Applications/ZCode.app")),
        shared("zencoder", "Zencoder", &[".zencoder/skills"], vec![Home(".zencoder/skills")], home!(".zencoder")),
        moved("zenflow", "Zenflow", &[".zencoder/skills"], vec![Home(".zencoder/skills")], home!(".zencoder")),
        agent("neovate", "Neovate", ".neovate/skills", Home(".neovate/skills"), home!(".neovate")),
        moved("pochi", "Pochi", &[".pochi/skills"], vec![Home(".pochi/skills")], home!(".pochi")),
        Agent { universal_prompt: false, ..agent("promptscript", "PromptScript", SHARED, None, |c| c.at_cwd(".promptscript") || c.at_cwd("promptscript.yaml")) },
        agent("adal", "AdaL", ".adal/skills", Home(".adal/skills"), home!(".adal")),
        Agent { universal_list: false, ..agent("universal", "Universal", SHARED, Config("agents/skills"), |_| false) },
    ]
}

/// `closestAgents`: the known names a wrong one is close to.
pub fn closest(name: &str, valid: &[String]) -> Vec<String> {
    let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect::<String>();
    let want = key(name);
    if want.len() <= 2 { return vec![] }
    let distance = |a: &str, b: &str| {
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.bytes().enumerate() {
            let mut row = vec![i + 1];
            for (j, y) in b.bytes().enumerate() { row.push((prev[j + 1] + 1).min(row[j] + 1).min(prev[j] + usize::from(x != y))) }
            prev = row;
        }
        prev[b.len()]
    };
    let mut l: Vec<String> = valid.iter().filter(|v| { let k = key(v); k.contains(&want) || (k.len() > 2 && want.contains(&k)) }).cloned().collect();
    if l.is_empty() && want.len() > 3 { l = valid.iter().filter(|v| distance(&key(v), &want) <= 2).cloned().collect() }
    if l.len() <= 3 { l } else { vec![] }
}
pub fn ids() -> Vec<String> { all().iter().map(|a| a.id.to_string()).collect() }
/// What to do about names that aren't agents.
pub fn meant(wrong: &[String]) -> String {
    let valid = ids();
    let mut l: Vec<String> = wrong.iter().flat_map(|n| closest(n, &valid)).collect();
    crate::js::unique(&mut l);
    format!("{}Valid agents: {}", if l.is_empty() { String::new() } else { format!("Did you mean {}?\n", l.join(", ")) }, valid.join(", "))
}
/// `SKILLS_INVALID_AGENTS`, when some of the names aren't agents.
pub fn check(names: &[String]) -> R<()> {
    let wrong: Vec<String> = names.iter().filter(|n| find(n).is_none()).cloned().collect();
    if wrong.is_empty() { Ok(()) } else { Err(crate::coded!(SKILLS_INVALID_AGENTS, "Invalid agents: {}", wrong.join(", ")).fix(meant(&wrong))) }
}

pub fn find(id: &str) -> Option<&'static Agent> { all().iter().find(|a| a.id == id) }
/// `detectInstalledAgents`.
pub fn detected(cx: &Cx) -> Vec<&'static Agent> { all().iter().filter(|a| a.detected(cx)).collect() }

/// `discoverEveSubagents`.
pub fn eve_subagents(cwd: &str) -> Vec<String> {
    let mut l: Vec<String> = crate::discover::entries(&join!(cwd, "agent", "subagents")).unwrap_or_default().into_iter().filter(|e| e.is_dir).map(|e| e.name).collect();
    l.sort_by(|a, b| crate::js::order(a, b));
    l
}
pub fn eve_subagent_dir(name: &str, cwd: &str) -> String { join!(cwd, "agent/subagents", crate::place::folder_name(name), "skills") }

/// `stripIgnoredEveFrontmatter`.
fn eve_frontmatter(raw: &str) -> R<String> {
    use crate::json::{Json, Obj};
    let data = crate::yaml::parse(raw).map_err(crate::fs::Error::from)?;
    let mut keep = Obj::new();
    for (k, v) in ["name", "description", "license", "compatibility", "version", "metadata"].iter().filter_map(|k| Some((*k, data.get(k)?))) {
        if match k { "compatibility" => true, "version" => matches!(v, Json::Str(_) | Json::Num(_)), "metadata" => matches!(v, Json::Obj(_)), _ => matches!(v, Json::Str(_)) } { keep.set(k, v) }
    }
    let content = crate::yaml::content(raw);
    let content = content.strip_prefix("\r\n").or_else(|| content.strip_prefix('\n')).unwrap_or(content);
    if keep.is_empty() { return Ok(content.into()) }
    Ok(format!("---\n{}\n---\n{content}", crate::js::trim_end(&crate::yaml_write::stringify(&Json::Obj(keep)))))
}

/// `AGENT_PROJECT_SKILL_DIRS`: every project folder, now and before, once, without `skills`, sorted.
pub fn project_dirs() -> Vec<&'static str> {
    let mut dirs: Vec<&'static str> = all().iter().flat_map(|a| std::iter::once(a.project).chain(a.legacy.iter().copied())).filter(|d| *d != "skills").collect();
    dirs.sort_by(|a, b| crate::js::order(a, b));
    dirs.dedup();
    dirs
}
/// `getMigratableLegacySkillsDirs`: the folders agents kept skills in before and no agent does now.
pub fn legacy_dirs(cx: &Cx, global: bool) -> Vec<String> {
    let mut now = vec![resolve(&[if global { &cx.home } else { &cx.cwd }, SHARED])];
    let mut then: Vec<String> = Vec::new();
    for a in all() {
        if global {
            if !a.reads_canonical_globally() { now.extend(a.global_dir(cx).map(|d| resolve(&[&d]))) }
            then.extend(a.legacy_global.iter().filter_map(|g| g.at(cx)).map(|d| resolve(&[&d])));
        } else {
            now.push(resolve(&[&cx.cwd, a.project]));
            then.extend(a.legacy.iter().map(|d| resolve(&[&cx.cwd, d])));
        }
    }
    then.retain(|d| !now.contains(d));
    then.sort_by(|a, b| crate::js::order(a, b));
    then.dedup();
    then
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_the_tools_78_agents_in_its_order() {
        let ids: Vec<&str> = all().iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), 78);
        assert_eq!(&ids[..12], ["aider-desk", "amp", "antigravity", "antigravity-cli", "astrbot", "autohand-code", "augment", "bob", "claude-code", "openclaw", "cline", "codearts-agent"]);
        assert_eq!(ids.last(), Some(&"universal"));
    }
    #[test]
    fn universal_readers_are_the_ones_the_tool_adds() {
        let list: Vec<&str> = all().iter().filter(|a| a.in_universal_list() && a.reads_canonical_globally()).map(|a| a.id).collect();
        assert_eq!(list, ["amp", "antigravity-cli", "autohand-code", "augment", "cline", "codestudio", "codex", "command-code", "crush", "cursor", "deepagents", "devin", "dexto", "droid", "firebender", "fx", "gemini-cli", "github-copilot", "goose", "grok", "junie", "kilo", "kimchi", "kimi-code-cli", "kiro-cli", "loaf", "mcpjam", "minimax-code", "mistral-vibe", "mux", "opencode", "openhands", "pi", "posit-assistant", "qoder", "qoder-cn", "qwen-code", "reasonix", "rovodev", "roo", "sarvam-code", "tabnine-cli", "warp", "windsurf", "zed", "zcode", "zencoder", "zenflow", "pochi"]);
    }
}
