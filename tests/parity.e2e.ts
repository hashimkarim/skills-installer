// Opt-in, real network: SKILL_STACK_E2E=1 node --test tests/parity.e2e.ts
// The same arguments to skill-stack and to the real skills CLI, each in its own
// throwaway HOME, must end with the same exit code and leave the same files,
// modes, links and locks (times aside). A command is ported when it has a case
// here. Repos made up for a case are real git repos on this machine, which git
// is told to find at github.com; the others are GitHub's own.
import { strict as assert } from "node:assert";
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { before, test } from "node:test";
import { BIN, envOf, exec, home, Hub, realPackage, skillMd, snapshot } from "./lib.ts";

const opts = { skip: process.env.SKILL_STACK_E2E !== "1" && "set SKILL_STACK_E2E=1 to run", timeout: 15 * 60_000 };
const AGENTS = [".claude", ".codex", ".gemini", ".cursor"];
const CREDENTIALS = Object.fromEntries(["GITHUB_TOKEN", "GH_TOKEN", "GH_CONFIG_DIR"].filter((k) => process.env[k]).map((k) => [k, process.env[k]]));
type Env = NodeJS.ProcessEnv;
const env = (h: string, extra: Env = {}) => envOf(h, { DISABLE_TELEMETRY: "1", ...CREDENTIALS, ...extra });
const theirs = async (h: string, cwd: string, args: string[], extra?: Env) => exec(process.execPath, [join(await realPackage(), "bin", "cli.mjs"), ...args], cwd, env(h, extra));
const ours = (h: string, cwd: string, args: string[], extra?: Env) => exec(BIN, args, cwd, env(h, extra));

type How = {
  agents?: string[]; project?: boolean; env?: Env; prepare?: (home: string) => void;
  /** Both must fail, and both must say this. */
  fails?: RegExp;
  /** Both must print this. */
  says?: RegExp;
  /** What must be left behind, so that two empty results don't pass for sameness. Default: some skill. */
  leaves?: RegExp | false;
};
/** `args` run by both, in `project` when given, then the two HOMEs compared. */
async function same(args: string[], { agents = AGENTS, project = false, prepare = () => {}, env, fails, says, leaves = /skills\// }: How = {}) {
  const homes = [home(agents), home(agents)];
  for (const h of homes) { prepare(h); mkdirSync(join(h, "proj"), { recursive: true }); }
  const cwd = (h: string) => (project ? join(h, "proj") : h);
  const [a, b] = await Promise.all([theirs(homes[0], cwd(homes[0]), args, env), ours(homes[1], cwd(homes[1]), args, env)]);
  const both = `${args.join(" ")}\n--- theirs (${a.status})\n${a.stdout}${a.stderr}\n--- ours (${b.status})\n${b.stdout}${b.stderr}`;
  assert.equal(a.status, fails ? 1 : 0, both);
  assert.equal(b.status, a.status, both);
  for (const r of [fails, says]) if (r) for (const x of [a, b]) assert.match(x.stdout + x.stderr, r, both);
  // npm's cache and gh's device id aren't the installer's.
  const [x, y] = homes.map((h) => snapshot(h, [".npm", ".cache", ".local"]));
  if (leaves && !fails) assert.ok(x.some((l) => leaves.test(l)), `the skills CLI left nothing\n${both}`);
  assert.deepEqual(y, x, both);
  return { theirs: a, ours: b, homes };
}

const tree = (repo: string, commit: string) => `https://github.com/${repo}/tree/${commit}`;
// Shapes that differ: a plugin marketplace of many skills, and a small repo.
const CASES: [string, string, string[]][] = [
  ["anthropics/skills", "c82f95bc9d46711013adb11f692bcd915f559ce0", ["frontend-design"]],
  ["heydamir/unslop", "896748a3220f50b16070b065941d9abba9e9b4f3", ["unslop"]],
];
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
test("a repo that isn't there fails", opts, async () => { await same(["add", "hashimkarim/no-such-repo-here", "-g", "-y"], { fails: /Could not access https:\/\/github\.com\/hashimkarim\/no-such-repo-here\.git/ }); });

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
  // The tool finds nothing at a path that holds links: it turns git's sparse checkout off, which checks nothing out.
  [["made_up/links/skills/a"], { fails: /No valid skills found/ }],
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
  await same(["add", `${P}#${"0".repeat(40)}`, "-g", "-y"], { prepare, fails: /Failed to clone/ });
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
