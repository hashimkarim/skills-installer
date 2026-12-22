// Loaded before the real skills CLI (NODE_OPTIONS=--import): what it asks of
// the web goes to the loopback server at SKILLS_INSTALLER_NET_BASE, as `/<host>/<path>`.
const base = process.env.SKILLS_INSTALLER_NET_BASE, real = globalThis.fetch;
const loopback = (u) => ["127.0.0.1", "[::1]"].includes(u.hostname);
globalThis.fetch = async (input, init = {}) => {
  let at = new URL(input?.url ?? input), headers = new Headers(init.headers);
  for (let i = 0; i <= 20; i++) {
    const to = loopback(at) ? at.href : `${base}/${at.host}${at.pathname}${at.search}`;
    const res = await real(to, { ...init, headers, redirect: "manual" });
    const next = [301, 302, 303, 307, 308].includes(res.status) && res.headers.get("location");
    if (!next || init.redirect === "manual") { Object.defineProperty(res, "url", { value: at.href }); return res; }
    if (init.redirect === "error") throw new TypeError("fetch failed");
    const then = new URL(next, at);
    if (then.origin !== at.origin) headers.delete("authorization");
    at = then;
  }
  throw new TypeError("fetch failed");
};
