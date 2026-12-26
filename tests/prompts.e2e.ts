// Every question the real skills CLI asks, asked by both in a terminal and
// answered with the same keys: what is on screen before each key, and what is
// left at the end. Opt-in: see parity.e2e.ts. Needs Python, for a terminal, and
// on Windows pywinpty and pyte.
import { strict as assert } from "node:assert";
import { mkdirSync } from "node:fs";
import { delimiter, join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, from, lay, opts as slow } from "./both.ts";
import { BIN, envOf, exec, type Files, home, Hub, ok, realPackage, said, skillMd, snapshot, temp, write, zip } from "./lib.ts";
import { Net } from "./net.ts";
import { Screen } from "./screen.ts";

const WIN = process.platform === "win32", opts = slow;
const hub = new Hub(), web = new Net();
const UP = "\x1b[A", DOWN = "\x1b[B", LEFT = "\x1b[D", ENTER = "\r", ESC = "\x1b", CTRL_C = "\x03", BACK = "\x7f", SPACE = " ";
/** What to type, or what must have come since the last key and then what to type. A pair of numbers: the terminal's new size. */
type Step = string | [see: string, keys: string | [number, number]];
type Ask = { agents?: string[]; project?: boolean; prepare?: (h: string) => void; env?: NodeJS.ProcessEnv; cols?: number; rows?: number; leaves?: RegExp; tidy?: (t: string) => string };

/** Wide enough for a path in the temporary folder, which is a long one on Windows. */
const WIDE = WIN ? 160 : 100;
const AT_ONCE = WIN ? 3 : 6;
const PTY = join(import.meta.dirname, "terminal.py");
async function type(argv: string[], h: string, steps: Step[], { project = true, env = {}, cols = WIDE, rows = 60, tidy = (t) => t }: Ask) {
  const job = { argv, cwd: project ? join(h, "proj") : h, env: { ...envOf(h, { DISABLE_TELEMETRY: "1", TERM: "xterm-256color", ...web.env, ...env }) }, cols, rows, steps: steps.map((s) => (typeof s === "string" ? ["", s] : s)) };
  const { out, typed, code } = JSON.parse(ok(await exec(WIN ? "python" : "python3", ["-X", "utf8", PTY, JSON.stringify(job)], h, process.env))) as { out: string[]; typed: number; code: number | null };
  const screen = new Screen(cols, rows);
  return { code, typed, shown: out.map((t, i) => {
    const shown = tidy(said(screen.write(t).show(), h)), keys = steps[i]?.[1];
    if (Array.isArray(keys)) screen.resize(...keys);
    return shown;
  }) };
}
const ask = (name: string, args: string[], steps: Step[], how: Ask = {}) => test(`${args.join(" ")}: ${name}`, opts, async () => {
  const homes = [home(how.agents ?? AGENTS), home(how.agents ?? AGENTS)];
  for (const h of homes) { hub.use(h); mkdirSync(join(h, "proj"), { recursive: true }); how.prepare?.(h); }
  const [a, b] = await Promise.all([[process.execPath, join(await realPackage(), "bin", "cli.mjs")], [BIN]].map((cmd, i) => type([...cmd, ...args], homes[i], steps, how)));
  a.shown.forEach((t, i) => assert.equal(b.shown[i], t, `${args.join(" ")}: the screen ${i < steps.length ? `before key ${i + 1}, ${JSON.stringify(steps[i])}` : "at the end"}`));
  assert.equal(a.typed, steps.length, `it ended before key ${a.typed + 1}\n${a.shown.at(-1)}`);
  assert.equal(b.typed, a.typed);
  assert.notEqual(a.code, null, `still running\n${a.shown.at(-1)}`);
  assert.equal(b.code, a.code);
  const [x, y] = homes.map((h) => snapshot(h, [".npm", ".cache", ".local"]));
  assert.deepEqual(y, x);
  if (how.leaves) assert.ok(x.some((l) => how.leaves!.test(l)), `nothing like ${how.leaves}\n${a.shown.at(-1)}`);
});

// As Windows 10 starts them. The real tool's own output isn't in question: Node does this for it.
if (WIN) test("colours in a window that starts with them off", opts, async () => {
  const h = home(), off = "import ctypes, subprocess, sys; k = ctypes.windll.kernel32; k.GetStdHandle.restype = ctypes.c_void_p; assert k.SetConsoleMode(ctypes.c_void_p(k.GetStdHandle(-11)), 3); sys.exit(subprocess.run(sys.argv[1:]).returncode)";
  const { code, shown } = await type(["python", "-c", off, BIN, "list"], h, [], { project: false });
  assert.equal(code, 0, shown.at(-1));
  assert.match(shown.at(-1)!, /^‹fg=38;5;102›No project skills found/);
});

const hidden = "metadata:\n  internal: true\n", long = "What it is for, at some length, so that it doesn't fit on one line of a terminal that is a hundred columns wide, nor quite on two of them if it goes on for long enough, which it does.";
before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  const all = (n: number): Files => Object.fromEntries(Array.from({ length: n }, (_, i) => [`skills/s${i}/SKILL.md`, skillMd(`s${i}`)]));
  await hub.repo("o/pack", { "skills/one/SKILL.md": skillMd("one"), "skills/two/SKILL.md": `---\nname: two\ndescription: ${long}\n---\nx\n`, "skills/three/SKILL.md": skillMd("three"), "skills/secret/SKILL.md": skillMd("secret", "x", hidden) });
  await hub.repo("o/lone", { "SKILL.md": skillMd("lone") });
  await hub.repo("o/many", all(20));
  await hub.repo("o/groups", { ".claude-plugin/marketplace.json": JSON.stringify({ plugins: [{ name: "first-group", source: "./a", skills: ["./x", "./y"] }, { name: "second", source: "./b", skills: ["./z"] }] }), "a/x/SKILL.md": skillMd("x"), "a/y/SKILL.md": skillMd("y"), "b/z/SKILL.md": skillMd("z"), "skills/w/SKILL.md": skillMd("w") });
  await hub.repo("vercel-labs/skills", { "skills/find-skills/SKILL.md": skillMd("find-skills") });
  await hub.repo("o/moves", { "skills/m/SKILL.md": skillMd("m"), "skills/n/SKILL.md": skillMd("n") });
  seeds.moved = home(AGENTS); hub.use(seeds.moved);
  await lay(seeds.moved, [{ args: ["add", "o/moves", "-y"], project: true }, { args: ["add", "o/moves", "-y", "-g"] }], web.env);
  await hub.commit("o/moves", { "skills/m/SKILL.md": skillMd("m", "newer") }, ["skills/n"]);
  const snapshots = web.hosts["skills.sh"];
  web.hosts["skills.sh"] = async (url, headers) => {
    if (url.pathname !== "/api/search") return url.pathname.startsWith("/api/v1/") ? undefined : snapshots(url, headers);
    const q = url.searchParams.get("q")!, l = q.startsWith("lo") ? [{ id: "o/lone/lone", name: "lone", source: "o/lone", installs: 1234 }, { id: "o/pack/one", name: "one", source: "o/pack", installs: 5 }] : q === "ma" ? Array.from({ length: 12 }, (_, i) => ({ id: `o/many/s${i}`, name: `s${i}`, source: "o/many", installs: i })) : [];
    return { body: { skills: l } };
  };
  web.hosts["www.skills.sh"] = (url) => (url.pathname === "/tele/audit" ? { body: Object.fromEntries(url.searchParams.get("skills")!.split(",").map((s) => [s, { ath: { risk: "safe" }, socket: { alerts: 1, risk: "low" }, snyk: { risk: s === "lone" || s === "m" ? "high" : "low" } }])) } : undefined);
});
const seeds: Record<string, string> = {};
/** A website that lists its skills. */
const listed = ["one", "two", "three"];
web.hosts["site.example.com"] = (url) => {
  const at = "/.well-known/skills/", name = url.pathname.slice(at.length).split("/")[0];
  if (url.pathname === `${at}index.json`) return { body: { skills: listed.map((n) => ({ name: n, description: n === "two" ? long : `About ${n}`, files: ["SKILL.md"] })) } };
  return listed.includes(name) && url.pathname.endsWith("SKILL.md") ? { body: mdOf(name) } : undefined;
};
const mdOf = (n: string) => (n === "two" ? `---\nname: two\ndescription: ${long}\n---\nx\n` : skillMd(n));
/** Notion's own `ntn`, saying what is in the files beside it. */
const NTN = temp("ntn");
write(NTN, { ntn: { run: `#!/bin/sh\ncat "$(dirname "$0")/$(printf %s "$2" | tr / _)"\n` },
  "_v1_ai_plugins": JSON.stringify({ results: [["b", "Beta Pack", "All of beta"], ["a", "Alpha", null], ["l", "Long", long]].map(([id, name, description]) => ({ id, name, version_id: `${id}-1`, description })), has_more: false, next_cursor: null }), "_v1_users_me": JSON.stringify({ bot: { workspace_name: "Acme" } }),
  ...Object.fromEntries(["a", "b", "l"].map((id) => [`_v1_ai_plugins_${id}`, JSON.stringify({ id, version_id: `${id}-1`, url: `https://notion-files.example.com/${id}.zip` })])) });
web.hosts["notion-files.example.com"] = (url) => ({ body: zip([{ path: `skills/${url.pathname[1]}1/SKILL.md`, data: Buffer.from(skillMd(`${url.pathname[1]}1`)) }, { path: `skills/${url.pathname[1]}2/SKILL.md`, data: Buffer.from(skillMd(`${url.pathname[1]}2`)) }]) });
/** Nobody is asked about find-skills. */
const settled = (h: string) => write(h, { ".agents/.skill-lock.json": JSON.stringify({ version: 3, skills: {}, dismissed: { findSkillsPrompt: true } }) });
const AGENTS_Q = "Which agents", SCOPE = "Installation scope", MODE = "Installation method", GO = "Proceed", FIND = "find-skills";

const usual: Step[] = [[SCOPE, ENTER], [AGENTS_Q, ENTER], [MODE, ENTER], [GO, ENTER]];

describe("add", { concurrency: AT_ONCE }, () => {
  // There a spinner that was on screen leaves a line behind; one that was too quick doesn't.
  ask("in GitHub's CI", ["add", "o/lone"], usual, { prepare: settled, env: { CI: "true", GITHUB_ACTIONS: "true" }, tidy: (t) => t.replace(/^(‹[^›]*›)*\n/gm, "") });
  for (const [k, env] of [["with ACCESSIBLE", { ACCESSIBLE: "1" }], ["in tmux", { TERM: "tmux", TMUX: "x" }], ["in an unknown terminal", { TERM: "vt52" }], ["in a dumb terminal", { TERM: "dumb" }], ["with FORCE_COLOR=0", { FORCE_COLOR: "0" }]] as const) ask(k, ["add", "o/lone"], usual, { prepare: settled, env });
  ask("all by the defaults, then no to find-skills", ["add", "o/lone"], [...usual, [FIND, "n"]], { leaves: /skills\/lone/ });
  ask("then yes to find-skills", ["add", "o/lone"], [...usual, [FIND, "y"]], { leaves: /skills\/find-skills/ });
  ask("then escape from find-skills", ["add", "o/lone"], [...usual, [FIND, ESC]]);
  ask("with find-skills already asked about", ["add", "o/lone"], usual, { prepare: settled });
  ask("with find-skills there", ["add", "o/lone"], usual, { prepare: (h) => write(h, { ".agents/skills/find-skills/SKILL.md": skillMd("find-skills") }) });
  ask("globally, as copies", ["add", "o/lone"], [[SCOPE, DOWN], ["", ENTER], [AGENTS_Q, ENTER], [MODE, DOWN], ["", ENTER], [GO, ENTER]], { prepare: settled });
  ask("other agents, searched for", ["add", "o/lone"], [[SCOPE, ENTER], [AGENTS_Q, DOWN], ["", SPACE], ["", DOWN], ["", SPACE], ["", UP], ["", "c"], ["", "u"], ["", "r"], ["", SPACE], ["", "zzz"], ["", BACK], ["", "\x15"], ["", BACK + BACK + BACK + BACK + BACK], ["", "\x01"], ["", "\x01"], ["", SPACE], ["", ENTER], [MODE, ENTER], [GO, ENTER]], { prepare: settled });
  ask("with the agents chosen last time", ["add", "o/lone"], usual, { prepare: (h) => write(h, { ".agents/.skill-lock.json": JSON.stringify({ version: 3, skills: {}, dismissed: { findSkillsPrompt: true }, lastSelectedAgents: ["windsurf", "claude-code", "nope"] }) }) });
  for (const scope of ["global", "project", "odd"]) ask(`where the scope chosen last time was ${scope}`, ["add", "o/lone"], usual, { prepare: (h) => write(h, { ".agents/.skill-lock.json": JSON.stringify({ version: 3, skills: {}, dismissed: { findSkillsPrompt: true }, lastSelectedScope: scope }) }) });
  ask("with only agents of the shared folder chosen last time", ["add", "o/lone"], [[SCOPE, ENTER], [AGENTS_Q, ENTER], [GO, ENTER]], { prepare: (h) => write(h, { ".agents/.skill-lock.json": JSON.stringify({ version: 3, skills: {}, dismissed: { findSkillsPrompt: true }, lastSelectedAgents: ["windsurf", "roo", "nope"] }) }) });
  ask("", ["add", "o/lone", "-g"], [[AGENTS_Q, ENTER], [MODE, ENTER], [GO, "n"]], { prepare: settled });
  ask("", ["add", "o/lone", "-p", "--copy"], [[AGENTS_Q, ENTER], [GO, LEFT], ["", ENTER]], { prepare: settled });
  ask("", ["add", "o/lone", "-a", "claude-code"], [[SCOPE, ENTER], [GO, ENTER]], { prepare: settled });
  ask("", ["add", "o/lone", "-a", "claude-code", "codex", "-g"], [[MODE, ENTER], [GO, ENTER]], { prepare: settled });
  ask("", ["add", "o/lone", "-y"], [], { prepare: settled });
  ask("with one agent", ["add", "o/lone"], [[SCOPE, ENTER], [MODE, ENTER], [GO, ENTER]], { agents: [".claude"], prepare: settled });
  ask("with no agents", ["add", "o/lone"], [["Select agents", SPACE], ["", DOWN], ["", SPACE], ["", ENTER], [SCOPE, ENTER], [MODE, ENTER], [GO, ENTER]], { agents: [], prepare: settled });
  ask("with no agents and none chosen", ["add", "o/lone"], [["Select agents", "\x01"], ["", "\x01"], ["", ENTER], ["", ESC]], { agents: [], prepare: settled });
  for (const [at, before] of [["scope", []], ["agents", usual.slice(0, 1)], ["method", usual.slice(0, 2)], ["go-ahead", usual.slice(0, 3)]] as [string, Step[]][]) for (const [k, key] of [["escape", ESC], ["ctrl-c", CTRL_C]]) ask(`${k} at the ${at}`, ["add", "o/lone"], [...before, [[SCOPE, AGENTS_Q, MODE, GO][before.length], key]], { prepare: settled });
  ask("some of the skills", ["add", "o/pack", "-g", "-a", "codex"], [["Select skills", SPACE], ["", DOWN], ["", DOWN], ["", SPACE], ["", UP], ["", SPACE], ["", ENTER], [GO, ENTER]], { prepare: settled, leaves: /skills\/two/ });
  ask("none of the skills, then escape", ["add", "o/pack", "-g", "-a", "codex"], [["Select skills", ENTER], ["", ESC]], { prepare: settled });
  ask("all of the skills", ["add", "o/pack", "-g", "-a", "codex"], [["Select skills", "\x01"], ["", ENTER], [GO, ENTER]], { prepare: settled });
  ask("ctrl-c at the skills", ["add", "o/pack"], [["Select skills", CTRL_C]], { prepare: settled });
  ask("skills that don't fit", ["add", "o/many", "-g", "-a", "codex"], [["Select skills", UP], ["", UP], ["", SPACE], ["", DOWN], ["", "s1"], ["", DOWN], ["", SPACE], ["", ENTER], [GO, ENTER]], { prepare: settled, rows: 24 });
  ask("in a narrow terminal", ["add", "o/pack", "-p"], [["Select skills", DOWN], ["", DOWN], ["", SPACE], ["", ENTER], [AGENTS_Q, DOWN], ["", ENTER], [MODE, ENTER], [GO, ENTER]], { prepare: settled, cols: 44, rows: 20 });
  ask("skills in groups", ["add", "o/groups", "-g", "-a", "codex"], [["Select skills", DOWN], ["", SPACE], ["", DOWN], ["", SPACE], ["", LEFT], ["", UP], ["", LEFT], ["", "\x1b[C"], ["", "z"], ["", SPACE], ["", BACK], ["", "\x1b[H"], ["", "\t"], ["", ENTER], [GO, ENTER]], { prepare: settled });
  ask("over one that is there", ["add", "o/pack", "-g", "-a", "codex", "-s", "one"], [[GO, ENTER]], { prepare: (h) => { settled(h); write(h, { ".agents/skills/one/SKILL.md": "mine" }); } });
  ask("with audits", ["add", "o/lone", "-g", "-a", "codex", "--audit"], [[GO, ENTER]], { prepare: settled });
  ask("with audits, in the project", ["add", "o/pack", "--audit"], [["Select skills", SPACE], ["", ENTER], ...usual], { prepare: settled });
  ask("some of a website's", ["add", "https://site.example.com", "-a", "codex"], [["Select skills", DOWN], ["", SPACE], ["", DOWN], ["", SPACE], ["", ENTER], [SCOPE, ENTER], [GO, ENTER]], { prepare: settled, leaves: /skills\/two/ });
  ask("escape at a website's", ["add", "https://site.example.com"], [["Select skills", "t"], ["", ESC]], { prepare: settled });
  // On Windows a program has to be an .exe, which the stand-in for Notion's isn't.
  const notion = { env: { PATH: `${NTN}${delimiter}${process.env.PATH}` }, prepare: settled };
  if (!WIN) ask("one of the packs", ["add", "notion", "-g", "-a", "codex"], [["Select Notion packs", SPACE], ["", ENTER], [GO, ENTER]], { ...notion, leaves: /skills\/a1/ });
  if (!WIN) ask("two packs", ["add", "notion", "-g", "-a", "codex", "--copy"], [["Select Notion packs", DOWN], ["", SPACE], ["", DOWN], ["", SPACE], ["", ENTER], [GO, ENTER]], notion);
  if (!WIN) ask("none of the packs, then escape", ["add", "notion"], [["Select Notion packs", ENTER], ["", ESC]], notion);
  ask("in an Eve project", ["add", "o/lone"], [["Detected an eve project", ENTER], ["", DOWN], ["", SPACE], ["", ENTER], [GO, ENTER]], { prepare: (h) => { settled(h); write(h, { "proj/package.json": '{"dependencies":{"eve":"1"}}', "proj/agent/instructions.md": "x", "proj/agent/subagents/helper/x": "x", "proj/agent/subagents/other/x": "x" }); } });
  ask("no to the Eve project", ["add", "o/lone"], [["Detected an eve project", "n"], ...usual], { prepare: (h) => { settled(h); write(h, { "proj/package.json": '{"dependencies":{"eve":"1"}}', "proj/agent/instructions.md": "x" }); } });
  ask("with agents ruled out by the settings", ["add", "o/lone"], usual, { prepare: (h) => { settled(h); write(h, { "proj/skills.config.yaml": "agents:\n  exclude: [codex, cursor, windsurf]\n" }); } });
  ask("without colour", ["add", "o/lone"], usual, { prepare: settled, env: { NO_COLOR: "1" } });
  ask("in a plain terminal", ["add", "o/lone"], usual, { prepare: settled, env: { TERM: "linux" } });
  ask("where an agent runs it", ["add", "o/lone"], [], { prepare: settled, env: { AI_AGENT: "claude-code" } });
  ask("in CI", ["add", "o/lone"], usual, { prepare: settled, env: { CI: "1" } });
  ask("the terminal made smaller", ["add", "o/pack", "-p"], [["Select skills", [60, 30]], ["", DOWN], ["", SPACE], ["", ENTER], [AGENTS_Q, ENTER], [MODE, ENTER], [GO, ENTER]], { prepare: settled });
});

describe("remove, update and sync", { concurrency: AT_ONCE }, () => {
  const prepare = (h: string) => from(seeds.moved)(h);
  ask("one of them", ["remove"], [["Select skills", SPACE], ["", ENTER], ["Remove ", ENTER]], { prepare });
  ask("all of them", ["remove", "-g"], [["Select skills", "a"], ["", ENTER], ["Remove ", "y"]], { prepare });
  ask("none", ["remove"], [["Select skills", ENTER], ["", DOWN], ["", SPACE], ["", ENTER], ["Remove ", "n"]], { prepare });
  ask("escape", ["remove"], [["Select skills", ESC]], { prepare });
  ask("escape at the end", ["remove", "m"], [["Remove ", ESC]], { prepare });
  ask("by name", ["remove", "m"], [["Remove ", ENTER]], { prepare });
  ask("nothing there", ["remove"], []);
  for (const [k, keys] of [["project", [ENTER]], ["global", [DOWN, ENTER]], ["both", [DOWN, DOWN, ENTER]], ["escape", [ESC]], ["ctrl-c", [CTRL_C]]] as const) ask(k, ["update"], [...keys.map((x, i): Step => [i ? "" : "Update scope", x]), ...(k === "escape" || k === "ctrl-c" ? [] : k === "both" ? [["Would you like", "n"], ["deleted upstream", "y"]] as Step[] : [["Would you like", "y"]] as Step[])], { prepare });
  ask("no to what is gone", ["update", "-g"], [["Would you like", ENTER]], { prepare });
  ask("escape at what is gone", ["update", "-g"], [["Would you like", ESC]], { prepare });
  ask("by name", ["update", "m"], [["Would you like", ENTER], ["deleted upstream", ENTER]], { prepare });
  for (const args of [["check"], ["check", "-g"], ["update", "-y"]]) ask("", args, [], { prepare });
  ask("nothing there", ["update"], [["Update scope", ENTER]]);
  ask("no to a flagged one", ["update", "-g", "m", "--audit"], [["Would you like", ENTER], ["anyway?", ENTER]], { prepare });
  ask("yes to a flagged one", ["update", "-g", "m", "--audit"], [["Would you like", ENTER], ["anyway?", "y"]], { prepare });
  const pkg = (h: string) => write(h, { "proj/package.json": '{"dependencies":{"p":"1"}}', "proj/node_modules/p/package.json": '{"name":"p","version":"1.0.0"}', "proj/node_modules/p/skills/one/SKILL.md": skillMd("one") });
  ask("yes", ["sync"], [[AGENTS_Q, ENTER], ["Proceed", ENTER]], { prepare: pkg, leaves: /skills\/one/ });
  ask("no", ["sync"], [[AGENTS_Q, ENTER], ["Proceed", "n"]], { prepare: pkg });
  ask("escape", ["sync"], [[AGENTS_Q, ESC]], { prepare: pkg });
  ask("", ["sync", "-a", "claude-code"], [["Proceed", ENTER]], { prepare: pkg });
  ask("", ["install"], [], { prepare });
  const old = (h: string) => write(h, { "proj/.codex/skills/one/SKILL.md": skillMd("one"), "proj/.codex/skills/two/SKILL.md": skillMd("two") });
  ask("yes", ["migrate", "--all"], [["Apply 2", ENTER]], { prepare: old, leaves: /\.agents\/skills\/two/ });
  ask("no", ["migrate", "--all"], [["Apply 2", "n"]], { prepare: old });
  ask("escape", ["migrate", "--all"], [["Apply 2", ESC]], { prepare: old });
  ask("where an agent runs it", ["migrate", "--all"], [["Apply 2", ENTER]], { prepare: old, env: { AI_AGENT: "claude-code" } });
  ask("", ["migrate", "--all", "-y"], [], { prepare: old });
  ask("on a terminal", ["update", "-g", "-y", "--json"], [], { prepare });
});

describe("find and use", { concurrency: AT_ONCE }, () => {
  ask("typed, picked and installed", ["find"], [["Search skills", "l"], ["", "o"], ["1.2K", DOWN], ["", UP], ["", ENTER], ...usual], { prepare: settled });
  ask("nothing found, then escape", ["find"], [["Search skills", "x"], ["", "y"], ["No skills", BACK], ["", ESC]], { prepare: settled });
  ask("nothing found, then enter", ["f"], [["Search skills", "xy"], ["No skills", ENTER]], { prepare: settled });
  ask("more than fit, then ctrl-c", ["search"], [["Search skills", "ma"], ["s0", DOWN + DOWN], ["", "\x0e"], ["", "\x10"], ["", DOWN.repeat(12)], ["", CTRL_C]], { prepare: settled });
  ask("with words", ["find", "lo"], []);
  ask("pasted, with keys that do nothing", ["find"], [["Search skills", "lone thing"], ["1.2K", "\x15"], ["", "\x17"], ["", "\x1b[F"], ["", "\x1b[H"], ["", ESC]], { prepare: settled });
  ask("with settings that choose for it", ["find"], [["Search skills", "lo"], ["1.2K", ENTER], [AGENTS_Q, ENTER], [GO, ENTER]], { prepare: (h) => { settled(h); write(h, { ".config/skills/config.yaml": "scope: global\nmode: copy\n" }); } });
  ask("where an agent runs it", ["find"], [], { env: { AI_AGENT: "x" } });
  const env = { PATH: `../bin${delimiter}${process.env.PATH}` }, prepare = (h: string) => write(h, { "bin/claude": { run: '#!/bin/sh\necho "got $#: $1" | head -3\n' } });
  ask("no to a flagged one", ["use", "o/lone", "--audit", "-a", "claude-code"], [["anyway?", ENTER]], { env, prepare });
  ask("yes to a flagged one", ["use", "o/lone", "--audit", "-a", "claude-code"], [["anyway?", "y"]], { env, prepare });
  ask("nobody asked without an agent", ["use", "o/lone", "--audit"], []);
  for (const args of [[], ["list"], ["config"], ["init", "x"], ["nope"], ["--help"]]) ask("", args, []);
});
