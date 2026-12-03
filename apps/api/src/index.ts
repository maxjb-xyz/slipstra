import { type Context, Hono } from "hono";
import type { z } from "zod";
import {
  ApproveBody,
  bearer,
  CODE_RESEND_MS,
  CODE_TTL_MS,
  checkCode,
  checkPublicKeyChange,
  checkRotation,
  DAY_MS,
  type EmailEnv,
  emailDay,
  hashCode,
  KeyReceivedBody,
  LAST_SEEN_STEP_MS,
  newCode,
  newId,
  newToken,
  PublicKeyBody,
  RevokeBody,
  StartBody,
  sendCode,
  sendRefusal,
  sha256Hex,
  timingSafeEqual,
  tokenExpired,
  VerifierBody,
  VerifyBody,
} from "./auth";
import { blobKey, MAX_BLOB_BYTES } from "./blobs";
import { run as buildCatalog, CATALOG_KEY, type CatalogEnv, openEnvelope } from "./catalog/publish";
import { MANIFEST_KEY, releaseFileKey, withDownloadLinks } from "./updates";

export { SyncHub } from "./sync-hub";

export interface Env extends EmailEnv, CatalogEnv {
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
  approval_tag: string | null;
  key_epochs: number;
  created_at: number;
  approved_at: number | null;
  last_seen_at: number | null;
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
  const d = await c.env.DB.prepare("SELECT * FROM devices WHERE token_hash = ?")
    .bind(await sha256Hex(token))
    .first<DeviceRow>();
  if (!d || d.status === "revoked") return d;
  const now = Date.now();
  // A token unused for 90 days stops working: that computer signs in again.
  if (tokenExpired(d, now)) {
    await c.env.DB.prepare("UPDATE devices SET status = 'revoked', wrapped_key = NULL WHERE id = ?")
      .bind(d.id)
      .run();
    return { ...d, status: "revoked" };
  }
  if (now - (d.last_seen_at ?? 0) > LAST_SEEN_STEP_MS) {
    await c.env.DB.prepare("UPDATE devices SET last_seen_at = ? WHERE id = ?")
      .bind(now, d.id)
      .run();
  }
  return d;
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
    approvalTag: d.status === "pending" ? d.approval_tag : null,
    // Approved but hasn't picked up its key: can't be handed a new one when keys change.
    keyPending: d.status === "approved" && d.wrapped_key !== null,
    // Its app understands key epochs, so it can be handed a new key when keys change.
    keyEpochs: d.key_epochs === 1,
  };
}

app.get("/health", (c) => c.json({ ok: true, service: "slipstra-api" }));

app.post("/v1/auth/email/start", async (c) => {
  const b = await body(c, StartBody);
  if (typeof b === "string") return error(c, 400, b);
  const now = Date.now();
  const last = await c.env.DB.prepare(
    "SELECT sent_at, day_start, day_sends, day_failures FROM email_codes WHERE email = ?",
  )
    .bind(b.email)
    .first<{ sent_at: number; day_start: number; day_sends: number; day_failures: number }>();
  if (last && now - last.sent_at < CODE_RESEND_MS) {
    return error(c, 429, "wait a few seconds before asking for another code");
  }
  const day = emailDay(last, now);
  const refusal = sendRefusal(day);
  if (refusal) return error(c, 429, refusal);
  const code = newCode();
  await c.env.DB.prepare(
    `INSERT INTO email_codes (email, code_hash, expires_at, attempts, sent_at, day_start, day_sends, day_failures)
     VALUES (?, ?, ?, 0, ?, ?, ?, ?)
     ON CONFLICT (email) DO UPDATE SET code_hash = excluded.code_hash,
       expires_at = excluded.expires_at, attempts = 0, sent_at = excluded.sent_at,
       day_start = excluded.day_start, day_sends = excluded.day_sends,
       day_failures = excluded.day_failures`,
  )
    .bind(
      b.email,
      await hashCode(b.email, code),
      now + CODE_TTL_MS,
      now,
      day.day_start,
      day.day_sends + 1,
      day.day_failures,
    )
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
    .prepare(
      "SELECT code_hash, expires_at, attempts, day_start, day_failures FROM email_codes WHERE email = ?",
    )
    .bind(b.email)
    .first<{
      code_hash: string;
      expires_at: number;
      attempts: number;
      day_start: number;
      day_failures: number;
    }>();
  const result = checkCode(row, await hashCode(b.email, b.code), now);
  if (result !== "ok") {
    if (result === "wrong") {
      await db
        .prepare(
          `UPDATE email_codes SET attempts = attempts + 1,
             day_failures = CASE WHEN ? - day_start >= ? THEN 1 ELSE day_failures + 1 END,
             day_start = CASE WHEN ? - day_start >= ? THEN ? ELSE day_start END
           WHERE email = ?`,
        )
        .bind(now, DAY_MS, now, DAY_MS, now, b.email)
        .run();
    }
    const msg = {
      missing: "ask for a new code",
      expired: "that code expired, ask for a new one",
      too_many_attempts: "too many tries, ask for a new code",
      too_many_today: "too many wrong codes today: try again tomorrow",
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
      `INSERT INTO devices (id, account_id, name, os, public_key, approval_tag, key_epochs, status, token_hash, created_at, approved_at, last_seen_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    )
    .bind(
      deviceId,
      account.id,
      b.device.name,
      b.device.os,
      b.device.publicKey,
      newAccount ? null : (b.device.approvalTag ?? null),
      // Only an app that understands key epochs sends an approval tag.
      b.device.approvalTag ? 1 : 0,
      status,
      await sha256Hex(token),
      now,
      newAccount ? now : null,
      now,
    )
    .run();
  return c.json({ accountId: account.id, deviceId, token, status, newAccount });
});

/** This device's own state; works while pending so it can wait for approval. */
app.get("/v1/devices/me", async (c) => {
  const d = await device(c);
  if (!d || d.status === "revoked") return error(c, 401, "sign in again");
  // An app that understands key epochs says so on every refresh; recorded once.
  if (c.req.query("epochs") === "1" && d.key_epochs !== 1) {
    await c.env.DB.prepare("UPDATE devices SET key_epochs = 1 WHERE id = ?").bind(d.id).run();
    d.key_epochs = 1;
  }
  const acct = await c.env.DB.prepare("SELECT vault_epoch, keyring FROM accounts WHERE id = ?")
    .bind(d.account_id)
    .first<{ vault_epoch: number; keyring: string | null }>();
  return c.json({
    ...publicDevice(d),
    accountId: d.account_id,
    wrappedKey: d.wrapped_key,
    // The current key epoch and the earlier keys, sealed under the current one.
    vaultEpoch: acct?.vault_epoch ?? 0,
    keyring: acct?.keyring ?? null,
  });
});

/**
 * A computer that holds its profile key asks the server to delete the wrapped copy: once
 * picked up, it's only something to steal.
 */
app.post("/v1/devices/me/key-received", async (c) => {
  const d = await device(c);
  if (!d || d.status === "revoked") return error(c, 401, "sign in again");
  const b = await body(c, KeyReceivedBody);
  if (typeof b === "string") return error(c, 400, b);
  // Only a key of the current epoch: an older app that ignores a new key mustn't clear it.
  await c.env.DB.prepare(
    `UPDATE devices SET wrapped_key = NULL WHERE id = ? AND status = 'approved'
       AND ? = (SELECT vault_epoch FROM accounts WHERE id = ?)`,
  )
    .bind(d.id, b.epoch, d.account_id)
    .run();
  return c.json({ ok: true });
});

/** A computer that signed in with an X25519-only key registers its hybrid key. */
app.put("/v1/devices/me/public-key", async (c) => {
  const d = await device(c);
  if (!d || d.status === "revoked") return error(c, 401, "sign in again");
  const b = await body(c, PublicKeyBody);
  if (typeof b === "string") return error(c, 400, b);
  // The approval tag only matters while waiting for approval.
  const tag = d.status === "pending" ? (b.approvalTag ?? d.approval_tag) : d.approval_tag;
  if (b.publicKey === d.public_key) {
    if (tag !== d.approval_tag) {
      await c.env.DB.prepare(
        "UPDATE devices SET approval_tag = ? WHERE id = ? AND status = 'pending'",
      )
        .bind(tag, d.id)
        .run();
    }
    return c.json({ ok: true });
  }
  const problem = checkPublicKeyChange(d, b.publicKey);
  if (problem) return error(c, 409, problem);
  // The condition repeats the checks, so a wrapped key that arrived meanwhile isn't orphaned.
  const res = await c.env.DB.prepare(
    "UPDATE devices SET public_key = ?, approval_tag = ? WHERE id = ? AND public_key = ? AND wrapped_key IS NULL AND status != 'revoked'",
  )
    .bind(b.publicKey, tag, d.id, d.public_key)
    .run();
  if (!res.meta.changes) return error(c, 409, "this computer changed meanwhile, try again");
  return c.json({ ok: true });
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
  // A computer that published no approval tag runs an older app and couldn't check the key.
  const res = await c.env.DB.prepare(
    `UPDATE devices SET status = 'approved', wrapped_key = ?, approved_at = ?, approved_by = ?
     WHERE id = ? AND account_id = ? AND status = 'pending' AND approval_tag IS NOT NULL`,
  )
    .bind(b.wrappedKey, Date.now(), d.id, c.req.param("id"), d.account_id)
    .run();
  if (!res.meta.changes) {
    return error(c, 404, "no computer waiting for approval with that id, or it needs updating");
  }
  return c.json({ status: "approved" });
});

/**
 * Remove a computer. With `rotation`, the remover also changes the profile key in the same
 * step: the new epoch, the keyring sealed under the new key, the new recovery verifier, and the
 * new key wrapped for each remaining approved computer. Approved computers it couldn't wrap for
 * (an older app, or one that hasn't picked up its key) go back to waiting for approval.
 */
app.post("/v1/devices/:id/revoke", async (c) => {
  const d = await approved(c);
  if (d instanceof Response) return d;
  const id = c.req.param("id");
  const json = await c.req.json().catch(() => ({}));
  const parsed = RevokeBody.safeParse(json ?? {});
  if (!parsed.success) return error(c, 400, parsed.error.issues[0]?.message ?? "invalid request");
  const rotation = parsed.data.rotation;
  const db = c.env.DB;
  const hub = c.env.SYNC_HUB.get(c.env.SYNC_HUB.idFromName(d.account_id));
  const disconnect = (device: string) =>
    hub.fetch(`https://hub/disconnect?device=${encodeURIComponent(device)}`, { method: "POST" });

  if (!rotation) {
    const res = await db
      .prepare(
        "UPDATE devices SET status = 'revoked', wrapped_key = NULL WHERE id = ? AND account_id = ? AND status != 'revoked'",
      )
      .bind(id, d.account_id)
      .run();
    if (!res.meta.changes) return error(c, 404, "no such computer");
    await disconnect(id);
    return c.json({ status: "revoked" });
  }

  const acct = await db
    .prepare("SELECT vault_epoch FROM accounts WHERE id = ?")
    .bind(d.account_id)
    .first<{ vault_epoch: number }>();
  const { results } = await db
    .prepare("SELECT id, status FROM devices WHERE account_id = ? AND status = 'approved'")
    .bind(d.account_id)
    .all<{ id: string; status: string }>();
  const approvedIds = results.map((r) => r.id);
  if (!approvedIds.includes(id) || id === d.id) return error(c, 404, "no such computer");
  const problem = checkRotation(rotation, acct?.vault_epoch ?? 0, id, d.id, approvedIds);
  if (problem) return error(c, 409, problem);

  const wrapped = new Set(rotation.wraps.map((w) => w.deviceId));
  const reapprove = approvedIds.filter((x) => x !== id && x !== d.id && !wrapped.has(x));
  // Every statement checks the epoch is still the one the remover started from, and the epoch
  // itself moves last, so a removal racing this one changes nothing.
  const sameEpoch = "(SELECT vault_epoch FROM accounts WHERE id = ?) = ?";
  const guard = [d.account_id, rotation.fromEpoch];
  const statements = [
    db
      .prepare(
        `UPDATE devices SET status = 'revoked', wrapped_key = NULL WHERE id = ? AND account_id = ? AND ${sameEpoch}`,
      )
      .bind(id, d.account_id, ...guard),
    ...rotation.wraps.map((w) =>
      db
        .prepare(
          `UPDATE devices SET wrapped_key = ? WHERE id = ? AND account_id = ? AND status = 'approved' AND ${sameEpoch}`,
        )
        .bind(w.wrappedKey, w.deviceId, d.account_id, ...guard),
    ),
    ...reapprove.map((x) =>
      db
        .prepare(
          `UPDATE devices SET status = 'pending', wrapped_key = NULL, approved_at = NULL WHERE id = ? AND account_id = ? AND ${sameEpoch}`,
        )
        .bind(x, d.account_id, ...guard),
    ),
    db
      .prepare(
        "UPDATE accounts SET vault_epoch = ?, keyring = ?, vault_verifier_hash = ? WHERE id = ? AND vault_epoch = ?",
      )
      .bind(
        rotation.epoch,
        rotation.keyring,
        await sha256Hex(rotation.verifier),
        d.account_id,
        rotation.fromEpoch,
      ),
  ];
  const outcome = await db.batch(statements);
  if (!outcome.at(-1)?.meta.changes) {
    return error(c, 409, "your keys changed meanwhile: wait a moment and try again");
  }
  for (const x of [id, ...reapprove]) await disconnect(x);
  return c.json({ status: "revoked", epoch: rotation.epoch, reapprove });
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

/**
 * The generated app catalog (see src/catalog). Public, like the app's own updates: the
 * agent checks the Ed25519 signature in `X-Slipstra-Signature`, and the ML-DSA-65 one in
 * `X-Slipstra-Signature-Mldsa65` once it's built with that key, before it uses any of it.
 */
app.get("/v1/catalog/apps", async (c) => {
  const obj = await c.env.BLOBS.get(CATALOG_KEY);
  if (!obj) return error(c, 404, "no catalog yet");
  if (c.req.header("If-None-Match") === obj.httpEtag) return c.body(null, 304);
  const opened = openEnvelope(new Uint8Array(await obj.arrayBuffer()));
  if (!opened) return error(c, 404, "no catalog yet");
  return new Response(opened.body, {
    headers: {
      "Content-Type": "application/json",
      ETag: obj.httpEtag,
      "X-Slipstra-Signature": opened.signature,
      ...(opened.pqSignature ? { "X-Slipstra-Signature-Mldsa65": opened.pqSignature } : {}),
      "Cache-Control": "public, max-age=3600",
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

export default {
  fetch: app.fetch,
  /**
   * Rebuilds the app catalog when a cron is set in wrangler.jsonc (off until the Workers
   * Paid plan: until then `pnpm --filter @slipstra/api catalog publish` does it).
   */
  async scheduled(_event: ScheduledController, env: Env, ctx: ExecutionContext) {
    ctx.waitUntil(
      buildCatalog(env, (url) => fetch(url)).then((r) => {
        if (r.published) console.log("app catalog published", JSON.stringify(r.report));
        else console.error("app catalog not published:", r.problem, JSON.stringify(r.report));
      }),
    );
  },
} satisfies ExportedHandler<Env>;
