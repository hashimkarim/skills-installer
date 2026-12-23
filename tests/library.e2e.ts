// What the npm package exports beside the library here, called with the same
// JSON: results, errors, warnings, progress and the files left. Opt-in: see
// parity.e2e.ts. `cargo test` builds the program that calls the library.
import { strict as assert } from "node:assert";
import { chmodSync, mkdirSync, symlinkSync } from "node:fs";
import { dirname, join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, from, lay, opts } from "./both.ts";
import { BIN, envOf, exec, home, Hub, ok, realPackage, ROOT, said, skillMd, snapshot, write } from "./lib.ts";
import { Net } from "./net.ts";

type Env = NodeJS.ProcessEnv;
type Call = { agents?: string[]; prepare?: (h: string) => void; env?: Env; stop?: string; /** What both answers must hold. */ says?: RegExp; /** Node's own words for an error, which aren't ours. */ words?: RegExp };
const hub = new Hub(), web = new Net();
const EXAMPLE = join(dirname(BIN), "examples", process.platform === "win32" ? "library.exe" : "library");
/** `HOME` in the arguments is the case's own. */
const call = (name: string, args: unknown[] = [], { agents = AGENTS, prepare = () => {}, env = {}, stop, says, words = /^$/ }: Call = {}, label = "") =>
  test(`${name} ${JSON.stringify(args)}${stop ? ` stopped at ${stop}` : ""} ${label}`.trim(), opts, async () => {
    const [a, b] = await Promise.all([false, true].map(async (mine) => {
      const h = home(agents), cwd = join(h, "proj");
      mkdirSync(cwd);
      hub.use(h); prepare(h);
      const ask = JSON.stringify({ call: name, args, stop }).replaceAll("HOME", JSON.stringify(h).slice(1, -1)), vars = envOf(h, { DISABLE_TELEMETRY: "1", ...web.env, ...env });
      const out = ok(await (mine ? exec(EXAMPLE, [ask], cwd, vars) : exec(process.execPath, [join(ROOT, "tests", "library.mjs"), await realPackage(), ask], cwd, vars)));
      const answer = JSON.parse(said(out, h).replace(words, ""));
      // The real one copies a skill's files at once, so what it warns of comes in no order.
      answer.warnings.sort((x: { message: string }, y: { message: string }) => (x.message < y.message ? -1 : 1));
      return { answer, files: snapshot(h, [".npm", ".cache", ".local"]) };
    }));
    assert.deepEqual(b.answer, a.answer);
    assert.deepEqual(b.files, a.files);
    if (says) assert.match(JSON.stringify(a.answer), says);
  });

const META = "metadata:\n  internal: false\n  version: 1.5\n  tags: [a, b]\n  deep: { x: null, y: 'z' }\n";
const seeds: Record<string, string> = {};
const started = (seed: string) => (h: string) => from(seeds[seed])(h);
const folder = (h: string) => {
  write(h, { "proj/pack/skills/one/SKILL.md": skillMd("one", "text", META), "proj/pack/skills/one/run.sh": { run: "x" }, "proj/pack/skills/two/SKILL.md": skillMd("two"), "proj/pack/skills/again/SKILL.md": skillMd("two"), "proj/pack/skills/Big Name/SKILL.md": skillMd("Big Name"),
    "proj/pack/skills/hid/SKILL.md": skillMd("hid", "x", "metadata:\n  internal: true\n"), "proj/pack/far/away/SKILL.md": skillMd("far"), "proj/pack/skills/bad/SKILL.md": "---\nname: bad\n---\n", "proj/lone/SKILL.md": skillMd("lone"), "proj/empty/x": "" });
  symlinkSync("run.sh", join(h, "proj/pack/skills/one/in.sh")); symlinkSync("../../../lone", join(h, "proj/pack/skills/one/out")); symlinkSync("gone", join(h, "proj/pack/skills/one/broken"));
};

before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  const pack = { "skills/one/SKILL.md": skillMd("one", "text", META), "skills/one/run.sh": { run: "x" }, "skills/two/SKILL.md": skillMd("two"), "skills/dup/two/SKILL.md": skillMd("two"), "skills/hid/SKILL.md": skillMd("hid", "x", "metadata:\n  internal: true\n") };
  for (const n of ["o/pack", "vercel-labs/snap", "o/old"]) { await hub.repo(n, { ...pack, ...(n.startsWith("v") ? { "skills/one/l": { link: "run.sh" } } : {}) }); await hub.git(n, "branch", "dev"); await hub.git(n, "tag", "v1"); }
  await hub.repo("o/none", { "x": "x" });
  await hub.repo("o/plugins", { ".claude-plugin/marketplace.json": JSON.stringify({ name: "m", plugins: [{ name: "tools", source: "./", skills: ["./a/one"] }] }), "a/one/SKILL.md": skillMd("one"), "skills/two/SKILL.md": skillMd("two") });
  const github = web.hosts["api.github.com"];
  web.hosts["api.github.com"] = (url, headers) => (url.pathname === "/repos/o/old" ? { body: { full_name: "o/pack", private: false } } : github(url, headers));
  const at = "/.well-known/skills/";
  web.hosts["site.example.com"] = (url) => {
    const files: Record<string, string | object> = { [`${at}index.json`]: { skills: [{ name: "one", description: "About one", files: ["SKILL.md", "more/x.md"] }, { name: "two", description: "About two", files: ["SKILL.md"] }] }, [`${at}one/SKILL.md`]: skillMd("one", "text", META), [`${at}one/more/x.md`]: "x", [`${at}two/SKILL.md`]: skillMd("two") };
    return url.pathname in files ? { body: files[url.pathname] } : undefined;
  };
  const snapshots = web.hosts["skills.sh"];
  const HITS: Record<string, object[]> = {
    "a b": [{ name: "ab", id: "o/r/ab", source: "o/r", installs: 5 }], "a": [{ name: "ab", id: "o/r/ab", source: "o/r", installs: 5 }, { name: "a1", id: "site.com/a1", source: "", installs: 2 }], "b": [{ name: "a1", id: "site.com/a1", source: "" }, { name: "b1", id: "x/y/b1", source: "x/y" }],
    "many": Array.from({ length: 14 }, (_, i) => ({ name: `m${i}`, id: `o/r/m${i}`, source: "o/r", installs: i })), "none": [], "bare": [{ name: "n", id: "", source: "" }],
  };
  web.hosts["skills.sh"] = (url, headers) => {
    if (url.pathname !== "/api/search") return snapshots(url, headers);
    const q = url.searchParams.get("q")!;
    if (q === "down") return { status: 503 };
    if (q === "odd") return { body: "{" };
    return { body: { skills: (HITS[q] ?? []).map((s) => ({ ...s, ...(url.searchParams.get("owner") && { name: `${(s as { name: string }).name}-of-${url.searchParams.get("owner")}` }) })) } };
  };
  seeds.laid = home(AGENTS); hub.use(seeds.laid); folder(seeds.laid);
  await lay(seeds.laid, [{ args: ["add", "o/pack", "-y"], project: true }, { args: ["add", "o/pack#v1", "-s", "one", "--rename", "uno", "-y"], project: true }, { args: ["add", "./lone", "-y", "--copy"], project: true }, { args: ["add", "o/pack", "-g", "-y"] }, { args: ["add", "./proj/lone", "-g", "-y"] }], web.env);
  write(seeds.laid, { "proj/.agents/skills/two/new.md": "changed", "proj/.claude/skills/mine/SKILL.md": skillMd("mine", "x", META), ".agents/skills/own/SKILL.md": skillMd("own"), "proj/.agents/skills/loose/SKILL.md": skillMd("loose") });
});

describe("agents and config", { concurrency: 8 }, () => {
  call("version");
  call("getSupportedAgents");
  call("getSupportedAgents", [], { env: { CLAUDE_CONFIG_DIR: "/x/claude", XDG_CONFIG_HOME: "/x/config", CODEX_HOME: "/x/codex" } });
  call("detectAgents");
  call("detectAgents", [{}], { agents: [] });
  for (const agents of [{ include: ["claude-code", "goose"] }, { exclude: ["codex"] }, { include: ["claude-code"], exclude: ["claude-code"] }, { include: ["claud"] }, { default: ["nope", "codex"] }]) call("detectAgents", [{ config: { agents } }]);
  call("detectAgents", [], { stop: "start" });
  call("detectAgents", [{ cwd: "HOME" }]);
  const LOCAL = "# mine\nmode: copy\nexclude: ['a*', b]\nagents:\n  include: [claude-code, codex]\n  default: [codex]\nscope: global\nnope: 1\nlockfile: 3\ngitignore: true\n";
  const GLOBAL = "scope: global\ntelemetry: true\naudit:\n  exclude: [acme/x]\ngit: { submodules: all }\nmode: symlink\nwellKnown:\n  maxIndexSize: 8MiB\nagents: { exclude: [goose] }\nduplicates: error\nsymlinks: reject\nfullDepth: true\n";
  const files = (more = {}) => ({ prepare: (h: string) => write(h, { "proj/skills.config.yaml": LOCAL, ".config/skills/config.yaml": GLOBAL, "other.yaml": "scope: project\nincludeInternal: true\naudit: false\nwellKnown: { maxIndexSize: 2048 }\ngitignore: false\n", "bad.yaml": "a: [\n", ...more }) });
  call("loadConfig");
  for (const o of [undefined, {}, { local: false }, { global: false }, { local: false, global: false }, { path: "../other.yaml" }, { path: "HOME/bad.yaml" }, { path: "gone.yaml" }, { env: false }, { cwd: "HOME" }]) call("loadConfig", o ? [o] : [], { ...files(), env: { DISABLE_TELEMETRY: "", DO_NOT_TRACK: "", SKILLS_API_URL: "http://127.0.0.1:1" } });
  for (const env of [{ SKILLS_CONFIG: "../other.yaml" }, { SKILLS_NO_CONFIG: "1" }, { INSTALL_INTERNAL_SKILLS: "1" }, { INSTALL_INTERNAL_SKILLS: "0", DO_NOT_TRACK: "1" }, { XDG_CONFIG_HOME: "/x" }] as Env[]) for (const o of [{}, { env: false }, { path: "../other.yaml" }]) call("loadConfig", [o], { ...files(), env }, JSON.stringify(env));
  call("loadConfig", [], files({ "proj/skills.config.yml": "mode: auto\n" }), "over both spellings");
  call("loadConfig", [], files({ "proj/skills.config.yaml": "- a\n" }), "over a list");
});

describe("resolveSource", { concurrency: 8 }, () => {
  const run = (source: string, o: object = {}, more: Call = {}) => call("resolveSource", [source, o], { prepare: folder, ...more });
  for (const s of ["o/pack", "o/pack@one", "o/pack@hid", "o/pack@gone", "o/pack#dev", "o/pack#gone", "o/pack/skills/one", "https://github.com/o/pack/tree/v1/skills", "o/old", "o/none", "o/gone", "o/plugins", "vercel-labs/snap", "vercel-labs/snap@one", "vercel-labs/snap#v1", "./pack", "./pack/skills/two", "./lone", "./empty", "./gone", "HOME/proj/lone", "https://site.example.com", "https://site.example.com/none/x", "https://gone.example.com", "https://site.example.com/a.zip", "ext::sh -c x", "o/pack/../x", "", " "]) run(s);
  run("o/pack", { ref: "dev" }); run("o/pack#dev", { ref: "v1" }); run("vercel-labs/snap", { ref: "dev" }); run("o/pack", { ref: " " }); run("./pack", { ref: "dev" }); run("https://site.example.com", { ref: "dev" });
  for (const s of ["o/pack", "vercel-labs/snap", "./pack"]) { run(s, { fullDepth: true }); run(s, { includeInternal: true }); run(s, { config: { fullDepth: true, includeInternal: true } }); run(s, { fullDepth: false, config: { fullDepth: true } }); }
  run("https://site.example.com", { wellKnown: { maxIndexSize: 10 } }); run("https://site.example.com", { wellKnown: { maxIndexSize: "1KiB" }, config: { wellKnown: { maxIndexSize: 10 } } }); run("https://site.example.com", { config: { wellKnown: { maxIndexSize: 10 } } });
  for (const maxIndexSize of ["big", 0, "65MiB"]) run("./pack", { wellKnown: { maxIndexSize } });
  run("o/pack", { git: { submodules: "all" } });
  for (const config of [{ exclude: [" "] }, { audit: { exclude: [""] } }, { agents: { include: ["claud"] } }]) run("./pack", { config });
  for (const stop of ["start", "resolve:start", "resolve:done"]) run("./pack", {}, { stop });
  run("./pack", {}, { env: { INSTALL_INTERNAL_SKILLS: "1" } });
});

describe("installSkills", { concurrency: 8 }, () => {
  const run = (source: string, o: object = {}, more: Call = {}, label = "") => { for (const scope of ["project", "global"]) call("installSkills", [source, { ...o, scope }], { prepare: folder, ...more }, label); };
  for (const s of ["o/pack", "o/pack#v1@one", "o/pack@gone", "o/old", "o/plugins", "o/gone", "vercel-labs/snap", "./pack", "./lone", "./empty", "https://site.example.com", "https://gone.example.com"]) run(s);
  call("installSkills", ["o/pack"]);
  for (const skills of [["one"], ["ONE", "two"], ["big-name"], ["*"], [], ["gone", "one"], ["hid"], ["o*"], [""]]) run("./pack", { skills });
  run("o/pack@one", { skills: ["two"] }); run("o/pack@one", { skills: [] }); run("o/pack", { ref: "v1" }); run("https://site.example.com", { skills: ["one"] });
  for (const mode of ["auto", "symlink", "copy"]) { run("./pack", { mode, skills: ["one", "two"] }); run("vercel-labs/snap", { mode }); run("https://site.example.com", { mode }); }
  for (const agents of [["claude-code"], ["codex"], ["claude-code", "claude-code"], ["goose", "windsurf"], ["eve"], ["eve", "codex"], ["universal"], ["claud"], [""], []]) run("./lone", { agents });
  run("./lone", {}, { agents: [] }, "with no agent found"); run("./lone", {}, { agents: [".goose", ".codeium", ".windsurf"] }, "with agents the project hasn't");
  run("./lone", {}, { env: { CLAUDECODE: "1" } }, "from an agent");
  for (const agents of [{ default: ["codex", "goose"] }, { include: ["codex"] }, { exclude: ["claude-code"] }, { include: ["claude-code"], default: ["codex", "claude-code"] }, { include: ["goose"], default: ["codex"] }]) { run("./lone", { config: { agents } }); run("./lone", { config: { agents }, agents: ["claude-code", "codex"] }); }
  for (const rename of [{ one: "uno" }, { ONE: "uno", two: "dos" }, { gone: "x" }, { one: "two" }, { one: "Uno" }, { one: "" }, { one: "one" }, { one: "two", two: "one" }]) run("./pack", { rename });
  run("o/pack", { rename: { one: "uno" }, skills: ["one"] }); run("vercel-labs/snap", { rename: { one: "uno" } }); run("https://site.example.com", { rename: { one: "uno" } }); run("./pack", { rename: { one: "uno" }, skills: ["two"] });
  for (const exclude of [["one"], ["o*", "Big Name"], ["*"], [" two "], [""]]) { run("./pack", { exclude }); run("https://site.example.com", { exclude }); }
  run("./pack", { exclude: ["one"], config: { exclude: ["two"] } }); run("./pack", { exclude: ["one"], skills: ["one"] }); run("./pack", { exclude: ["one"], skills: ["gone"] });
  for (const s of ["./pack", "o/pack", "vercel-labs/snap"]) { run(s, { duplicates: "error" }); run(s, { duplicates: "error", skills: ["one"] }); run(s, { symlinks: "reject" }); run(s, { symlinks: "reject", skills: ["two"] }); }
  run("./pack", { duplicates: "first", config: { duplicates: "error", symlinks: "reject" } });
  run("./pack", { lockfile: false }); run("./lone", { config: { lockfile: false }, lockfile: true });
  for (const gitignore of ["auto", "always", true, false]) run("./lone", { gitignore });
  run("o/pack", { gitignore: "always", agents: ["claude-code", "codex"] });
  run("./lone", { includeInternal: true, audit: false }); run("./pack", { includeInternal: true }); run("./pack", { fullDepth: true });
  for (const stop of ["start", "resolve:start", "resolve:done", "install:start"]) run("./lone", {}, { stop });
  const broken = { prepare: (h: string) => { folder(h); write(h, { "proj/skills-lock.json": "{", ".agents/.skill-lock.json": "{" }); } };
  run("./lone", {}, broken, "over broken locks"); run("./lone", { lockfile: false }, broken, "over broken locks");
  const shut = { prepare: (h: string) => { folder(h); mkdirSync(join(h, "proj/.claude")); chmodSync(join(h, "proj/.claude"), 0o500); chmodSync(join(h, ".claude"), 0o500); } };
  if (process.getuid?.() !== 0) run("./lone", { agents: ["claude-code", "codex"] }, shut, "into a folder it can't write");
  run("./lone", {}, { prepare: (h) => { folder(h); for (const d of ["", "proj/"]) write(h, { [`${d}.agents/skills/lone/inner/SKILL.md`]: skillMd("inner") }); } }, "over a category");
  run("./lone", {}, { prepare: started("laid") }, "again"); run("o/pack", {}, { prepare: started("laid") }, "again");
  run("./.agents/skills/loose", {}, { prepare: started("laid") }, "from where it goes");
  call("both", ["o/pack", {}, { skills: ["one"] }, { scope: "global" }, { agents: ["codex"], rename: { two: "dos" } }]);
  call("both", ["./pack@one", { fullDepth: true }, { exclude: ["two"] }, { mode: "copy", agents: ["claude-code"] }], { prepare: folder });
  call("both", ["./pack", {}, { ref: "x" }], { prepare: folder });
  call("both", ["https://site.example.com", {}, {}, { scope: "global" }]);
  call("both", ["vercel-labs/snap@one", {}, {}, { scope: "global", symlinks: "reject" }]);
});

describe("listSkills", { concurrency: 8 }, () => {
  const run = (o: object = {}, more: Call = {}, label = "") => call("listSkills", [o], { prepare: started("laid"), ...more }, label);
  for (const scope of [undefined, "all", "project", "global"]) for (const agents of [undefined, ["claude-code"], ["codex", "goose"], []]) run({ scope, agents });
  run({ agents: ["claud"] }); run({ cwd: "HOME" }); run({ config: { agents: { include: ["claud"] } } }); run({}, { stop: "start" });
  run({}, { prepare: () => {} }, "with nothing"); run({}, { env: { XDG_STATE_HOME: "/x/state" } });
  run({}, { prepare: (h) => { started("laid")(h); write(h, { "proj/skills-lock.json": "{", ".agents/.skill-lock.json": "[]" }); } }, "over broken locks");
  run({}, { prepare: (h) => { started("laid")(h); for (const n of ["gone", "Big Gone"]) write(h, { "proj/skills-lock.json": JSON.stringify({ version: 1, skills: { [n]: { source: "o/x", sourceType: "github", ref: "v1", commit: "c", skillName: "was", computedHash: "x" }, one: { source: "o/pack", sourceType: "github", computedHash: "x" }, half: {} } }) }); } }, "with a missing one");
});

describe("removeSkills", { concurrency: 8 }, () => {
  const run = (names: string[], o: object = {}, more: Call = {}, label = "") => { for (const scope of ["project", "global"]) call("removeSkills", [names, { ...o, scope }], { prepare: started("laid"), ...more }, label); };
  for (const names of [["one"], ["one", "gone", "ONE"], ["*"], ["o/pack"], [], [""], ["loose", "own"], ["uno"], ["mine"], ["two"]]) run(names);
  call("removeSkills", [["one"]], { prepare: started("laid") });
  for (const agents of [["claude-code"], ["codex"], ["claud"], ["claude-code", "codex", "gemini-cli", "cursor"], []]) run(["one", "lone"], { agents });
  run(["one"], { lockfile: false }); run(["*"], { config: { lockfile: false } });
  for (const agents of [{ include: ["claude-code"] }, { exclude: ["claude-code"] }]) { run(["one"], { config: { agents } }); run(["one"], { config: { agents }, agents: ["claude-code"] }); }
  run(["one"], { agents: ["eve"] }); run(["one"], {}, { stop: "start" });
  run(["one", "own"], { cwd: "HOME" });
  run(["one"], {}, { prepare: (h) => { started("laid")(h); write(h, { "proj/skills-lock.json": "{", ".agents/.skill-lock.json": "{" }); } }, "over broken locks");
  if (process.getuid?.() !== 0) run(["one", "lone"], {}, { prepare: (h) => { started("laid")(h); for (const d of [".agents/skills", "proj/.agents/skills"]) chmodSync(join(h, d), 0o500); } }, "from a folder it can't write");
});

describe("searchSkills", { concurrency: 8 }, () => {
  for (const [q, o] of [["a b"], [" a b "], ["many"], ["many", { limit: 3 }], ["many", { limit: 0 }], ["none"], ["bare"], ["down"], [""], [" "], ["a", { owner: "Acme" }], ["a", { owner: "@x!" }], ["a", { owner: "" }]] as [string, object?][]) call("searchSkills", o ? [q, o] : [q]);
  call("searchSkills", ["odd"], { words: /(?<=Could not search for skills: )[^"]*(\\"[^"]*)*/ });
  call("searchSkills", ["a"], { stop: "start" });
  call("searchSkills", ["a"], { env: { SKILLS_API_URL: "http://127.0.0.1:1" }, says: /SKILLS_SEARCH_FAILED/ });
});
