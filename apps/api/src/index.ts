import { type Context, Hono } from "hono";
import type { z } from "zod";
import {
  ApproveBody,
  bearer,
  CODE_RESEND_MS,
  CODE_TTL_MS,
  checkCode,
  type EmailEnv,
  hashCode,
  newCode,
  newId,
  newToken,
  StartBody,
  sendCode,
  sha256Hex,
  timingSafeEqual,
  VerifierBody,
  VerifyBody,
} from "./auth";
import { blobKey, MAX_BLOB_BYTES } from "./blobs";
import {
  MAX_SETUPS_PER_ACCOUNT,
  newSetupId,
  type PublicItem,
  PublishBody,
  renderSetupPage,
  SETUP_ID,
} from "./setups";
import { MANIFEST_KEY, releaseFileKey, withDownloadLinks } from "./updates";

export { SyncHub } from "./sync-hub";

export interface Env extends EmailEnv {
  SYNC_HUB: DurableObjectNamespace;
  BLOBS: R2Bucket;
  DB: D1Database;
  /** Local development only: lets the old unauthenticated sync route work. */
  DEV_ALLOW_UNAUTHENTICATED: string;
}

interface DeviceRow {
  id: string;
  account_id: string;
  name: string;
  os: string;
  public_key: string;
  status: "pending" | "approved" | "revoked";
  wrapped_key: string | null;
  created_at: number;
  approved_at: number | null;
}

type Ctx = Context<{ Bindings: Env }>;

const app = new Hono<{ Bindings: Env }>();

const error = (c: Ctx, status: 400 | 401 | 403 | 404 | 409 | 413 | 429 | 502, message: string) =>
  c.json({ error: message }, status);

async function body<T extends z.ZodTypeAny>(c: Ctx, schema: T): Promise<z.infer<T> | string> {
  const json = await c.req.json().catch(() => undefined);
  const parsed = schema.safeParse(json);
  return parsed.success ? parsed.data : (parsed.error.issues[0]?.message ?? "invalid request");
}

/** The device behind the request's bearer token, if any. */
async function device(c: Ctx): Promise<DeviceRow | null> {
  const token = bearer(c.req.header("Authorization"));
  if (!token) return null;
  return c.env.DB.prepare("SELECT * FROM devices WHERE token_hash = ?")
    .bind(await sha256Hex(token))
    .first<DeviceRow>();
}

/** Only an approved device may sync or manage other devices. */
async function approved(c: Ctx): Promise<DeviceRow | Response> {
  const d = await device(c);
  if (!d || d.status === "revoked") return error(c, 401, "sign in again");
  if (d.status !== "approved") return error(c, 403, "this computer is waiting for approval");
  return d;
}

function publicDevice(d: DeviceRow) {
  return {
    id: d.id,
    name: d.name,
    os: d.os,
    publicKey: d.public_key,
    status: d.status,
    createdAt: d.created_at,
    approvedAt: d.approved_at,
  };
}

app.get("/health", (c) => c.json({ ok: true, service: "slipstra-api" }));

app.post("/v1/auth/email/start", async (c) => {
  const b = await body(c, StartBody);
  if (typeof b === "string") return error(c, 400, b);
  const now = Date.now();
  const last = await c.env.DB.prepare("SELECT sent_at FROM email_codes WHERE email = ?")
    .bind(b.email)
    .first<{ sent_at: number }>();
  if (last && now - last.sent_at < CODE_RESEND_MS) {
    return error(c, 429, "wait a few seconds before asking for another code");
  }
  const code = newCode();
  await c.env.DB.prepare(
    `INSERT INTO email_codes (email, code_hash, expires_at, attempts, sent_at) VALUES (?, ?, ?, 0, ?)
     ON CONFLICT (email) DO UPDATE SET code_hash = excluded.code_hash,
       expires_at = excluded.expires_at, attempts = 0, sent_at = excluded.sent_at`,
  )
    .bind(b.email, await hashCode(b.email, code), now + CODE_TTL_MS, now)
    .run();
  try {
    await sendCode(c.env, b.email, code);
  } catch (e) {
    console.error("sending sign-in code failed", e);
    return error(c, 502, "couldn't send the email, try again shortly");
  }
  // Same answer whether or not the address has an account.
  return c.json({ sent: true });
});

app.post("/v1/auth/email/verify", async (c) => {
  const b = await body(c, VerifyBody);
  if (typeof b === "string") return error(c, 400, b);
  const db = c.env.DB;
  const now = Date.now();
  const row = await db
    .prepare("SELECT code_hash, expires_at, attempts FROM email_codes WHERE email = ?")
    .bind(b.email)
    .first<{ code_hash: string; expires_at: number; attempts: number }>();
  const result = checkCode(row, await hashCode(b.email, b.code), now);
  if (result !== "ok") {
    if (result === "wrong") {
      await db
        .prepare("UPDATE email_codes SET attempts = attempts + 1 WHERE email = ?")
        .bind(b.email)
        .run();
    }
    const msg = {
      missing: "ask for a new code",
      expired: "that code expired, ask for a new one",
      too_many_attempts: "too many tries, ask for a new code",
      wrong: "that code isn't right",
    }[result];
    return error(c, 401, msg);
  }
  await db.prepare("DELETE FROM email_codes WHERE email = ?").bind(b.email).run();

  let account = await db
    .prepare("SELECT id FROM accounts WHERE email = ?")
    .bind(b.email)
    .first<{ id: string }>();
  const newAccount = !account;
  if (!account) {
    account = { id: newId("acct") };
    await db
      .prepare("INSERT INTO accounts (id, email, created_at) VALUES (?, ?, ?)")
      .bind(account.id, b.email, now)
      .run();
  }
  // The first device creates the vault, so it needs no approval.
  const status = newAccount ? "approved" : "pending";
  const deviceId = newId("dev");
  const token = newToken();
  await db
    .prepare(
      `INSERT INTO devices (id, account_id, name, os, public_key, status, token_hash, created_at, approved_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    )
    .bind(
      deviceId,
      account.id,
      b.device.name,
      b.device.os,
      b.device.publicKey,
      status,
      await sha256Hex(token),
      now,
      newAccount ? now : null,
    )
    .run();
  return c.json({ accountId: account.id, deviceId, token, status, newAccount });
});

/** This device's own state; works while pending so it can wait for approval. */
app.get("/v1/devices/me", async (c) => {
  const d = await device(c);
  if (!d || d.status === "revoked") return error(c, 401, "sign in again");
  return c.json({ ...publicDevice(d), accountId: d.account_id, wrappedKey: d.wrapped_key });
});

/** The first device registers a verifier so the recovery code can approve devices later. */
app.put("/v1/account/vault-verifier", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const b = await body(c, VerifierBody);
  if (typeof b === "string") return error(c, 400, b);
  const res = await c.env.DB.prepare(
    "UPDATE accounts SET vault_verifier_hash = ? WHERE id = ? AND vault_verifier_hash IS NULL",
  )
    .bind(await sha256Hex(b.verifier), d.account_id)
    .run();
  if (!res.meta.changes) return error(c, 409, "the vault already exists");
  return c.json({ ok: true });
});

/** A pending device that holds the recovery code approves itself. */
app.post("/v1/devices/me/recover", async (c) => {
  const d = await device(c);
  if (!d || d.status === "revoked") return error(c, 401, "sign in again");
  const b = await body(c, VerifierBody);
  if (typeof b === "string") return error(c, 400, b);
  const acct = await c.env.DB.prepare("SELECT vault_verifier_hash FROM accounts WHERE id = ?")
    .bind(d.account_id)
    .first<{ vault_verifier_hash: string | null }>();
  if (
    !acct?.vault_verifier_hash ||
    !timingSafeEqual(acct.vault_verifier_hash, await sha256Hex(b.verifier))
  ) {
    return error(c, 403, "that recovery code doesn't match this account");
  }
  await c.env.DB.prepare(
    "UPDATE devices SET status = 'approved', approved_at = ?, approved_by = 'recovery' WHERE id = ?",
  )
    .bind(Date.now(), d.id)
    .run();
  return c.json({ status: "approved" });
});

app.get("/v1/devices", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const { results } = await c.env.DB.prepare(
    "SELECT * FROM devices WHERE account_id = ? AND status != 'revoked' ORDER BY created_at",
  )
    .bind(d.account_id)
    .all<DeviceRow>();
  return c.json({ devices: results.map(publicDevice) });
});

app.post("/v1/devices/:id/approve", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const b = await body(c, ApproveBody);
  if (typeof b === "string") return error(c, 400, b);
  const res = await c.env.DB.prepare(
    `UPDATE devices SET status = 'approved', wrapped_key = ?, approved_at = ?, approved_by = ?
     WHERE id = ? AND account_id = ? AND status = 'pending'`,
  )
    .bind(b.wrappedKey, Date.now(), d.id, c.req.param("id"), d.account_id)
    .run();
  if (!res.meta.changes) return error(c, 404, "no computer waiting for approval with that id");
  return c.json({ status: "approved" });
});

app.post("/v1/devices/:id/revoke", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const id = c.req.param("id");
  const res = await c.env.DB.prepare(
    "UPDATE devices SET status = 'revoked', wrapped_key = NULL WHERE id = ? AND account_id = ? AND status != 'revoked'",
  )
    .bind(id, d.account_id)
    .run();
  if (!res.meta.changes) return error(c, 404, "no such computer");
  // Drop its live sync connection too.
  const hub = c.env.SYNC_HUB.get(c.env.SYNC_HUB.idFromName(d.account_id));
  await hub.fetch(`https://hub/disconnect?device=${encodeURIComponent(id)}`, { method: "POST" });
  return c.json({ status: "revoked" });
});

/** Upload an encrypted blob. The same id always holds the same content, so a repeat is a no-op. */
app.put("/v1/blobs/:kind/:id", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const key = blobKey(c.req.param("kind"), d.account_id, c.req.param("id"));
  if (!key) return error(c, 400, "bad blob kind or id");
  const size = Number(c.req.header("Content-Length") ?? Number.NaN);
  if (!Number.isFinite(size) || size <= 0) return error(c, 400, "Content-Length is required");
  if (size > MAX_BLOB_BYTES) return error(c, 413, "that's too big to sync");
  if (await c.env.BLOBS.head(key)) return c.json({ ok: true });
  const bytes = await c.req.arrayBuffer();
  if (bytes.byteLength !== size || bytes.byteLength > MAX_BLOB_BYTES) {
    return error(c, 400, "the upload was cut short");
  }
  await c.env.BLOBS.put(key, bytes);
  return c.json({ ok: true });
});

app.get("/v1/blobs/:kind/:id", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const key = blobKey(c.req.param("kind"), d.account_id, c.req.param("id"));
  if (!key) return error(c, 400, "bad blob kind or id");
  const obj = await c.env.BLOBS.get(key);
  if (!obj) return error(c, 404, "no such blob, or it expired");
  return new Response(obj.body, { headers: { "Content-Type": "application/octet-stream" } });
});

/** The newest release, for the app's updater. No release yet: 204, which means "up to date". */
interface SetupRow {
  id: string;
  account_id: string;
  title: string;
  description: string;
  items: string;
  item_count: number;
  created_at: number;
  updated_at: number;
}

function publicSetup(r: SetupRow) {
  return {
    id: r.id,
    title: r.title,
    description: r.description,
    items: JSON.parse(r.items) as PublicItem[],
    itemCount: r.item_count,
    createdAt: r.created_at,
    updatedAt: r.updated_at,
  };
}

// Publish a setup page. Only an approved computer can; the items are checked one by one.
app.post("/v1/setups", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const b = await body(c, PublishBody);
  if (typeof b === "string") return error(c, 400, b);
  const count = await c.env.DB.prepare("SELECT COUNT(*) AS n FROM setups WHERE account_id = ?")
    .bind(d.account_id)
    .first<{ n: number }>();
  if ((count?.n ?? 0) >= MAX_SETUPS_PER_ACCOUNT) {
    return error(c, 409, `you can publish up to ${MAX_SETUPS_PER_ACCOUNT} setups`);
  }
  const id = newSetupId();
  const now = Date.now();
  await c.env.DB.prepare(
    "INSERT INTO setups (id, account_id, title, description, items, item_count, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
  )
    .bind(
      id,
      d.account_id,
      b.title,
      b.description,
      JSON.stringify(b.items),
      b.items.length,
      now,
      now,
    )
    .run();
  const url = new URL(`/s/${id}`, c.req.url).toString();
  return c.json({ id, url });
});

// Your own published setups.
app.get("/v1/setups/mine", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const rows = await c.env.DB.prepare(
    "SELECT * FROM setups WHERE account_id = ? ORDER BY updated_at DESC",
  )
    .bind(d.account_id)
    .all<SetupRow>();
  return c.json({ setups: rows.results.map(publicSetup) });
});

// Discover: the newest setups, optionally matching a word in the title.
app.get("/v1/setups", async (c) => {
  const q = (c.req.query("q") ?? "").trim().slice(0, 60);
  const limit = Math.min(Math.max(Number(c.req.query("limit") ?? 30) || 30, 1), 50);
  const rows = q
    ? await c.env.DB.prepare(
        "SELECT * FROM setups WHERE title LIKE ? ESCAPE '\\' ORDER BY updated_at DESC LIMIT ?",
      )
        .bind(`%${q.replace(/[\\%_]/g, (ch) => `\\${ch}`)}%`, limit)
        .all<SetupRow>()
    : await c.env.DB.prepare("SELECT * FROM setups ORDER BY updated_at DESC LIMIT ?")
        .bind(limit)
        .all<SetupRow>();
  return c.json({
    setups: rows.results.map((r) => {
      const { items: _, ...rest } = publicSetup(r);
      return rest;
    }),
  });
});

app.get("/v1/setups/:id", async (c) => {
  const id = c.req.param("id");
  if (!SETUP_ID.test(id)) return error(c, 404, "no such setup");
  const row = await c.env.DB.prepare("SELECT * FROM setups WHERE id = ?")
    .bind(id)
    .first<SetupRow>();
  if (!row) return error(c, 404, "no such setup");
  return c.json(publicSetup(row));
});

app.delete("/v1/setups/:id", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const res = await c.env.DB.prepare("DELETE FROM setups WHERE id = ? AND account_id = ?")
    .bind(c.req.param("id"), d.account_id)
    .run();
  if (!res.meta.changes) return error(c, 404, "no such setup of yours");
  return c.json({ ok: true });
});

// The public page for a setup.
app.get("/s/:id", async (c) => {
  const id = c.req.param("id");
  const row = SETUP_ID.test(id)
    ? await c.env.DB.prepare("SELECT * FROM setups WHERE id = ?").bind(id).first<SetupRow>()
    : null;
  if (!row)
    return c.html(
      "<!DOCTYPE html><title>Not found</title><p>This setup isn't shared anymore.</p>",
      404,
    );
  return c.html(renderSetupPage(publicSetup(row)), 200, {
    "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'",
  });
});

app.get("/v1/updates/latest.json", async (c) => {
  const obj = await c.env.BLOBS.get(MANIFEST_KEY);
  if (!obj) return c.body(null, 204);
  const manifest = await obj.json<Parameters<typeof withDownloadLinks>[0]>();
  const origin = new URL(c.req.url).origin;
  return c.json(withDownloadLinks(manifest, origin), 200, { "Cache-Control": "no-cache" });
});

/** A release file named in the manifest. */
app.get("/v1/updates/files/:name", async (c) => {
  const key = releaseFileKey(c.req.param("name"));
  if (!key) return error(c, 400, "bad file name");
  const obj = await c.env.BLOBS.get(key);
  if (!obj) return error(c, 404, "no such release file");
  return new Response(obj.body, {
    headers: {
      "Content-Type": "application/octet-stream",
      "Content-Length": String(obj.size),
      "Cache-Control": "public, max-age=31536000, immutable",
    },
  });
});

/** Sync WebSocket for an approved device. The hub trusts the device id set here. */
app.get("/v1/sync", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const url = new URL("https://hub/connect");
  url.searchParams.set("device", d.id);
  const hub = c.env.SYNC_HUB.get(c.env.SYNC_HUB.idFromName(d.account_id));
  return hub.fetch(new Request(url, c.req.raw));
});

app.get("/v0/accounts/:accountId/sync", async (c) => {
  if (c.env.DEV_ALLOW_UNAUTHENTICATED !== "true") {
    return c.json({ error: "use /v1/sync with a device token" }, 401);
  }
  const hub = c.env.SYNC_HUB.get(c.env.SYNC_HUB.idFromName(c.req.param("accountId")));
  return hub.fetch(c.req.raw);
});

export default app;
