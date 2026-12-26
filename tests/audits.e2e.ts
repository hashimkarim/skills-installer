// What skills.sh's security audits say, shown and asked about as the real
// skills CLI does. Opt-in: see parity.e2e.ts.
import { strict as assert } from "node:assert";
import { before, describe, test } from "node:test";
import { AGENTS, from, type How, lay, opts, same } from "./both.ts";
import { type Files, home, Hub, skillMd, write } from "./lib.ts";
import { type Answer, Net } from "./net.ts";

const hub = new Hub(), web = new Net();
const safe = { ath: { risk: "safe" }, socket: { alerts: 0, risk: "safe" }, snyk: { risk: "low" } };
const AUDITS: Record<string, unknown> = {
  "o/safe": { one: safe, two: safe }, "o/mixed": { one: safe, two: { ath: { risk: "medium", analyzedAt: "x" }, socket: { alerts: 3, risk: "high" }, snyk: { risk: "critical" } } },
  "o/part": { one: { snyk: { risk: "unknown" } }, two: {} }, "o/empty": {}, "o/moves": { m: { ath: { risk: "critical" }, socket: { alerts: 1, risk: "low" } } }, "vercel-labs/snap": { one: { socket: { alerts: 2, risk: "medium" } } },
};
const DETAIL: Record<string, object> = {
  "two": { audits: [{ slug: "snyk", provider: "Snyk", status: "fail", summary: `${"It asks for a token and sends it on, ".repeat(5)}\u001b[31m\nand more.`, riskLevel: "CRITICAL", categories: ["DATA_EXFILTRATION", "prompt_injection", ""] }, { slug: "agent-trust-hub", provider: "Gen", status: "pass", summary: "Fine", riskLevel: "SAFE" }, { slug: "nobody" }] },
  "m": { audits: [{ slug: "socket", status: "warn", summary: "An alert" }] },
};
const seeds: Record<string, string> = {};
/** Telemetry isn't turned off here, so the audits are on; nothing leaves this machine, as `web` answers for everybody. */
const on = { DISABLE_TELEMETRY: "", DO_NOT_TRACK: "" };
const run = (name: string, args: string[], { prepare = () => {}, ...how }: How = {}) => test(`${args.join(" ")}${name && ` ${name}`}`, opts, () => same(args, { either: true, leaves: false, ...how, env: { ...web.env, ...on, ...how.env }, prepare: (h) => { hub.use(h); prepare(h); } }));
const settings = (text: string) => (h: string) => write(h, { ".config/skills/config.yaml": text });

before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub, { visible: (r) => r !== "o/hidden", refuse: undefined });
  const pack: Files = { "skills/one/SKILL.md": skillMd("one"), "skills/two/SKILL.md": skillMd("two") };
  for (const n of ["o/safe", "o/mixed", "o/part", "o/empty", "o/down", "o/odd", "o/hidden", "vercel-labs/snap"]) await hub.repo(n, pack);
  await hub.repo("o/moves", { "skills/m/SKILL.md": skillMd("m"), "skills/n/SKILL.md": skillMd("n") });
  const github = web.hosts["skills.sh"];
  web.hosts["skills.sh"] = (url, headers): Answer | Promise<Answer> => {
    const m = /^\/api\/v1\/skills\/audit\/(.+)\/([^/]+)$/.exec(url.pathname);
    return m ? (DETAIL[m[2]] ? { body: DETAIL[m[2]] } : undefined) : github(url, headers);
  };
  web.hosts["www.skills.sh"] = (url) => { const s = url.searchParams.get("source")!; return url.pathname !== "/tele/audit" ? undefined : s === "o/down" ? { status: 500 } : s === "o/odd" ? { body: "{" } : { body: AUDITS[s] ?? {} }; };
  seeds.moves = home(AGENTS); hub.use(seeds.moves);
  await lay(seeds.moves, [{ args: ["add", "o/moves", "-y"], project: true }, { args: ["add", "o/moves", "-y", "-g"] }], web.env);
  await hub.commit("o/moves", { "skills/m/SKILL.md": skillMd("m", "newer"), "skills/n/SKILL.md": skillMd("n", "newer") });
});

describe("add", { concurrency: 8 }, () => {
  for (const repo of ["o/safe", "o/mixed", "o/part", "o/empty", "o/down", "o/odd", "o/hidden", "vercel-labs/snap"]) for (const more of [[], ["--json"], ["-q"]]) run("", ["add", repo, "-g", "-y", ...more]);
  for (const more of [["-s", "one"], ["--bypass-audit"], ["--audit"], ["--audit", "--bypass-audit"], ["-l"], ["-s", "two", "--rename", "deux"], ["--no-telemetry"], ["--no-telemetry", "--audit"]]) run("", ["add", "o/mixed", "-g", "-y", ...more]);
  run("in colour", ["add", "o/mixed", "-g", "-y"], { env: { FORCE_COLOR: "1" } });
  run("shown", ["add", "o/mixed", "-g", "-y"], { says: /Security Risk Assessments[\s\S]*Critical[\s\S]*Review before installing/ });
  run("with telemetry off", ["add", "o/mixed", "-g", "-y"], { env: { DISABLE_TELEMETRY: "1" } });
  run("with telemetry off", ["add", "o/mixed", "-g", "-y", "--audit"], { env: { DO_NOT_TRACK: "1" } });
  run("with telemetry not off", ["add", "o/mixed", "-g", "-y"], { env: { DISABLE_TELEMETRY: "false", DO_NOT_TRACK: " 0 " } });
  for (const text of ["audit: false\n", "audit: true\ntelemetry: false\n", "audit:\n  exclude: [O/Mixed]\n", "audit:\n  exclude: ['o/mixed@two']\n", "audit:\n  exclude: ['o/mixed@*']\n", "audit:\n  enabled: false\n  exclude: ['o/x']\n", "telemetry: false\n"]) for (const more of [[], ["--audit"]]) run(`with ${JSON.stringify(text)}`, ["add", "o/mixed", "-g", "-y", ...more], { prepare: settings(text) });
  test("nothing went anywhere but here", opts, () => assert.ok(web.asked.some((a) => a.startsWith("https://www.skills.sh/tele/audit?source=o%2Fmixed"))));
});

describe("update and the rest", { concurrency: 8 }, () => {
  const prepare = (h: string) => from(seeds.moves)(h);
  for (const args of [["update", "-g"], ["update", "-g", "-y"], ["update", "-y", "-p"], ["update", "m", "-g", "-y"], ["update", "n", "-g", "-y"], ["update", "-g", "-y", "--bypass-audit"], ["update", "-g", "-y", "--audit"], ["check", "-g"], ["update", "-g", "-y", "--no-telemetry"]]) for (const project of args.includes("-p") ? [true] : [false]) run("", args, { prepare, project });
  run("shown", ["update", "-g", "-y"], { prepare, says: /SKILLS_AUDIT_FLAGGED/ });
  run("in colour", ["update", "-g", "-y"], { prepare, env: { FORCE_COLOR: "1" } });
  run("with m left out", ["update", "-g", "-y"], { prepare: (h) => { prepare(h); settings("audit:\n  exclude: ['o/moves@m']\n")(h); } });
  run("", ["install", "--force"], { prepare, project: true });
  run("", ["update", "-g", "--discover", "-y"], { prepare });
});
