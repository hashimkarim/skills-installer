// What the tests share: throwaway homes, and a loopback stand-in for GitHub
// that serves codeload tarballs and API answers.
import { strict as assert } from "node:assert";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { crc32, deflateRawSync, gzipSync } from "node:zlib";

export const ROOT = resolve(import.meta.dirname, "..");
/** The binary under test. */
export const BIN = resolve(process.env.SKILLS_INSTALLER_TEST_BIN ?? join(ROOT, "target", "debug", process.platform === "win32" ? "skills.exe" : "skills"));

/** Where both programs are told to put temporary files. macOS's own is a long path that wraps on screen. */
export const TEMP = process.platform === "darwin" ? "/tmp" : process.platform === "win32" ? realpathSync.native(tmpdir()) : tmpdir();
/** By its real path: a link between two folders that goes through the system's own links holds this folder's name. */
const TMP = realpathSync(mkdtempSync(join(TEMP, "skills-installer-")));
/** A case may have left a folder nothing can be taken out of. */
const open = (dir: string) => { chmodSync(dir, 0o700); for (const e of readdirSync(dir, { withFileTypes: true })) if (e.isDirectory()) open(join(dir, e.name)); };
process.on("exit", () => { open(TMP); rmSync(TMP, { recursive: true, force: true, maxRetries: 3 }); });
export const temp = (name: string) => mkdtempSync(join(TMP, `${name}-`));

/** A throwaway HOME where these agents are present. */
export function home(agents: string[] = [".claude"]): string {
  const h = temp("home");
  for (const a of agents) mkdirSync(join(h, a));
  return h;
}

/** Only what a program needs to start, plus this HOME: no agent, token or config of the person running the tests. */
export function envOf(h: string, extra: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const keep = ["PATH", "Path", "SystemRoot", "SYSTEMROOT", "ComSpec", "PATHEXT", "LANG"];
  return { ...Object.fromEntries(keep.filter((k) => process.env[k] !== undefined).map((k) => [k, process.env[k]])), TMPDIR: TEMP, TEMP, TMP: TEMP, HOME: h, USERPROFILE: h, ...extra };
}

export type Ran = { status: number; stdout: string; stderr: string };
/** Async, so this process's own server can answer it. */
export function exec(cmd: string, args: string[], cwd: string, env: NodeJS.ProcessEnv, shell = false): Promise<Ran> {
  return new Promise((done) => {
    const child = execFile(cmd, args, { cwd, env, shell, encoding: "utf8", timeout: 10 * 60_000, maxBuffer: 64 << 20 }, (err, stdout, stderr) => {
      done({ status: err ? (typeof err.code === "number" ? err.code : 1) : 0, stdout, stderr });
    });
    child.stdin!.end();
  });
}
export const ok = (r: Ran) => { assert.equal(r.status, 0, r.stdout + r.stderr); return r.stdout; };

/** A path in text, also where JSON or JavaScript has doubled its backslashes. */
const spelled = (path: string) => path.replace(/[.*+?^${}()|[\]]/g, "\\$&").replace(/\\(?![.*+?^${}()|[\]])/g, "\\\\+");
const TEMPS = new RegExp(`${spelled(join(TEMP, "skills-"))}[\\w-]+`, "g");
/** `text` with HOME for this HOME's place. */
export const unplaced = (text: string, h: string) => text.replace(new RegExp(spelled(h), "g"), "HOME");

/**
 * What a program printed, without what differs by nature: colours, the spinner's
 * passing frames, this HOME's place, and `npx`, which this tool's hints leave out.
 */
export const said = (text: string, h: string) => unplaced(text
  .replace(/(?:\x1b\[\d+m)*[•oO0](?:\x1b\[\d+m)*  (?:(?!\x1b\[1G)[^\n])*\x1b\[1G\x1b\[J/g, "")
  .replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "").replace(/[◒◐◓◑]  [^\n│◇■▲└◒◐◓◑]*/g, "").replace(/\x1b\][^\x07]*\x07/g, "").replace(/^[•oO0]  [^\n|]*(?=\|\r?\n)/gm, "")
  , h).replace(TEMPS, "TEMP").replace(/npx skills/g, "skills");

let package_: Promise<string> | undefined;
/** The real skills CLI, at the release the binary says it matches, installed once in a throwaway folder: its package's path. */
export const realPackage = () => (package_ ??= (async () => {
  const dir = temp("real"), h = home([]);
  const version = /matches skills ([\d.]+)/.exec(ok(await exec(BIN, ["--version"], dir, envOf(h))))![1];
  writeFileSync(join(dir, "package.json"), "{}");
  ok(await exec("npm", ["install", "--ignore-scripts", "--no-audit", "--no-fund", `skills@${version}`], dir, envOf(h), process.platform === "win32"));
  return join(dir, "node_modules", "skills");
})());

/** What a commit holds: a file's text, `{ link }`, or `{ run: text }` for an executable. */
export type Files = Record<string, string | { link: string } | { run: string }>;
export function write(dir: string, files: Files) {
  for (const [path, what] of Object.entries(files)) {
    const at = join(dir, path);
    mkdirSync(dirname(at), { recursive: true });
    if (typeof what === "string") writeFileSync(at, what);
    else if ("link" in what) symlinkSync(what.link, at);
    else { writeFileSync(at, what.run); chmodSync(at, 0o755); }
  }
}
export const skillMd = (name: string, body = "text", extra = "") => `---\nname: ${name}\ndescription: About ${name}\n${extra}---\n${body}\n`;

/** A folder of git repos that git finds at `https://github.com/`: real clones, no network. */
export class Hub {
  readonly dir = temp("hub");
  private readonly env = envOf(home([]), { GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@example.com", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@example.com", GIT_AUTHOR_DATE: "2026-01-01T00:00:00Z", GIT_COMMITTER_DATE: "2026-01-01T00:00:00Z" });
  async git(repo: string, ...args: string[]) { return ok(await exec("git", ["-c", "protocol.file.allow=always", ...args], join(this.dir, `${repo}.git`), this.env)).trim(); }
  /** A new repo with one commit on `main`. */
  async repo(name: string, files: Files) {
    const at = join(this.dir, `${name}.git`);
    mkdirSync(at, { recursive: true });
    await this.git(name, "init", "-q", "-b", "main");
    for (const k of ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"]) await this.git(name, "config", k, "true");
    return this.commit(name, files);
  }
  async commit(name: string, files: Files, remove: string[] = []) {
    const at = join(this.dir, `${name}.git`);
    for (const p of remove) rmSync(join(at, p), { recursive: true });
    write(at, files);
    await this.git(name, "add", "-A");
    await this.git(name, "commit", "-q", "-m", "change");
    return this.git(name, "rev-parse", "HEAD");
  }
  /** Makes git in this HOME find the repos here. */
  use(h: string, ...at: string[]) { writeFileSync(join(h, ".gitconfig"), `[url "${pathToFileURL(this.dir)}/"]\n${(at.length ? at : ["https://github.com/"]).map((a) => `\tinsteadOf = ${a}\n`).join("")}[protocol "file"]\n\tallow = always\n`); }
}

/** Every path under `dir` with its mode, link target or content hash; a lock is shown whole, its times blanked and `dir` named HOME. `skip`: paths left out. */
export function snapshot(dir: string, skip: string[] = []): string[] {
  const out: string[] = [];
  const walk = (d: string) => {
    for (const name of readdirSync(d).sort()) {
      const p = join(d, name), rel = relative(dir, p).split("\\").join("/");
      if (skip.includes(rel)) continue;
      const st = lstatSync(p), mode = (st.mode & 0o777).toString(8);
      if (st.isSymbolicLink()) out.push(`${rel} -> ${unplaced(readlinkSync(p), dir)}`);
      else if (st.isDirectory()) { out.push(`${rel}/`); walk(p); }
      else if (/lock\.json$/.test(name)) out.push(`${rel} ${mode}\n${unplaced(readFileSync(p, "utf8"), dir).replace(/"(installedAt|updatedAt)": "[^"]+"/g, '"$1": "T"')}`);
      else out.push(`${rel} ${mode} ${createHash("sha256").update(readFileSync(p)).digest("hex")}`);
    }
  };
  walk(dir);
  return out;
}

export type Entry = { path: string; data?: Buffer; mode?: number; link?: string; dir?: boolean };

/** A ustar archive, gzipped unless told not to, every entry under `top/`. */
export function tarball(top: string, entries: Entry[], gzip = true): Buffer {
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
  const tar = Buffer.concat(blocks);
  return gzip ? gzipSync(tar) : tar;
}
/** A zip archive. `store`: not compressed. */
export function zip(entries: Entry[], { store = false } = {}): Buffer {
  const files: Buffer[] = [], list: Buffer[] = [];
  let at = 0;
  for (const { path, data = Buffer.alloc(0), mode = 0o644 } of entries) {
    const name = Buffer.from(path), body = store ? data : deflateRawSync(data), common = Buffer.alloc(26);
    common.writeUInt16LE(20, 0); common.writeUInt16LE(store ? 0 : 8, 4); common.writeUInt32LE(0x5b210000, 6);
    common.writeUInt32LE(crc32(data), 10); common.writeUInt32LE(body.length, 14); common.writeUInt32LE(data.length, 18); common.writeUInt16LE(name.length, 22);
    files.push(Buffer.from("PK\u0003\u0004"), common, name, body);
    const tail = Buffer.alloc(14);
    tail.writeUInt32LE((((mode & 0o170000) || 0o100000) | (mode & 0o7777)) * 0x10000, 6); tail.writeUInt32LE(at, 10);
    list.push(Buffer.from("PK\u0001\u0002"), Buffer.from([20, 3]), common, tail, name);
    at += 30 + name.length + body.length;
  }
  const size = Buffer.concat(list).length, end = Buffer.alloc(18);
  end.writeUInt16LE(entries.length, 4); end.writeUInt16LE(entries.length, 6); end.writeUInt32LE(size, 8); end.writeUInt32LE(at, 12);
  return Buffer.concat([...files, ...list, Buffer.from("PK\u0005\u0006"), end]);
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
 * rate-limit answer. `moved`: old names redirected to new ones, on the server
 * at `movedTo` when that is given.
 */
export async function github(repos: Record<string, Repo>, opts: { limited?: boolean; moved?: Record<string, string>; movedTo?: string } = {}) {
  const asked: Asked[] = [];
  const server = createServer((req: IncomingMessage, res) => {
    const url = new URL(req.url ?? "/", "http://x");
    asked.push({ path: req.url ?? "", auth: req.headers.authorization });
    const send = (status: number, body: string | Buffer, headers: Record<string, string> = {}) => { res.writeHead(status, headers); res.end(body); };
    const json = (v: unknown) => send(200, JSON.stringify(v), { "content-type": "application/json" });
    const parts = url.pathname.split("/").filter(Boolean);
    const api = parts[0] === "repos";
    const at = api ? 1 : 0, moved = opts.moved?.[parts.slice(at, at + 2).join("/")];
    if (moved) return send(301, "", { location: `${opts.movedTo ?? ""}/${[...parts.slice(0, at), moved, ...parts.slice(at + 2)].join("/")}${url.search}` });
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
