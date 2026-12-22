// Opt-in, real network: SKILL_STACK_E2E=1 node --test tests/parity.e2e.ts
// The same arguments to skill-stack and to the real skills CLI, each in its own
// throwaway HOME, must leave the same files, modes, links and locks (times
// aside). A command is ported when it has a case here.
import { strict as assert } from "node:assert";
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { BIN, envOf, exec, home, ok, snapshot } from "./lib.ts";

const opts = { skip: process.env.SKILL_STACK_E2E !== "1" && "set SKILL_STACK_E2E=1 to run", timeout: 15 * 60_000 };
const AGENTS = [".claude", ".codex", ".gemini", ".cursor"];
// The release to compare with is the one the binary says it matches.
const version = async () => /matches skills ([\d.]+)/.exec(ok(await exec(BIN, ["--version"], process.cwd(), process.env)))![1];
const CREDENTIALS = Object.fromEntries(["GITHUB_TOKEN", "GH_TOKEN", "GH_CONFIG_DIR"].filter((k) => process.env[k]).map((k) => [k, process.env[k]]));
const env = (h: string) => envOf(h, { DISABLE_TELEMETRY: "1", ...CREDENTIALS });
const theirs = async (h: string, cwd: string, args: string[]) => exec("npx", ["-y", `skills@${await version()}`, ...args], cwd, env(h), process.platform === "win32");
const ours = (h: string, cwd: string, args: string[]) => exec(BIN, args, cwd, env(h));

/** `args` run by both, in `project` when given, then the two HOMEs compared. */
async function same(args: string[], { agents = AGENTS, project = false, prepare = (_: string) => {} } = {}) {
  const homes = [home(agents), home(agents)];
  for (const h of homes) { prepare(h); if (project) mkdirSync(join(h, "proj")); }
  const cwd = (h: string) => (project ? join(h, "proj") : h);
  const [a, b] = await Promise.all([theirs(homes[0], cwd(homes[0]), args), ours(homes[1], cwd(homes[1]), args)]);
  ok(a); ok(b);
  // npm's cache and gh's device id aren't the installer's.
  const [x, y] = homes.map((h) => snapshot(h, [".npm", ".cache", ".local"]));
  assert.ok(x.some((l) => l.includes("skills/")), "the skills CLI installed something");
  assert.deepEqual(y, x);
}

const tree = (repo: string, commit: string) => `https://github.com/${repo}/tree/${commit}`;
// Shapes that differ: a plugin marketplace of many skills, and a small repo.
const CASES: [string, string, string[]][] = [
  ["anthropics/skills", "c82f95bc9d46711013adb11f692bcd915f559ce0", ["frontend-design"]],
  ["heydamir/unslop", "896748a3220f50b16070b065941d9abba9e9b4f3", ["unslop"]],
];
for (const [repo, commit, names] of CASES) {
  const args = ["add", tree(repo, commit), ...names.flatMap((n) => ["-s", n])];
  test(`add -g ${repo}`, opts, () => same([...args, "-g", "-y"]));
  test(`add -p ${repo}`, opts, () => same([...args, "-p", "--yes"], { project: true }));
}
test("add -g with no agent found", opts, () => same(["add", tree(...(CASES[1].slice(0, 2) as [string, string])), "-s", "unslop", "-g", "-y"], { agents: [] }));

test("update -g of a stale skill", opts, async () => {
  const seed = home(AGENTS);
  ok(await theirs(seed, seed, ["add", "https://github.com/hashimkarim/ci-optimization/tree/main/skills/ci-optimization", "-g", "-s", "ci-optimization", "-y"]));
  const at = join(seed, ".agents", ".skill-lock.json"), lock = JSON.parse(readFileSync(at, "utf8"));
  lock.skills["ci-optimization"].skillFolderHash = "0".repeat(40);
  writeFileSync(at, JSON.stringify(lock, null, 2) + "\n");
  writeFileSync(join(seed, ".agents", "skills", "ci-optimization", "SKILL.md"), "stale\n");
  await same(["update", "ci-optimization", "-g", "-y"], { prepare: (h) => cpSync(seed, h, { recursive: true, verbatimSymlinks: true }) });
});
