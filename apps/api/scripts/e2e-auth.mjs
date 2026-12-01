import { readFileSync } from "node:fs";

// Usage: wrangler dev --var DEV_LOG_EMAIL_CODES:true > dev.log, then node scripts/e2e-auth.mjs dev.log
const B = process.env.API ?? "http://localhost:8787";
const j = async (method, path, body, token) => {
  const r = await fetch(B + path, {
    method,
    headers: {
      "Content-Type": "application/json",
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
  });
  return [r.status, await r.json().catch(() => null)];
};
const code = () => {
  const m = [
    ...readFileSync(process.argv[2], "utf8").matchAll(/code for max@example.com: (\d{6})/g),
  ];
  return m.at(-1)[1];
};
const key = (c) => c.repeat(43) + "=";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
console.log("start", await j("POST", "/v1/auth/email/start", { email: "Max@Example.com" }));
console.log("too soon", (await j("POST", "/v1/auth/email/start", { email: "max@example.com" }))[0]);
await wait(500);
console.log(
  "wrong",
  await j("POST", "/v1/auth/email/verify", {
    email: "max@example.com",
    code: "000000",
    device: { name: "Laptop", os: "macos", publicKey: key("A") },
  }),
);
const [s1, d1] = await j("POST", "/v1/auth/email/verify", {
  email: "max@example.com",
  code: code(),
  device: { name: "Laptop", os: "macos", publicKey: key("A") },
});
console.log("first device", s1, d1.status, d1.newAccount);
console.log(
  "reuse code",
  (
    await j("POST", "/v1/auth/email/verify", {
      email: "max@example.com",
      code: code(),
      device: { name: "X", os: "linux", publicKey: key("B") },
    })
  )[0],
);
console.log(
  "verifier",
  await j("PUT", "/v1/account/vault-verifier", { verifier: "a".repeat(64) }, d1.token),
);
console.log(
  "verifier again",
  (await j("PUT", "/v1/account/vault-verifier", { verifier: "b".repeat(64) }, d1.token))[0],
);
// second device
await wait(31000);
await j("POST", "/v1/auth/email/start", { email: "max@example.com" });
const [, d2] = await j("POST", "/v1/auth/email/verify", {
  email: "max@example.com",
  code: code(),
  device: { name: "Gaming PC", os: "windows", publicKey: key("B") },
});
console.log("second device", d2.status, d2.accountId === d1.accountId);
console.log("pending lists devices", (await j("GET", "/v1/devices", null, d2.token))[0]);
console.log(
  "pending sync",
  (await fetch(B + "/v1/sync", { headers: { Authorization: `Bearer ${d2.token}` } })).status,
);
console.log(
  "devices",
  (await j("GET", "/v1/devices", null, d1.token))[1].devices.map((d) => `${d.name}:${d.status}`),
);
console.log(
  "approve",
  await j("POST", `/v1/devices/${d2.deviceId}/approve`, { wrappedKey: "W".repeat(80) }, d1.token),
);
console.log("me", (await j("GET", "/v1/devices/me", null, d2.token))[1].wrappedKey?.length);
// sync with tokens
const ws = new WebSocket(B.replace("http", "ws") + "/v1/sync", {
  headers: { Authorization: `Bearer ${d2.token}` },
});
await new Promise((r, e) => {
  ws.onopen = r;
  ws.onerror = e;
});
const got = new Promise((r) => (ws.onmessage = (m) => r(JSON.parse(m.data))));
ws.send(
  JSON.stringify({
    type: "push",
    ops: [{ key: "a".repeat(64), version: "1764615600000-0000-a", ciphertext: "AAAA" }],
  }),
);
console.log("push", await got);
const closed = new Promise((r) => (ws.onclose = (e) => r(e.code)));
console.log("revoke", await j("POST", `/v1/devices/${d2.deviceId}/revoke`, null, d1.token));
console.log("socket closed", await closed);
console.log("revoked me", (await j("GET", "/v1/devices/me", null, d2.token))[0]);
console.log(
  "bad recover",
  (await j("POST", "/v1/devices/me/recover", { verifier: "c".repeat(64) }, d1.token))[0],
);
console.log("no token sync", (await fetch(B + "/v1/sync")).status);
