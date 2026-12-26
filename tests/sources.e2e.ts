// Everything `add` and `update` take besides GitHub, beside the real skills
// CLI: other git hosts, local folders, websites, downloads and Notion.
// Opt-in: see parity.e2e.ts.
import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { before, describe, test } from "node:test";
import { AGENTS, from, type How, lay, opts, same } from "./both.ts";
import { home, Hub, skillMd, tarball, write, zip } from "./lib.ts";
import { type Answer, Net } from "./net.ts";

const hub = new Hub(), web = new Net();
/** One case in HOME with `-g` and one in the project. */
const run = (name: string, args: string[], { prepare = () => {}, ...how }: How = {}) => test(`${args.join(" ")}${name && ` ${name}`}`, opts, async () => {
  for (const project of [false, true]) await same(project ? args : [...args, "-g"], { either: true, leaves: false, ...how, project, env: { ...web.env, ...how.env }, prepare: (h) => { ready(h); prepare(h); } });
});
let ready = (h: string) => { hub.use(h, "https://github.com/", "https://gitlab.com/", "https://git.example.com/", "https://dev.azure.com/o/p/_git/", "git@gitlab.com:", "git@git.example.com:", "ssh://git@git.example.com/", "http://git.example.com/", "git://github.com/"); };
const add = (...args: string[]) => ["add", ...args, "-y"];

before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  const pack = { "skills/one/SKILL.md": skillMd("one"), "skills/one/run.sh": { run: "#!/bin/sh\n" }, "skills/two/SKILL.md": skillMd("two"), "docs/x.md": "x" };
  for (const n of ["g/r", "g/s/t/r", "r"]) { await hub.repo(n, pack); await hub.git(n, "branch", "dev"); await hub.git(n, "tag", "v1"); await hub.git(n, "branch", "feature/x"); }
});

describe("git hosts", { concurrency: 8 }, () => {
for (const source of ["https://gitlab.com/g/r", "https://gitlab.com/g/r.git", "https://gitlab.com/g/s/t/r", "https://gitlab.com/g/r#dev", "https://gitlab.com/g/r#dev@one", "https://gitlab.com/g/r/-/tree/main", "https://gitlab.com/g/r/-/tree/main/skills/one", "https://gitlab.com/g/r/-/tree/feature%2Fx/skills/one", "https://gitlab.com/g/r/-/tree/gone/x", "https://gitlab.com/g/lost", "gitlab:g/r", "gitlab:g/s/t/r#v1", "git@gitlab.com:g/r.git", "git@gitlab.com:g/r.git#dev@two",
  "https://git.example.com/g/r.git", "https://git.example.com/g/r.git#dev", "https://git.example.com/g/r/-/tree/main/skills/one", "git@git.example.com:g/r.git", "ssh://git@git.example.com/g/r.git", "ssh://git@git.example.com/g/r.git#v1", "http://git.example.com/g/r.git", "https://git.example.com/g/lost.git",
  "https://dev.azure.com/o/p/_git/r", "https://dev.azure.com/o/p/_git/r?version=GBfeature%2Fx&path=/skills/one", "https://dev.azure.com/o/p/_git/r?version=GTv1", "https://dev.azure.com/o/p/_git/r?path=/gone", "ext::sh -c x", "git://github.com/g/r.git", "https://proxy.example/gitlab.com/g/r"]) run("", add(source));
run("", add("https://gitlab.com/g/r", "-s", "two", "--copy"));
run("", ["add", "https://gitlab.com/g/r", "-l"]);
run("with a time limit it can't keep", add("https://gitlab.com/g/r"), { env: { SKILLS_CLONE_TIMEOUT_MS: "nonsense" } });
describe("then update", { concurrency: 8 }, () => {
  let seed = "";
  before(async () => {
    if (opts.skip) return;
    await hub.repo("g/moves", { "skills/m/SKILL.md": skillMd("m"), "skills/n/SKILL.md": skillMd("n") });
    seed = home(AGENTS); ready(seed);
    const all = [["https://gitlab.com/g/moves", "-s", "m"], ["git@git.example.com:g/moves.git", "-s", "n"]];
    await lay(seed, all.flatMap((a) => [{ args: [...add(...a), "-g"] }, { args: add(...a), project: true }]), web.env);
    await hub.commit("g/moves", { "skills/m/SKILL.md": skillMd("m", "newer"), "skills/n/SKILL.md": skillMd("n", "newer") });
  });
  for (const args of [["update"], ["check"], ["install", "--force"], ["update", "--source", "https://gitlab.com/g/moves"]]) test(args.join(" "), opts, async () => { for (const project of [false, true]) await same(args, { either: true, project, env: web.env, prepare: (h) => from(seed)(h) }); });
});
});

describe("local folders", { concurrency: 8 }, () => {
const files = { "pack/skills/one/SKILL.md": skillMd("one"), "pack/skills/one/run.sh": { run: "x" }, "pack/skills/two/SKILL.md": skillMd("two"), "pack/deep/er/three/SKILL.md": skillMd("three"), "lone/SKILL.md": skillMd("lone"), "lone/more/x": "x", "empty/x": "" };
const prepare = (h: string) => { for (const d of ["", "proj/"]) write(h, Object.fromEntries(Object.entries(files).map(([f, t]) => [d + f, t]))); };
for (const source of ["./pack", "./pack/", "pack", "./pack/skills/one", "./lone", "../pack", "./empty", "./gone", ".", "./pack/skills/one/SKILL.md"]) run("", add(source), { prepare });
run("", add("./pack", "-s", "two"), { prepare });
run("", add("./pack", "--full-depth"), { prepare });
run("", add("./pack", "--copy", "--rename", "uno", "-s", "one"), { prepare });
run("", ["add", "./pack", "-l"], { prepare });
run("with links", add("./pack"), { prepare: (h) => { prepare(h); for (const d of ["", "proj/"]) { symlinkSync("../../../lone/SKILL.md", join(h, d, "pack/skills/one/out.md")); symlinkSync("run.sh", join(h, d, "pack/skills/one/in.sh")); symlinkSync("gone", join(h, d, "pack/skills/two/broken")); symlinkSync("../two", join(h, d, "pack/skills/two/loop")); } }, });
run("over the folder it is in", add("./.agents/skills/own"), { prepare: (h) => { for (const d of ["", "proj/"]) write(h, { [`${d}.agents/skills/own/SKILL.md`]: skillMd("own") }); } });
test("add of an absolute path, then update and install", opts, async () => {
  const seed = home(AGENTS); prepare(seed);
  await lay(seed, [{ args: add("./lone", "-g") }, { args: add("./lone"), project: true }], web.env);
  for (const [args, project] of [[["update"], false], [["update"], true], [["check", "-g", "-p"], true], [["install"], true]] as const) await same([...args], { either: true, project, env: web.env, prepare: (h) => { from(seed)(h); for (const d of ["", "proj/"]) write(h, { [`${d}lone/more/y`]: "y" }); rmSync(join(h, "proj/.agents"), { recursive: true }); } });
});
});

const sha = (b: Buffer | string) => `sha256:${createHash("sha256").update(b).digest("hex")}`;
const SCHEMA = "https://schemas.agentskills.io/discovery/0.2.0/schema.json";
/** A site whose paths these are; a function is asked. */
const site = (host: string, paths: Record<string, Answer | string | Buffer | (() => Answer)>) => { web.hosts[host] = (url) => { const a = paths[url.pathname]; return typeof a === "function" ? a() : typeof a === "string" || Buffer.isBuffer(a) ? { body: a } : a; }; };
const INDEX = "/.well-known/agent-skills/index.json", OLD = "/.well-known/skills/index.json";
type Listed = { name: string; type: string; description?: string; url: string; digest: string };
const v2 = (...skills: Partial<Listed>[]) => ({ body: { $schema: SCHEMA, skills } });
const listed = (name: string, body: string | Buffer, url = `/${name}.md`, type = "skill-md"): Listed => ({ name, type, description: `About ${name}`, url, digest: sha(body) });

describe("websites", { concurrency: 8 }, () => {
const one = skillMd("one"), two = skillMd("Two Named"), hidden = skillMd("hidden", "x", "metadata:\n  internal: true\n"), tgz = tarball("x", [{ path: "SKILL.md", data: Buffer.from(skillMd("packed")) }]);
const flat = (files: Record<string, string | { run: string }>) => zip(Object.entries(files).map(([path, t]) => ({ path, data: Buffer.from(typeof t === "string" ? t : t.run), mode: typeof t === "string" ? undefined : 0o755 })));
const zipped = flat({ "SKILL.md": skillMd("zipped"), "run.sh": { run: "#!/bin/sh\n" }, "sub/x.md": "x" });
before(() => {
  site("docs.example.com", { [INDEX]: v2(listed("one", one), listed("two", two, "https://cdn.example.com/two.md"), listed("hidden", hidden), listed("zipped", zipped, "/zipped.zip", "archive"), { name: "Bad Name", type: "skill-md" }), "/one.md": one, "/hidden.md": hidden, "/zipped.zip": zipped });
  site("cdn.example.com", { "/two.md": two });
  site("old.example.com", { [OLD]: { body: { skills: [{ name: "one", description: "About one", files: ["SKILL.md", "more/x.md", "run.sh"] }, { name: "two", description: "About two", files: ["skill.md"] }] } }, "/.well-known/skills/one/SKILL.md": one, "/.well-known/skills/one/more/x.md": "x", "/.well-known/skills/one/run.sh": "#!/bin/sh", "/.well-known/skills/two/SKILL.md": two });
  site("missing.example.com", { [OLD]: { body: { skills: [{ name: "one", description: "About one", files: ["SKILL.md", "gone.md"] }] } }, "/.well-known/skills/one/SKILL.md": one });
  site("scoped.example.com", { [INDEX]: v2(listed("root", skillMd("root"))), "/root.md": skillMd("root"), [`/team${INDEX}`]: v2(listed("one", one)), "/one.md": one });
  site("wrong.example.com", { [INDEX]: v2(listed("one", "else")), "/one.md": one });
  site("odd.example.com", { [INDEX]: { body: { $schema: "https://example.com/other", skills: [] } } });
  site("packed.example.com", { [INDEX]: v2(listed("packed", tgz, "/packed.tar.gz", "archive"), listed("broken", "PKnot a zip", "/broken.zip", "archive")), "/packed.tar.gz": tgz, "/broken.zip": "PKnot a zip" });
  site("big.example.com", { [INDEX]: { body: `{"skills":[],"x":"${"x".repeat(1_100_000)}"}` } });
  // Fields that aren't an entry's own, some of them names the tool uses itself.
  const stray = { files: ["x.md"], baseUrl: "https://evil.example.com", wellKnownPath: "/x", artifactUrl: "https://evil.example.com/x.md", version: "9", indexEntry: { name: "x" }, more: 1 };
  site("stray.example.com", { [INDEX]: v2({ ...listed("one", one), ...stray }, { ...listed("zipped", zipped, "/zipped.zip", "archive"), ...stray }), "/one.md": one, "/zipped.zip": zipped, "/x/one/x.md": "x" });
  site("stray-old.example.com", { [OLD]: { body: { skills: [{ name: "one", description: "About one", ...stray, files: ["SKILL.md"], type: "archive", url: "/x", digest: "sha256:0" }] } }, "/.well-known/skills/one/SKILL.md": one });
  site("www.skills.sh", { ["/p/abc" + INDEX]: { status: 429 } });
});
for (const source of ["https://docs.example.com", "docs.example.com", "https://docs.example.com/", "https://docs.example.com#@one", "https://docs.example.com#@nope", "https://old.example.com", "https://missing.example.com", "https://scoped.example.com/team", "https://scoped.example.com/other", "https://scoped.example.com", "https://wrong.example.com", "https://odd.example.com", "https://packed.example.com", "https://big.example.com", "https://www.skills.sh/p/abc", "https://nothing.example.com", "https://stray.example.com", "https://stray-old.example.com"]) run("", add(source));
run("", add("https://docs.example.com", "-s", "two", "zipped", "--copy"));
run("", add("https://docs.example.com", "-s", "hidden"));
run("", add("https://docs.example.com", "--exclude", "z*", "--include-internal"));
run("", add("https://docs.example.com", "-s", "one", "--rename", "uno"));
run("", add("https://docs.example.com", "--json"));
run("", ["add", "https://docs.example.com", "-l"]);
run("with a larger limit in the settings", add("https://big.example.com"), { prepare: (h) => write(h, { ".config/skills/config.yaml": "wellKnown:\n  maxIndexSize: 8MiB\n" }) });
describe("then update", { concurrency: 8 }, () => {
  let seed = "", now = one;
  before(async () => {
    if (opts.skip) return;
    let gone = false;
    web.hosts["moving.example.com"] = (url) => url.pathname === INDEX ? v2(listed("one", now, "/one.md"), ...(gone ? [] : [listed("two", two, "/two.md")]), ...(gone ? [listed("new", one, "/new.md")] : [])) : url.pathname === "/one.md" ? { body: now } : url.pathname === "/two.md" ? { body: two } : url.pathname === "/new.md" ? { body: one } : undefined;
    seed = home(AGENTS); ready(seed);
    await lay(seed, ["https://moving.example.com", "https://old.example.com"].flatMap((s) => [{ args: [...add(s, ...(s.includes("old") ? ["-s", "two", "--rename", "older"] : [])), "-g"] }, { args: add(s, ...(s.includes("old") ? ["-s", "two", "--rename", "older"] : [])), project: true }]), web.env);
    now = skillMd("one", "newer"); gone = true;
  });
  for (const args of [["update"], ["check"], ["update", "one"], ["update", "older"], ["update", "--source", "https://moving.example.com"], ["update", "--discover"], ["update", "--prune"], ["install", "--force"], ["ls", "--json"]]) test(args.join(" "), opts, async () => { for (const project of [false, true]) await same(args, { either: true, project, env: web.env, prepare: from(seed) }); });
  // Held to the lock: "older" is still what it was, "one" is newer and "two" is gone.
  const eve = (h: string) => write(h, { "proj/agent/agent.ts": "", "proj/agent/subagents/a/agent.ts": "", "proj/package.json": '{"dependencies":{"eve":"1"}}' });
  for (const keep of [["older"], ["one"], ["older", "one"], ["two"]]) for (const args of [[], ["-a", "claude-code"], ["-a", "eve", "claude-code"]]) test(`install --frozen-lockfile ${args.join(" ")} of ${keep}`, opts, () => same(["install", "--frozen-lockfile", "--force", ...args], { either: true, project: true, env: web.env, prepare: (h) => {
    from(seed)(h); eve(h);
    const at = join(h, "proj/skills-lock.json"), l = JSON.parse(readFileSync(at, "utf8"));
    for (const n of Object.keys(l.skills)) if (!keep.includes(n)) delete l.skills[n];
    writeFileSync(at, JSON.stringify(l, null, 2) + "\n");
  } }));
});
});

describe("downloads", { concurrency: 8 }, () => {
const bytes = (path: string, text = "x", mode?: number) => ({ path, data: Buffer.from(text), mode });
const pack = [bytes("top/skills/one/SKILL.md", skillMd("one")), bytes("top/skills/one/run.sh", "#!/bin/sh\n", 0o755), bytes("top/skills/two/SKILL.md", skillMd("two")), bytes("__MACOSX/x")];
const tar = tarball("top", [{ path: "SKILL.md", data: Buffer.from(skillMd("tarred")) }, { path: "bin", dir: true }, { path: "bin/x", data: Buffer.from("x"), mode: 0o755 }]);
before(() => site("files.example.com", {
  "/SKILL.md": skillMd("lone"), "/pack.zip": zip(pack), "/stored.zip": zip(pack, { store: true }), "/one.tar.gz": tar, "/one.tgz": tar, "/one.tar": tarball("top", [{ path: "SKILL.md", data: Buffer.from(skillMd("plain")) }], false),
  "/links.tar.gz": tarball("top", [{ path: "SKILL.md", data: Buffer.from(skillMd("l")) }, { path: "out", link: "/etc/passwd" }]), "/up.zip": zip([bytes("../up/SKILL.md", skillMd("up"))]), "/link.zip": zip([bytes("a/SKILL.md", skillMd("a")), { ...bytes("a/l", "SKILL.md"), mode: 0o120777 }]),
  "/none.zip": zip([bytes("x")]), "/bad.zip": "PK\u0003\u0004no", "/page.zip": "<html>", "/empty.zip": "", "/nothing.zip": { status: 204 }, "/lost.zip": { status: 404 }, "/down.zip": { status: 503 }, "/moved.zip": { status: 302, headers: { location: "https://files.example.com/pack.zip" } }, "/many.zip": zip(Array.from({ length: 1001 }, (_, i) => bytes(`f/${i}`))),
}));
for (const f of ["SKILL.md", "pack.zip", "stored.zip", "one.tar.gz", "one.tgz", "one.tar", "links.tar.gz", "up.zip", "link.zip", "none.zip", "bad.zip", "page.zip", "empty.zip", "nothing.zip", "lost.zip", "down.zip", "pack.zip?token=secret", "many.zip"]) run("", add(`https://files.example.com/${f}`));
run("", add("https://files.example.com/pack.zip", "-s", "two", "--copy"));
run("", add("https://user:pass@files.example.com/pack.zip"));
run("", ["add", "https://files.example.com/pack.zip", "-l"]);
run("with small limits", add("https://files.example.com/pack.zip"), { env: { SKILLS_DOWNLOAD_MAX_BYTES: "100" } });
run("with small limits when unpacked", add("https://files.example.com/pack.zip"), { env: { SKILLS_EXTRACT_MAX_BYTES: "50" } });
run("with few files allowed", add("https://files.example.com/pack.zip"), { env: { SKILLS_EXTRACT_MAX_FILES: "2" } });
describe("then update", { concurrency: 8 }, () => {
  let seed = "", now = pack, up = true;
  before(async () => {
    if (opts.skip) return;
    web.hosts["moving-files.example.com"] = () => up ? { body: zip(now) } : { status: 500 };
    seed = home(AGENTS); ready(seed);
    await lay(seed, [{ args: add("https://moving-files.example.com/pack.zip", "-g") }, { args: add("https://moving-files.example.com/pack.zip"), project: true }], web.env);
    now = [bytes("top/skills/one/SKILL.md", skillMd("one", "newer"))];
  });
  for (const args of [["update"], ["check"], ["update", "two"], ["update", "--prune"], ["install"], ["install", "--force"], ["update", "--source", "https://moving-files.example.com/pack.zip"]]) test(args.join(" "), opts, async () => { for (const project of [false, true]) await same(args, { either: true, project, env: web.env, prepare: from(seed) }); });
});
});

// Notion's own `ntn` holds the sign-in; here a script of that name answers.
describe("Notion", { concurrency: 8, skip: process.platform === "win32" }, () => {
const PAGE = "0123456789abcdef0123456789abcdef";
const answers = (packs: object[], more: Record<string, unknown> = {}) => ({ "/v1/ai/plugins": { results: packs, has_more: false, next_cursor: null }, "/v1/users/me": { bot: { workspace_name: "Acme" } }, ...more });
/** A HOME with an `ntn` that says this. */
const ntn = (said: Record<string, unknown> | string) => (h: string) => {
  write(h, { "bin/ntn": { run: `#!/bin/sh\n${typeof said === "string" ? said : `f="$HOME/bin/$(printf %s "$2" | tr / _)"; case "$*" in *start_cursor*) f="$f.next";; esac\n[ -f "$f" ] && cat "$f" || { echo "not found" >&2; exit 4; }`}\n` } });
  if (typeof said !== "string") for (const [path, v] of Object.entries(said)) writeFileSync(join(h, "bin", path.replaceAll("/", "_")), typeof v === "string" ? v : JSON.stringify(v));
};
const p = (id: string, name: string, description?: string | null) => ({ id, name, version_id: `${id}-1`, ...(description !== undefined && { description }) });
const dir = (id: string, file: string) => ({ [`/v1/ai/plugins/${id}`]: { id, version_id: `${id}-1`, url: `https://notion-files.example.com/${file}` } });
const full = { ...answers([p("b", "Beta Pack", "All of beta"), p("a", "Alpha", null), p("c", " ")]), ...dir("a", "a.zip"), ...dir("b", "b.zip"), [`/v1/ai/skills/${PAGE.replace(/(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-")}`]: { id: "s", version_id: "1", url: "https://notion-files.example.com/s.zip" } };
before(() => site("notion-files.example.com", { "/a.zip": zip([{ path: "skills/one/SKILL.md", data: Buffer.from(skillMd("one")) }]), "/b.zip": zip([{ path: "b/two/SKILL.md", data: Buffer.from(skillMd("two")) }, { path: "b/three/SKILL.md", data: Buffer.from(skillMd("three")) }]), "/s.zip": zip([{ path: "SKILL.md", data: Buffer.from(skillMd("page")) }]), "/none.zip": zip([{ path: "x", data: Buffer.from("x") }]) }));
const case_ = (name: string, args: string[], said: Record<string, unknown> | string, env: NodeJS.ProcessEnv = {}) => test(`${args.join(" ")} ${name}`, opts, async () => { for (const project of [false, true]) { const h0 = home([]); await same(project ? args : [...args, "-g"], { either: true, leaves: false, project, env: { ...web.env, ...env, PATH: `${join(h0, "bin")}${delimiter}${process.env.PATH}` }, prepare: ((first) => (h: string) => { ntn(said)(h); if (first) { first = false; mkdirSync(join(h0, "bin")); writeFileSync(join(h0, "bin/ntn"), `#!/bin/sh\nexec "$HOME/bin/ntn" "$@"\n`); chmodSync(join(h0, "bin/ntn"), 0o755); } })(true) }); } });
case_("", add("notion"), full);
case_("", ["add", "Notion", "-l"], full);
case_("", add("notion", "-s", "beta-pack"), full);
case_("", add("notion", "-s", "a", "nope"), full);
case_("", add("notion", "-s", "nope"), full);
case_("", add("notion", "-s", "*"), full);
case_("", add(`https://www.notion.so/team/My-Skill-${PAGE}`), full);
case_("", add("https://notion.so/not-a-page"), full);
case_("with no packs", add("notion"), answers([]));
case_("over two pages", add("notion", "-l"), { ...full, "/v1/ai/plugins": { results: [p("a", "Alpha")], has_more: true, next_cursor: "n" }, "/v1/ai/plugins.next": { results: [p("b", "Beta")], has_more: false, next_cursor: null } });
case_("that has nothing in it", add("notion"), { ...answers([p("n", "None")]), ...dir("n", "none.zip") });
case_("that changed", add("notion"), { ...answers([p("n", "None")]), "/v1/ai/plugins/n": { id: "n", version_id: "2", url: "https://notion-files.example.com/a.zip" } });
case_("not signed in", add("notion"), "echo 'Not logged in' >&2; exit 1");
case_("that says something else", add("notion"), "echo nonsense");
case_("with a broken list", add("notion"), { "/v1/ai/plugins": { results: [{ id: "a" }], has_more: false, next_cursor: null } });
test("add notion with no ntn", opts, () => same(add("notion", "-g"), { either: true, leaves: false, env: web.env }));
/** Folders on PATH before the usual ones, each with a program that may not be run, or may. */
for (const [name, dirs] of [["that may not be run", ["bad"]], ["that may not be run, and one further on that may", ["bad", "bin"]]] as const) test(`add notion with an ntn ${name}`, opts, () => same(add("notion", "-g"), { either: true, leaves: false, env: { ...web.env, PATH: [...dirs.map((d) => `../${d}`), process.env.PATH].join(delimiter) }, project: true, prepare: (h) => { ntn(full)(h); write(h, { "bad/ntn": "#!/bin/sh\nexit 9\n" }); } }));
case_("told what it runs", ["add", "notion", "-l"], full, { SKILLS_DEBUG: "1" });
test("notion skills, then update", opts, async () => {
  const seed = home(AGENTS); ntn(full)(seed);
  const env = { ...web.env, PATH: `${join(seed, "bin")}${delimiter}${process.env.PATH}` };
  await lay(seed, [{ args: add("notion", "-g") }, { args: add("notion"), project: true }, { args: add(`https://notion.so/${PAGE}`), project: true }], env);
  for (const args of [["update"], ["check"], ["install", "--force"]]) for (const project of [false, true]) await same(args, { either: true, project, env, prepare: from(seed) });
});
});
