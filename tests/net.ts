// A loopback server that answers for every host both programs ask, so a case
// can say what the web said: the real skills CLI is sent here by hook.mjs, this
// one by SKILLS_INSTALLER_NET_BASE. GitHub's part is answered from a Hub's git repos.
import { createServer } from "node:http";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { type Hub, ROOT } from "./lib.ts";

export type Answer = { status?: number; body?: string | Buffer | object; headers?: Record<string, string> } | undefined;
export type Handler = (url: URL, headers: NodeJS.Dict<string | string[]>) => Answer | Promise<Answer>;

export class Net {
  /** By host. What no handler answers is a 404. */
  readonly hosts: Record<string, Handler> = {};
  readonly asked: string[] = [];
  /** What was sent, and where to. */
  readonly posted: [url: string, body: string][] = [];
  private base = "";
  private readonly server = createServer(async (req, res) => {
    const [, host, rest] = /^\/([^/]+)(.*)$/.exec(req.url ?? "") ?? [];
    const url = new URL(`https://${host}${rest}`);
    this.asked.push(url.href);
    if (req.method === "POST") { let body = ""; for await (const c of req) body += c; this.posted.push([url.href, body]); }
    const { status = 200, body = "", headers = {} } = (await this.hosts[host]?.(url, req.headers)) ?? { status: 404, body: "{}" };
    const raw = typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body);
    res.writeHead(status, headers).end(raw);
  });
  async start() { await new Promise<void>((ok) => this.server.listen(0, "127.0.0.1", ok)); this.server.unref(); this.base = `http://127.0.0.1:${(this.server.address() as { port: number }).port}`; return this; }
  close() { this.server.close(); }
  /** What sends both programs here. Nothing they ask reaches the web, telemetry included. */
  get env() { return { SKILLS_INSTALLER_NET_BASE: this.base, NODE_OPTIONS: `--import=${pathToFileURL(join(ROOT, "tests", "hook.mjs"))}` }; }

  /** GitHub's API and raw files, and skills.sh's snapshots, for the repos in `hub`. `refuse`: what the API says instead. */
  github(hub: Hub, { refuse, snapshots = true, visible = () => true }: { refuse?: () => Answer; snapshots?: boolean; visible?: (repo: string) => boolean } = {}) {
    const git = (repo: string, ...args: string[]) => hub.git(repo, ...args).catch(() => undefined);
    const no = { status: 404, body: { message: "Not Found" } };
    const tree = async (repo: string, ref: string) => {
      const top = await git(repo, "rev-parse", "--verify", "-q", `${ref}^{tree}`);
      if (!top) return undefined;
      const lines = (await hub.git(repo, "ls-tree", "-r", "-t", "-z", top)).split("\0").filter(Boolean);
      return { sha: top, truncated: false, tree: lines.map((l) => { const [head, path] = l.split("\t"), [mode, type, sha] = head.split(" "); return { path, mode, type, sha }; }) };
    };
    this.hosts["api.github.com"] = async (url) => {
      if (refuse) return refuse();
      const [, , owner, name, ...rest] = url.pathname.split("/").map(decodeURIComponent), repo = `${owner}/${name}`;
      if (!(await git(repo, "rev-parse", "HEAD"))) return no;
      if (!rest.length) return { body: { full_name: repo, private: !visible(repo) } };
      if (rest[0] === "git") { const t = await tree(repo, rest.slice(2).join("/")); return t ? { body: t } : no; }
      const sha = await git(repo, "rev-parse", "--verify", "-q", `${url.searchParams.get("sha") ?? "HEAD"}^{commit}`);
      return sha ? { body: [{ sha, commit: { tree: { sha: await hub.git(repo, "rev-parse", `${sha}^{tree}`) } } }] } : no;
    };
    this.hosts["raw.githubusercontent.com"] = async (url) => {
      const [, owner, name, ref, ...path] = url.pathname.split("/").map(decodeURIComponent);
      const text = await git(`${owner}/${name}`, "show", `${ref}:${path.join("/")}`);
      return text === undefined ? no : { body: `${text}\n` };
    };
    if (snapshots) this.hosts["skills.sh"] = async (url) => {
      const m = /^\/api\/download\/([^/]+)\/([^/]+)\/([^/]+)$/.exec(url.pathname), t = m && (await tree(`${m[1]}/${m[2]}`, "HEAD"));
      const md = t?.tree.find((e) => e.path.toLowerCase().endsWith(`/${m![3]}/skill.md`));
      if (!md) return no;
      const at = md.path.slice(0, -"SKILL.md".length), files = t!.tree.filter((e) => e.type === "blob" && e.path.startsWith(at));
      return { body: { hash: "x", files: await Promise.all(files.map(async (f) => ({ path: f.path.slice(at.length), contents: `${await hub.git(`${m![1]}/${m![2]}`, "cat-file", "blob", f.sha)}\n` }))) } };
    };
    return this;
  }
}
