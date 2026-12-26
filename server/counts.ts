// Takes what src/telemetry.rs sends and keeps one number a day for each kind of
// event. Never who sent it: addresses are neither stored nor logged.
// `node counts.ts` (Node 24, no packages); PORT and DATA (the database's path) are optional.
import { createServer, type Server } from "node:http";
import { DatabaseSync } from "node:sqlite";

const BODY = 256 * 1024, EVENTS = 1000;
const REPO = /^[a-z0-9][a-z0-9-]{0,38}\/[a-z0-9._-]{1,100}$/, WORD = /^[a-z0-9][a-z0-9.+-]{0,39}$/i;

type Event = { event: string; skill: string; repo: string; agents: string[]; version: string };
/** Anyone can post here, so only what the tool could have sent is counted. */
function valid(e: any): e is Event {
  return !!e && ["install", "update", "remove"].includes(e.event)
    && typeof e.repo === "string" && REPO.test(e.repo.toLowerCase())
    && typeof e.skill === "string" && e.skill.length > 0 && e.skill.length <= 100 && !/\p{C}/u.test(e.skill)
    && typeof e.version === "string" && WORD.test(e.version)
    && Array.isArray(e.agents) && e.agents.length <= 100 && e.agents.every((a: unknown) => typeof a === "string" && WORD.test(a));
}

/** `rows`: the most kinds of event kept for one day, so made-up names can't fill the disk. */
export function serve(path: string, rows = 100_000): Server {
  const db = new DatabaseSync(path);
  db.exec(`PRAGMA journal_mode = WAL;
    CREATE TABLE IF NOT EXISTS counts (day TEXT, event TEXT, repo TEXT, skill TEXT, agents TEXT, version TEXT, n INTEGER NOT NULL,
      PRIMARY KEY (day, event, repo, skill, agents, version)) WITHOUT ROWID`);
  const more = db.prepare("UPDATE counts SET n = n + 1 WHERE day = ? AND event = ? AND repo = ? AND skill = ? AND agents = ? AND version = ?");
  const first = db.prepare("INSERT INTO counts VALUES (?, ?, ?, ?, ?, ?, 1)");
  const today = db.prepare("SELECT count(*) AS n FROM counts WHERE day = ?");
  const keep = (events: Event[]) => {
    const day = new Date().toISOString().slice(0, 10);
    let left = rows - Number(today.get(day)!.n);
    db.exec("BEGIN");
    try {
      for (const e of events) {
        const row = [day, e.event, e.repo.toLowerCase(), e.skill, [...new Set(e.agents)].sort().join(","), e.version];
        if (!more.run(...row).changes && left-- > 0) first.run(...row);
      }
      db.exec("COMMIT");
    } catch (e) { db.exec("ROLLBACK"); throw e; }
  };
  const server = createServer((req, res) => {
    const end = (status: number) => { res.writeHead(status, status === 413 ? { connection: "close" } : {}).end(); };
    if (req.url === "/health") return end(204);
    if (req.url !== "/v1") return end(404);
    if (req.method !== "POST") return end(405);
    const parts: Buffer[] = [];
    let size = 0;
    req.on("error", () => {});
    req.on("data", (b: Buffer) => {
      size += b.length;
      if (size <= BODY) parts.push(b);
      else if (!res.headersSent) end(413);
    });
    req.on("end", () => {
      if (res.headersSent) return;
      let list: unknown;
      try { list = JSON.parse(Buffer.concat(parts).toString()); } catch { return end(400); }
      if (!Array.isArray(list) || list.length > EVENTS) return end(400);
      try { keep(list.filter(valid)); } catch (e) { console.error("not kept:", (e as Error).message); return end(500); }
      end(204);
    });
  });
  server.requestTimeout = server.headersTimeout = 10_000;
  server.on("close", () => db.close());
  return server;
}

if (import.meta.main) {
  const server = serve(process.env.DATA ?? "counts.db").listen(Number(process.env.PORT ?? 8080));
  for (const s of ["SIGTERM", "SIGINT"]) process.on(s, () => { server.close(); server.closeAllConnections(); });
}
