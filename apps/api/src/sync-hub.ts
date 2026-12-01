import { DurableObject } from "cloudflare:workers";
import type { Env } from "./index";
import {
  type Change,
  isNewer,
  parseClientMessage,
  type ServerMessage,
  type StoredChange,
} from "./protocol";

const PAGE = 500;

/**
 * One SyncHub per account. It orders every change in its built-in SQLite and pushes new
 * changes to the account's connected devices over hibernating WebSockets.
 */
export class SyncHub extends DurableObject<Env> {
  private sql: SqlStorage;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS changes (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        key TEXT NOT NULL,
        version TEXT NOT NULL,
        device_id TEXT NOT NULL,
        ciphertext TEXT NOT NULL
      );
      CREATE TABLE IF NOT EXISTS latest (key TEXT PRIMARY KEY, version TEXT NOT NULL);
    `);
  }

  async fetch(request: Request): Promise<Response> {
    const deviceId = new URL(request.url).searchParams.get("device");
    if (!deviceId) return new Response("missing device", { status: 400 });
    if (request.headers.get("Upgrade") !== "websocket") {
      return new Response("expected websocket", { status: 426 });
    }
    const { 0: client, 1: server } = new WebSocketPair();
    // Tag the socket with its device so broadcasts can skip the sender.
    this.ctx.acceptWebSocket(server, [deviceId]);
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(ws: WebSocket, raw: string | ArrayBuffer): Promise<void> {
    const deviceId = this.ctx.getTags(ws)[0] ?? "unknown";
    const msg = parseClientMessage(typeof raw === "string" ? raw : new TextDecoder().decode(raw));
    if ("error" in msg) return send(ws, { type: "error", message: msg.error });

    if (msg.type === "pull") {
      const changes = this.since(msg.since);
      return send(ws, { type: "changes", changes, head: this.head() });
    }

    const accepted: StoredChange[] = [];
    for (const change of msg.changes) {
      const stored = this.append(change, deviceId);
      if (stored) accepted.push(stored);
    }
    const head = this.head();
    send(ws, {
      type: "ack",
      accepted: accepted.length,
      rejected: msg.changes.length - accepted.length,
      head,
    });
    if (accepted.length > 0) {
      for (const peer of this.ctx.getWebSockets()) {
        if (peer !== ws) send(peer, { type: "changes", changes: accepted, head });
      }
    }
  }

  async webSocketClose(ws: WebSocket, code: number): Promise<void> {
    // 1005 and 1006 are reserved and cannot be sent back; the socket may also be closed already.
    try {
      ws.close(code === 1005 || code === 1006 ? 1000 : code, "closing");
    } catch {
      // Already closed.
    }
  }

  private append(change: Change, deviceId: string): StoredChange | null {
    const existing = this.sql
      .exec<{ version: string }>("SELECT version FROM latest WHERE key = ?", change.key)
      .toArray()[0]?.version;
    if (!isNewer(change.version, existing)) return null;
    this.sql.exec(
      "INSERT INTO latest (key, version) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET version = excluded.version",
      change.key,
      change.version,
    );
    const row = this.sql
      .exec<{ seq: number }>(
        "INSERT INTO changes (key, version, device_id, ciphertext) VALUES (?, ?, ?, ?) RETURNING seq",
        change.key,
        change.version,
        deviceId,
        change.ciphertext,
      )
      .one();
    return { ...change, seq: row.seq, deviceId };
  }

  private since(seq: number): StoredChange[] {
    return this.sql
      .exec<{ seq: number; key: string; version: string; device_id: string; ciphertext: string }>(
        "SELECT seq, key, version, device_id, ciphertext FROM changes WHERE seq > ? ORDER BY seq LIMIT ?",
        seq,
        PAGE,
      )
      .toArray()
      .map((r) => ({
        seq: r.seq,
        key: r.key,
        version: r.version,
        deviceId: r.device_id,
        ciphertext: r.ciphertext,
      }));
  }

  private head(): number {
    return (
      this.sql.exec<{ head: number | null }>("SELECT MAX(seq) AS head FROM changes").one().head ?? 0
    );
  }
}

function send(ws: WebSocket, msg: ServerMessage): void {
  ws.send(JSON.stringify(msg));
}
