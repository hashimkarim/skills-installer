//! The agents skills@1.11.0 knows (`AGENT_SPECS` in its discovery chunk), in
//! its order: where each keeps skills in a project and for the user, and how
//! it is detected. Order matters: targets and their folders follow it.

use crate::join;
use crate::run::Env;

/// What detection and global folders look at.
pub struct Ctx<'a> { pub cwd: &'a str, pub home: &'a str, pub config_home: String, pub env: &'a Env }
impl<'a> Ctx<'a> {
    pub fn new(cwd: &'a str, home: &'a str, env: &'a Env) -> Self {
        let config_home = env.get("XDG_CONFIG_HOME").map(str::trim).filter(|s| !s.is_empty()).map_or_else(|| join!(home, ".config"), String::from);
        Ctx { cwd, home, config_home, env }
    }
    /// `envHome`: the variable, trimmed, when set; else `~/<fallback>`.
    fn env_home(&self, var: &str, fallback: &str) -> String {
        self.env.get(var).map(str::trim).filter(|s| !s.is_empty()).map_or_else(|| join!(self.home, fallback), String::from)
    }
    fn reasonix_home(&self) -> String {
        if let Some(v) = self.env.get("REASONIX_HOME").map(str::trim).filter(|s| !s.is_empty()) { return v.into() }
        if cfg!(windows) {
            let appdata = self.env.get("APPDATA").map(str::trim).filter(|s| !s.is_empty()).map_or_else(|| join!(self.home, "AppData", "Roaming"), String::from);
            join!(appdata, "reasonix")
        } else { join!(self.home, ".reasonix") }
    }
    fn at_home(&self, rel: &str) -> bool { exists(&join!(self.home, rel)) }
    fn at_cwd(&self, rel: &str) -> bool { exists(&join!(self.cwd, rel)) }
}
fn exists(p: &str) -> bool { std::fs::metadata(p).is_ok() }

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
    pub project: &'static str,
    pub global: Global,
    detect: fn(&Ctx) -> bool,
    /// `showInUniversalList` (default true).
    universal_list: bool,
    /// `globalReadsCanonical` (default true).
    reads_canonical: bool,
    /// `createProjectSkillsDirByDefault`.
    pub create_project_dir: bool,
    /// `ownsCanonicalDir`.
    pub owns_canonical: bool,
    /// `projectExclusive` is set.
    pub project_exclusive: bool,
    /// `detectProject`, when it has one.
    pub detect_project: Option<fn(&str) -> bool>,
}

impl Agent {
    pub fn detected(&self, ctx: &Ctx) -> bool { (self.detect)(ctx) }
    pub fn universal(&self) -> bool { self.project == ".agents/skills" }
    /// `getUniversalAgents` membership, then `readsCanonicalGlobally`.
    pub fn in_universal_list(&self) -> bool { self.universal() && self.universal_list }
    pub fn reads_canonical_globally(&self) -> bool { self.universal() && self.reads_canonical }
    pub fn global_dir(&self, ctx: &Ctx) -> Option<String> {
        Some(match self.global {
            Global::Home(rel) => join!(ctx.home, rel),
            Global::Config(rel) => join!(ctx.config_home, rel),
            Global::EnvHome(var, dir) => join!(ctx.env_home(var, dir), "skills"),
            Global::Reasonix => join!(ctx.reasonix_home(), "skills"),
            Global::OpenClaw => {
                let pick = [".openclaw", ".clawdbot", ".moltbot"].into_iter().find(|d| ctx.at_home(d)).unwrap_or(".openclaw");
                join!(ctx.home, pick, "skills")
            }
            Global::None => return None,
        })
    }
}

const fn agent(id: &'static str, project: &'static str, global: Global, detect: fn(&Ctx) -> bool) -> Agent {
    Agent { id, project, global, detect, universal_list: true, reads_canonical: true, create_project_dir: false, owns_canonical: false, project_exclusive: false, detect_project: None }
}

/// A detection that is one path under HOME, as the tool's string `detect`.
macro_rules! home { ($rel:literal) => { |c: &Ctx| c.at_home($rel) } }

fn astrbot_project(cwd: &str) -> bool { exists(&join!(cwd, "astrbot")) || exists(&join!(cwd, "data", "plugins")) }
fn eve(c: &Ctx) -> bool {
    let dep = || std::fs::read_to_string(join!(c.cwd, "package.json")).ok().and_then(|t| crate::json::parse(&t)).is_some_and(|j| {
        let has = |k: &str| j.get(k).and_then(|d| d.get("eve")).is_some_and(truthy);
        has("dependencies") || has("devDependencies")
    });
    c.at_cwd("agent") && dep()
}
/// JavaScript truthiness of a JSON value.
fn truthy(v: &crate::json::Json) -> bool {
    use crate::json::Json;
    match v { Json::Null => false, Json::Bool(b) => *b, Json::Num(n) => *n != 0.0 && !n.is_nan(), Json::Str(s) => !s.is_empty(), _ => true }
}
fn zed(c: &Ctx) -> bool {
    let var = |k: &str| c.env.get(k).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    exists(&join!(c.config_home, "zed")) || var("APPDATA").is_some_and(|d| exists(&join!(d, "Zed"))) || var("FLATPAK_XDG_CONFIG_HOME").is_some_and(|d| exists(&join!(d, "zed")))
}

pub fn all() -> Vec<Agent> {
    use Global::*;
    vec![
        agent("aider-desk", ".aider-desk/skills", Home(".aider-desk/skills"), home!(".aider-desk")),
        agent("amp", ".agents/skills", Config("agents/skills"), |c| exists(&join!(c.config_home, "amp"))),
        Agent { reads_canonical: false, ..agent("antigravity", ".agents/skills", Home(".gemini/config/skills"), |c| [".gemini/antigravity", ".gemini/antigravity-ide", ".gemini/config/skills", ".gemini/config/config.json"].iter().any(|p| c.at_home(p))) },
        Agent { reads_canonical: false, ..agent("antigravity-cli", ".agents/skills", Home(".gemini/config/skills"), home!(".gemini/antigravity-cli")) },
        Agent { detect_project: Some(astrbot_project), ..agent("astrbot", "data/skills", Home(".astrbot/data/skills"), |c| c.at_home(".astrbot") || astrbot_project(c.cwd)) },
        agent("autohand-code", ".autohand/skills", EnvHome("AUTOHAND_HOME", ".autohand"), |c| exists(&c.env_home("AUTOHAND_HOME", ".autohand"))),
        agent("augment", ".augment/skills", Home(".augment/skills"), home!(".augment")),
        agent("bob", ".bob/skills", Home(".bob/skills"), home!(".bob")),
        Agent { create_project_dir: true, ..agent("claude-code", ".claude/skills", EnvHome("CLAUDE_CONFIG_DIR", ".claude"), |c| exists(&c.env_home("CLAUDE_CONFIG_DIR", ".claude"))) },
        agent("openclaw", "skills", OpenClaw, |c| c.at_home(".openclaw") || c.at_home(".clawdbot") || c.at_home(".moltbot")),
        agent("cline", ".agents/skills", Home(".agents/skills"), home!(".cline")),
        agent("codearts-agent", ".codeartsdoer/skills", Home(".codeartsdoer/skills"), home!(".codeartsdoer")),
        agent("codebuddy", ".codebuddy/skills", Home(".codebuddy/skills"), |c| c.at_cwd(".codebuddy") || c.at_home(".codebuddy")),
        agent("codemaker", ".codemaker/skills", Home(".codemaker/skills"), home!(".codemaker")),
        agent("codestudio", ".codestudio/skills", Home(".codestudio/skills"), home!(".codestudio")),
        agent("codex", ".agents/skills", Home(".agents/skills"), |c| exists(&c.env_home("CODEX_HOME", ".codex")) || exists("/etc/codex")),
        agent("command-code", ".commandcode/skills", Home(".commandcode/skills"), home!(".commandcode")),
        agent("continue", ".continue/skills", Home(".continue/skills"), |c| c.at_cwd(".continue") || c.at_home(".continue")),
        agent("cortex", ".cortex/skills", Home(".snowflake/cortex/skills"), home!(".snowflake/cortex")),
        agent("crush", ".crush/skills", Home(".config/crush/skills"), home!(".config/crush")),
        agent("cursor", ".agents/skills", Home(".cursor/skills"), home!(".cursor")),
        agent("deepagents", ".agents/skills", Home(".deepagents/agent/skills"), home!(".deepagents")),
        agent("devin", ".devin/skills", Config("devin/skills"), |c| exists(&join!(c.config_home, "devin"))),
        agent("dexto", ".agents/skills", Home(".agents/skills"), home!(".dexto")),
        agent("droid", ".agents/skills", Home(".factory/skills"), home!(".factory")),
        Agent { owns_canonical: true, project_exclusive: true, ..agent("eve", "agent/skills", None, eve) },
        agent("firebender", ".agents/skills", Home(".firebender/skills"), home!(".firebender")),
        agent("forgecode", ".forge/skills", Home(".forge/skills"), home!(".forge")),
        agent("fx", ".agents/skills", Home(".agents/skills"), home!(".fx")),
        agent("gemini-cli", ".agents/skills", Home(".gemini/skills"), home!(".gemini")),
        agent("github-copilot", ".agents/skills", Home(".copilot/skills"), home!(".copilot")),
        agent("goose", ".agents/skills", Config("goose/skills"), |c| exists(&join!(c.config_home, "goose"))),
        agent("grok", ".grok/skills", EnvHome("GROK_HOME", ".grok"), |c| exists(&c.env_home("GROK_HOME", ".grok"))),
        agent("hermes-agent", ".hermes/skills", EnvHome("HERMES_HOME", ".hermes"), |c| exists(&c.env_home("HERMES_HOME", ".hermes"))),
        agent("inference-sh", ".inferencesh/skills", Home(".inferencesh/skills"), home!(".inferencesh")),
        agent("jazz", ".jazz/skills", Home(".jazz/skills"), |c| c.at_home(".jazz") || c.at_cwd(".jazz")),
        agent("junie", ".junie/skills", Home(".junie/skills"), home!(".junie")),
        agent("iflow-cli", ".iflow/skills", Home(".iflow/skills"), home!(".iflow")),
        agent("kilo", ".agents/skills", Home(".kilo/skills"), |c| c.at_home(".kilo") || c.at_home(".kilocode")),
        agent("kimchi", ".kimchi/skills", Home(".config/kimchi/harness/skills"), home!(".config/kimchi")),
        agent("kimi-code-cli", ".agents/skills", Home(".agents/skills"), |c| c.at_home(".kimi-code") || c.at_home(".kimi")),
        agent("kiro-cli", ".kiro/skills", Home(".kiro/skills"), home!(".kiro")),
        agent("kode", ".kode/skills", Home(".kode/skills"), home!(".kode")),
        agent("lingma", ".lingma/skills", Home(".lingma/skills"), home!(".lingma")),
        agent("loaf", ".agents/skills", Home(".agents/skills"), home!(".loaf")),
        agent("mcpjam", ".mcpjam/skills", Home(".mcpjam/skills"), home!(".mcpjam")),
        agent("minimax-code", ".minimax/skills", Home(".minimax/skills"), |c| c.at_home(".minimax") || exists("/Applications/MiniMax Code.app")),
        agent("mistral-vibe", ".vibe/skills", EnvHome("VIBE_HOME", ".vibe"), |c| exists(&c.env_home("VIBE_HOME", ".vibe"))),
        agent("moxby", ".moxby/skills", Home(".moxby/skills"), home!(".moxby")),
        agent("mux", ".mux/skills", Home(".mux/skills"), home!(".mux")),
        agent("opencode", ".agents/skills", Config("opencode/skills"), |c| exists(&join!(c.config_home, "opencode"))),
        agent("openhands", ".openhands/skills", Home(".openhands/skills"), home!(".openhands")),
        agent("ona", ".ona/skills", Home(".ona/skills"), home!(".ona")),
        agent("pi", ".agents/skills", Home(".agents/skills"), home!(".pi/agent")),
        agent("posit-assistant", ".posit/assistant/skills", Home(".posit/assistant/skills"), |c| c.at_home(".posit/assistant") || c.at_home(".positai")),
        agent("qoder", ".qoder/skills", Home(".qoder/skills"), home!(".qoder")),
        agent("qoder-cn", ".qoder/skills", Home(".qoder-cn/skills"), home!(".qoder-cn")),
        agent("qwen-code", ".qwen/skills", Home(".qwen/skills"), home!(".qwen")),
        Agent { universal_list: false, ..agent("replit", ".agents/skills", Config("agents/skills"), |c| c.at_cwd(".replit")) },
        agent("reasonix", ".reasonix/skills", Reasonix, |c| exists(&c.reasonix_home())),
        agent("rovodev", ".rovodev/skills", Home(".rovodev/skills"), home!(".rovodev")),
        agent("roo", ".roo/skills", Home(".roo/skills"), home!(".roo")),
        agent("sarvam-code", ".agents/skills", Home(".agents/skills"), |c| exists(&c.env_home("SARVAM_HOME", ".sarvam"))),
        agent("tabnine-cli", ".tabnine/agent/skills", Home(".tabnine/agent/skills"), home!(".tabnine")),
        agent("terramind", ".terramind/skills", Home(".terramind/skills"), home!(".terramind")),
        agent("tinycloud", ".tinycloud/skills", Home(".tinycloud/skills"), home!(".tinycloud")),
        agent("trae", ".trae/skills", Home(".trae/skills"), home!(".trae")),
        agent("trae-cn", ".trae/skills", Home(".trae-cn/skills"), home!(".trae-cn")),
        agent("warp", ".agents/skills", Home(".agents/skills"), home!(".warp")),
        agent("windsurf", ".windsurf/skills", Home(".codeium/windsurf/skills"), home!(".codeium/windsurf")),
        agent("zed", ".agents/skills", Home(".agents/skills"), zed),
        agent("zcode", ".zcode/skills", Home(".zcode/skills"), |c| c.at_home(".zcode") || exists("/Applications/ZCode.app")),
        agent("zencoder", ".agents/skills", Home(".agents/skills"), home!(".zencoder")),
        agent("zenflow", ".zencoder/skills", Home(".zencoder/skills"), home!(".zencoder")),
        agent("neovate", ".neovate/skills", Home(".neovate/skills"), home!(".neovate")),
        agent("pochi", ".pochi/skills", Home(".pochi/skills"), home!(".pochi")),
        agent("promptscript", ".agents/skills", None, |c| c.at_cwd(".promptscript") || c.at_cwd("promptscript.yaml")),
        agent("adal", ".adal/skills", Home(".adal/skills"), home!(".adal")),
        Agent { universal_list: false, ..agent("universal", ".agents/skills", Config("agents/skills"), |_| false) },
    ]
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
        let list: Vec<&str> = all().into_iter().filter(|a| a.in_universal_list() && a.reads_canonical_globally()).map(|a| a.id).collect();
        assert_eq!(list, ["amp", "cline", "codex", "cursor", "deepagents", "dexto", "droid", "firebender", "fx", "gemini-cli", "github-copilot", "goose", "kilo", "kimi-code-cli", "loaf", "opencode", "pi", "sarvam-code", "warp", "zed", "zencoder", "promptscript"]);
    }
}
