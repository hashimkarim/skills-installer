// Opt-in, real network: SKILLS_INSTALLER_E2E=1 node --test tests/parity.e2e.ts
// The same arguments to skills-installer and to the real skills CLI, each in its own
// throwaway HOME, must end with the same exit code and leave the same files,
// modes, links and locks (times aside). A command is ported when it has a case
// here. Repos made up for a case are real git repos on this machine, which git
// is told to find at github.com; the others are GitHub's own.
import { strict as assert } from "node:assert";
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, type How, opts, same, theirs } from "./both.ts";
import { home, Hub, skillMd, write } from "./lib.ts";

const tree = (repo: string, commit: string) => `https://github.com/${repo}/tree/${commit}`;
// Shapes that differ: a plugin marketplace of many skills, and a small repo.
const CASES: [string, string, string[]][] = [
  ["anthropics/skills", "c82f95bc9d46711013adb11f692bcd915f559ce0", ["frontend-design"]],
  ["heydamir/unslop", "896748a3220f50b16070b065941d9abba9e9b4f3", ["unslop"]],
];
describe("both", { concurrency: 4 }, () => {
for (const [repo, commit, names] of CASES) {
  const args = ["add", tree(repo, commit), ...names.flatMap((n) => ["-s", n])];
  test(`add -g ${repo}`, opts, async () => { await same([...args, "-g", "-y"]); });
  test(`add -p ${repo}`, opts, async () => { await same([...args, "-p", "--yes"], { project: true }); });
}
test("add -g with no agent found", opts, async () => { await same(["add", tree(...(CASES[1].slice(0, 2) as [string, string])), "-s", "unslop", "-g", "-y"], { agents: [] }); });

// GitHub itself: names GitHub answers for, its API's trees, and skills.sh's snapshots.
for (const [what, args, how] of [
  ["owner/repo", ["heydamir/unslop"], {}],
  ["another casing of owner/repo", ["HeyDamir/Unslop"], {}],
  ["owner/repo@skill", ["antfu/skills@antfu-query"], {}],
  ["a tag", ["supabase/agent-skills#v0.1.8", "-s", "supabase"], {}],
  ["a branch with a slash", ["anthropics/skills#klazuka/export", "-s", "algorithmic-art"], {}],
  ["a path to one skill", ["https://github.com/antfu/skills/tree/main/skills/antfu-query"], {}],
  ["a renamed repo", ["hyf0/vue-skills"], { says: /hyf0\/vue-skills has moved to vuejs-ai\/skills/ }],
  ["a renamed repo that has snapshots", ["vercel-labs/add-skill"], { says: /vercel-labs\/add-skill has moved to vercel-labs\/skills/ }],
  ["a snapshot", ["vercel-labs/agent-skills@web-design-guidelines"], {}],
  ["several snapshots", ["vercel-labs/agent-skills"], {}],
  ["a snapshot under a path", ["vercel-labs/agent-skills/skills/deploy-to-vercel"], {}],
  ["a repo with snapshots, at a branch", ["vercel-labs/agent-skills#main", "-s", "web-design-guidelines"], {}],
  ["a repo that serves its own snapshots", ["zapier/connectors@notion"], {}],
] as [string, string[], How][]) {
  test(`add -g from ${what}: ${args[0]}`, opts, async () => { await same(["add", ...args, "-g", "-y"], how); });
  test(`add -p from ${what}: ${args[0]}`, opts, async () => { await same(["add", ...args, "-y"], { ...how, project: true }); });
}
test("a repo that isn't there fails", opts, async () => { await same(["add", "hashimkarim/no-such-repo-here", "-g", "-y"], { env: { GCM_INTERACTIVE: "never" }, fails: /Could not access https:\/\/github\.com\/hashimkarim\/no-such-repo-here\.git/ }); });

// Made-up repos. An owner with `_` is one the tool never asks GitHub's API about.
const hub = new Hub();
const made: Record<string, string> = {};
before(async () => {
  if (opts.skip) return;
  const a = "made_up/pack";
  made.first = await hub.repo(a, { "skills/one/SKILL.md": skillMd("one"), "skills/one/run.sh": { run: "#!/bin/sh\n" }, "skills/two/SKILL.md": skillMd("two"), "skills/hidden/SKILL.md": skillMd("hidden", "x", "metadata:\n  internal: true\n"), "deep/a/b/three/SKILL.md": skillMd("three") });
  await hub.git(a, "tag", "v1.0.0");
  await hub.git(a, "tag", "-a", "-m", "x", "noted");
  await hub.git(a, "checkout", "-q", "-b", "feature/x");
  await hub.commit(a, { "skills/one/SKILL.md": skillMd("one", "on the branch") });
  await hub.git(a, "branch", "both");
  await hub.git(a, "tag", "both", made.first);
  await hub.git(a, "checkout", "-q", "main");
  made.second = await hub.commit(a, { "skills/one/SKILL.md": skillMd("one", "newer") });
  await hub.repo("made_up/root", { "SKILL.md": skillMd("rooted"), "extra.txt": "x", "skills/inner/SKILL.md": skillMd("inner") });
  await hub.repo("made_up/none", { "README.md": "no skills" });
  await hub.repo("made_up/links", { "shared/note.md": "shared", "skills/a/SKILL.md": skillMd("a"), "skills/a/note.md": { link: "../../shared/note.md" }, "skills/a/gone": { link: "nowhere" }, "skills/a/out": { link: "/etc/hostname" }, "skills/a/dir": { link: "../../shared" } });
  await hub.repo("made_up/attributes", { ".gitattributes": "skills/a/notes export-ignore\nskills/a/v.txt export-subst\n", "skills/a/SKILL.md": skillMd("a"), "skills/a/notes/n.md": "kept by git", "skills/a/v.txt": "$Format:%H$\n" });
  await hub.repo("made_up/sub", { "tool.md": "from a submodule", "skills/s/SKILL.md": skillMd("s") });
  await hub.repo("made_up/outer", { "skills/o/SKILL.md": skillMd("o") });
  await hub.git("made_up/outer", "-c", `url.file://${hub.dir}/.insteadOf=https://github.com/`, "submodule", "add", "-q", "https://github.com/made_up/sub.git", "skills/o/sub");
  await hub.git("made_up/outer", "commit", "-q", "-m", "submodule");
});
const P = "made_up/pack";
for (const [args, how] of [
  [[P], {}],
  [[P, "-l"], { leaves: false, says: /About two/ }],
  [[`${P}@one`], {}], [[`${P}@one`, "-l"], { leaves: false, says: /About two/ }], [[`${P}@ONE`, "-s", "two"], {}],
  [[`${P}@hidden`], {}], [[P, "-s", "three"], {}],
  [[`${P}@nope`], { fails: /No matching skills found for: nope[\s\S]*- one[\s\S]*- two/ }], [[P, "-s", "nope", "two"], {}],
  [[`${P}#feature/x`], {}], [[`${P}#feature%2Fx@one`], {}], [[`https://github.com/${P}/tree/feature%2Fx/skills/one`], {}],
  // The first segment after `tree` is the whole ref, so this asks for a branch named `feature`.
  [[`https://github.com/${P}/tree/feature/x/skills/one`], { fails: /Remote branch feature not found/ }],
  [[`${P}#v1.0.0`, "-s", "one"], {}], [[`${P}@v1.0.0`, "-s", "one"], {}], [[`${P}#noted`, "-s", "one"], {}],
  // A branch wins over a tag of the same name.
  [[`${P}#both`, "-s", "one"], {}],
  [[`${P}#gone`], { fails: /Remote branch gone not found/ }], [[`${P}#HEAD`], { fails: /Remote branch HEAD not found/ }], [[`${P}#refs/heads/main`], { fails: /not found in upstream/ }], [[`${P}#-x`], { fails: /unsafe git ref/ }],
  [[`${P}/skills/one`], {}], [[`${P}/skills/one/`], {}], [[`${P}/skills`], {}], [[`${P}/skills@one`], { fails: /No valid skills found/ }], [[`${P}/skills#v1.0.0@one`], {}],
  [[`${P}/deep`], {}], [[`${P}/skills/one/SKILL.md`], { fails: /No valid skills found/ }], [[`${P}/gone`], { fails: /No valid skills found/ }], [[`${P}/../x`], { fails: /Unsafe subpath/ }],
  [[`${P}/skills/one`, "-s", "two"], { fails: /No matching skills found for: two/ }],
  [["made_up/root"], {}], [["made_up/root", "-s", "inner"], {}], [["made_up/root/skills"], {}],
  [["made_up/none"], { fails: /No valid skills found/ }], [["made_up/links"], {}], 
  // The warnings come in no fixed order; only Linux is sure to have the file one of the links leaves for.
  [["made_up/links/skills/a"], { says: process.platform === "linux" ? /^(?=[\s\S]*SKILLS_BROKEN_SYMLINK)[\s\S]*SKILLS_SYMLINK_OUTSIDE_SKILL/ : /SKILLS_BROKEN_SYMLINK/ }],
  [["made_up/attributes"], {}], [["made_up/outer"], {}], [["made_up/outer/skills/o"], {}],
  [[P, "made_up/root"], {}],
] as [string[], How][]) {
  const listing = args.includes("-l");
  test(`add ${args.join(" ")}`, opts, async () => {
    await same(["add", ...args, "-g", "-y"], { ...how, prepare: (h) => hub.use(h) });
    if (!listing) await same(["add", ...args, "-y"], { ...how, project: true, prepare: (h) => hub.use(h) });
  });
}
test("add at a full commit, in either case, and never at a short one", opts, async () => {
  const prepare = (h: string) => hub.use(h);
  await same(["add", `${P}#${made.first}`, "-g", "-y"], { prepare });
  await same(["add", `${P}@${made.first.toUpperCase()}`, "-g", "-y"], { prepare });
  await same(["add", `${P}#${made.first.slice(0, 10)}`, "-g", "-y"], { prepare, fails: /Remote branch [0-9a-f]{10} not found/ });
  // Git's two processes each say it, and either may be first.
  await same(["add", `${P}#${"0".repeat(40)}`, "-g", "-y"], { prepare, fails: /Failed to clone/, tidy: (t) => t.replace(/fatal: (git |remote error: )upload-pack: not our ref/g, "fatal: not our ref") });
});

// Choosing: the agents, the skills, the scope, how they are put there, and what is printed.
for (const [args, how] of [
  [["-y", "-a", "claude-code"], {}], [["-y", "-a", "claude-code", "windsurf"], {}], [["-y", "-a", "*"], {}], [["--all"], {}], [["-y", "--agent=codex"], {}], [["-y", "-a", "claude-code", "--copy"], {}],
  [["-y", "--copy"], {}], [["-y", "--symlink"], {}], [["-y", "--copy", "--symlink"], {}], [["-y", "-a", "claud-code"], { fails: /Did you mean claude-code\?/ }], [["-y", "-a", "nobody"], { fails: /Invalid agents: nobody/ }],
  [["-y", "-s", "*"], {}], [["-y", "-s", "o*"], {}], [["-y", "-s", "{one,two}"], {}], [["-y", "-s", "h*"], { fails: /No matching skills/ }], [["-y", "-s", "hidden"], {}], [["-y", "--include-internal"], {}], [["-y", "--include-internal", "--no-include-internal"], {}],
  [["-y", "--exclude", "one"], {}], [["-y", "--exclude", "t*,o*"], { leaves: false }], [["-y", "-s", "one", "--exclude", "one"], { leaves: false }], [["-y", "-s", "one", "two", "--exclude", "one"], {}], [["-l", "--exclude", "one"], { leaves: false }], [["-y", "--exclude", ","], { fails: /at least one skill name/ }],
  [["-y", "--full-depth"], {}], [["-y", "--no-full-depth"], {}],
  [["-y", "-s", "one", "--rename", "uno"], {}], [["-y", "--rename", "uno"], { fails: /--rename installs one skill/ }], [["-y", "-s", "one", "--rename", "Uno Dos"], { fails: /must be a skill name/ }],
  [["-y", "-q"], {}], [["-y", "-q", "-s", "nope"], { fails: /No matching/ }], [["-q", "-l"], { fails: /--quiet must be used without --list/ }], [["-q", "-y", "--json"], { fails: /--quiet must be used without --json/ }],
  [["-y", "--json"], {}], [["-y", "--json", "-s", "one", "nope"], { fails: /No matching skill found in source/ }], [["-y", "--json", "-s", "nope"], { fails: /No matching skills/ }], [["--json"], { fails: /requires --yes/ }], [["--json", "-y", "-l"], { fails: /cannot be combined with --list/ }], [["--json", "-y", "-s", "one", "--exclude", "one"], { leaves: false }],
  [["-y", "--no-lockfile"], {}], [["-y", "--no-config", "--no-telemetry", "--bypass-audit"], {}], [["-y", "--audit"], {}], [["-y", "--metadata", '{"a":1}'], {}], [["-y", "--metadata", "{"], { fails: /--metadata must be valid JSON/ }],
  [["-y", "--gitignore"], {}], [["-y", "--no-gitignore"], {}],
  [["-y", "--nonsense"], { fails: /Unknown option: --nonsense/ }], [["-y", "--copy=1"], { fails: /does not take a value/ }], [["-y", "--rename"], { fails: /--rename requires a skill name/ }], [["-yz"], { fails: /Unknown option: -z/ }], [["-ys", "one"], {}],
  [["-y", "-s", "one", "-s", "two"], {}],
] as [string[], How][]) {
  test(`add ${P} ${args.join(" ")}`, opts, async () => {
    const prepare = (h: string) => hub.use(h);
    await same(["add", P, "-g", ...args], { ...how, prepare });
    await same(["add", P, ...args], { ...how, project: true, prepare });
  });
}
for (const word of ["a", "i", "install"]) test(`${word} with a source is add`, opts, async () => { await same([word, `${P}@one`, "-g", "-y"], { prepare: (h) => hub.use(h) }); });
test("add with no source", opts, async () => { for (const more of [[], ["-q"], ["--json"], ["-y", "--json"]]) await same(["add", ...more], { fails: /Missing required argument: source/ }); });
test("add with nothing to choose with, and nobody to ask", opts, async () => { await same(["add", P, "-g"], { prepare: (h) => hub.use(h), fails: /stdin is not a TTY/ }); });
test("add for Eve and its subagents", opts, async () => {
  const eve = (h: string) => { hub.use(h); write(h, { "proj/agent/agent.ts": "x", "proj/agent/subagents/helper/agent.ts": "x", "proj/package.json": '{"dependencies":{"eve":"1"}}' }); };
  for (const args of [["-y"], ["-y", "--subagent", "root"], ["-y", "--subagent", "helper"], ["-y", "--subagent", "helper", "root", "--json"], ["-y", "--subagent", "nobody"], ["-y", "-a", "claude-code", "--subagent", "helper"], ["-y", "-a", "eve", "--copy"]]) await same(["add", P, ...args], { project: true, prepare: eve });
  await same(["add", P, "-g", "-y", "--subagent", "root"], { prepare: eve, fails: /./ });
  await same(["add", P, "-y", "--subagent", "root"], { project: true, prepare: (h) => hub.use(h) });
});
// An agent running the tool gets its own skills, without questions.
for (const [vars, id] of [[{ CLAUDECODE: "1" }, "claude-code"], [{ CODEX_CI: "1" }, "codex"], [{ GEMINI_CLI: "1" }, "gemini-cli"], [{ AI_AGENT: "cursor-cli", CURSOR_AGENT: "1" }, "cursor"], [{ AI_AGENT: "somebody" }, "unknown"], [{ REPL_ID: "1" }, "replit"]] as const) {
  test(`add run by an agent: ${id}`, opts, async () => {
    const prepare = (h: string) => hub.use(h);
    await same(["add", P, "-g"], { env: vars, prepare });
    await same(["add", P], { env: vars, project: true, prepare });
    await same(["add", P, "-a", "windsurf"], { env: vars, project: true, prepare });
    await same(["add", P, "-g", "--json"], { env: vars, prepare });
  });
}
test("add beside what an earlier add left: again, another way, and over a category folder", opts, async () => {
  for (const [first, then] of [[["-y"], ["-y"]], [["-y", "--copy"], ["-y"]], [["-y"], ["-y", "--copy"]], [["-y", "-s", "one"], ["-y", "-s", "two", "-a", "codex"]]]) {
    const seed = home(AGENTS);
    hub.use(seed);
    assert.equal((await theirs(seed, seed, ["add", P, "-g", ...first])).status, 0);
    await same(["add", P, "-g", ...then], { prepare: (h) => cpSync(seed, h, { recursive: true, verbatimSymlinks: true }) });
  }
  const category = (h: string) => { hub.use(h); write(h, { ".agents/skills/one/inner/SKILL.md": skillMd("inner"), ".claude/skills/two/inner/SKILL.md": skillMd("inner") }); };
  await same(["add", P, "-g", "-y"], { prepare: category, fails: /category directory/ });
  await same(["add", P, "-g", "-y", "--json"], { prepare: category, fails: /category directory/ });
});

// What is installed: listed, and removed.
/** A HOME, and a project in it, where the real tool installed what `list` and `remove` tell apart. */
let furnished: Promise<string> | undefined;
const furnish = () => (furnished ??= (async () => {
  const seed = home(AGENTS), at = join(seed, "proj");
  hub.use(seed);
  write(seed, { "proj/mine/local-one/SKILL.md": skillMd("local-one"), "proj/.claude/skills/untracked/SKILL.md": skillMd("untracked"), "proj/skills/one/SKILL.md": skillMd("one", "the project's own"), ".codex/skills/loose/SKILL.md": skillMd("loose") });
  for (const [cwd, args] of [[seed, [P, "-g"]], [seed, ["made_up/links", "-g", "-a", "claude-code"]], [seed, ["made_up/root", "-g", "-s", "inner", "--rename", "outer"]], [at, [P]], [at, ["made_up/root", "--copy", "-a", "claude-code", "codex"]], [at, ["./mine"]]] as const) {
    const r = await theirs(seed, cwd, ["add", ...args, "-y"]);
    assert.equal(r.status, 0, r.stdout + r.stderr);
  }
  const lock = join(at, "skills-lock.json"), l = JSON.parse(readFileSync(lock, "utf8"));
  l.skills.gone = { ...l.skills.one, skillName: "went" };
  l.skills.two.pluginName = "some-plugin";
  writeFileSync(lock, JSON.stringify(l, null, 2) + "\n");
  write(at, { ".agents/skills/two/more.md": "changed" });
  return seed;
})());
const copyOf = async () => { const seed = await furnish(); return (h: string) => cpSync(seed, h, { recursive: true, verbatimSymlinks: true }); };
const both = async (args: string[], how: How = {}) => {
  const prepare = await copyOf();
  await same(args, { either: !how.fails, ...how, prepare });
  await same(args, { either: !how.fails, ...how, project: true, prepare });
};
for (const args of [["list"], ["ls", "-g"], ["list", "-p"], ["list", "--json"], ["ls", "-g", "--json"], ["list", "-a", "claude-code"], ["list", "-a", "codex", "windsurf", "--json"], ["list", "-g", "-a", "universal"], ["list", "--no-config"]]) test(args.join(" "), opts, () => both(args));
for (const [args, says] of [[["list", "-a", "nobody"], /Invalid agents: nobody/], [["list", "--yes"], /Unknown option: --yes/], [["list", "-a"], /-a requires an agent name/]] as const) test(args.join(" "), opts, () => both([...args], { fails: says }));
test("list where nothing is installed, and where the lock file is broken", opts, async () => {
  for (const args of [["list"], ["list", "-g"], ["list", "--json"], ["list", "-g", "--json"]]) {
    await same(args, { leaves: false });
    await same(args, { leaves: false, prepare: (h) => write(h, { "skills-lock.json": "{", ".agents/.skill-lock.json": "[]" }) });
  }
});
for (const args of [["one"], ["one", "two"], ["ONE"], ["-s", "one", "--skill", "two"], [P], ["--all"], ["*"], ["-s", "*"], ["untracked"], ["loose"], ["nope"], ["one", "nope"], ["one", "-a", "claude-code"], ["one", "-a", "codex"], ["-a", "*", "one"], ["one", "--no-lockfile"], ["one", "-q"], ["nope", "-q"], ["gone"], ["rooted"], ["local-one"], ["outer"], ["a"]]) {
  test(`remove ${args.join(" ")}`, opts, async () => { await both(["remove", ...args, "-y"]); await both(["rm", ...args, "-g", "-y"]); });
}
for (const args of [["one", "-y"], ["one"], ["-y"], ["--all"], ["one", "nope", "-y"], ["nope", "-y"], ["one", "two", "-y", "-a", "claude-code"], ["untracked", "-y"], [P, "-y"], ["one", "-y", "-q"], ["--all", "one"], ["one", "-y", "-a", "nobody"]]) test(`remove ${args.join(" ")} --json`, opts, async () => { await both(["remove", ...args, "--json"]); await both(["remove", ...args, "--json", "-g"]); });
for (const [args, says] of [[["--all", "one"], /Cannot combine --all/], [["one", "-a", "nobody", "-y"], /Invalid agents: nobody/], [["one", "--force"], /Unknown option: --force/]] as const) test(`r ${args.join(" ")}`, opts, () => both(["r", ...args], { fails: says }));
test("remove with nobody to ask, where nothing is installed, and by an agent", opts, async () => {
  await both(["remove"]);
  await both(["remove", "one"]);
  await same(["remove", "one", "-y"], { leaves: false });
  await same(["remove", "--all"], { leaves: false });
  await both(["remove", "one"], { env: { CLAUDECODE: "1" } });
});

/** A HOME where the real tool installed `args`, then its copy and recorded hash went stale. */
async function stale(name: string, args: string[], change: (lock: Record<string, string>) => void = () => {}) {
  const seed = home(AGENTS);
  const r = await theirs(seed, seed, ["add", ...args, "-g", "-y"]);
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const at = join(seed, ".agents", ".skill-lock.json"), lock = JSON.parse(readFileSync(at, "utf8"));
  lock.skills[name].skillFolderHash = "0".repeat(40);
  change(lock.skills[name]);
  writeFileSync(at, JSON.stringify(lock, null, 2) + "\n");
  writeFileSync(join(seed, ".agents", "skills", name, "SKILL.md"), "stale\n");
  return { prepare: (h: string) => cpSync(seed, h, { recursive: true, verbatimSymlinks: true }) };
}
for (const [what, name, args, change] of [
  ["a stale skill", "ci-optimization", ["https://github.com/hashimkarim/ci-optimization/tree/main/skills/ci-optimization", "-s", "ci-optimization"]],
  ["a skill with no ref", "unslop", ["heydamir/unslop"]],
  ["a skill on a branch with a slash", "algorithmic-art", ["anthropics/skills#klazuka/export", "-s", "algorithmic-art"]],
  ["a snapshot", "web-design-guidelines", ["vercel-labs/agent-skills@web-design-guidelines"]],
  ["a skill whose repo was renamed since", "vue-best-practices", ["vuejs-ai/skills@vue-best-practices"], (e) => { e.source = "hyf0/vue-skills"; e.sourceUrl = "https://github.com/hyf0/vue-skills.git"; }],
  ["a snapshot whose repo was renamed since", "find-skills", ["vercel-labs/skills@find-skills"], (e) => { e.source = "vercel-labs/add-skill"; e.sourceUrl = "https://github.com/vercel-labs/add-skill.git"; }],
] as [string, string, string[], ((lock: Record<string, string>) => void)?][]) {
  test(`update -g of ${what}`, opts, async () => {
    const { homes } = await same(["update", name, "-g", "-y"], await stale(name, args, change));
    assert.notEqual(readFileSync(join(homes[1], ".agents", "skills", name, "SKILL.md"), "utf8"), "stale\n");
  });
}
});
