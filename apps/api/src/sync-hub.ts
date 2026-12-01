import { DurableObject } from "cloudflare:workers";
import type { Env } from "./index";
import {
  canRecordSnapshot,
  isNewer,
  type Op,
  parseClientMessage,
  type ServerMessage,
  type SnapshotRef,
  type StoredOp,
} from "./protocol";

const PAGE = 500;

/**
 * One SyncHub per account: a blind, strictly ordered log of encrypted ops (see protocol.ts).
 *
 * It keeps at most one op per key (older ones are dropped when a newer one arrives), truncates
 * everything covered by the latest snapshot, and pushes new ops to the account's connected
 * devices over hibernating WebSockets.
 */
export class SyncHub extends DurableObject<Env> {
  private sql: SqlStorage;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS ops (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        key TEXT NOT NULL,
        version TEXT NOT NULL,
        device_id TEXT NOT NULL,
        ciphertext TEXT NOT NULL
      );
      CREATE INDEX IF NOT EXISTS ops_key ON ops (key);
      CREATE TABLE IF NOT EXISTS latest (key TEXT PRIMARY KEY, version TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);
    `);
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const deviceId = url.searchParams.get("device");
    if (!deviceId) return new Response("missing device", { status: 400 });
    if (url.pathname === "/disconnect" && request.method === "POST") {
      for (const ws of this.ctx.getWebSockets(deviceId)) ws.close(4001, "device signed out");
      return new Response(null, { status: 204 });
    }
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

    switch (msg.type) {
      case "pull":
        return send(ws, this.pull(msg.since));
      case "snapshot":
        return send(ws, this.recordSnapshot(msg.snapshot));
      case "push": {
        const accepted: StoredOp[] = [];
        for (const op of msg.ops) {
          const stored = this.append(op, deviceId);
          if (stored) accepted.push(stored);
        }
        const head = this.head();
        send(ws, {
          type: "ack",
          accepted: accepted.length,
          superseded: msg.ops.length - accepted.length,
          head,
        });
        if (accepted.length > 0) {
          for (const peer of this.ctx.getWebSockets()) {
            if (peer !== ws) send(peer, { type: "ops", ops: accepted, head, more: false });
          }
        }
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

  /** Append an op if it is the newest for its key, dropping the op it supersedes. */
  private append(op: Op, deviceId: string): StoredOp | null {
    const existing = this.sql
      .exec<{ version: string }>("SELECT version FROM latest WHERE key = ?", op.key)
      .toArray()[0]?.version;
    if (!isNewer(op.version, existing)) return null;
    this.sql.exec(
      "INSERT INTO latest (key, version) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET version = excluded.version",
      op.key,
      op.version,
    );
    this.sql.exec("DELETE FROM ops WHERE key = ?", op.key);
    const row = this.sql
      .exec<{ seq: number }>(
        "INSERT INTO ops (key, version, device_id, ciphertext) VALUES (?, ?, ?, ?) RETURNING seq",
        op.key,
        op.version,
        deviceId,
        op.ciphertext,
      )
      .one();
    return { ...op, seq: row.seq, deviceId };
  }

  private pull(since: number): ServerMessage {
    const snapshot = this.snapshot();
    const head = this.head();
    if (snapshot && since < snapshot.seq) return { type: "snapshot_required", snapshot, head };
    const ops = this.sql
      .exec<{ seq: number; key: string; version: string; device_id: string; ciphertext: string }>(
        "SELECT seq, key, version, device_id, ciphertext FROM ops WHERE seq > ? ORDER BY seq LIMIT ?",
        since,
        PAGE + 1,
      )
      .toArray();
    const more = ops.length > PAGE;
    return {
      type: "ops",
      head,
      more,
      ops: ops.slice(0, PAGE).map((r) => ({
        seq: r.seq,
        key: r.key,
        version: r.version,
        deviceId: r.device_id,
        ciphertext: r.ciphertext,
      })),
    };
  }

  private recordSnapshot(next: SnapshotRef): ServerMessage {
    if (!canRecordSnapshot(next, this.snapshot(), this.head())) {
      return {
        type: "error",
        message: "snapshot is older than the current one or ahead of the log",
      };
    }
    this.sql.exec(
      "INSERT INTO meta (name, value) VALUES ('snapshot', ?) ON CONFLICT(name) DO UPDATE SET value = excluded.value",
      JSON.stringify(next),
    );
    const pruned = this.sql.exec("DELETE FROM ops WHERE seq <= ?", next.seq).rowsWritten;
    return { type: "snapshot_recorded", snapshot: next, pruned };
  }

  private snapshot(): SnapshotRef | undefined {
    const row = this.sql
      .exec<{ value: string }>("SELECT value FROM meta WHERE name = 'snapshot'")
      .toArray()[0];
    return row ? (JSON.parse(row.value) as SnapshotRef) : undefined;
  }

  /** Highest sequence number ever issued; survives pruning because AUTOINCREMENT never reuses. */
  private head(): number {
    const row = this.sql
      .exec<{ seq: number }>("SELECT seq FROM sqlite_sequence WHERE name = 'ops'")
      .toArray()[0];
    return row?.seq ?? 0;
  }
}

function send(ws: WebSocket, msg: ServerMessage): void {
  ws.send(JSON.stringify(msg));
}
