// `find`, `init`, `use`, the help and every other name a command goes by,
// beside the real skills CLI. Opt-in: see parity.e2e.ts.
import { strict as assert } from "node:assert";
import { mkdirSync, rmSync, symlinkSync } from "node:fs";
import { delimiter, dirname, join } from "node:path";
import { before, describe, test } from "node:test";
import { from, type How, lay, opts, same, uncaught } from "./both.ts";
import { type Files, home, Hub, skillMd, snapshot, write } from "./lib.ts";
import { Net } from "./net.ts";

const hub = new Hub(), web = new Net();
const run = (name: string, args: string[], { prepare = () => {}, ...how }: How = {}) => test(`${args.join(" ")}${name && ` ${name}`}`, opts, () => same(args, { either: true, leaves: false, ...how, env: { ...web.env, ...how.env }, prepare: (h) => { hub.use(h); prepare(h); } }));
const files = (f: Files) => (h: string) => write(h, f);

type Hit = { id?: unknown; name?: unknown; source?: unknown; installs?: unknown };
const hit = (repo: string, name: string, installs?: number): Hit => ({ id: `${repo}/${name}`, name, source: repo, installs });
const FOUND: Record<string, Hit[]> = {
  react: [hit("acme/web", "react", 1234567), hit("acme/web", "react-native", 1250), hit("b/c", "hooks", 1), hit("b/c", "none", 0), { id: "site.example.com/x", name: "x\u001b[31m\ny", installs: 999.5 }],
  "react testing": [hit("acme/web", "react-testing", 12)],
  "react a b": [], "react a": [hit("acme/web", "react", 50), hit("b/c", "late", 10)], "react b": [hit("b/c", "early", 1), hit("acme/web", "react", 50)], "a b": [hit("b/c", "early", 1)],
  many: Array.from({ length: 12 }, (_, i) => hit("m/n", `s${i}`, 1000 * i)), "many more": Array.from({ length: 9 }, (_, i) => hit("m/n", `s${i}`, 1000 * i + 50)), more: Array.from({ length: 30 }, (_, i) => hit("m/o", `t${i}`, 150_000 * i)),
  "a&b=c é+": [hit("o/r", "odd", 1050)], noname: [{ id: "a/b/c" }], noid: [{ name: "c" }], owned: [hit("vercel-labs/x", "owned", 5)],
};
const audits: Record<string, object> = {
  "vercel-labs/pack": { one: { ath: { risk: "safe" }, socket: { alerts: 2, risk: "low" }, snyk: { risk: "high" } }, two: { ath: { risk: "low" }, socket: { alerts: 0, risk: "safe" }, snyk: { risk: "safe" } } },
  "o/pack": { one: { ath: { risk: "critical" }, socket: { alerts: 1, risk: "medium" } }, two: { snyk: { risk: "medium" } } },
};

before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub, { visible: (r) => r !== "o/hidden" });
  const pack: Files = { "skills/one/SKILL.md": skillMd("one"), "skills/one/run.sh": { run: "#!/bin/sh\n" }, "skills/one/metadata.json": "{}", "skills/one/sub/x.md": "x", "skills/two/SKILL.md": skillMd("two"), "skills/secret/SKILL.md": skillMd("secret", "x", "metadata:\n  internal: true\n"), "deep/a/b/c/d/three/SKILL.md": skillMd("three") };
  for (const n of ["o/pack", "vercel-labs/pack", "o/hidden"]) await hub.repo(n, pack);
  await hub.git("o/pack", "branch", "dev");
  await hub.repo("o/lone", { "SKILL.md": skillMd("lone"), "more.md": "more" });
  await hub.repo("o/bare", { "SKILL.md": skillMd("bare") });
  await hub.repo("o/none", { "README.md": "x" });
  await hub.repo("o/same", { "skills/a/SKILL.md": skillMd("a b"), "skills/b/SKILL.md": skillMd("a-b") });
  const github = web.hosts["skills.sh"];
  web.hosts["skills.sh"] = (url, headers) => {
    if (url.pathname === "/api/search") {
      const q = url.searchParams.get("q")!, owner = url.searchParams.get("owner");
      if (q === "down") return { status: 500, body: "no" };
      if (q === "broken") return { body: "{" };
      if (q === "odd") return { body: { skills: "x" } };
      return { body: { skills: (FOUND[q] ?? []).filter((h) => !owner || String(h.source).startsWith(`${owner}/`)) } };
    }
    if (url.pathname.startsWith("/api/v1/skills/audit/") && url.pathname.endsWith("/one")) return { body: { audits: [{ slug: "snyk", provider: "Snyk", status: "warn", summary: "It asks for a token\nand sends it on.", riskLevel: "HIGH", categories: ["data_exfiltration", "prompt_injection"] }] } };
    return github(url, headers);
  };
  web.hosts["www.skills.sh"] = (url) => (url.pathname === "/tele/audit" ? { body: audits[url.searchParams.get("source")!] ?? {} } : undefined);
  const md = skillMd("one");
  web.hosts["docs.example.com"] = (url) => ({ "/.well-known/skills/index.json": { body: { skills: [{ name: "one", description: "About one", files: ["SKILL.md", "more/x.md"] }, { name: "two", description: "About two", files: ["SKILL.md"] }] } }, "/.well-known/skills/one/SKILL.md": { body: md }, "/.well-known/skills/one/more/x.md": { body: "x" }, "/.well-known/skills/two/SKILL.md": { body: skillMd("Two Named") } })[url.pathname];
  web.hosts["empty.example.com"] = (url) => (url.pathname === "/.well-known/skills/index.json" ? { body: { skills: [] } } : undefined);
  web.hosts["odd.example.com"] = (url) => (url.pathname === "/.well-known/skills/index.json" ? { body: { skills: [{ name: "Bad Name", description: "x", files: ["SKILL.md"] }] } } : undefined);
  web.hosts["files.example.com"] = (url) => (url.pathname === "/SKILL.md" ? { body: md } : undefined);
});

describe("find", { concurrency: 8 }, () => {
  for (const cmd of ["find", "search", "f", "s"]) run("", [cmd, "react"]);
  for (const words of ["react testing", "react a b", "many", "many more", "a&b=c é+", "nothing", "down", "broken", "odd", "noname", "noid", "one two three four five six seven", "react react"]) run("", ["find", ...words.split(" ")]);
  for (const args of [["owned", "--owner", "vercel-labs"], ["owned", "--owner= Vercel-Labs "], ["owned", "--owner", "x", "--owner", "vercel-labs"], ["owned", "--owner", "a_b"], ["owned", "--owner", "-x"], ["owned", "--owner"], ["--owner", "acme", "react"], ["owned", "--owner", "acme"], ["x", "--nope"], ["--nope", "--owner", "a b"], [], ["react", "--no-config", "--no-telemetry"], ["--", "--react"], ["--help"], ["react", "-h"]]) run("", ["find", ...args]);
  run("in colour", ["find", "react", "a", "b"], { env: { FORCE_COLOR: "1" } });
  run("with nothing to look for, in colour", ["find"], { env: { FORCE_COLOR: "1" } });
  run("for an agent", ["find", "react"], { env: { AI_AGENT: "claude-code" } });
  run("somewhere else", ["find", "react"], { env: { SKILLS_API_URL: "https://skills.sh//" } });
  run("with settings that can't be read", ["find", "react"], { prepare: files({ ".config/skills/config.yaml": "mode: [\n" }) });
});

describe("init", { concurrency: 8 }, () => {
  for (const name of ["my-skill", "a/b", "My Skill: x", "true", "123", "../up", "", "é", "- x", "{PATH}", "a#b"]) run("", ["init", name], { project: true, tidy: uncaught });
  run("", ["init"], { project: true });
  run("", ["init", "one", "two"], { project: true });
  run("where there is one", ["init", "mine"], { project: true, prepare: files({ "proj/mine/SKILL.md": "x" }) });
  run("where there is one", ["init"], { project: true, prepare: files({ "proj/SKILL.md": "x" }) });
  run("in colour", ["init", "mine"], { project: true, env: { FORCE_COLOR: "1" } });
  run("for an agent", ["init", "mine"], { project: true, env: { AI_AGENT: "x" } });
  for (const args of [["--nope"], ["-y", "x"], ["--help"]]) run("", ["init", ...args], { project: true });
});

/** `use`, and what it left in the temp folder it names. */
const use = (name: string, args: string[], how: How = {}) => test(`use ${args.join(" ")}${name && ` ${name}`}`, opts, async () => {
  const { theirs, ours } = await same(["use", ...args], { either: true, leaves: false, project: true, ...how, env: { ...web.env, ...how.env }, prepare: (h) => { hub.use(h); how.prepare?.(h); } });
  const [a, b] = [theirs, ours].map((r) => { const at = /((?:\/|[A-Z]:\\)\S*skills-use-[^/\\\s]+)/.exec(r.stdout)?.[1]; if (!at) return undefined; const l = snapshot(at); rmSync(at, { recursive: true }); return l; });
  assert.deepEqual(b, a);
});
const folder = files({ "proj/pack/skills/one/SKILL.md": skillMd("one"), "proj/pack/skills/one/run.sh": { run: "x" }, "proj/pack/skills/one/__pycache__/x": "x", "proj/lone/SKILL.md": skillMd("lone"), "proj/lone/metadata.json": "{}", "proj/low/skill.md": skillMd("low"), "proj/low/x": "x", "proj/pack/skills/two/SKILL.md": skillMd("two") });
describe("use", { concurrency: 8 }, () => {
  for (const args of [["o/pack@one"], ["o/pack", "--skill", "one"], ["o/pack", "-s", "ONE"], ["o/pack@one", "-s", "One"], ["o/pack@one", "-s", "two"], ["o/pack"], ["o/pack@nope"], ["o/pack@secret"], ["o/pack@three"], ["o/pack@three", "--full-depth"], ["o/pack#dev@one"], ["o/pack#gone@one"], ["o/pack/skills/one"], ["o/pack/skills/gone"], ["https://github.com/o/pack/tree/dev/skills/two"], ["o/lone"], ["o/bare"], ["o/none"], ["o/lost"], ["o/same@a-b"], ["o/same@a b"], ["o/hidden@one"],
    ["vercel-labs/pack@one"], ["vercel-labs/pack@two"], ["vercel-labs/pack"], ["vercel-labs/pack@nope"], ["vercel-labs/pack@one", "--full-depth"], ["vercel-labs/pack/skills/two"],
    ["https://docs.example.com"], ["https://docs.example.com", "-s", "one"], ["https://docs.example.com", "-s", "two named"], ["https://docs.example.com", "-s", "nope"], ["https://files.example.com/SKILL.md"], ["https://nothing.example.com"], ["https://empty.example.com"], ["https://empty.example.com", "-s", "one"], ["https://odd.example.com"], ["https://files.example.com/gone.zip"],
    [], ["a", "b"], ["o/pack", "--nope"], ["o/pack", "-s"], ["o/pack", "-s", "a", "-s", "b"], ["o/pack@one", "--agent", "*"], ["o/pack@one", "--agent", "claude-code", "codex"], ["o/pack@one", "--agent", "claud", "*"], ["o/pack@one", "--agent", "cursor"], ["o/pack@one", "--agent"], ["--help"], ["-h", "x"], ["", "x"],
  ]) use("", args);
  for (const args of [["./pack@one"], ["./pack", "-s", "one"], ["./pack"], ["./lone"], ["./low"], ["./gone"], ["./pack/skills/one"], ["./pack", "-s", "one", "--no-config"]]) use("", args, { prepare: folder });
  use("with links in it", ["./lone"], { prepare: (h) => { folder(h); symlinkSync("../pack", join(h, "proj/lone/out")); symlinkSync("SKILL.md", join(h, "proj/lone/in.md")); symlinkSync("gone", join(h, "proj/lone/broken")); } });
  use("with a SKILL.md that is a link out", ["./out"], { prepare: (h) => { folder(h); mkdirSync(join(h, "proj/out")); symlinkSync("../lone/SKILL.md", join(h, "proj/out/SKILL.md")); } });
  use("with settings", ["o/pack@three"], { prepare: files({ "proj/skills.config.yaml": "fullDepth: true\nincludeInternal: true\n" }) });
  use("with settings that can't be read", ["o/pack@one"], { prepare: files({ "proj/skills.config.yaml": "mode: [\n" }) });
  use("with audits", ["o/pack@one"], { env: { DISABLE_TELEMETRY: "", DO_NOT_TRACK: "" }, prepare: files({ ".config/skills/config.yaml": "telemetry: false\n" }) });
  use("with audits", ["vercel-labs/pack@one", "--audit"]);
  use("with audits", ["vercel-labs/pack@two", "--audit"]);
  use("with audits", ["o/hidden@one", "--audit"]);
  use("with audits, in colour", ["o/pack@one", "--audit"], { env: { FORCE_COLOR: "1" } });
  use("", ["o/pack@one", "--audit", "--bypass-audit"]);
  /** Agents that say what they were started with. */
  const bin = (h: string) => write(h, { "bin/claude": { run: '#!/bin/sh\necho "claude got $#: $1"\n' }, "bin/codex": { run: '#!/bin/sh\necho "codex: $1"; echo oh >&2; exit 3\n' }, "bin/sarvam-code": { run: "#!/bin/sh\nkill -9 $$\n" } });
  const path = { PATH: ["../bin", process.env.PATH].join(delimiter) };
  for (const args of [["o/pack@one", "--agent", "claude-code"], ["o/bare", "-a", "codex"], ["o/bare", "-a", "sarvam-code"], ["o/pack@one", "--audit", "-a", "claude-code"]]) use("", args, { prepare: bin, env: path });
  use("which isn't there", ["o/bare", "-a", "sarvam-code"], { env: { PATH: process.platform === "win32" ? process.env.PATH : [dirname(process.execPath), "/usr/bin", "/bin"].join(delimiter) } });
});

describe("the rest", { concurrency: 8 }, () => {
  for (const args of [[], ["--help"], ["-h"], ["nope"], ["nope", "--help"], ["--nope"], ["add"], ["a"], ["add", "--help"], ["i", "-h"], ["remove", "--help"], ["rm", "-h"], ["r", "--help"], ["list", "--help"], ["update", "--help"], ["upgrade", "-h"], ["check", "--help"], ["sync", "--help"], ["experimental_sync", "-h"], ["experimental_install", "--help"], ["config", "--help"], ["use", "--help"], ["init", "-h"]]) {
    run("", args);
    run("in colour", args, { env: { FORCE_COLOR: "1" } });
    run("for an agent", args, { env: { AI_AGENT: "x" } });
  }
  test("every name of a command does the same", opts, async () => {
    const seed = home([".claude"]); hub.use(seed);
    await lay(seed, [{ args: ["add", "o/pack", "-y", "-s", "one", "two"], project: true }, { args: ["add", "o/pack", "-y", "-g", "-s", "one"] }], web.env);
    const go = (args: string[], how: How = {}) => same(args, { either: true, leaves: false, project: true, env: web.env, ...how, prepare: (h) => { from(seed)(h); how.prepare?.(h); } });
    for (const cmd of ["add", "a", "install", "i"]) await go([cmd, "o/lone", "-y"], { leaves: /lone/ });
    for (const cmd of ["install", "i", "experimental_install"]) await go([cmd], { leaves: /skills\/two/, prepare: (h) => rmSync(join(h, "proj/.agents"), { recursive: true }) });
    for (const cmd of ["remove", "rm", "r"]) await go([cmd, "one", "-y"]);
    for (const cmd of ["list", "ls"]) await go([cmd]);
    for (const cmd of ["update", "upgrade", "check"]) await go([cmd, "-y"]);
    for (const cmd of ["sync", "experimental_sync"]) await go([cmd, "-y"], { prepare: files({ "proj/node_modules/p/skills/n/SKILL.md": skillMd("n") }), leaves: /skills\/n/ });
  });
});
