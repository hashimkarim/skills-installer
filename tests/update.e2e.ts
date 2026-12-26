// `update` and `check` beside the real skills CLI, against repos that changed
// after their skills were installed. Opt-in: see parity.e2e.ts.
import { chmodSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, from, type How, lay, opts, same } from "./both.ts";
import { home, Hub, skillMd, write } from "./lib.ts";
import { Net } from "./net.ts";

const hub = new Hub(), web = new Net();
const U = "made-up/pack";
const edit = (h: string, file: string, change: (l: any) => void) => { const at = join(h, file), l = JSON.parse(readFileSync(at, "utf8")); change(l.skills); writeFileSync(at, JSON.stringify(l, null, 2) + "\n"); };
const GLOBAL = ".agents/.skill-lock.json", LOCAL = "proj/skills-lock.json";
let seed = "", calm = "", generic = "";

describe("update and check", { concurrency: 8 }, () => {
before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  const files = Object.fromEntries(["one", "two", "gone", "moved", "Cased", "twin"].map((n) => [`skills/${n.toLowerCase()}/SKILL.md`, skillMd(n)]));
  await hub.repo(U, { ...files, "skills/one/run.sh": { run: "#!/bin/sh\n" }, "skills/gone/more.md": "more" });
  await hub.repo("made-up/calm", { "skills/still/SKILL.md": skillMd("still"), "skills/other/SKILL.md": skillMd("other") });
  await hub.repo("made-up/top", { "SKILL.md": skillMd("top"), "x.txt": "x" });
  await hub.repo("team/tools", { "skills/g/SKILL.md": skillMd("g"), "skills/h/SKILL.md": skillMd("h") });
  const start = () => { const h = home(AGENTS); hub.use(h); return h; };
  const add = (args: string[], project = false) => ({ args: ["add", ...args, "-y", ...(project ? [] : ["-g"])], project });
  seed = await lay(start(), [add([U]), add([U], true), add(["made-up/top"]), add(["made-up/top", "-a", "claude-code", "--copy"], true)], web.env);
  calm = await lay(start(), [add(["made-up/calm", "-s", "still"]), add(["made-up/calm", "-s", "still"], true)], web.env);
  generic = home(AGENTS);
  hub.use(generic, "https://git.example.com/");
  await lay(generic, [add(["https://git.example.com/team/tools.git", "-s", "g"]), add(["https://git.example.com/team/tools.git", "-s", "g", "--rename", "mine"], true)], web.env);
  await hub.git(U, "mv", "skills/moved", "skills/elsewhere");
  await hub.git(U, "mv", "skills/twin", "skills/twin-a");
  await hub.git(U, "mv", "skills/cased", "skills/cased-");
  await hub.git(U, "mv", "skills/cased-", "skills/CASED");
  await hub.commit(U, { "skills/one/SKILL.md": skillMd("one", "newer"), "skills/one/more.md": "more", "skills/twin-b/SKILL.md": skillMd("twin"), "skills/fresh/SKILL.md": skillMd("fresh"), "skills/hidden/SKILL.md": skillMd("hidden", "x", "metadata:\n  internal: true\n"), "skills/loud/SKILL.md": skillMd("loud") }, ["skills/gone"]);
  await hub.commit("made-up/top", { "SKILL.md": skillMd("top", "newer") });
  await hub.commit("team/tools", { "skills/g/SKILL.md": skillMd("g", "newer") });
});
/** `args` from each lock's place: HOME, then the project. */
const run = (name: string, args: string[], how: How & { at?: () => string; change?: (h: string) => void; where?: ("home" | "project")[] } = {}) => test(`${args.join(" ")}${name && ` ${name}`}`, opts, async () => {
  const { at = () => seed, change, where = ["home", "project"], ...rest } = how;
  for (const w of where) await same(args, { either: true, ...rest, env: { ...web.env, ...rest.env }, project: w === "project", prepare: (h) => { from(at())(h); change?.(h); } });
});

for (const args of [["update"], ["update", "-g"], ["update", "-p"], ["update", "-g", "-p", "-y"], ["upgrade", "-y"], ["check"], ["check", "-g"], ["check", "-p"], ["check", "-g", "-p"], ["update", "one"], ["update", "one", "TWO", "-g"], ["check", "one"], ["update", "nope"], ["update", U],
  ["update", "--source", U], ["update", "--source", `https://github.com/${U}`, "-g"], ["update", "--source", `git@github.com:${U}.git`, "-p"], ["update", "--source", "no/such", "-g"], ["check", "--source", U, "one"], ["update", "one", "--source", "no/such"],
  ["update", "--prune", "-p"], ["update", "--prune", "-g"], ["update", "gone", "--prune"], ["update", "one", "--prune"], ["update", "--prune", "--source", U],
  ["update", "--discover", "-p"], ["update", "--discover", "-g"], ["update", "--discover", "one"], ["check", "--discover"], ["check", "--prune", "-y"], ["update", "--bypass-audit"], ["update", "--no-config", "--no-telemetry"],
]) run("", args);
for (const [args, says] of [[["update", "--force"], /Unknown option: --force/], [["update", "--source"], /--source requires a skill source/], [["check", "--source", "a", "--source", "b"], /--source/]] as const) run("", [...args], { fails: says, where: ["home"] });

for (const args of [["update", "--json"], ["update", "--json", "-y"], ["update", "--json", "-y", "-g"], ["update", "--json", "-y", "-p"], ["update", "--json", "-y", "-g", "-p"], ["check", "--json"], ["check", "--json", "-g"], ["check", "--json", "-p"], ["check", "--json", "one", "nope"], ["update", "--json", "-y", "one"], ["update", "--json", "-y", "nope"], ["update", "--json", "-y", "--prune", "-p"], ["update", "--json", "-y", "--discover"], ["check", "--json", "--source", U], ["check", "--json", "--bogus"]]) {
  run("", args);
  run("where nothing changed", args, { at: () => calm });
  run("at a generic git address", args, { at: () => generic });
}
run("with a changed copy", ["check", "--json"], { at: () => calm, change: (h) => { for (const d of ["", "proj/"]) write(h, { [`${d}.agents/skills/still/SKILL.md`]: "mine" }); } });
run("with a broken lock", ["update", "--json", "-y"], { change: (h) => write(h, { [GLOBAL]: "{", [LOCAL]: "{" }) });
run("where nothing is installed", ["update", "--json", "-y"], { at: () => home(AGENTS), leaves: false });
run("where nothing is installed", ["update"], { at: () => home(AGENTS), leaves: false });
run("where nothing is installed", ["update", "-g", "-p"], { at: () => home(AGENTS), leaves: false });
run("where nothing is installed", ["check", "one"], { at: () => home(AGENTS), leaves: false });
for (const args of [["update"], ["update", "-g"], ["check", "-g", "-p"], ["update", "--discover", "-g", "-p"]]) {
  run("where nothing changed", args, { at: () => calm });
  run("at a generic git address", args, { at: () => generic });
}
run("by its address", ["update", "--source", "https://git.example.com/team/tools.git"], { at: () => generic });
run("by a shorthand that could be anywhere", ["update", "--source", "team/tools"], { at: () => generic });

// What is on disk isn't what was installed.
run("over a changed copy", ["update"], { at: () => calm, change: (h) => { for (const d of ["", "proj/"]) write(h, { [`${d}.agents/skills/still/SKILL.md`]: "mine" }); } });
run("over a changed copy", ["check", "-g", "-p"], { at: () => calm, change: (h) => { for (const d of ["", "proj/"]) write(h, { [`${d}.agents/skills/still/SKILL.md`]: "mine" }); } });
run("with the copy gone", ["update", "-g", "-p"], { at: () => calm, change: (h) => { for (const d of ["", "proj/"]) rmSync(join(h, d, ".agents/skills/still"), { recursive: true }); } });
run("with only an agent's own copy left", ["update", "-g", "-p"], { change: (h) => { for (const d of ["", "proj/"]) { rmSync(join(h, d, ".agents/skills/one"), { recursive: true }); rmSync(join(h, d, ".claude/skills/one"), { recursive: true, force: true }); write(h, { [`${d}.claude/skills/one/SKILL.md`]: skillMd("one", "a copy") }); } } });
run("with local changes", ["update", "--prune", "-p"], { change: (h) => write(h, { "proj/.agents/skills/gone/more.md": "mine" }) });
run("with the skill in HOME too", ["update", "--prune", "-p"], { where: ["home"], change: (h) => { rmSync(join(h, "skills-lock.json"), { force: true }); } });

// What the lock file says.
run("with paths the lock doesn't have", ["update", "-g", "-p"], { change: (h) => { for (const f of [GLOBAL, LOCAL]) edit(h, f, (s) => { delete s.one.skillPath; }); } });
run("with no hashes in the lock", ["update", "-g", "-p"], { change: (h) => { edit(h, GLOBAL, (s) => { s.one.skillFolderHash = ""; }); edit(h, LOCAL, (s) => { delete s.one.computedHash; }); } });
run("with no commits in the lock", ["update", "-g", "-p"], { at: () => calm, change: (h) => { for (const f of [GLOBAL, LOCAL]) edit(h, f, (s) => { delete s.still.commit; }); } });
run("with sources it can't fetch", ["update", "-g", "-p"], { change: (h) => { for (const f of [GLOBAL, LOCAL]) edit(h, f, (s) => { s.one.source = "made-up/lost"; s.one.sourceUrl = "https://github.com/made-up/lost.git"; s.two.sourceType = "gitlab"; delete s.two.sourceUrl; s.moved.sourceType = "local"; s.gone.sourceType = "node_modules"; }); } });
run("with a mode in the lock", ["update", "-g", "-p"], { change: (h) => { for (const f of [GLOBAL, LOCAL]) edit(h, f, (s) => { s.one.installMode = "copy"; s.moved.installMode = "symlink"; }); } });
run("a skill renamed when it was installed", ["update", "-g", "-p"], { change: (h) => { for (const f of [GLOBAL, LOCAL]) edit(h, f, (s) => { s.first = { ...s.one, skillName: "one" }; delete s.one; }); } });
for (const more of [[], ["one"]]) for (const shared of [true, false]) run(`where Eve has it as one file${shared ? "" : " and nobody else"}`, ["update", ...more, "-p"], { where: ["project"], change: (h) => {
  write(h, { "proj/agent/agent.ts": "", "proj/agent/skills/one.md": skillMd("one", "old"), "proj/package.json": '{"dependencies":{"eve":"1"}}' });
  if (!shared) for (const d of [".agents/skills", ".claude/skills"]) rmSync(join(h, "proj", d, "one"), { recursive: true, force: true });
} });
run("where Eve's subagents have it", ["update", "-p"], { where: ["project"], change: (h) => { write(h, { "proj/agent/subagents/a/x": "", "proj/agent/agent.ts": "", "proj/package.json": '{"dependencies":{"eve":"1"}}' }); edit(h, LOCAL, (s) => { s.one.subagents = ["", "a"]; }); } });
run("with a broken lock", ["update", "-g"], { where: ["home"], change: (h) => write(h, { [GLOBAL]: "{" }) });
run("with a broken lock", ["check", "-p"], { where: ["project"], change: (h) => write(h, { [LOCAL]: "{" }) });
run("by an agent", ["update"], { env: { CLAUDECODE: "1" } });
if (process.platform !== "win32") run("into a folder it can't write to", ["update", "-g"], { where: ["home"], change: (h) => chmodSync(join(h, ".agents/skills/one"), 0o500) });

for (const [what, refuse] of [["is down", () => ({ status: 500 })], ["is at its limit", () => ({ status: 403, body: "{}", headers: { "x-ratelimit-remaining": "0" } })]] as const) test(`when GitHub's API ${what}, update and check look at a clone`, opts, async () => {
  const down = await new Net().start();
  down.github(hub, { refuse });
  for (const args of [["update", "-g"], ["check", "-g"], ["update", "one", "-g"], ["update", "--discover", "-g"]]) for (const at of [seed, calm]) await same(args, { either: true, env: down.env, prepare: from(at) });
  down.close();
});
});
