// The server that counts: what it keeps, and what it turns away.
import { strict as assert } from "node:assert";
import { mkdtempSync, rmSync } from "node:fs";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, beforeEach, test } from "node:test";
import { serve } from "../server/counts.ts";

const one = { event: "install", skill: "one", repo: "o/pack", agents: ["claude-code"], version: "0.1.0" };
let dir = "", server: ReturnType<typeof serve>;
const start = async (rows?: number) => { server = serve(join(dir, "c.db"), rows); await new Promise<void>((r) => server.listen(0, "127.0.0.1", r)); };
const stop = async () => { server.closeAllConnections(); await new Promise((r) => server.close(r)); };
const ask = async (path: string, init?: RequestInit) => (await fetch(`http://127.0.0.1:${(server.address() as AddressInfo).port}${path}`, init)).status;
const post = (body: unknown) => ask("/v1", { method: "POST", body: typeof body === "string" ? body : JSON.stringify(body) });
const kept = () => { const db = new DatabaseSync(join(dir, "c.db")); try { return db.prepare("SELECT * FROM counts ORDER BY repo, skill").all().map((r) => ({ ...r })); } finally { db.close(); } };

beforeEach(async () => { dir = mkdtempSync(join(tmpdir(), "counts-")); await start(); });
afterEach(async () => { await stop(); rmSync(dir, { recursive: true, force: true }); });

test("the same event adds up, whatever the repo's case and the agents' order, and outlives a restart", async () => {
  assert.equal(await post([{ ...one, agents: ["b", "a"] }]), 204);
  await stop(); await start();
  assert.equal(await post([{ ...one, repo: "O/Pack", agents: ["a", "b"] }]), 204);
  const [row, ...rest] = kept();
  assert.deepEqual(rest, []);
  assert.match(String(row.day), /^\d{4}-\d\d-\d\d$/);
  assert.deepEqual({ ...row, day: "" }, { day: "", event: "install", repo: "o/pack", skill: "one", agents: "a,b", version: "0.1.0", n: 2 });
});

test("one that the tool couldn't have sent is dropped, and the rest kept", async () => {
  const bad = [null, 1, {}, { ...one, event: "sync" }, { ...one, repo: "/home/me/x" }, { ...one, repo: "nope" }, { ...one, skill: "" }, { ...one, skill: "x".repeat(101) },
    { ...one, skill: "a\nb" }, { ...one, version: "<b>" }, { ...one, agents: "a" }, { ...one, agents: ["a,b"] }];
  assert.equal(await post([...bad, one]), 204);
  assert.equal(kept().length, 1);
});

test("anything but a list of events is refused", async () => {
  assert.equal(await post("nope"), 400);
  assert.equal(await post(one), 400);
  assert.equal(await post(Array(1001).fill(one)), 400);
  assert.equal(await post("x".repeat(257 * 1024)), 413);
  assert.equal(await ask("/v1"), 405);
  assert.equal(await ask("/"), 404);
  assert.equal(await ask("/health"), 204);
  assert.deepEqual(kept(), []);
});

test("a day has room for so many kinds of event; those it knows still add up", async () => {
  await stop(); await start(2);
  await post(["a", "b", "c"].map((skill) => ({ ...one, skill })));
  await post([{ ...one, skill: "a" }, { ...one, skill: "d" }]);
  assert.deepEqual(kept().map((r) => [r.skill, r.n]), [["a", 2], ["b", 1]]);
});
