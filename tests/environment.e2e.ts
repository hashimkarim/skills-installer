// What the environment changes, in both programs: where agents keep their
// skills, GitHub's host and tokens, git's own settings, and how much is asked
// at once. Opt-in: see parity.e2e.ts.
import { strict as assert } from "node:assert";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { before, describe, test } from "node:test";
import { pathToFileURL } from "node:url";
import { AGENTS, from, type How, lay, opts, ours, same, theirs } from "./both.ts";
import { type Files, home, Hub, skillMd, write } from "./lib.ts";
import { Net } from "./net.ts";

const hub = new Hub(), web = new Net();
/** A case in a HOME, where `HOME` in the environment names it. */
const run = (name: string, args: string[], env: NodeJS.ProcessEnv, { prepare = () => {}, ...how }: How = {}) =>
  test(`${args.join(" ")} ${name || JSON.stringify(env)}`, opts, () => same(args, { either: true, ...how, env: { ...web.env, ...env }, prepare: (h) => { hub.use(h); prepare(h); } }));
const site = (n: number) => `s${n}.example.com`;

before(async () => {
  if (opts.skip) return;
  await web.start();
  web.github(hub);
  const pack: Files = { "skills/one/SKILL.md": skillMd("one"), "skills/two/SKILL.md": skillMd("two") };
  for (const n of ["o/pack", "vercel-labs/snap", "o/sub"]) await hub.repo(n, pack);
  web.hosts["mirror.example.com"] = web.hosts["skills.sh"];
});

describe("where agents keep their skills", { concurrency: 8 }, () => {
  const HOMES = { AUTOHAND_HOME: "autohand-code", CLAUDE_CONFIG_DIR: "claude-code", CODEX_HOME: "codex", GROK_HOME: "grok", HERMES_HOME: "hermes-agent", SARVAM_HOME: "sarvam-code", VIBE_HOME: "mistral-vibe", REASONIX_HOME: "reasonix", QWEN_HOME: "qwen-code", OPENCLAW_HOME: "openclaw", OPENCLAW_STATE_DIR: "openclaw", HERMES_DATA_DIR_SUFFIX: "hermes-agent" };
  for (const [name, agent] of Object.entries(HOMES)) for (const value of ["elsewhere", " elsewhere ", " "]) {
    run(`with ${name}=${JSON.stringify(value)}`, ["add", "./lone", "-g", "-y", "-a", agent], { [name]: value }, { prepare: (h) => write(h, { "lone/SKILL.md": skillMd("lone") }) });
    run(`with ${name}=${JSON.stringify(value)}`, ["add", "./lone", "-g", "-y"], { [name]: value }, { agents: [], prepare: (h) => { write(h, { "lone/SKILL.md": skillMd("lone") }); mkdirSync(join(h, "elsewhere"), { recursive: true }); } });
  }
  const lone = (more: string[] = []) => ({ agents: [], project: true, prepare: (h: string) => { write(h, { "proj/lone/SKILL.md": skillMd("lone") }); for (const d of more) mkdirSync(join(h, d), { recursive: true }); } });
  const add = ["add", "./lone", "-y"];
  run("", add, { ASTRBOT_ROOT: "/x" }, lone()); run("", add, { ASTRBOT_ROOT: " " }, lone()); run("in one of its projects", add, {}, lone(["proj/data/plugins"]));
  run("", add, { FLATPAK_XDG_CONFIG_HOME: "conf" }, lone(["proj/conf/zed"])); run("", add, { APPDATA: "conf" }, lone(["proj/conf/Zed"])); run("", add, { XDG_CONFIG_HOME: "conf" }, lone(["proj/conf/zed", "proj/conf/amp", "proj/conf/goose"]));
  run("", [...add, "-g"], { XDG_CONFIG_HOME: "conf" }, lone(["proj/conf/zed", "proj/conf/amp", "proj/conf/goose"])); run("", [...add, "-g"], { XDG_STATE_HOME: "state" }, lone([".claude"]));
});

describe("GitHub", { concurrency: 4 }, () => {
  for (const s of ["o/pack", "ghe.example.com/o/pack", "https://ghe.example.com/o/pack", "https://github.com/o/pack", "github:o/pack"]) for (const GH_HOST of ["ghe.example.com", " ", "https://x", "github.com"])
    run("", ["add", s, "-g", "-y"], { GH_HOST }, { leaves: false, prepare: (h) => { writeFileSync(join(h, ".gitconfig"), readFileSync(join(h, ".gitconfig"), "utf8").replace("insteadOf = https://github.com/", "$&\n\tinsteadOf = https://ghe.example.com/")); } });
  run("", ["add", "vercel-labs/snap", "-g", "-y"], { SKILLS_DOWNLOAD_URL: "https://mirror.example.com" });
  run("", ["add", "vercel-labs/snap", "-g", "-y"], { SKILLS_DOWNLOAD_URL: "https://gone.example.com" });
  /** A `gh` that has this token, or none: the person's own is never asked. */
  const gh = (token?: string) => (h: string) => write(h, { "bin/gh": { run: `#!/bin/sh\n${token ? `[ "$1 $2" = "auth token" ] && echo ${token} && exit 0\n` : ""}exit 1\n` } });
  for (const [what, vars, token] of [["GITHUB_TOKEN", { GITHUB_TOKEN: "one" }], ["GH_TOKEN", { GH_TOKEN: "two" }], ["both", { GITHUB_TOKEN: "one", GH_TOKEN: "two" }], ["gh's", {}, "three"], ["none", {}]] as [string, NodeJS.ProcessEnv, string?][]) for (const refuse of [false, true]) for (const repo of ["vercel-labs/snap", "o/pack"])
    test(`the token sent for ${repo}: ${what}${refuse ? ", when GitHub refuses without one" : ""}`, opts, async () => {
      // Each program has a web of its own, so who sent what is known.
      const sent = await Promise.all([theirs, ours].map(async (program) => {
        const net = await new Net().start(), seen = new Set<string>();
        net.github(hub);
        for (const [host, answer] of Object.entries(net.hosts)) net.hosts[host] = (url, headers) => { seen.add(`${host} ${headers.authorization ?? "-"}`); return refuse && host === "api.github.com" && !headers.authorization ? { status: 403, body: "{}", headers: { "x-ratelimit-remaining": "0" } } : answer(url, headers); };
        const h = home(AGENTS); hub.use(h); gh(token)(h);
        const r = await program(h, h, ["add", repo, "-g", "-y"], { ...net.env, ...vars, PATH: `${join(h, "bin")}${delimiter}${process.env.PATH}` });
        net.close();
        assert.equal(r.status, 0, r.stdout + r.stderr);
        return seen;
      }));
      assert.deepEqual([...sent[1]].sort(), [...sent[0]].sort());
      assert.ok(![...sent[1]].some((s) => !s.startsWith("api.github.com ") && !s.endsWith(" -")), "only GitHub's API is told the token");
    });
});

describe("git", { concurrency: 8 }, () => {
  const none = (h: string) => writeFileSync(join(h, ".gitconfig"), ""), to = pathToFileURL(hub.dir).href + "/", url = "https://git.example.com/o/pack.git";
  const two = { GIT_CONFIG_COUNT: "2", GIT_CONFIG_KEY_0: `url.${to}.insteadOf`, GIT_CONFIG_VALUE_0: "https://git.example.com/", GIT_CONFIG_KEY_1: "protocol.file.allow", GIT_CONFIG_VALUE_1: "always" };
  run("with settings in GIT_CONFIG_COUNT", ["add", url, "-g", "-y"], two, { prepare: none });
  run("with a wrong GIT_CONFIG_COUNT", ["add", url, "-g", "-y"], { ...two, GIT_CONFIG_COUNT: "x" }, { prepare: none, leaves: false });
  run("with settings in GIT_CONFIG_PARAMETERS", ["add", url, "-g", "-y"], { GIT_CONFIG_PARAMETERS: `'url.${to}.insteadOf'='https://git.example.com/' 'protocol.file.allow'='always'` }, { prepare: none });
  run("with GIT_SSH_COMMAND", ["add", "git@git.example.com:o/pack.git", "-g", "-y"], { GIT_SSH_COMMAND: "echo called >> \"$HOME/ssh.txt\"; false" }, { leaves: false });
  // What git is told of the tokens there are, by a git that writes it down.
  const LAB = "https://gitlab.com/o/pack", OWN = "https://lab.example.com/o/pack.git", secrets = /s3cret/;
  for (const [address, vars, token] of [
    ["https://github.com/o/pack", { GITHUB_TOKEN: "s3cret-hub", GITLAB_TOKEN: "s3cret-lab" }, "x-access-token:s3cret-hub"], ["https://github.com/o/pack", { GH_TOKEN: " s3cret-gh " }, "x-access-token:s3cret-gh"], ["https://github.com/o/pack", { GITHUB_TOKEN: "s3cret-hub", GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "http.extraHeader", GIT_CONFIG_VALUE_0: "X: y" }],
    [LAB, { GITLAB_TOKEN: "s3cret-lab", GITHUB_TOKEN: "s3cret-hub" }, "oauth2:s3cret-lab"], [LAB, { CI_JOB_TOKEN: "s3cret-job" }, "gitlab-ci-token:s3cret-job"], [LAB, { GITLAB_TOKEN: "s3cret-lab", CI_SERVER_URL: "https://lab.example.com" }], [LAB, { GITHUB_TOKEN: "s3cret-hub" }],
    [OWN, { CI_JOB_TOKEN: "s3cret-job", CI_SERVER_URL: "https://lab.example.com/" }, "gitlab-ci-token:s3cret-job"], [OWN, { CI_JOB_TOKEN: "s3cret-job", CI_SERVER_URL: "http://lab.example.com" }], [OWN, { GITLAB_TOKEN: "s3cret-lab" }], [url, { GITLAB_TOKEN: "s3cret-lab", GITHUB_TOKEN: "s3cret-hub", CI_JOB_TOKEN: "s3cret-job" }],
  ] as [string, NodeJS.ProcessEnv, string?][]) if (process.platform !== "win32") test(`what git is told for ${address} with ${JSON.stringify(vars)}`, opts, async () => {
    const [a, b] = await Promise.all([theirs, ours].map(async (program) => {
      const h = home(AGENTS);
      hub.use(h, "https://github.com/", "https://gitlab.com/", "https://lab.example.com/", "https://git.example.com/");
      write(h, { "bin/git": { run: `#!/bin/sh\ncase " $* " in *" clone "*|*" fetch "*) env | grep "^GIT_CONFIG_[CKV]" >> "$HOME/told.txt"; echo "ran" >> "$HOME/told.txt";; esac\nPATH="$REST" exec git "$@"\n` } });
      const r = await program(h, h, ["add", address, "-g", "-y"], { ...web.env, ...vars, REST: process.env.PATH, PATH: `${join(h, "bin")}${delimiter}${process.env.PATH}` });
      assert.equal(r.status, 0, r.stdout + r.stderr);
      assert.doesNotMatch(r.stdout + r.stderr, secrets);
      return [...new Set(readFileSync(join(h, "told.txt"), "utf8").split("\n"))].sort();
    }));
    assert.deepEqual(b, a);
    assert.deepEqual(b.flatMap((l) => /AUTHORIZATION: basic (.*)/.exec(l)?.[1] ?? []).map((x) => Buffer.from(x, "base64").toString()), token ? [token] : []);
    const own = new URL(address).origin;
    for (const l of b.filter((l) => l.startsWith("GIT_CONFIG_KEY_") && l.includes("https://"))) assert.ok(l.includes(`=http.${own}/`), `${l} for ${own}`);
  });
  run("inside another repo", ["add", "o/pack", "-g", "-y"], { GIT_DIR: "/nowhere", GIT_WORK_TREE: "/nowhere", GIT_INDEX_FILE: "/nowhere/i" });
  if (process.platform !== "win32") run("with a git that may not be run, and one further on that may", ["add", url, "-g", "-y"], { ...two, PATH: `../bad${delimiter}bad${delimiter}${process.env.PATH}` }, { prepare: (h: string) => write(h, { "bad/git": "#!/bin/sh\nexit 9\n" }) });
  run("with no git to run", ["add", url, "-g", "-y"], { PATH: "/nowhere" }, { leaves: false });
});

test("how many are asked at once", opts, async () => {
  const seed = home([".claude"]);
  let now = 0, most = 0;
  for (let n = 0; n < 9; n++) web.hosts[site(n)] = async (url) => {
    most = Math.max(most, ++now);
    await new Promise((ok) => setTimeout(ok, 300));
    now--;
    return url.pathname === "/.well-known/skills/index.json" ? { body: { skills: [{ name: `k${n}`, description: "x", files: ["SKILL.md"] }] } } : url.pathname.endsWith("/SKILL.md") ? { body: skillMd(`k${n}`) } : undefined;
  };
  await lay(seed, Array.from({ length: 9 }, (_, n) => ({ args: ["add", `https://${site(n)}`, "-g", "-y"] })), web.env);
  for (const [limit, want] of [["1", undefined], ["3", undefined], ["nine", undefined], [undefined, undefined]] as [string?, number?][]) {
    const peak: number[] = [];
    for (const program of [theirs, ours]) {
      const h = home([".claude"]); from(seed)(h); most = 0;
      const r = await program(h, h, ["check", "-g"], { ...web.env, ...(limit && { SKILLS_CLONE_CONCURRENCY: limit }) });
      assert.equal(r.status, 0, r.stdout + r.stderr);
      peak.push(most);
    }
    assert.equal(peak[1], peak[0], `SKILLS_CLONE_CONCURRENCY=${limit}: at once, ours and theirs`);
  }
});

describe("options written out", { concurrency: 8 }, () => {
  const lone = (h: string) => write(h, { "lone/SKILL.md": skillMd("lone"), "proj/lone/SKILL.md": skillMd("lone") });
  for (const args of [["--global", "--yes", "--quiet"], ["--global", "--yes", "--agent", "codex", "--skill", "lone"], ["--global", "--list"]]) run("", ["add", "./lone", ...args], {}, { prepare: lone, leaves: false });
  run("", ["add", "./lone", "--project", "--yes"], {}, { prepare: lone, project: true });
  test("the other commands", opts, async () => {
    const seed = home(AGENTS); hub.use(seed); lone(seed);
    await lay(seed, [{ args: ["add", "o/pack", "-g", "-y"] }, { args: ["add", "o/pack", "-y"], project: true }], web.env);
    write(seed, { "proj/package.json": JSON.stringify({ workspaces: ["w"], dependencies: {} }), "proj/w/package.json": JSON.stringify({ name: "w", dependencies: { dep: "1" } }), "proj/node_modules/dep/package.json": JSON.stringify({ name: "dep", version: "1.0.0" }), "proj/node_modules/dep/skills/d/SKILL.md": skillMd("d") });
    for (const args of [["remove", "--global", "--yes", "--quiet", "one"], ["remove", "--skill", "one", "--agent", "codex", "--yes"], ["list", "--global", "--agent", "codex"], ["list", "--project"], ["update", "--global", "--yes"], ["update", "--project", "--yes"], ["sync", "--recursive", "--yes", "--agent", "codex"], ["config", "list", "--local"], ["config", "path", "--global"]])
      await same(args, { project: true, either: true, leaves: false, prepare: from(seed), env: web.env });
  });
});
