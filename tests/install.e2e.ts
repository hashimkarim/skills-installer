// `install` with no source (skills-lock.json put back) and `sync` (skills that
// npm packages ship) beside the real skills CLI. Opt-in: see parity.e2e.ts.
import { chmodSync, mkdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, from, type How, lay, opts, same } from "./both.ts";
import { home, Hub, skillMd, write } from "./lib.ts";
import { Net } from "./net.ts";

const hub = new Hub(), web = new Net();
const LOCK = "proj/skills-lock.json";
const edit = (h: string, change: (skills: any, lock: any) => void) => { const at = join(h, LOCK), l = JSON.parse(readFileSync(at, "utf8")); change(l.skills, l); writeFileSync(at, JSON.stringify(l, null, 2) + "\n"); };
/** The real `sync` lists skills as each is done, several at a time. */
// It may draw the list of agents before it sees that nobody can answer.
const tidy = (text: string) => text.replace(/◆  Which agents do you want to install to\?\n(?:[│└].*\n?)*(?=■)/g, "").replace(/([◇o]  Synced .*\n.*\n)((?:[│|]  [✓ ] *[^│|\s].*\n)+)/g, (_, head, body: string) => head + body.split(/^(?=[│|]  ✓)/m).sort().join(""));
type Case = How & { at?: () => string; change?: (h: string) => void };
const run = (name: string, args: string[], { at = () => locked, change, ...how }: Case = {}) => test(`${args.join(" ")}${name && ` ${name}`}`, opts, () => same(args, { either: true, project: true, tidy, ...how, env: { ...web.env, ...how.env }, prepare: (h) => { from(at())(h); change?.(h); } }));
const gone = (h: string) => { for (const d of [".agents", ".claude", ".codex", ".gemini", ".cursor"]) rmSync(join(h, "proj", d), { recursive: true, force: true }); };
/** The npm packages of a project, each with its files, in `proj/node_modules`. */
const npm = (h: string, root: object, packages: Record<string, { pkg?: object; [file: string]: any }>) => {
  write(h, { "proj/package.json": JSON.stringify({ name: "app", dependencies: Object.fromEntries(Object.keys(packages).filter((n) => !n.includes("/node_modules/")).map((n) => [n, "1"])), ...root }) });
  for (const [n, { pkg = {}, ...files }] of Object.entries(packages)) write(h, Object.fromEntries([["package.json", JSON.stringify({ name: n, version: "1.0.0", ...pkg })], ...Object.entries(files)].map(([f, t]) => [`proj/node_modules/${n}/${f}`, t])));
};
let locked = "", nothing = "", synced = "", plain = "";

before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  await hub.repo("made-up/pack", { "skills/one/SKILL.md": skillMd("one"), "skills/one/run.sh": { run: "#!/bin/sh\n" }, "skills/two/SKILL.md": skillMd("two"), "skills/three/SKILL.md": skillMd("three") });
  await hub.repo("made-up/top", { "SKILL.md": skillMd("top"), "x.txt": "x" });
  await hub.repo("team/tools", { "skills/g/SKILL.md": skillMd("g"), "skills/h/SKILL.md": skillMd("h") });
  const start = () => { const h = home(AGENTS); hub.use(h, "https://github.com/", "https://git.example.com/"); return h; };
  nothing = start();
  mkdirSync(join(nothing, "proj"));
  const add = (...args: string[]) => ({ args: ["add", ...args, "-y"], project: true });
  locked = start();
  write(locked, { "proj/mine/own/SKILL.md": skillMd("own") });
  await lay(locked, [add("made-up/pack", "-s", "one", "two"), add("made-up/top", "--copy", "-a", "claude-code"), add("https://git.example.com/team/tools.git", "-s", "g", "--rename", "mine"), add("./mine")], web.env);
  plain = start();
  npm(plain, {}, {
    "with-skills": { "skills/alpha/SKILL.md": skillMd("alpha"), "skills/alpha/run.sh": "x", "skills/beta/SKILL.md": skillMd("Beta Two"), "skills/not-one/x": "" },
    "@org/one": { pkg: { version: "2.0.0" }, "SKILL.md": skillMd("whole"), "skills/unseen/SKILL.md": skillMd("unseen") },
    "in-dist": { "dist/skills/gamma/SKILL.md": skillMd("gamma") },
    none: {},
  });
  synced = start();
  from(plain)(synced);
  await lay(synced, [{ args: ["sync", "-y"], project: true }], web.env);
  // Upstream moves on; a lock still gives what it names.
  await hub.commit("made-up/pack", { "skills/one/SKILL.md": skillMd("one", "newer"), "skills/one/more.md": "x" }, ["skills/two"]);
  await hub.commit("made-up/top", { "x.txt": "newer" });
  await hub.commit("team/tools", { "skills/g/SKILL.md": skillMd("g", "newer") });
});

describe("install from the lock file", { concurrency: 8 }, () => {
for (const args of [["install"], ["i"], ["experimental_install"], ["install", "--dry-run"], ["install", "--force"], ["install", "--frozen-lockfile"], ["install", "-a", "claude-code"], ["install", "-a", "*"], ["install", "-a", "nope"], ["install", "--no-frozen-lockfile", "--no-config", "--no-telemetry"]]) {
  run("", args);
  run("on a new machine", args, { change: gone });
}
for (const args of [["--copy"], ["--copy", "--dry-run"], ["--copy", "--force"], ["--copy", "-a", "claude-code"], ["--copy", "--frozen-lockfile"]]) {
  run("", ["install", ...args]);
  run("on a new machine", ["install", ...args], { change: gone });
  run("with packages in the lock on a new machine", ["install", ...args], { at: () => synced, change: gone });
}
for (const mode of ["copy", "symlink", "auto"]) for (const change of [undefined, gone]) run(`with mode ${mode} in the settings${change ? " on a new machine" : ""}`, ["install"], { change: (h) => { change?.(h); write(h, { "proj/skills.config.yaml": `mode: ${mode}\n` }); } });
run("with skills that moved", ["install", "--force"], { change: (h) => edit(h, (s) => { for (const e of Object.values<any>(s)) delete e.commit; s.one.skillPath = "old/one/SKILL.md"; s.three = { ...s.one, skillPath: "Skills/Three/SKILL.md" }; }) });
run("with a name two skills go by", ["install", "--force"], { change: (h) => { write(h, { "proj/mine/other/SKILL.md": skillMd("own") }); edit(h, (s) => { s.own.skillPath = "gone/SKILL.md"; }); } });
run("with no paths in the lock", ["install", "--force"], { change: (h) => edit(h, (s) => { for (const e of Object.values<any>(s)) delete e.skillPath; }) });
run("for Eve's subagents", ["install", "-a", "eve"], { change: (h) => { gone(h); write(h, { "proj/agent/agent.ts": "", "proj/agent/subagents/a/agent.ts": "", "proj/package.json": '{"dependencies":{"eve":"1"}}' }); edit(h, (s) => { s.one.subagents = ["", "a"]; s.one.via = "npm:x"; }); } });
run("with a lock that asks for odd things to be shown", ["install"], { change: (h) => { gone(h); edit(h, (s) => { s["a\u001b[31mb"] = { ...s.one, source: "made-up/\u001b[2Jlost" }; }); } });
run("", ["install", "--bogus"], { fails: /Unknown option: --bogus/ });
run("", ["install", "-a"], { fails: /-a/ });
run("with no lock", ["install"], { at: () => nothing, leaves: false });
run("with no lock", ["install", "--frozen-lockfile"], { at: () => nothing, leaves: false, fails: /absent or has no skills/ });
run("with no lock in CI", ["install"], { at: () => nothing, leaves: false, env: { CI: "1" }, fails: /absent or has no skills/ });
run("in CI", ["install"], { env: { GITHUB_ACTIONS: "true" }, change: gone });
run("by an agent", ["install"], { env: { CLAUDECODE: "1" }, change: gone });
run("with a broken lock", ["install"], { change: (h) => write(h, { [LOCK]: "{" }), leaves: false });
run("over changed copies", ["install"], { change: (h) => write(h, { "proj/.agents/skills/one/SKILL.md": "mine", "proj/.agents/skills/two/new.md": "mine" }) });
run("over changed copies", ["install", "--dry-run"], { change: (h) => write(h, { "proj/.agents/skills/one/SKILL.md": "mine", "proj/.agents/skills/two/new.md": "mine" }) });
run("over one changed copy", ["install"], { change: (h) => write(h, { "proj/.agents/skills/one/SKILL.md": "mine" }) });
run("with agents without their links", ["install"], { change: (h) => { for (const d of [".claude", ".codex", ".gemini", ".cursor"]) rmSync(join(h, "proj", d), { recursive: true, force: true }); } });
run("with no commits in the lock", ["install"], { change: (h) => edit(h, (s) => { for (const e of Object.values<any>(s)) delete e.commit; }) });
run("with no commits in the lock on a new machine", ["install"], { change: (h) => { gone(h); edit(h, (s) => { for (const e of Object.values<any>(s)) delete e.commit; }); } });
run("with no commits in the lock, held to it", ["install", "--frozen-lockfile"], { change: (h) => { gone(h); edit(h, (s) => { for (const e of Object.values<any>(s)) delete e.commit; }); } });
run("with a branch in the lock", ["install"], { change: (h) => { gone(h); edit(h, (s) => { s.one.ref = "main"; }); } });
run("with a skill that isn't there", ["install"], { change: (h) => { gone(h); edit(h, (s) => { s.lost = { ...s.one, skillPath: "skills/lost/SKILL.md" }; }); } });
run("with sources it can't fetch", ["install"], { change: (h) => { gone(h); edit(h, (s) => { s.one.source = "made-up/lost"; delete s.one.sourceUrl; s.two.sourceType = "git"; delete s.two.sourceUrl; s.own.source = "./nowhere"; }); } });
run("with a skill under two names", ["install"], { change: (h) => { gone(h); edit(h, (s) => { s.first = { ...s.one, skillName: "one" }; }); } });
run("from a version 1 lock", ["install"], { change: (h) => edit(h, (_, l) => { l.version = 1; }) });
run("from a version 1 lock", ["install", "--dry-run"], { change: (h) => edit(h, (_, l) => { l.version = 1; }) });
run("with the agents chosen last time", ["install"], { change: (h) => { gone(h); write(h, { ".agents/.skill-lock.json": JSON.stringify({ version: 3, skills: {}, lastSelectedAgents: ["cursor", "claude-code", "gone"] }) }); } });
run("with agents in the settings", ["install"], { change: (h) => { gone(h); write(h, { "proj/skills.config.yaml": "agents:\n  default: [claude-code]\n  exclude: [cursor]\n" }); } });
run("with an agent the settings exclude", ["install", "-a", "cursor"], { change: (h) => write(h, { "proj/skills.config.yaml": "agents:\n  exclude: [cursor]\n" }) });
run("with packages in the lock", ["install"], { at: () => synced });
run("with packages in the lock on a new machine", ["install"], { at: () => synced, change: gone });
run("with packages in the lock", ["install", "--dry-run"], { at: () => synced, change: gone });
run("with packages in the lock", ["install", "--frozen-lockfile"], { at: () => synced, change: gone });
run("with a package that is gone", ["install"], { at: () => synced, change: (h) => rmSync(join(h, "proj/node_modules/in-dist"), { recursive: true }) });
if (process.platform !== "win32") run("into a folder it can't write to", ["install"], { change: (h) => { rmSync(join(h, "proj/.claude/skills/one"), { recursive: true }); chmodSync(join(h, "proj/.claude/skills"), 0o500); } });
});

describe("sync", { concurrency: 8 }, () => {
const at = () => plain;
for (const args of [["sync", "-y"], ["experimental_sync", "-y"], ["sync", "-y", "--copy"], ["sync", "-y", "--symlink"], ["sync", "--dry-run"], ["sync", "--dry-run", "--copy", "-y"], ["sync", "-y", "-a", "claude-code"], ["sync", "-y", "-a", "*"], ["sync", "-y", "-a", "nope"], ["sync", "-y", "--no-remote", "--no-cleanup"],
  ["sync", "-y", "--include", "with-skills"], ["sync", "-y", "--include", "with-skills#al*", "@org/*"], ["sync", "-y", "--exclude", "@org/one"], ["sync", "-y", "--exclude", "*#beta*", "in-*"], ["sync", "-y", "--frozen-lockfile"], ["sync", "-y", "--gitignore"], ["sync", "-y", "--gitignore", "never"], ["sync", "-y", "--gitignore=on"], ["sync", "-y", "--no-gitignore"], ["sync", "--gitignore", "--dry-run"], ["sync", "-y", "-r"]]) {
  run("", args, { at });
  run("where it was synced", args, { at: () => synced });
}
for (const [args, says] of [[["sync", "--gitignore", "maybe"], /--gitignore/], [["sync", "--bogus"], /Unknown option/], [["sync", "--include"], /--include/]] as const) run("", [...args], { at, fails: says });
for (const [what, change] of [["its own", (h: string) => write(h, { "proj/node_modules/@org/one/package.json": "{" })], ["another's", (h: string) => write(h, { "proj/node_modules/none/package.json": "[]" })], ["one that is a folder", (h: string) => { rmSync(join(h, "proj/node_modules/none/package.json")); mkdirSync(join(h, "proj/node_modules/none/package.json")); }]] as const) for (const [at, was] of [[() => plain, ""], [() => synced, " where it was synced"]] as const) run(`where a package.json is broken: ${what}${was}`, ["sync", "-y"], { at, change });
run("with a skill a broken package shipped", ["sync", "-y"], { at: () => synced, change: (h) => { write(h, { "proj/node_modules/in-dist/package.json": "{" }); rmSync(join(h, "proj/node_modules/in-dist/dist"), { recursive: true }); } });
run("with a mode in the settings", ["sync", "-y"], { at: () => plain, change: (h) => write(h, { "proj/skills.config.yaml": "mode: copy\n" }) });
run("with nothing to answer", ["sync"], { at, leaves: false });
run("with no package.json", ["sync", "-y"], { at: () => nothing, leaves: false });
run("with no package.json", ["sync", "-y", "--frozen-lockfile"], { at: () => nothing, leaves: false });
for (const [what, text] of [["broken", "{"], ["a list", "[]"], ["with skills that aren't a list", '{"skills":{}}'], ["with skills it can't read", '{"skills":[1,{"source":2},{"source":"a/b","ref":3},"./here",{"source":"npm:x","ref":"y"},{"source":"a/b#c","ref":"d"},"npm:not-there"]}']] as const) run(`with a package.json that is ${what}`, ["sync", "-y"], { at: () => nothing, leaves: false, change: (h) => write(h, { "proj/package.json": text }) });
run("with a package.json linked from outside", ["sync", "-y"], { at: () => nothing, leaves: false, change: (h) => { write(h, { "package.json": "{}" }); symlinkSync("../package.json", join(h, "proj/package.json")); } });
run("by an agent", ["sync"], { at, env: { CLAUDECODE: "1" } });
run("in CI", ["sync"], { at, env: { CI: "1" } });
run("in a git repo", ["sync", "-y"], { at, change: (h) => write(h, { "proj/.git/HEAD": "ref: refs/heads/main\n", "proj/.gitignore": "node_modules\n.claude\n" }) });
run("in a git repo", ["sync", "--dry-run"], { at: () => synced, change: (h) => { write(h, { "proj/.git/HEAD": "ref: refs/heads/main\n", "proj/.gitignore": "node_modules\n# skills:start\n/.agents/skills/gamma\n/.agents/skills/old\n/other\n# skills:end\n" }); rmSync(join(h, "proj/node_modules/in-dist"), { recursive: true }); } });
run("in a git repo where a package went", ["sync", "-y"], { at: () => synced, change: (h) => { write(h, { "proj/.git/HEAD": "ref: refs/heads/main\n", "proj/.gitignore": "node_modules\n# skills:start\n/.agents/skills/gamma\n/.agents/skills/old\n/other\n# skills:end\n" }); rmSync(join(h, "proj/node_modules/in-dist"), { recursive: true }); } });
run("with settings", ["sync", "-y"], { at, change: (h) => write(h, { "proj/skills.config.yaml": "mode: copy\ngitignore: always\nagents:\n  default: [claude-code]\n" }) });

// Packages that went, or changed.
run("where every package went", ["sync", "-y"], { at: () => synced, change: (h) => rmSync(join(h, "proj/node_modules"), { recursive: true }) });
run("where every package went", ["sync", "-y", "--no-cleanup"], { at: () => synced, change: (h) => rmSync(join(h, "proj/node_modules"), { recursive: true }) });
run("where every package went", ["sync", "-y", "--frozen-lockfile"], { at: () => synced, change: (h) => rmSync(join(h, "proj/node_modules"), { recursive: true }) });
run("where a package is newer", ["sync", "-y", "--frozen-lockfile"], { at: () => synced, change: (h) => write(h, { "proj/node_modules/@org/one/package.json": '{"name":"@org/one","version":"3.0.0"}' }) });
run("where a package's skill changed", ["sync", "-y", "--frozen-lockfile"], { at: () => synced, change: (h) => write(h, { "proj/node_modules/@org/one/SKILL.md": skillMd("whole", "newer") }) });
run("where a package's skill changed", ["sync", "-y"], { at: () => synced, change: (h) => write(h, { "proj/node_modules/@org/one/SKILL.md": skillMd("whole", "newer") }) });

// Folders sync didn't make.
run("over someone's own skill", ["sync", "-y"], { at, change: (h) => { write(h, { "proj/.agents/skills/alpha/SKILL.md": skillMd("alpha", "mine"), "elsewhere/x": "" }); mkdirSync(join(h, "proj/.claude/skills"), { recursive: true }); symlinkSync("../../../elsewhere", join(h, "proj/.claude/skills/gamma")); } });
run("over a skill that was added", ["sync", "-y"], { at: () => locked, change: (h) => npm(h, {}, { p: { "skills/one/SKILL.md": skillMd("one", "from p"), "skills/new/SKILL.md": skillMd("new") } }) });
run("with an agent's folder in the open", ["sync", "-y", "-a", "openclaw", "claude-code"], { at });
run("where a folder in the open was changed", ["sync", "-y"], { at: () => synced, change: (h) => { rmSync(join(h, "proj/node_modules/in-dist"), { recursive: true }); write(h, { "proj/skills/gamma/SKILL.md": "mine" }); } });

// Which package a skill is taken from.
run("with a skill two packages ship", ["sync", "-y"], { at: () => nothing, change: (h) => npm(h, {}, { a: { "skills/x/SKILL.md": skillMd("x") }, b: { "skills/x/SKILL.md": skillMd("x", "b's") } }) });
const asks = (h: string) => npm(h, { skills: ["npm:c", { source: "npm:d", skills: ["y"] }, { source: "npm:gone" }] }, { a: { pkg: { skills: ["npm:e"], dependencies: { e: "1" } }, "skills/x/SKILL.md": skillMd("x") }, "a/node_modules/e": { "skills/e/SKILL.md": skillMd("e"), "skills/x/SKILL.md": skillMd("x", "deeper") }, c: { "skills/c/SKILL.md": skillMd("c") }, d: { "skills/y/SKILL.md": skillMd("y"), "skills/z/SKILL.md": skillMd("z") } });
run("with packages that ask for packages", ["sync", "-y"], { at: () => nothing, change: asks, leaves: false });
run("with packages that ask for packages that are there", ["sync", "-y"], { at: () => nothing, change: (h) => { asks(h); const at = join(h, "proj/package.json"), p = JSON.parse(readFileSync(at, "utf8")); p.skills.pop(); writeFileSync(at, JSON.stringify(p)); } });
const mono = (h: string, how: object) => {
  npm(h, how, { a: { "skills/x/SKILL.md": skillMd("x") } });
  write(h, { "proj/apps/web/package.json": '{"name":"web","dependencies":{"w":"1","a":"1"}}', "proj/apps/web/node_modules/w/package.json": '{"name":"w","version":"1.0.0"}', "proj/apps/web/node_modules/w/skills/w/SKILL.md": skillMd("w"), "proj/apps/web/node_modules/w/skills/x/SKILL.md": skillMd("x", "deeper"),
    "proj/apps/old/package.json": '{"dependencies":{"o":"1"}}', "proj/apps/old/node_modules/o/package.json": "{}", "proj/apps/old/node_modules/o/SKILL.md": skillMd("o"), "proj/libs/deep/er/package.json": '{"skills":["made-up/pack@one"]}' });
};
for (const [what, how, yaml] of [["package.json's", { workspaces: ["apps/*", "libs/**"] }], ["package.json's packages", { workspaces: { packages: ["./apps/web", "!apps/old"] } }], ["pnpm's", {}, "packages:\n  - 'apps/{web,old}'\n  - '!apps/old'\n"]] as const) for (const args of [["sync", "-y", "-r"], ["sync", "-y"]]) run(`with ${what} workspaces`, args, { at: () => nothing, change: (h) => { mono(h, how); if (yaml) write(h, { "proj/pnpm-workspace.yaml": yaml }); } });

// Git sources a package.json asks for.
const git = (...skills: unknown[]) => (h: string) => npm(h, { skills }, { p: { pkg: { skills: ["made-up/pack@three"] }, "skills/p/SKILL.md": skillMd("p") } });
run("from git", ["sync", "-y"], { at: () => nothing, change: git("made-up/top", { source: "https://git.example.com/team/tools.git", skills: ["h"], ref: "main" }) });
run("from git", ["sync", "--dry-run"], { at: () => nothing, change: git("made-up/top"), leaves: false });
run("from git", ["sync", "-y", "--no-remote"], { at: () => nothing, change: git("made-up/top") });
run("from git", ["sync", "-y", "--include", "p#p"], { at: () => nothing, change: git("made-up/top") });
run("from git", ["sync", "-y", "--exclude", "p"], { at: () => nothing, change: git("made-up/top") });
run("from git, not there", ["sync", "-y"], { at: () => nothing, change: git("made-up/lost", { source: "made-up/pack", skills: ["nope"] }) });
run("from git, not in the lock", ["sync", "-y", "--frozen-lockfile"], { at: () => nothing, change: git("made-up/top"), leaves: false });
describe("where git sources were synced", { concurrency: 8 }, () => {
  let done = "";
  before(async () => { if (opts.skip) return; done = home(AGENTS); from(nothing)(done); git("made-up/top", { source: "made-up/pack", skills: ["one"] })(done); await lay(done, [{ args: ["sync", "-y"], project: true }], web.env); });
  const at = () => done;
  run("", ["sync", "-y"], { at });
  run("for one more agent", ["sync", "-y", "-a", "claude-code", "openclaw"], { at });
  run("on a new machine", ["sync", "-y"], { at, change: gone });
  run("on a new machine", ["sync", "-y", "--frozen-lockfile"], { at, change: gone });
  run("on a new machine", ["install"], { at, change: gone });
  run("and are asked for no more", ["sync", "-y"], { at, change: (h) => npm(h, {}, { p: {} }) });
  run("and are asked for no more", ["sync", "-y", "--no-remote"], { at, change: (h) => npm(h, {}, { p: {} }) });
  run("under another name", ["sync", "-y"], { at, change: (h) => { edit(h, (s) => { s.first = { ...s.one, skillName: "one" }; delete s.one; }); renameSync(join(h, "proj/.agents/skills/one"), join(h, "proj/.agents/skills/first")); } });
});

// Eve keeps a copy of its own, with less in its frontmatter.
run("in a project of Eve's", ["sync", "-y"], { at, words: "whether the shared copy's path is shown depends on which copy was done first", change: (h) => { const f = join(h, "proj/package.json"), p = JSON.parse(readFileSync(f, "utf8")); p.dependencies.eve = "1"; writeFileSync(f, JSON.stringify(p)); write(h, { "proj/agent/agent.ts": "", "proj/node_modules/in-dist/dist/skills/gamma/SKILL.md": skillMd("gamma", "x", "allowed-tools: Read\nmetadata:\n  a: 1\n") }); } });
});
