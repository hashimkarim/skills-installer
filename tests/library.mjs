// examples/library.rs with the npm package: `node library.mjs PACKAGE JSON`.
import { pathToFileURL } from "node:url";
import { join } from "node:path";

const lib = await import(pathToFileURL(join(process.argv[2], "dist", "index.mjs")).href), ask = JSON.parse(process.argv[3]);
const warnings = [], progress = [], stop = new AbortController();
const error = (e) => ({ code: lib.diagnostics.is(e) ? e.code : e.name === "AbortError" ? "ABORT_ERR" : "", message: e.message, ...(e.fix && { fix: e.fix }) });
const with_ = (o = {}) => ({ ...o, signal: stop.signal, onWarning: (w) => warnings.push(error(w)), onProgress: (p) => { progress.push(p); if (ask.stop === p.type) stop.abort(); } });
const calls = {
  version: () => lib.version,
  getSupportedAgents: () => lib.getSupportedAgents(),
  detectAgents: (o) => lib.detectAgents(with_(o)),
  loadConfig: (o) => lib.loadConfig(with_(o)),
  resolveSource: async (from, o) => { const { source, skills, dispose } = await lib.resolveSource(from, with_(o)); await dispose(); return { source, skills }; },
  installSkills: (from, o) => lib.installSkills(from, with_(o)),
  both: async (from, o, ...more) => { const s = await lib.resolveSource(from, with_(o)), out = []; try { for (const m of more) out.push(await lib.installSkills(s, with_(m))); } finally { await s.dispose(); } return out; },
  listSkills: (o) => lib.listSkills(with_(o)),
  removeSkills: (names, o) => lib.removeSkills(names, with_(o)),
  searchSkills: (q, o) => lib.searchSkills(q, with_(o)),
};
if (ask.stop === "start") stop.abort();
const out = await Promise.resolve().then(() => calls[ask.call](...(ask.args ?? []))).then((result) => ({ result }), (e) => ({ error: error(e) }));
console.log(JSON.stringify({ ...out, warnings, progress }, null, 2));
