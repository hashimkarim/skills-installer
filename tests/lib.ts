// What the tests share: throwaway homes, and a loopback stand-in for GitHub
// that serves codeload tarballs and API answers.
import { strict as assert } from "node:assert";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, rmSync } from "node:fs";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";
import { gzipSync } from "node:zlib";

export const ROOT = resolve(import.meta.dirname, "..");
/** The binary under test. */
export const BIN = resolve(process.env.SKILL_STACK_TEST_BIN ?? join(ROOT, "target", "debug", process.platform === "win32" ? "skill-stack.exe" : "skill-stack"));

const TMP = mkdtempSync(join(tmpdir(), "skill-stack-"));
process.on("exit", () => rmSync(TMP, { recursive: true, force: true, maxRetries: 3 }));
export const temp = (name: string) => mkdtempSync(join(TMP, `${name}-`));

/** A throwaway HOME where these agents are present. */
export function home(agents: string[] = [".claude"]): string {
  const h = temp("home");
  for (const a of agents) mkdirSync(join(h, a));
  return h;
}

/** Only what a program needs to start, plus this HOME: no agent, token or config of the person running the tests. */
export function envOf(h: string, extra: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const keep = ["PATH", "Path", "SystemRoot", "SYSTEMROOT", "ComSpec", "PATHEXT", "TMPDIR", "TEMP", "TMP", "LANG"];
  return { ...Object.fromEntries(keep.filter((k) => process.env[k] !== undefined).map((k) => [k, process.env[k]])), HOME: h, USERPROFILE: h, ...extra };
}

export type Ran = { status: number; stdout: string; stderr: string };
/** Async, so this process's own server can answer it. */
export function exec(cmd: string, args: string[], cwd: string, env: NodeJS.ProcessEnv, shell = false): Promise<Ran> {
  return new Promise((done) => {
    execFile(cmd, args, { cwd, env, shell, encoding: "utf8", timeout: 10 * 60_000, maxBuffer: 64 << 20 }, (err, stdout, stderr) => {
      done({ status: err ? (typeof err.code === "number" ? err.code : 1) : 0, stdout, stderr });
    });
  });
}
export const ok = (r: Ran) => { assert.equal(r.status, 0, r.stdout + r.stderr); return r.stdout; };

/** Every path under `dir` with its mode, link target or content hash; a lock is shown whole, its times blanked. `skip`: paths left out. */
export function snapshot(dir: string, skip: string[] = []): string[] {
  const out: string[] = [];
  const walk = (d: string) => {
    for (const name of readdirSync(d).sort()) {
      const p = join(d, name), rel = relative(dir, p).split("\\").join("/");
      if (skip.includes(rel)) continue;
      const st = lstatSync(p), mode = (st.mode & 0o777).toString(8);
      if (st.isSymbolicLink()) out.push(`${rel} -> ${readlinkSync(p)}`);
      else if (st.isDirectory()) { out.push(`${rel}/`); walk(p); }
      else if (/lock\.json$/.test(name)) out.push(`${rel} ${mode}\n${readFileSync(p, "utf8").replace(/"(installedAt|updatedAt)": "[^"]+"/g, '"$1": "T"')}`);
      else out.push(`${rel} ${mode} ${createHash("sha256").update(readFileSync(p)).digest("hex")}`);
    }
  };
  walk(dir);
  return out;
}

export type Entry = { path: string; data?: Buffer; mode?: number; link?: string; dir?: boolean };

/** A gzipped ustar archive, every entry under `top/`. */
export function tarball(top: string, entries: Entry[]): Buffer {
  const blocks: Buffer[] = [];
  const header = (name: string, size: number, mode: number, type: string, link = "") => {
    assert.ok(Buffer.byteLength(name) <= 100, `tar name too long for this writer: ${name}`);
    const h = Buffer.alloc(512);
    const put = (s: string, at: number, len: number) => h.write(s, at, len, "utf8");
    const oct = (n: number, len: number) => n.toString(8).padStart(len - 1, "0") + "\0";
    put(name, 0, 100);
    put(oct(mode, 8), 100, 8); put(oct(0, 8), 108, 8); put(oct(0, 8), 116, 8);
    put(oct(size, 12), 124, 12); put(oct(0, 12), 136, 12);
    put("        ", 148, 8); put(type, 156, 1); put(link, 157, 100);
    put("ustar\0", 257, 6); put("00", 263, 2);
    let sum = 0;
    for (const b of h) sum += b;
    put(sum.toString(8).padStart(6, "0") + "\0 ", 148, 8);
    return h;
  };
  blocks.push(header(`${top}/`, 0, 0o775, "5"));
  for (const e of entries) {
    const name = `${top}/${e.path}`;
    if (e.dir) blocks.push(header(`${name}/`, 0, 0o775, "5"));
    else if (e.link !== undefined) blocks.push(header(name, 0, 0o777, "2", e.link));
    else {
      blocks.push(header(name, e.data!.length, e.mode ?? 0o664, "0"), e.data!);
      const pad = (512 - (e.data!.length % 512)) % 512;
      if (pad) blocks.push(Buffer.alloc(pad));
    }
  }
  blocks.push(Buffer.alloc(1024));
  return gzipSync(Buffer.concat(blocks));
}

export type Repo = {
  entries: Entry[];
  commit: string;
  /** Branches the API answers for, each naming `commit`. */
  branches?: string[];
  /** Changes every folder's tree sha, as a new upstream commit would. */
  version?: number;
};
export type Asked = { path: string; auth: string | undefined };

/** The tree the API gives: a sha per folder and file, from its path and the repo's version. */
export function treeOf(name: string, r: Repo) {
  const sha = (s: string) => createHash("sha1").update(`${name}:${r.version ?? 0}:${s}`).digest("hex");
  const tree = r.entries.map((e) => ({ path: e.path, type: e.dir ? "tree" : "blob", sha: sha(e.path) }));
  return { sha: sha(""), tree, truncated: false };
}

/**
 * A loopback GitHub: codeload tarballs, `repos/O/R`, trees, commits and raw
 * files. `limited`: API calls without `authorization: Bearer good` get the
 * rate-limit answer.
 */
export async function github(repos: Record<string, Repo>, opts: { limited?: boolean } = {}) {
  const asked: Asked[] = [];
  const server = createServer((req: IncomingMessage, res) => {
    const url = new URL(req.url ?? "/", "http://x");
    asked.push({ path: req.url ?? "", auth: req.headers.authorization });
    const send = (status: number, body: string | Buffer, headers: Record<string, string> = {}) => { res.writeHead(status, headers); res.end(body); };
    const json = (v: unknown) => send(200, JSON.stringify(v), { "content-type": "application/json" });
    const parts = url.pathname.split("/").filter(Boolean);
    const api = parts[0] === "repos";
    if (api && opts.limited && req.headers.authorization !== "Bearer good") return send(403, "{}", { "x-ratelimit-remaining": "0" });
    const name = api ? `${parts[1]}/${parts[2]}` : `${parts[0]}/${parts[1]}`;
    const r = repos[name];
    if (!r) return send(404, "{}");
    if (!api && parts[2] === "tar.gz") return parts[3] === r.commit ? send(200, tarball(`${parts[1]}-${r.commit}`, r.entries)) : send(404, "");
    if (!api) { // raw.githubusercontent.com/O/R/<commit>/<path>
      const e = r.entries.find((x) => x.path === parts.slice(3).join("/") && x.data);
      return e && parts[2] === r.commit ? send(200, e.data!) : send(404, "");
    }
    if (parts.length === 3) return json({ full_name: name });
    const t = treeOf(name, r);
    if (parts[3] === "git" && parts[4] === "trees") return parts[5] === r.commit || (r.branches ?? []).includes(parts[5]) ? json(t) : send(404, "{}");
    if (parts[3] === "commits") return json([{ sha: r.commit, commit: { tree: { sha: t.sha } } }]);
    send(404, "{}");
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  const { port } = server.address() as { port: number };
  return { base: `http://127.0.0.1:${port}`, asked, close: () => server.close() };
}
