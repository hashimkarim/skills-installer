// Opt-in, real network: SKILLS_INSTALLER_E2E=1 node --test tests/golden.e2e.ts
// tests/data/*.json holds what the real package's own functions answer; the
// Rust unit tests check this port against those files. This checks the files
// are still what the package says. SKILLS_INSTALLER_GOLDEN=write rewrites them.
import { strict as assert } from "node:assert";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { envOf, exec, home, ok, realPackage, ROOT, temp } from "./lib.ts";

const opts = { skip: process.env.SKILLS_INSTALLER_E2E !== "1" && "set SKILLS_INSTALLER_E2E=1 to run", timeout: 5 * 60_000 };
/** `body` run by Node with the package's chunks at `chunks` and `cases` in scope; what it prints is JSON. */
async function answers(cases: unknown, body: string, extra: NodeJS.ProcessEnv = {}) {
  const chunks = join(await realPackage(), "dist", "_chunks"), dir = temp("ask"), h = home([]);
  writeFileSync(join(dir, "cases.json"), JSON.stringify(cases));
  writeFileSync(join(dir, "ask.mjs"), `import { readFileSync } from "node:fs"; import { pathToFileURL } from "node:url"; import { createRequire } from "node:module"; import { join } from "node:path";
const chunks = ${JSON.stringify(chunks)};
const chunk = (n) => import(pathToFileURL(chunks + "/" + n + ".mjs").href);
const cases = JSON.parse(readFileSync("cases.json", "utf8"));
${body}`);
  return JSON.parse(ok(await exec(process.execPath, ["ask.mjs"], dir, envOf(h, extra))));
}

function golden(name: string, body: string, extra: NodeJS.ProcessEnv = {}) {
  test(`${name} is what the real package answers`, opts, async () => {
    const at = join(ROOT, "tests", "data", `${name}.json`);
    const file = JSON.parse(readFileSync(at, "utf8")) as [unknown, unknown][];
    const now = await answers(file.map(([ask]) => ask), body, extra);
    const pairs = file.map(([ask], i) => [ask, now[i]]);
    if (process.env.SKILLS_INSTALLER_GOLDEN === "write") writeFileSync(at, `[\n${pairs.map((p) => "  " + JSON.stringify(p)).join(",\n")}\n]\n`);
    else assert.deepEqual(pairs, file);
  });
}

golden("sources", `
const { parseAddSource } = await chunk("parser");
console.log(JSON.stringify(cases.map(([text, host]) => {
  if (host) process.env.GH_HOST = host; else delete process.env.GH_HOST;
  try { const { type, url, ref, subpath, skillFilter } = parseAddSource(text); return [type, type === "local" ? "" : url, ref ?? "", subpath ?? "", skillFilter ?? ""]; } catch (e) { return e.message; }
})));`);

golden("globs", `
const { splitExcludePatterns } = await chunk("discovery"), { posix } = await import("node:path");
const names = cases.find(([kind]) => kind === "names")[1];
console.log(JSON.stringify(cases.map(([kind, v]) => kind === "names" ? v : kind === "split" ? splitExcludePatterns(v) : names.filter((n) => posix.matchesGlob(n, v)))));`);

golden("yaml", `
const { setFrontmatterName } = await chunk("frontmatter"), { stringify } = createRequire(join(chunks, "x.js"))("yaml");
console.log(JSON.stringify(cases.map((c) => c?.[0] === "name" && c.length === 3 ? setFrontmatterName(c[1], c[2]) : stringify(c))));`);

golden("yaml-docs", `
const { parseDocument } = createRequire(join(chunks, "x.js"))("yaml");
console.log(JSON.stringify(cases.map(([text, changes = []]) => {
  const doc = parseDocument(text, { prettyErrors: false });
  if (doc.errors.length) return [doc.errors[0].message, parseDocument(text).errors[0].message];
  let data; try { data = JSON.stringify(doc.toJS()); } catch (e) { data = e.message; }
  if (changes.length && !doc.contents) return [data, "nothing"];
  try { for (const [what, path, v] of changes) what === "set" ? doc.setIn(path, v) : doc.deleteIn(path); return [data, doc.toString()]; } catch (e) { return [data, e.message]; }
})));`);

golden("json-errors", `
console.log(JSON.stringify(cases.map((c) => { try { JSON.parse(c); return ""; } catch (e) { return e.message; } })));`);

golden("sorted", `
console.log(JSON.stringify(cases.map((c) => [...c].sort((a, b) => a.localeCompare(b)))));`);
