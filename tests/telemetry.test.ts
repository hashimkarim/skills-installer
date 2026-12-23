// What docs/telemetry.md promises, against a server on this machine. It needs a
// terminal, so python3 and not Windows.
import { strict as assert } from "node:assert";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { before, beforeEach, test } from "node:test";
import { BIN, envOf, exec, home, Hub, ok, skillMd, write } from "./lib.ts";
import { Net } from "./net.ts";

const skip = process.platform === "win32" && "no terminal to be had";
const TO = "https://counts.example.com/v1", VERSION = "0.1.0";
const hub = new Hub(), web = new Net();
const PTY = new URL("terminal.py", import.meta.url).pathname;
let h = "", up = true, visible = true;

/** Runs in a terminal, or with its output taken when `piped`. */
async function run(args: string[], env: NodeJS.ProcessEnv = {}, piped = false): Promise<string> {
  const e = envOf(h, { TERM: "xterm-256color", ...web.env, SKILLS_INSTALLER_TELEMETRY: TO, ...env });
  if (piped) return ok(await exec(BIN, args, h, e));
  const r = JSON.parse(ok(await exec("python3", [PTY, JSON.stringify({ argv: [BIN, ...args], cwd: h, env: e, cols: 100, rows: 60, steps: [] })], h, process.env)));
  assert.equal(r.code, 0, r.out.join(""));
  return r.out.join("");
}
const sent = () => web.posted.splice(0).flatMap(([url, body]) => { assert.equal(url, TO); return JSON.parse(body); });
const told = () => existsSync(join(h, ".local", "state", "skills-installer", "telemetry-notice"));
const add = ["add", "o/pack", "-s", "one", "-g", "-y", "-a", "claude-code"];
const seen = (files = {}) => write(h, { ".local/state/skills-installer/telemetry-notice": "shown\n", ...files });

before(async () => {
  if (skip) return;
  await web.start();
  web.github(hub, { visible: () => visible });
  web.hosts["counts.example.com"] = () => (up ? { body: "{}" } : { status: 500 });
  await hub.repo("o/pack", { "skills/one/SKILL.md": skillMd("one"), "skills/two/SKILL.md": skillMd("two") });
  await hub.repo("o/moves", { "skills/m/SKILL.md": skillMd("m") });
});
beforeEach(() => { if (skip) return; h = home(); hub.use(h); web.posted.length = 0; up = visible = true; });

test("the first run says so and sends nothing; the next sends one skill", { skip }, async () => {
  const first = await run(add);
  assert.match(first, /counts installs of public skills/);
  assert.match(first, /DISABLE_TELEMETRY=1/);
  assert.deepEqual(sent(), []);
  assert.doesNotMatch(await run(add), /counts installs/);
  assert.deepEqual(sent(), [{ event: "install", skill: "one", repo: "o/pack", agents: ["claude-code"], version: VERSION }]);
});

test("updates and removals are counted, by the name the skill has in its repo", { skip }, async () => {
  seen();
  await run(["add", "o/moves", "-g", "-y", "-a", "claude-code", "--rename", "mine"]);
  await hub.commit("o/moves", { "skills/m/SKILL.md": skillMd("m", "newer") });
  await run(["update", "-g", "-y"]);
  await run(["remove", "mine", "-g", "-y"]);
  assert.deepEqual(sent().map((e) => [e.event, e.skill, e.repo]), [["install", "m", "o/moves"], ["update", "m", "o/moves"], ["remove", "m", "o/moves"]]);
});

for (const [name, env, args] of [
  ["DISABLE_TELEMETRY", { DISABLE_TELEMETRY: "1" }, []], ["DO_NOT_TRACK", { DO_NOT_TRACK: "1" }, []], ["--no-telemetry", {}, ["--no-telemetry"]],
  ["CI", { CI: "1" }, []], ["an agent running it", { CLAUDECODE: "1" }, []],
] as const) test(`${name} stops it, notice included`, { skip }, async () => {
  assert.doesNotMatch(await run([...add, ...args], env), /counts installs/);
  assert.ok(!told());
  seen();
  await run([...add, ...args], env);
  assert.deepEqual(sent(), []);
});

test("the setting stops it", { skip }, async () => {
  seen();
  await run(["config", "set", "telemetry", "false", "--global"]);
  await run(add);
  assert.deepEqual(sent(), []);
});

test("nothing is sent with no terminal", { skip }, async () => {
  seen();
  await run(add, {}, true);
  assert.deepEqual(sent(), []);
});

test("nothing is sent of a repo not known to be public, nor of a folder", { skip }, async () => {
  seen({ "mine/SKILL.md": skillMd("mine") });
  await run(["add", "./mine", "-g", "-y"]);
  visible = false;
  await run(add);
  assert.deepEqual(sent(), []);
});

test("a server that fails changes nothing", { skip }, async () => {
  seen();
  up = false;
  await run(add);
  assert.equal(web.posted.length, 1);
  assert.ok(existsSync(join(h, ".claude", "skills", "one", "SKILL.md")));
});

test("with no server to send to, nothing is said, kept or sent", { skip }, async () => {
  assert.doesNotMatch(await run(add, { SKILLS_INSTALLER_TELEMETRY: "" }), /counts installs/);
  assert.ok(!told());
});
