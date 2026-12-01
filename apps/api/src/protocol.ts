/**
 * Sync wire protocol between devices and an account's SyncHub.
 *
 * The hub is a blind, strictly ordered, append-only log. It never decrypts anything and never
 * merges or resolves overrides; all of that happens in the Rust agent. Each op carries:
 *
 * - `key`: an opaque per-item key the device computes as HMAC(profile key, item id + scope
 *   layer). Same item on the same layer always yields the same key; the hub cannot reverse it.
 * - `version`: the hybrid logical clock stamp, in plaintext, so the hub can keep only the
 *   newest op per key (blind last-writer-wins) and drop superseded ones.
 * - `ciphertext`: the encrypted item.
 *
 * To keep the log small, a device periodically uploads an encrypted snapshot of the whole
 * state to R2 and tells the hub its sequence number; the hub then truncates everything at or
 * below it. A device that is further behind than the snapshot is told to load it first.
 */
import { z } from "zod";

const Hlc = z.string().regex(/^[0-9]{13}-[0-9]{4}-[A-Za-z0-9_-]+$/);

export const Op = z.object({
  /** Hex HMAC-SHA256 of item id + scope layer, computed on the device. */
  key: z.string().regex(/^[0-9a-f]{64}$/),
  version: Hlc,
  ciphertext: z
    .string()
    .min(1)
    .max(256 * 1024),
});
export type Op = z.infer<typeof Op>;

export const SnapshotRef = z.object({
  /** Every op with seq <= this is captured in the snapshot. */
  seq: z.number().int().positive(),
  /** R2 object key of the encrypted snapshot. */
  blob: z.string().regex(/^snapshots\/[A-Za-z0-9._-]{1,128}$/),
});
export type SnapshotRef = z.infer<typeof SnapshotRef>;

export const ClientMessage = z.discriminatedUnion("type", [
  z.object({ type: z.literal("push"), ops: z.array(Op).min(1).max(500) }),
  z.object({ type: z.literal("pull"), since: z.number().int().nonnegative() }),
  z.object({ type: z.literal("snapshot"), snapshot: SnapshotRef }),
]);
export type ClientMessage = z.infer<typeof ClientMessage>;

export interface StoredOp extends Op {
  seq: number;
  deviceId: string;
}

export type ServerMessage =
  | { type: "ack"; accepted: number; superseded: number; head: number }
  | { type: "ops"; ops: StoredOp[]; head: number; more: boolean }
  | { type: "snapshot_required"; snapshot: SnapshotRef; head: number }
  | { type: "snapshot_recorded"; snapshot: SnapshotRef; pruned: number }
  | { type: "error"; message: string };

export function parseClientMessage(raw: string): ClientMessage | { error: string } {
  let json: unknown;
  try {
    json = JSON.parse(raw);
  } catch {
    return { error: "invalid JSON" };
  }
  const parsed = ClientMessage.safeParse(json);
  return parsed.success ? parsed.data : { error: parsed.error.issues[0]?.message ?? "invalid" };
}

/** Blind last-writer-wins: accept an op only if it is newer than what the hub holds for its key. */
export function isNewer(incoming: string, existing: string | undefined): boolean {
  return existing === undefined || incoming > existing;
}

/**
 * Decide whether a recorded snapshot can replace the current one: it must move forward and
 * cannot claim ops the hub hasn't issued yet.
 */
export function canRecordSnapshot(
  next: SnapshotRef,
  current: SnapshotRef | undefined,
  head: number,
): boolean {
  return next.seq <= head && (current === undefined || next.seq > current.seq);
}
