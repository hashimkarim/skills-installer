// `skills aliases`, on a copy of the program in a folder of its own.
import { strict as assert } from "node:assert";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, delimiter, join } from "node:path";
import { beforeEach, test } from "node:test";
import { BIN, envOf, exec, home, ok } from "./lib.ts";

const win = process.platform === "win32", NAMES = ["skills-installer", "si"];
const PTY = new URL("terminal.py", import.meta.url).pathname;
let h = "", dir = "", exe = "";
const file = (name: string) => join(dir, win ? `${name}.cmd` : name);
const have = () => NAMES.filter((n) => existsSync(file(n)));
const env = (extra = {}) => envOf(h, { TERM: "xterm-256color", ...extra });
const run = (...args: string[]) => exec(exe, ["aliases", ...args], h, env());
async function type(steps: [string, string][], extra = {}) {
  const r = JSON.parse(ok(await exec("python3", [PTY, JSON.stringify({ argv: [exe, "aliases"], cwd: h, env: env(extra), cols: 100, rows: 40, steps })], h, process.env)));
  return { code: r.code, out: r.out.join("") as string };
}

beforeEach(() => { h = home(); dir = join(h, "bin"); mkdirSync(dir); exe = join(dir, basename(BIN)); copyFileSync(BIN, exe); });

test("named, they are added, once or twice, and run the same command", async () => {
  ok(await run("si", "skills-installer"));
  ok(await run("si"));
  assert.deepEqual(have(), ["skills-installer", "si"]);
  const say = async (cmd: string) => ok(await exec(cmd, ["list", "--json"], h, env(), win));
  assert.equal(await say(file("si")), await say(exe));
});

test("one that isn't offered, or no name and nobody to ask, adds nothing", async () => {
  for (const no of ["ls", "skillpedia", "add-skill"]) assert.equal((await run("si", no)).status, 1, no);
  const r = await run();
  assert.equal(r.status, 1);
  assert.match(r.stdout + r.stderr, /Say which: skills aliases/);
  assert.deepEqual(have(), []);
});

test("another program of that name is left alone", async () => {
  writeFileSync(file("si"), "mine");
  const r = await run("si");
  assert.equal(r.status, 1);
  assert.match(r.stdout + r.stderr, /another program/);
  assert.equal(readFileSync(file("si"), "utf8"), "mine");
});

const skip = win && "no terminal to be had";
test("asked, it adds what is chosen and removes what no longer is", { skip }, async () => {
  assert.equal((await type([["Which do you want", "\x1b[B"], ["", " "], ["", "\r"]])).code, 0);
  assert.deepEqual(have(), ["si"]);
  const r = await type([["Which do you want", " "], ["", "\x1b[B"], ["", " "], ["", "\r"]]);
  assert.match(r.out, /Removed si/);
  assert.deepEqual(have(), ["skills-installer"]);
  await type([["Which do you want", " "], ["", "\x03"]]);
  assert.deepEqual(have(), ["skills-installer"]);
});

test("nothing is chosen for you, and a name in use elsewhere is said to be", { skip }, async () => {
  const other = join(h, "other");
  mkdirSync(other);
  writeFileSync(join(other, "si"), "", { mode: 0o755 });
  const r = await type([["Which do you want", "\x1b[B"], ["", "\r"]], { PATH: [other, process.env.PATH].join(delimiter) });
  assert.match(r.out, /already another program/);
  assert.deepEqual(have(), []);
});
