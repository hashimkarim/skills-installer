// Opt-in: SKILLS_INSTALLER_E2E=1 node --test tests/config.e2e.ts
// `config` with the same words, over the same files, in this CLI and the real one.
import { chmodSync, mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { opts, same, uncaught, type How } from "./both.ts";

const LOCAL = "proj/skills.config.yaml", GLOBAL = ".config/skills/config.yaml";
type Files = { [path: string]: string };
const lay = (files: Files) => (h: string) => { for (const [p, text] of Object.entries(files)) { mkdirSync(dirname(join(h, p)), { recursive: true }); writeFileSync(join(h, p), text); } };
/** `config …` in the project, over these files. */
const run = (words: string, files: Files = {}, how: How = {}) =>
  test(`config ${words}${Object.keys(files).length ? " over " + JSON.stringify(files) : ""}`.slice(0, 160), { ...opts, concurrency: true }, () => same(["config", ...words.split(" ").filter(Boolean)], { project: true, leaves: false, prepare: lay(files), ...how }));

const L = "# mine\nmode: copy # why\n\n# rules\nagents:\n  include: [claude-code, codex]\n  # none\n  exclude: []\nexclude:\n  - \"a*\"\n  - b\n";
const G = "scope: global\ntelemetry: false\naudit:\n  exclude:\n    - acme/x\ngit: { submodules: all }\nmode: symlink\nwellKnown:\n  maxIndexSize: 8MiB\n";
const both = { [LOCAL]: L, [GLOBAL]: G };
const BAD = "mode: fast\nmodes: copy\nscope: global\nagents:\n  include: [claude, codex]\n  nope: 1\nexclude: a\nlockfile: null\ngit: all\naudit: 1\n";

for (const words of ["", "list", "ls", "-l", "-g", "list --json", "-l --json", "-g --json", "-l -g", "-lg", "--help", "-h", "get --help", "get", "get mode", "get mode --json", "get -l mode", "get -g mode", "get -g mode --json", "get -l scope", "get -l scope --json", "get exclude", "get agents.exclude", "get -l agents.exclude", "get agents.default", "get audit", "get -g audit", "get audit --json", "get audit.exclude", "get audit.enabled", "get telemetry", "get wellKnown.maxIndexSize", "get nope", "get agent.default", "get -l -g mode", "path", "path -l", "path -g", "path --json", "path -l --json", "path -g --json", "path -l -g", "validate", "validate -l", "check -g", "validate --json", "validate -l -g"]) {
  run(words, {}, { either: true });
  run(words, both, { either: true });
}
for (const words of ["", "--json", "-l", "-l --json", "validate", "validate --json", "check -l", "get mode", "get -l mode"]) run(words, { [LOCAL]: BAD }, { either: true });
for (const words of ["-g", "validate", "get audit"]) run(words, { [GLOBAL]: BAD }, { either: true });
for (const bad of ["mode: [a\n", "- a\n", "mode: a\nmode: b\n", "a: b: c\n", "mode: *x\n", "text\n", "\tmode: a\n", "mode: 'a\n"]) for (const words of ["", "validate", "get -l mode", "set mode copy", "unset mode"]) run(words, { [LOCAL]: bad }, { either: true });
run("", { "proj/skills.config.yml": L, [GLOBAL]: G });
run("", { "proj/skills.config.yml": L, [LOCAL]: "mode: auto\n" });
for (const words of ["-l", "-l --json", "validate", "path", "set mode auto", "unset mode"]) run(words, { "proj/skills.config.yml": L, [LOCAL]: "mode: auto\n" }, { either: true });
for (const words of ["set mode auto", "init", "path"]) run(words, { "proj/skills.config.yml": L }, { either: true });
run("", both, { env: { SKILLS_NO_CONFIG: "1" } });
run("", { ...both, "other.yaml": "mode: auto\nscope: global\n" }, { env: { SKILLS_CONFIG: "../other.yaml" } });
run("--json", { ...both, "other.yaml": "mode: auto\nscope: global\n" }, { env: { SKILLS_CONFIG: "../other.yaml" } });
run("", both, { env: { SKILLS_CONFIG: "nope.yaml" }, fails: /does not exist/ });
run("", both, { env: { INSTALL_INTERNAL_SKILLS: "1", FORCE_COLOR: "1" } });
run("-l", both, { env: { FORCE_COLOR: "1" } });
run("--help", {}, { env: { FORCE_COLOR: "1" } });
run("get telemetry", {}, { env: { DISABLE_TELEMETRY: "" } });

const SET: [string, string?][] = [
  ["mode copy"], ["mode symlink"], ["mode fast", "x"], ["mode a b", "x"], ["mode", "x"], ["", "x"], ["nope 1", "x"], ["scope global", "x"], ["-g scope global"], ["-g scope here", "x"], ["-g telemetry no"], ["-g telemetry maybe", "x"], ["lockfile 0"], ["lockfile TRUE"],
  ["gitignore true"], ["gitignore Always"], ["gitignore never"], ["gitignore maybe", "x"], ["duplicates error"], ["duplicates all", "x"], ["symlinks reject"], ["symlinks x", "x"], ["-g git.submodules all"], ["-g git.submodules x", "x"], ["git.submodules all", "x"], ["fullDepth yes"], ["includeInternal 1"],
  ["exclude a b,c a"], ["exclude {a,b}* c"], ["exclude ,", "x"], ["agents.default claude-code codex,claude-code"], ["agents.include claude", "x"], ["agents.exclude ,", "x"], ["-g audit false"], ["-g audit.enabled no"], ["-g audit.exclude acme/x acme/y@z"], ["-g audit.exclude ,", "x"],
  ["wellKnown.maxIndexSize 8MiB"], ["wellKnown.maxIndexSize 2048"], ["wellKnown.maxIndexSize 1TiB", "x"], ["-l -g mode copy", "x"], ["--json mode copy"], ["--nope mode copy", "x"],
];
for (const [words, bad] of SET) for (const files of [{}, both]) run(`set ${words}`, files, bad ? { fails: /./ } : { leaves: /config\.yaml/ });
for (const key of ["mode", "exclude", "agents.include", "agents.exclude", "-g scope", "-g audit", "-g audit.exclude", "-g git.submodules", "-g wellKnown.maxIndexSize", "lockfile", "nope", "", "-l -g mode"]) for (const files of [{}, both]) run(`unset ${key}`, files, { either: true });
run("rm mode", both); run("delete mode", both);
// The tool ends with a stack trace here; ours says the same thing without it.
for (const [words, files] of [["unset agents.default", { [LOCAL]: "mode: copy\n" }], ["set agents.default codex", { [LOCAL]: "agents:\n" }], ["set agents.default codex", { [LOCAL]: "agents: [a]\n" }], ["unset mode", { [LOCAL]: "a: &x 1\nmode: copy\n" }]] as [string, Files][]) run(words, files, { either: true, words: "a stack trace" });
for (const audit of ["true", "false # why", "{ enabled: false, exclude: [a/b] }", "\n  enabled: true"]) for (const words of ["set -g audit.exclude x/y", "set -g audit.enabled false", "unset -g audit.enabled", "unset -g audit.exclude", "set -g audit true"]) run(words, { [GLOBAL]: `# top\naudit: ${audit}\nscope: global\n` });
for (const text of ["", "\n", "# only this\n", "---\n", "---\nmode: auto\n", "{ mode: auto }\n", "{\n  mode: auto, # c\n  exclude: [a, b]\n}\n", "mode: 'auto'\r\nlockfile: true\r\n", "mode: |\n  auto\n# end\n", "\n\n# a\n\nmode: auto\n\n\n\nlockfile:   true\n\n# z\n", "agents: {include: [codex]}\n", "lockfile: true\n---\nmode: copy\n", `exclude: [${Array.from({ length: 14 }, (_, i) => `skill-${i}`).join(", ")}]\n`]) {
  for (const words of ["set mode copy", "set agents.default codex", "unset mode"]) run(words, { [LOCAL]: text }, { either: true });
}
for (const words of ["init", "init -g", "init --force", "init -g --force", "init -l -g", "init --json"]) for (const files of [{}, both]) run(words, files, { either: true });

const script = (text: string) => (h: string) => { lay(both)(h); writeFileSync(join(h, "ed.sh"), `#!/bin/sh\n${text}\n`); chmodSync(join(h, "ed.sh"), 0o755); };
for (const [what, text, words] of [["changes it", 'echo "editing $@"; for f; do :; done; echo "lockfile: false" >> "$f"', "edit"], ["breaks it", 'for f; do :; done; echo "nope: 1" >> "$f"', "edit -g"], ["fails", "exit 7", "edit"]] as const) {
  test(`config ${words} with an editor that ${what}`, opts, () => same(["config", ...words.split(" ")], { project: true, leaves: false, either: true, tidy: uncaught, prepare: script(text), env: { VISUAL: " ../ed.sh  --wait ", EDITOR: "false" } }));
}
run("edit", {}, { env: { VISUAL: "", EDITOR: "true" }, leaves: /config\.yaml/ });
run("edit -g", {}, { env: { EDITOR: "true" }, leaves: /config\.yaml/ });
run("edit", both, { env: { EDITOR: "no-such-editor" }, fails: /ENOENT/, words: "a stack trace" });
for (const words of ["", "nope", "listing x"]) if (words) run(words, {}, { fails: /must be one of/ });

test("config set through a link to a file in the project", opts, () => same(["config", "set", "mode", "copy"], { project: true, leaves: false, prepare: (h) => { lay({ "proj/real.yaml": L })(h); symlinkSync("real.yaml", join(h, LOCAL)); } }));
for (const words of [["set", "mode", "copy"], ["list"], ["unset", "mode"], ["init", "--force"]]) test(`config ${words.join(" ")} through a link out of the project`, opts, () => same(["config", ...words], { project: true, leaves: false, fails: /outside the project/, prepare: (h) => { lay({ "out.yaml": L, "proj/x": "" })(h); symlinkSync("../out.yaml", join(h, LOCAL)); } }));
test("config set -g through a link", opts, () => same(["config", "set", "-g", "mode", "copy"], { project: true, leaves: false, prepare: (h) => { lay({ "dots/c.yaml": G })(h); mkdirSync(join(h, ".config/skills"), { recursive: true }); symlinkSync("../../dots/c.yaml", join(h, GLOBAL)); } }));
