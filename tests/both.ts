// Runs the same arguments through skills-installer and the real skills CLI, each in
// its own throwaway HOME, and compares what they print and what they leave.
import { strict as assert } from "node:assert";
import { cpSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { BIN, envOf, exec, home, realPackage, said, snapshot } from "./lib.ts";

export const opts = { skip: process.env.SKILLS_INSTALLER_E2E !== "1" && "set SKILLS_INSTALLER_E2E=1 to run", timeout: 15 * 60_000 };
export const AGENTS = [".claude", ".codex", ".gemini", ".cursor"];
const CREDENTIALS = Object.fromEntries(["GITHUB_TOKEN", "GH_TOKEN", "GH_CONFIG_DIR"].filter((k) => process.env[k]).map((k) => [k, process.env[k]]));
type Env = NodeJS.ProcessEnv;
/** With a stand-in for the web, no credentials: `gh` would take them to the real one. */
const env = (h: string, extra: Env = {}) => envOf(h, { DISABLE_TELEMETRY: "1", ...(extra.SKILLS_INSTALLER_NET_BASE ? {} : CREDENTIALS), ...extra });
export const theirs = async (h: string, cwd: string, args: string[], extra?: Env) => exec(process.execPath, [join(await realPackage(), "bin", "cli.mjs"), ...args], cwd, env(h, extra));
export const ours = (h: string, cwd: string, args: string[], extra?: Env) => exec(BIN, args, cwd, env(h, extra));

/** The first line where two texts part, with a little around it. */
function alike(ours: string, theirs: string, what: string) {
  if (ours === theirs) return;
  const [x, y] = [ours, theirs].map((t) => t.split("\n")), at = x.findIndex((l, i) => l !== y[i]), i = at < 0 ? x.length : at;
  const near = (l: string[]) => l.slice(Math.max(0, i - 3), i + 6).join("\n");
  assert.fail(`${what} differs at line ${i + 1}\n--- theirs\n${near(y)}\n--- ours\n${near(x)}`);
}

/** The real one looks through folders and copies files several at once, so warnings that follow each other come in no order (see docs/parity.md). */
const settled = (t: string) => t.replace(/(?:^\[SKILLS_\w+\] .*\n)+/gm, (l) => l.split(/^/m).sort().join(""))
  .replace(/(?:^[│|]\n[▲!]  \[SKILLS_\w+\] .*\n(?:[│|]  .*\n)*)+/gm, (l) => l.split(/^(?=[│|]\n[▲!])/m).sort().join(""));

export type How = {
  agents?: string[]; project?: boolean; env?: Env; prepare?: (home: string) => void;
  /** Both must fail, and both must say this. */
  fails?: RegExp;
  /** Whichever way it ends, they must both end so. */
  either?: boolean;
  /** Both must print this. */
  says?: RegExp;
  /** What must be left behind, so that two empty results don't pass for sameness. Default: some skill. */
  leaves?: RegExp | false;
  /** Puts what the real tool prints in no fixed order in one. */
  tidy?: (text: string) => string;
  /** Why what they print isn't compared. */
  words?: string;
};
/** `args` run by both, in `project` when given, then the two HOMEs compared. */
export async function same(args: string[], { agents = AGENTS, project = false, prepare = () => {}, env, fails, says, leaves = /skills\//, words, either, tidy = (t) => t }: How = {}) {
  const homes = [home(agents), home(agents)];
  for (const h of homes) { prepare(h); mkdirSync(join(h, "proj"), { recursive: true }); }
  const cwd = (h: string) => (project ? join(h, "proj") : h);
  const [a, b] = await Promise.all([theirs(homes[0], cwd(homes[0]), args, env), ours(homes[1], cwd(homes[1]), args, env)]);
  const both = `${args.join(" ")}\n--- theirs (${a.status})\n${a.stdout}${a.stderr}\n--- ours (${b.status})\n${b.stdout}${b.stderr}`;
  if (!either) assert.equal(a.status, fails ? 1 : 0, both);
  assert.equal(b.status, a.status, both);
  for (const r of [fails, says]) if (r) for (const x of [a, b]) assert.match(x.stdout + x.stderr, r, both);
  // npm's cache and gh's device id aren't the installer's.
  const [x, y] = homes.map((h) => snapshot(h, [".npm", ".cache", ".local"]));
  if (leaves && !fails) assert.ok(x.some((l) => leaves.test(l)), `the skills CLI left nothing\n${both}`);
  assert.deepEqual(y, x, both);
  if (!words) for (const k of ["stdout", "stderr"] as const) alike(tidy(settled(said(b[k], homes[1]))), tidy(settled(said(a[k], homes[0]))), `${args.join(" ")}: ${k}`);
  return { theirs: a, ours: b, homes };
}

/** For `tidy`: of an error the real tool didn't expect, what Node says without where in the code it was (see docs/parity.md). */
export const uncaught = (t: string) => (/\nNode\.js v[\d.]+\s*$/.test(t) ? `${/^Error: .*$/m.exec(t)![0]}\n` : t);

/** Starts a case where `seed` (a HOME a case made ready) left off. */
export const from = (seed: string) => (h: string) => cpSync(seed, h, { recursive: true, verbatimSymlinks: true });
/** Lays a HOME out with the real tool: `args` run in HOME, or in the project in it when `project`. */
export async function lay(seed: string, runs: { args: string[]; project?: boolean }[], env?: NodeJS.ProcessEnv) {
  mkdirSync(join(seed, "proj"), { recursive: true });
  for (const { args, project } of runs) {
    const r = await theirs(seed, project ? join(seed, "proj") : seed, args, env);
    assert.equal(r.status, 0, `${args.join(" ")}\n${r.stdout}${r.stderr}`);
  }
  return seed;
}
