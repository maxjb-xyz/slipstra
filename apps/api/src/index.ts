import { Hono } from "hono";

export { SyncHub } from "./sync-hub";

export interface Env {
  SYNC_HUB: DurableObjectNamespace;
  BLOBS: R2Bucket;
  DB: D1Database;
  /** Phase 0 only: real device auth lands with accounts in Phase 2. */
  DEV_ALLOW_UNAUTHENTICATED: string;
}

const app = new Hono<{ Bindings: Env }>();

app.get("/health", (c) => c.json({ ok: true, service: "slipstra-api" }));

app.get("/v0/accounts/:accountId/sync", async (c) => {
  if (c.env.DEV_ALLOW_UNAUTHENTICATED !== "true") {
    return c.json({ error: "device authentication is not implemented yet" }, 401);
  }
  const hub = c.env.SYNC_HUB.get(c.env.SYNC_HUB.idFromName(c.req.param("accountId")));
  return hub.fetch(c.req.raw);
});

export default app;
