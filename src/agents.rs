//! The agents skills@1.11.0 knows (`AGENT_SPECS` in its discovery chunk), in
//! its order: where each keeps skills in a project and for the user, and how
//! it is detected. Order matters: targets and their folders follow it.

use crate::fs::exists;
use std::sync::LazyLock;

use crate::join;
use crate::cx::Cx;
use crate::fs::R;

impl Cx {
    /// `envHome`: the variable, trimmed, when set; else `~/<fallback>`.
    fn env_home(&self, var: &str, fallback: &str) -> String { self.var(var).unwrap_or_else(|| join!(self.home, fallback)) }
    fn reasonix_home(&self) -> String {
        if let Some(v) = self.var("REASONIX_HOME") { return v }
        if cfg!(windows) { join!(self.var("APPDATA").unwrap_or_else(|| join!(self.home, "AppData", "Roaming")), "reasonix") } else { join!(self.home, ".reasonix") }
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
    Reasonix,
    OpenClaw,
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
    pub fn reads_canonical_globally(&self) -> bool { self.universal() && self.reads_canonical }
    pub fn global_dir(&self, cx: &Cx) -> Option<String> {
        Some(match self.global {
            Global::Home(rel) => join!(cx.home, rel),
            Global::Config(rel) => join!(cx.config_home, rel),
            Global::EnvHome(var, dir) => join!(cx.env_home(var, dir), "skills"),
            Global::Reasonix => join!(cx.reasonix_home(), "skills"),
            Global::OpenClaw => {
                let pick = [".openclaw", ".clawdbot", ".moltbot"].into_iter().find(|d| cx.at_home(d)).unwrap_or(".openclaw");
                join!(cx.home, pick, "skills")
            }
            Global::None => return None,
        })
    }
}

const fn agent(id: &'static str, name: &'static str, project: &'static str, global: Global, detect: fn(&Cx) -> bool) -> Agent {
    Agent { id, name, project, global, detect, universal_list: true, universal_prompt: true, use_command: None, reads_canonical: true, create_project_dir: false, eve: false, detect_project: None }
}

/// A detection that is one path under HOME, as the tool's string `detect`.
macro_rules! home { ($rel:literal) => { |c: &Cx| c.at_home($rel) } }

fn astrbot_project(cwd: &str) -> bool { exists(&join!(cwd, "astrbot")) || exists(&join!(cwd, "data", "plugins")) }
fn eve(c: &Cx) -> bool {
    let dep = || std::fs::read_to_string(join!(c.cwd, "package.json")).ok().and_then(|t| crate::json::parse(&t)).is_some_and(|j| {
        let has = |k: &str| j.get(k).and_then(|d| d.get("eve")).is_some_and(crate::json::Json::truthy);
        has("dependencies") || has("devDependencies")
    });
    c.at_cwd("agent") && dep()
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
        agent("amp", "Amp", ".agents/skills", Config("agents/skills"), |c| exists(&join!(c.config_home, "amp"))),
        Agent { universal_prompt: false, reads_canonical: false, ..agent("antigravity", "Antigravity", ".agents/skills", Home(".gemini/config/skills"), |c| [".gemini/antigravity", ".gemini/antigravity-ide", ".gemini/config/skills", ".gemini/config/config.json"].iter().any(|p| c.at_home(p))) },
        Agent { universal_prompt: false, reads_canonical: false, ..agent("antigravity-cli", "Antigravity CLI", ".agents/skills", Home(".gemini/config/skills"), home!(".gemini/antigravity-cli")) },
        Agent { detect_project: Some(astrbot_project), ..agent("astrbot", "AstrBot", "data/skills", Home(".astrbot/data/skills"), |c| c.at_home(".astrbot") || c.var("ASTRBOT_ROOT").is_some() || astrbot_project(&c.cwd)) },
        agent("autohand-code", "Autohand Code CLI", ".autohand/skills", EnvHome("AUTOHAND_HOME", ".autohand"), |c| exists(&c.env_home("AUTOHAND_HOME", ".autohand"))),
        agent("augment", "Augment", ".augment/skills", Home(".augment/skills"), home!(".augment")),
        agent("bob", "IBM Bob", ".bob/skills", Home(".bob/skills"), home!(".bob")),
        Agent { use_command: Some("claude"), create_project_dir: true, ..agent("claude-code", "Claude Code", ".claude/skills", EnvHome("CLAUDE_CONFIG_DIR", ".claude"), |c| exists(&c.env_home("CLAUDE_CONFIG_DIR", ".claude"))) },
        agent("openclaw", "OpenClaw", "skills", OpenClaw, |c| c.at_home(".openclaw") || c.at_home(".clawdbot") || c.at_home(".moltbot")),
        agent("cline", "Cline", ".agents/skills", Home(".agents/skills"), home!(".cline")),
        agent("codearts-agent", "CodeArts Agent", ".codeartsdoer/skills", Home(".codeartsdoer/skills"), home!(".codeartsdoer")),
        agent("codebuddy", "CodeBuddy", ".codebuddy/skills", Home(".codebuddy/skills"), |c| c.at_cwd(".codebuddy") || c.at_home(".codebuddy")),
        agent("codemaker", "Codemaker", ".codemaker/skills", Home(".codemaker/skills"), home!(".codemaker")),
        agent("codestudio", "Code Studio", ".codestudio/skills", Home(".codestudio/skills"), home!(".codestudio")),
        Agent { use_command: Some("codex"), ..agent("codex", "Codex", ".agents/skills", Home(".agents/skills"), |c| exists(&c.env_home("CODEX_HOME", ".codex")) || exists("/etc/codex")) },
        agent("command-code", "Command Code", ".commandcode/skills", Home(".commandcode/skills"), home!(".commandcode")),
        agent("continue", "Continue", ".continue/skills", Home(".continue/skills"), |c| c.at_cwd(".continue") || c.at_home(".continue")),
        agent("cortex", "Cortex Code", ".cortex/skills", Home(".snowflake/cortex/skills"), home!(".snowflake/cortex")),
        agent("crush", "Crush", ".crush/skills", Home(".config/crush/skills"), home!(".config/crush")),
        agent("cursor", "Cursor", ".agents/skills", Home(".cursor/skills"), home!(".cursor")),
        Agent { universal_prompt: false, ..agent("deepagents", "Deep Agents", ".agents/skills", Home(".deepagents/agent/skills"), home!(".deepagents")) },
        agent("devin", "Devin for Terminal", ".devin/skills", Config("devin/skills"), |c| exists(&join!(c.config_home, "devin"))),
        Agent { universal_prompt: false, ..agent("dexto", "Dexto", ".agents/skills", Home(".agents/skills"), home!(".dexto")) },
        agent("droid", "Droid", ".agents/skills", Home(".factory/skills"), home!(".factory")),
        Agent { eve: true, ..agent("eve", "Eve", "agent/skills", None, eve) },
        Agent { universal_prompt: false, ..agent("firebender", "Firebender", ".agents/skills", Home(".firebender/skills"), home!(".firebender")) },
        agent("forgecode", "ForgeCode", ".forge/skills", Home(".forge/skills"), home!(".forge")),
        agent("fx", "fx", ".agents/skills", Home(".agents/skills"), home!(".fx")),
        agent("gemini-cli", "Gemini CLI", ".agents/skills", Home(".gemini/skills"), home!(".gemini")),
        agent("github-copilot", "GitHub Copilot", ".agents/skills", Home(".copilot/skills"), home!(".copilot")),
        agent("goose", "Goose", ".agents/skills", Config("goose/skills"), |c| exists(&join!(c.config_home, "goose"))),
        agent("grok", "Grok Build", ".grok/skills", EnvHome("GROK_HOME", ".grok"), |c| exists(&c.env_home("GROK_HOME", ".grok"))),
        agent("hermes-agent", "Hermes Agent", ".hermes/skills", EnvHome("HERMES_HOME", ".hermes"), |c| exists(&c.env_home("HERMES_HOME", ".hermes"))),
        agent("inference-sh", "inference.sh", ".inferencesh/skills", Home(".inferencesh/skills"), home!(".inferencesh")),
        agent("jazz", "Jazz", ".jazz/skills", Home(".jazz/skills"), |c| c.at_home(".jazz") || c.at_cwd(".jazz")),
        agent("junie", "Junie", ".junie/skills", Home(".junie/skills"), home!(".junie")),
        agent("iflow-cli", "iFlow CLI", ".iflow/skills", Home(".iflow/skills"), home!(".iflow")),
        agent("kilo", "Kilo Code", ".agents/skills", Home(".kilo/skills"), |c| c.at_home(".kilo") || c.at_home(".kilocode")),
        agent("kimchi", "Kimchi", ".kimchi/skills", Home(".config/kimchi/harness/skills"), home!(".config/kimchi")),
        agent("kimi-code-cli", "Kimi Code CLI", ".agents/skills", Home(".agents/skills"), |c| c.at_home(".kimi-code") || c.at_home(".kimi")),
        agent("kiro-cli", "Kiro CLI", ".kiro/skills", Home(".kiro/skills"), home!(".kiro")),
        agent("kode", "Kode", ".kode/skills", Home(".kode/skills"), home!(".kode")),
        agent("lingma", "Lingma", ".lingma/skills", Home(".lingma/skills"), home!(".lingma")),
        Agent { universal_prompt: false, ..agent("loaf", "Loaf", ".agents/skills", Home(".agents/skills"), home!(".loaf")) },
        agent("mcpjam", "MCPJam", ".mcpjam/skills", Home(".mcpjam/skills"), home!(".mcpjam")),
        agent("minimax-code", "MiniMax Code", ".minimax/skills", Home(".minimax/skills"), |c| c.at_home(".minimax") || exists("/Applications/MiniMax Code.app")),
        agent("mistral-vibe", "Mistral Vibe", ".vibe/skills", EnvHome("VIBE_HOME", ".vibe"), |c| exists(&c.env_home("VIBE_HOME", ".vibe"))),
        agent("moxby", "Moxby", ".moxby/skills", Home(".moxby/skills"), home!(".moxby")),
        agent("mux", "Mux", ".mux/skills", Home(".mux/skills"), home!(".mux")),
        agent("opencode", "OpenCode", ".agents/skills", Config("opencode/skills"), |c| exists(&join!(c.config_home, "opencode"))),
        agent("openhands", "OpenHands", ".openhands/skills", Home(".openhands/skills"), home!(".openhands")),
        agent("ona", "Ona", ".ona/skills", Home(".ona/skills"), home!(".ona")),
        agent("pi", "Pi", ".agents/skills", Home(".agents/skills"), home!(".pi/agent")),
        agent("posit-assistant", "Posit Assistant", ".posit/assistant/skills", Home(".posit/assistant/skills"), |c| c.at_home(".posit/assistant") || c.at_home(".positai")),
        agent("qoder", "Qoder", ".qoder/skills", Home(".qoder/skills"), home!(".qoder")),
        agent("qoder-cn", "Qoder CN", ".qoder/skills", Home(".qoder-cn/skills"), home!(".qoder-cn")),
        agent("qwen-code", "Qwen Code", ".qwen/skills", Home(".qwen/skills"), home!(".qwen")),
        Agent { universal_list: false, ..agent("replit", "Replit", ".agents/skills", Config("agents/skills"), |c| c.at_cwd(".replit")) },
        agent("reasonix", "Reasonix", ".reasonix/skills", Reasonix, |c| exists(&c.reasonix_home())),
        agent("rovodev", "Rovo Dev", ".rovodev/skills", Home(".rovodev/skills"), home!(".rovodev")),
        agent("roo", "Roo Code", ".roo/skills", Home(".roo/skills"), home!(".roo")),
        Agent { use_command: Some("sarvam-code"), universal_prompt: false, ..agent("sarvam-code", "Sarvam Code", ".agents/skills", Home(".agents/skills"), |c| exists(&c.env_home("SARVAM_HOME", ".sarvam"))) },
        agent("tabnine-cli", "Tabnine CLI", ".tabnine/agent/skills", Home(".tabnine/agent/skills"), home!(".tabnine")),
        agent("terramind", "Terramind", ".terramind/skills", Home(".terramind/skills"), home!(".terramind")),
        agent("tinycloud", "Tinycloud", ".tinycloud/skills", Home(".tinycloud/skills"), home!(".tinycloud")),
        agent("trae", "Trae", ".trae/skills", Home(".trae/skills"), home!(".trae")),
        agent("trae-cn", "Trae CN", ".trae/skills", Home(".trae-cn/skills"), home!(".trae-cn")),
        agent("warp", "Warp", ".agents/skills", Home(".agents/skills"), home!(".warp")),
        agent("windsurf", "Windsurf", ".windsurf/skills", Home(".codeium/windsurf/skills"), home!(".codeium/windsurf")),
        agent("zed", "Zed", ".agents/skills", Home(".agents/skills"), zed),
        agent("zcode", "ZCode", ".zcode/skills", Home(".zcode/skills"), |c| c.at_home(".zcode") || exists("/Applications/ZCode.app")),
        agent("zencoder", "Zencoder", ".agents/skills", Home(".agents/skills"), home!(".zencoder")),
        agent("zenflow", "Zenflow", ".zencoder/skills", Home(".zencoder/skills"), home!(".zencoder")),
        agent("neovate", "Neovate", ".neovate/skills", Home(".neovate/skills"), home!(".neovate")),
        agent("pochi", "Pochi", ".pochi/skills", Home(".pochi/skills"), home!(".pochi")),
        Agent { universal_prompt: false, ..agent("promptscript", "PromptScript", ".agents/skills", None, |c| c.at_cwd(".promptscript") || c.at_cwd("promptscript.yaml")) },
        agent("adal", "AdaL", ".adal/skills", Home(".adal/skills"), home!(".adal")),
        Agent { universal_list: false, ..agent("universal", "Universal", ".agents/skills", Config("agents/skills"), |_| false) },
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

/// `LEGACY_AGENT_PROJECT_SKILL_DIRS`.
const LEGACY_PROJECT_DIRS: [&str; 10] = [".cline/skills", ".codex/skills", ".factory/skills", ".github/skills", ".goose/skills", ".kilo/skills", ".kilocode/skills", ".opencode/skills", ".pi/skills", ".zencoder/skills"];

/// `AGENT_PROJECT_SKILL_DIRS`: every project folder and the legacy ones, once, without `skills`, sorted.
pub fn project_dirs() -> Vec<&'static str> {
    let mut dirs: Vec<&'static str> = all().iter().map(|a| a.project).chain(LEGACY_PROJECT_DIRS).filter(|d| *d != "skills").collect();
    dirs.sort_by(|a, b| crate::js::order(a, b));
    dirs.dedup();
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_the_tools_79_agents_in_its_order() {
        let ids: Vec<&str> = all().iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), 79);
        assert_eq!(&ids[..12], ["aider-desk", "amp", "antigravity", "antigravity-cli", "astrbot", "autohand-code", "augment", "bob", "claude-code", "openclaw", "cline", "codearts-agent"]);
        assert_eq!(ids.last(), Some(&"universal"));
    }
    #[test]
    fn universal_readers_are_the_ones_the_tool_adds() {
        let list: Vec<&str> = all().iter().filter(|a| a.in_universal_list() && a.reads_canonical_globally()).map(|a| a.id).collect();
        assert_eq!(list, ["amp", "cline", "codex", "cursor", "deepagents", "dexto", "droid", "firebender", "fx", "gemini-cli", "github-copilot", "goose", "kilo", "kimi-code-cli", "loaf", "opencode", "pi", "sarvam-code", "warp", "zed", "zencoder", "promptscript"]);
    }
}
