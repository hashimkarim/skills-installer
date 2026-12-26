// `migrate`, and what `add`, `update`, `remove` and `sync` do with the folders
// agents used to read, beside the real skills CLI. Opt-in: see parity.e2e.ts.
import { cpSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, from, type How, lay, opts, same } from "./both.ts";
import { home, Hub, skillMd, write } from "./lib.ts";
import { Net } from "./net.ts";

const hub = new Hub(), web = new Net();
let seed = "";
const link = (h: string, at: string, to: string) => { mkdirSync(join(h, at, ".."), { recursive: true }); symlinkSync(to, join(h, at)); };
const edit = (h: string, file: string, change: (skills: any) => void) => { const at = join(h, file), l = JSON.parse(readFileSync(at, "utf8")); change(l.skills); writeFileSync(at, JSON.stringify(l, null, 2) + "\n"); };

describe("migrate", { concurrency: 8 }, () => {
before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  await hub.repo("made-up/pack", Object.fromEntries(["one", "two", "three", "four"].map((n) => [`skills/${n}/SKILL.md`, skillMd(n)])));
  seed = home(AGENTS);
  hub.use(seed);
  await lay(seed, [{ args: ["add", "made-up/pack", "-y", "-g"] }, { args: ["add", "made-up/pack", "-y"], project: true }], web.env);
  await hub.commit("made-up/pack", { "skills/one/SKILL.md": skillMd("one", "newer") }, ["skills/four"]);
  for (const d of ["", "proj/"]) {
    // Locked and only in the old place; the same in both; not the same; a link to the shared copy; nobody's; a link elsewhere; a folder of skills; no skill.
    cpSync(join(seed, `${d}.agents/skills/one`), join(seed, `${d}.codex/skills/one`), { recursive: true });
    rmSync(join(seed, `${d}.agents/skills/one`), { recursive: true });
    cpSync(join(seed, `${d}.agents/skills/two`), join(seed, `${d}.codex/skills/two`), { recursive: true });
    write(seed, { [`${d}.codex/skills/three/SKILL.md`]: skillMd("three", "mine"), [`${d}.codex/skills/loose/SKILL.md`]: skillMd("loose"), [`${d}.codex/skills/loose/run.sh`]: { run: "#!/bin/sh\n" }, [`${d}.codex/skills/group/inner/SKILL.md`]: skillMd("inner"), [`${d}.codex/skills/none/x`]: "x", "elsewhere/SKILL.md": skillMd("elsewhere") });
    link(seed, `${d}.codex/skills/four`, "../../.agents/skills/four");
    link(seed, `${d}.codex/skills/away`, d ? "../../../elsewhere" : "../../elsewhere");
    // The same skill in two old places, alike and not.
    write(seed, { [`${d}.factory/skills/loose/SKILL.md`]: skillMd("loose", "other"), [`${d}.factory/skills/one/SKILL.md`]: readFileSync(join(seed, `${d}.codex/skills/one/SKILL.md`), "utf8") });
    link(seed, `${d}.factory/skills/loose/in`, "SKILL.md");
  }
});
const run = (name: string, args: string[], { change, where = ["home", "project"], ...how }: How & { change?: (h: string) => void; where?: ("home" | "project")[] } = {}) => test(`${args.join(" ")}${name && ` ${name}`}`, opts, async () => {
  for (const w of where) await same(args, { either: true, ...how, env: { ...web.env, ...how.env }, project: w === "project", prepare: (h) => { from(seed)(h); change?.(h); } });
});
for (const args of [[], ["-g"], ["-y"], ["-g", "-y"], ["--dry-run"], ["-g", "--dry-run"], ["--all", "-y"], ["-g", "--all", "-y"], ["--all", "--dry-run"], ["--json"], ["-g", "--json"], ["--json", "--dry-run", "--all"], ["--json", "--all"], ["-g", "--json", "--all"]]) run("", ["migrate", ...args]);
for (const [args, says] of [[["--bogus"], /Unknown option/], [["-p"], /Unknown option/], [["--help"], /./]] as const) run("", ["migrate", ...args], { says, where: ["home"] });
run("in CI", ["migrate"], { env: { CI: "1" } });
run("in colour", ["migrate", "-y", "--all"], { env: { FORCE_COLOR: "1" } });
run("with the settings global", ["migrate", "-y"], { where: ["project"], change: (h) => write(h, { ".config/skills/config.yaml": "scope: global\n" }) });
for (const more of [[], ["--json"]]) {
  run("with a broken lock", ["migrate", "-y", ...more], { change: (h) => write(h, { "proj/skills-lock.json": "{", "skills-lock.json": "{" }) });
  run("with a broken lock", ["migrate", "-y", "-g", ...more], { where: ["home"], change: (h) => write(h, { ".agents/.skill-lock.json": "{" }) });
  run("twice", ["migrate", "-y", ...more], { where: ["project"], change: (h) => { cpSync(join(h, "proj/.codex/skills/one"), join(h, "proj/.agents/skills/one"), { recursive: true }); rmSync(join(h, "proj/.codex/skills/four")); } });
  run("with nothing there", ["migrate", "-y", ...more], { where: ["project"], change: (h) => { for (const d of [".codex", ".factory"]) rmSync(join(h, "proj", d), { recursive: true }); } });
  run("where the shared folder is a link", ["migrate", "-y", ...more], { where: ["project"], change: (h) => { rmSync(join(h, "proj/.agents"), { recursive: true }); mkdirSync(join(h, "shared/skills"), { recursive: true }); link(h, "proj/.agents", "../shared"); } });
  run("where the old folder is a link", ["migrate", "-y", ...more], { where: ["project"], change: (h) => { rmSync(join(h, "proj/.codex"), { recursive: true }); link(h, "proj/.codex", "../.codex"); } });
}
run("with a home of its own for codex", ["migrate", "-g", "-y"], { env: { CODEX_HOME: "" } });

// The others take away an old link to a skill they touch.
const old = (h: string) => { for (const d of ["", "proj/"]) for (const n of ["one", "two"]) { rmSync(join(h, `${d}.codex/skills/${n}`), { recursive: true }); link(h, `${d}.codex/skills/${n}`, `../../.agents/skills/${n}`); } };
for (const args of [["add", "made-up/pack", "-y"], ["add", "made-up/pack", "-y", "-g"], ["update", "-y"], ["update", "-y", "-g"], ["remove", "two", "-y"], ["remove", "two", "-y", "-g"], ["remove", "two", "-y", "-a", "codex"], ["remove", "--all"], ["install"], ["install", "--force"], ["list"], ["list", "-g", "--json"]]) run("over old links", args, { change: old, where: ["project"] });
run("where the lock has them", ["update", "-y", "--json"], { change: (h) => { old(h); edit(h, "proj/skills-lock.json", (s) => { delete s.three; }); }, where: ["project"] });
});
