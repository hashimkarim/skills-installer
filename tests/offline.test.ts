// The command against a loopback GitHub: no network. Sameness with the real
// skills CLI is tests/parity.e2e.ts.
import { strict as assert } from "node:assert";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, readlinkSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, extname, join, relative } from "node:path";
import { test } from "node:test";
import { BIN, type Entry, envOf, exec, github, home, ok, type Repo, snapshot, temp, treeOf } from "./lib.ts";

const NAME = "fixture-org/pack";
const COMMIT = "1".repeat(40);
const URL_ = `https://github.com/${NAME}/tree/${COMMIT}`;
const md = (name: string, body = "text") => Buffer.from(`---\nname: ${name}\ndescription: About ${name}\n---\n${body}\n`);
const dirs = (...paths: string[]): Entry[] => paths.map((path) => ({ path, dir: true }));
const ONE = md("one");
const PACK: Repo = {
  commit: COMMIT, branches: ["main"],
  entries: [...dirs("skills", "skills/one", "skills/two"), { path: "skills/one/SKILL.md", data: ONE }, { path: "skills/two/SKILL.md", data: md("two") }, { path: "skills/two/run.sh", data: Buffer.from("#!/bin/sh\n"), mode: 0o755 }],
};
const plus = (...entries: Entry[]): Repo => ({ ...PACK, entries: [...PACK.entries, ...entries] });

const run = (h: string, base: string, args: string[], { cwd = h, ...extra }: NodeJS.ProcessEnv & { cwd?: string } = {}) => exec(BIN, args, cwd, envOf(h, { SKILLS_INSTALLER_FETCH_BASE: base, ...extra }));
const add = (...names: string[]) => ["add", URL_, "-g", ...names.flatMap((n) => ["-s", n]), "-y"];
const GLOBAL = (h: string) => join(h, ".agents", ".skill-lock.json");
const lock = (p: string) => JSON.parse(readFileSync(p, "utf8"));
const fileHash = (data: Buffer) => createHash("sha256").update(`SKILL.md\0${data.length}\0`).update(data).digest("hex");

test("every name it is installed under runs the same command", async () => {
  const h = home(), say = async (name: string, ...args: string[]) => ok(await exec(join(dirname(BIN), name + extname(BIN)), args, h, envOf(h)));
  for (const name of ["add-skill", "skillpedia", "sp", "skp"]) for (const args of [["--version"], ["--help"], ["list", "--json"]]) assert.equal(await say(name, ...args), await say("skills", ...args), name);
});

async function withGitHub(repo: Repo, opts: Parameters<typeof github>[1], body: (gh: Awaited<ReturnType<typeof github>>) => Promise<void>) {
  const gh = await github({ [NAME]: repo }, opts);
  try { await body(gh); } finally { gh.close(); }
}

test("add -g: the canonical folder, a relative link for Claude Code, and the global lock", () => withGitHub(PACK, {}, async (gh) => {
  const h = home();
  ok(await run(h, gh.base, add("one", "two")));
  for (const name of ["one", "two"]) {
    const canonical = join(h, ".agents", "skills", name);
    assert.ok(statSync(join(canonical, "SKILL.md")).isFile());
    if (process.platform !== "win32") assert.equal(readlinkSync(join(h, ".claude", "skills", name)), relative(join(h, ".claude", "skills"), canonical));
  }
  if (process.platform !== "win32") assert.equal(statSync(join(h, ".agents", "skills", "two", "run.sh")).mode & 0o100, 0o100, "still executable");
  const e = lock(GLOBAL(h)).skills.one;
  assert.deepEqual({ ...e, installedAt: typeof e.installedAt, updatedAt: typeof e.updatedAt }, {
    source: NAME, sourceType: "github", sourceUrl: `https://github.com/${NAME}.git`, ref: COMMIT, commit: COMMIT, skillPath: "skills/one/SKILL.md",
    skillFolderHash: treeOf(NAME, PACK).tree.find((t) => t.path === "skills/one")!.sha, installedAt: "string", updatedAt: "string",
  });
  assert.ok(gh.asked.every((a) => a.auth === undefined), "no credentials were sent");
}));

test("add in a project: skills-lock.json with the content hash, and no global lock", () => withGitHub(PACK, {}, async (gh) => {
  const h = home(), cwd = temp("project");
  ok(await run(h, gh.base, ["add", URL_, "-s", "one", "-y"], { cwd }));
  assert.ok(statSync(join(cwd, ".agents", "skills", "one", "SKILL.md")).isFile());
  assert.equal(existsSync(GLOBAL(h)), false);
  assert.deepEqual(lock(join(cwd, "skills-lock.json")), { version: 2, skills: { one: { source: NAME, sourceType: "github", ref: COMMIT, commit: COMMIT, skillPath: "skills/one/SKILL.md", computedHash: fileHash(ONE) } } });
}));

test("add -l lists every skill and installs none", () => withGitHub(PACK, {}, async (gh) => {
  const h = home();
  assert.match(ok(await run(h, gh.base, ["add", URL_, "-l"])), /Available Skills[\s\S]*one[\s\S]*About one[\s\S]*two[\s\S]*About two/);
  assert.deepEqual(readdirSync(h), [".claude"]);
}));

/** A HOME with the skill `one` tracked on `main`, as the skills CLI leaves it. */
function tracked(hash: string): string {
  const h = home(), dir = join(h, ".agents", "skills", "one"), at = "2026-01-01T00:00:00.000Z";
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "SKILL.md"), md("one", "old"));
  mkdirSync(join(h, ".claude", "skills"));
  symlinkSync(process.platform === "win32" ? dir : relative(join(h, ".claude", "skills"), dir), join(h, ".claude", "skills", "one"), "junction");
  writeFileSync(GLOBAL(h), JSON.stringify({ version: 3, skills: { one: { source: NAME, sourceType: "github", sourceUrl: `https://github.com/${NAME}.git`, ref: "main", skillPath: "skills/one/SKILL.md", skillFolderHash: hash, installedAt: at, updatedAt: at } }, dismissed: {} }, null, 2) + "\n");
  return h;
}
const CURRENT = treeOf(NAME, PACK).tree.find((t) => t.path === "skills/one")!.sha;

test("update reinstalls a skill whose folder changed, and records the new hash and commit", () => withGitHub(PACK, {}, async (gh) => {
  const h = tracked("0".repeat(40));
  ok(await run(h, gh.base, ["update", "one", "-g", "-y"]));
  assert.deepEqual(readFileSync(join(h, ".agents", "skills", "one", "SKILL.md")), ONE);
  const e = lock(GLOBAL(h)).skills.one;
  assert.deepEqual([e.skillFolderHash, e.commit, e.ref, e.installedAt], [CURRENT, COMMIT, "main", "2026-01-01T00:00:00.000Z"]);
  assert.notEqual(e.updatedAt, e.installedAt);
}));

test("update downloads and changes nothing when the folder is the same", () => withGitHub(PACK, {}, async (gh) => {
  const h = tracked(CURRENT), before = snapshot(h);
  ok(await run(h, gh.base, ["update", "one", "-g", "-y"]));
  assert.deepEqual(snapshot(h), before);
  assert.ok(!gh.asked.some((a) => a.path.includes("tar.gz")));
}));

test("when the hourly limit is spent, API calls are retried with GITHUB_TOKEN, and only they carry it", () => withGitHub(PACK, { limited: true }, async (gh) => {
  const h = home();
  ok(await run(h, gh.base, add("one"), { GITHUB_TOKEN: "good" }));
  assert.equal(lock(GLOBAL(h)).skills.one.skillFolderHash, CURRENT);
  assert.ok(gh.asked.filter((a) => !a.path.startsWith("/repos/")).every((a) => a.auth === undefined));
}));

test("with no tree from the API, the lock records the folder's file hash", () => withGitHub(PACK, { limited: true }, async (gh) => {
  const h = home();
  ok(await run(h, gh.base, add("one")));
  assert.equal(lock(GLOBAL(h)).skills.one.skillFolderHash, fileHash(ONE));
}));

// With no git to run, a GitHub repo comes from its tarball: every way of naming it still works.
for (const [from, skills, ref] of [
  [NAME, ["one", "two"], undefined], [`${NAME}@one`, ["one"], undefined], [`${NAME}#main@two`, ["two"], "main"], [`https://github.com/${NAME}/tree/main/skills/two`, ["two"], "main"], [`${NAME}/skills/one#${COMMIT.toUpperCase()}`, ["one"], COMMIT],
] as [string, string[], string?][]) {
  test(`add ${from} without git`, () => withGitHub(PACK, {}, async (gh) => {
    const h = home();
    ok(await run(h, gh.base, ["add", from, "-g", "-y"]));
    assert.deepEqual(readdirSync(join(h, ".agents", "skills")), skills);
    const e = lock(GLOBAL(h)).skills[skills[0]];
    assert.deepEqual([e.ref, e.commit, e.skillPath], [ref, COMMIT, `skills/${skills[0]}/SKILL.md`]);
  }));
}

const OLD = "old-org/pack";
/** A HOME whose tracked skill `one` came from a repo's old name. */
function renamed(): string {
  const h = tracked("0".repeat(40)), l = lock(GLOBAL(h));
  l.skills.one.source = OLD;
  l.skills.one.sourceUrl = `https://github.com/${OLD}.git`;
  writeFileSync(GLOBAL(h), JSON.stringify(l));
  return h;
}

test("a renamed repo is followed by add and update, with the token on every call to the same host", () => withGitHub(PACK, { limited: true, moved: { [OLD]: NAME } }, async (gh) => {
  const env = { GITHUB_TOKEN: "good" }, fresh = home(), old = renamed();
  ok(await run(fresh, gh.base, ["add", `${OLD}@one`, "-g", "-y"], env));
  assert.equal(lock(GLOBAL(fresh)).skills.one.commit, COMMIT);
  ok(await run(old, gh.base, ["update", "one", "-g", "-y"], env));
  assert.equal(lock(GLOBAL(old)).skills.one.commit, COMMIT);
  assert.ok(gh.asked.some((a) => a.path.startsWith(`/repos/${NAME}/`) && a.auth === "Bearer good"), "the token went along");
}));

test("a token doesn't follow a redirect to another host", async () => {
  const other = await github({ [NAME]: PACK }, { limited: true }); // it wants a token, so ours is in play
  try {
    await withGitHub(PACK, { limited: true, moved: { [OLD]: NAME }, movedTo: other.base }, async (gh) => {
      for (const [h, args] of [[home(), ["add", `${OLD}@one`]], [renamed(), ["update", "one"]]] as const) {
        await run(h, gh.base, [...args, "-g", "-y"], { GITHUB_TOKEN: "good" });
      }
      assert.ok(other.asked.length > 0, "the redirect was followed");
      assert.ok(gh.asked.some((a) => a.auth === "Bearer good"), "the token was sent to its own host");
      assert.deepEqual(other.asked.filter((a) => a.auth !== undefined), []);
    });
  } finally { other.close(); }
});

test("a path that leaves the repo is refused, and nothing is installed", () => withGitHub(plus({ path: "../escape.md", data: Buffer.from("x") }), {}, async (gh) => {
  const h = home(), r = await run(h, gh.base, add("one"));
  assert.equal(r.status, 1);
  assert.match(r.stdout, /refused a path that leaves the repo/);
  assert.deepEqual(readdirSync(h), [".claude"]);
}));

test("a link pointing outside the repo isn't followed into the copy", async () => {
  const outside = temp("outside");
  writeFileSync(join(outside, "secret.txt"), "not yours");
  await withGitHub(plus({ path: "skills/one/leak.txt", link: join(outside, "secret.txt") }), {}, async (gh) => {
    const h = home();
    ok(await run(h, gh.base, add("one")));
    assert.deepEqual(readdirSync(join(h, ".agents", "skills", "one")), ["SKILL.md"]);
  });
});

for (const [what, extra] of [
  ["a folder link", (out: string): Entry[] => [{ path: "zz", link: out }, { path: "zz/pwned.txt", data: Buffer.from("x") }]],
  ["a file link", (out: string): Entry[] => [{ path: "zv", link: join(out, "victim.txt") }, { path: "zv", data: Buffer.from("x") }]],
] as const) {
  test(`unpacking never writes through ${what} an earlier entry made`, async () => {
    const outside = temp("outside");
    writeFileSync(join(outside, "victim.txt"), "untouched");
    const before = snapshot(outside);
    await withGitHub(plus(...extra(outside)), {}, async (gh) => {
      const r = await run(home(), gh.base, ["add", URL_, "-l"]);
      assert.deepEqual(snapshot(outside), before);
      // On Windows no link is unpacked, so there is none to go through.
      if (process.platform === "win32") return;
      assert.equal(r.status, 1);
      assert.match(r.stdout, /refused (an entry that goes through a link|a second entry)/);
    });
  });
}

test("a skill the repo doesn't hold fails with the ones it does", () => withGitHub(PACK, {}, async (gh) => {
  const h = home(), r = await run(h, gh.base, add("three"));
  assert.equal(r.status, 1);
  assert.match(r.stdout, /No matching skills found for: three[\s\S]*- one\n[\s\S]*- two/);
  assert.deepEqual(readdirSync(h), [".claude"]);
}));

test("with GitHub unreachable, add fails, says so and writes nothing", async () => {
  const h = home(), r = await run(h, "http://127.0.0.1:9", add("one"));
  assert.equal(r.status, 1);
  assert.match(r.stdout, /GitHub could not be reached/);
  assert.deepEqual(readdirSync(h), [".claude"]);
});

test("install puts back what the lock file says, at the commit it says, and refuses to when it may not change it", () => withGitHub(PACK, {}, async (gh) => {
  const h = home(), cwd = temp("project"), at = join(cwd, "skills-lock.json");
  ok(await run(h, gh.base, ["add", URL_, "-y"], { cwd }));
  const was = readFileSync(at, "utf8");
  for (const args of [["install"], ["i", "--frozen-lockfile"]]) {
    rmSync(join(cwd, ".agents"), { recursive: true });
    ok(await run(h, gh.base, args, { cwd }));
    assert.deepEqual(readFileSync(join(cwd, ".agents", "skills", "one", "SKILL.md")), ONE);
    assert.equal(readFileSync(at, "utf8"), was);
  }
  rmSync(join(cwd, ".agents"), { recursive: true });
  writeFileSync(at, was.replace(fileHash(ONE), "0".repeat(64)));
  const r = await run(h, gh.base, ["install", "--frozen-lockfile"], { cwd });
  assert.equal(r.status, 1);
  assert.match(r.stdout, /one has changed since skills-lock\.json was written/);
  assert.equal(existsSync(join(cwd, ".agents", "skills", "one")), false);
}));

test("sync links what packages ship, and takes away only what it put there", async () => {
  const h = home(), cwd = temp("project"), web = "http://127.0.0.1:9";
  const file = (p: string, text: string | Buffer) => { mkdirSync(join(cwd, p, ".."), { recursive: true }); writeFileSync(join(cwd, p), text); };
  file("package.json", '{"dependencies":{"p":"1"}}');
  file("node_modules/p/package.json", '{"name":"p","version":"1.2.3"}');
  file("node_modules/p/skills/one/SKILL.md", ONE);
  file("node_modules/p/skills/two/SKILL.md", md("two"));
  file(".agents/skills/two/SKILL.md", md("two", "mine"));
  assert.match(ok(await run(h, web, ["sync", "-y"], { cwd })), /Skipped two from p: .*already exists and was not installed by sync/);
  assert.deepEqual(readFileSync(join(cwd, ".agents", "skills", "one", "SKILL.md")), ONE);
  assert.deepEqual(lock(join(cwd, "skills-lock.json")).skills, { one: { source: "p", sourceType: "node_modules", version: "1.2.3", skillPath: "skills/one/SKILL.md", computedHash: fileHash(ONE) } });
  rmSync(join(cwd, "node_modules"), { recursive: true });
  ok(await run(h, web, ["sync", "-y"], { cwd }));
  assert.deepEqual(readdirSync(join(cwd, ".agents", "skills")), ["two"]);
  assert.deepEqual(lock(join(cwd, "skills-lock.json")).skills, {});
});

test("a new skill starts from a template, and one that is there stays", async () => {
  const h = home(), cwd = temp("project"), go = (...args: string[]) => run(h, "http://127.0.0.1:9", args, { cwd });
  ok(await go("init", "true"));
  const md = readFileSync(join(cwd, "true", "SKILL.md"), "utf8");
  assert.match(md, /^---\nname: "true"\n/);
  writeFileSync(join(cwd, "true", "SKILL.md"), "mine");
  assert.match(ok(await go("init", "true")), /already exists/);
  assert.equal(readFileSync(join(cwd, "true", "SKILL.md"), "utf8"), "mine");
  const r = await go("use", "./true");
  assert.equal(r.status, 1);
  assert.match(r.stderr, /SKILLS_NO_VALID_SKILLS/);
  writeFileSync(join(cwd, "true", "SKILL.md"), md);
  assert.ok(ok(await go("use", "./true")).includes(`<SKILL.md>\n${md}\n</SKILL.md>`));
});

test("a setting written to the project's file is the one used, and what can't be used is refused", async () => {
  const h = home(), cwd = temp("project"), go = (...args: string[]) => run(h, "http://127.0.0.1:9", args, { cwd });
  writeFileSync(join(cwd, "skills.config.yaml"), "# mine\nmode: symlink # why\n");
  ok(await go("config", "set", "mode", "copy"));
  assert.equal(readFileSync(join(cwd, "skills.config.yaml"), "utf8"), "# mine\nmode: copy # why\n");
  assert.match(ok(await go("config", "get", "mode")), /copy/);
  const r = await go("config", "set", "mode", "fast");
  assert.equal(r.status, 1);
  assert.match(r.stderr + r.stdout, /mode/);
  assert.equal(readFileSync(join(cwd, "skills.config.yaml"), "utf8"), "# mine\nmode: copy # why\n");
});

test("a project install with no agent found goes to the shared folder and the agents with a folder of their own", () => withGitHub(PACK, {}, async (gh) => {
  const cwd = temp("project");
  ok(await run(home([]), gh.base, ["add", URL_, "-s", "one", "-y"], { cwd }));
  assert.ok(readdirSync(join(cwd, ".agents", "skills")).includes("one"));
  assert.ok(readdirSync(cwd).includes("skills-lock.json"));
}));
