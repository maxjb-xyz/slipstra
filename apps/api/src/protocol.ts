/**
 * Sync wire protocol between devices and an account's SyncHub.
 *
 * The server never sees plaintext: each change carries an opaque `key` (a keyed hash of the
 * item id and scope, computed on the device) and `ciphertext`. The only thing the server
 * reads is the clock stamp, which it uses to keep the newest change per key.
 */
import { z } from "zod";

const Hlc = z.string().regex(/^[0-9]{13}-[0-9]{4}-[A-Za-z0-9_-]+$/);

export const Change = z.object({
  key: z.string().min(1).max(128),
  version: Hlc,
  ciphertext: z.string().max(256 * 1024),
});
export type Change = z.infer<typeof Change>;

export const ClientMessage = z.discriminatedUnion("type", [
  z.object({ type: z.literal("push"), changes: z.array(Change).min(1).max(500) }),
  z.object({ type: z.literal("pull"), since: z.number().int().nonnegative() }),
]);
export type ClientMessage = z.infer<typeof ClientMessage>;

export interface StoredChange extends Change {
  seq: number;
  deviceId: string;
}

export type ServerMessage =
  | { type: "ack"; accepted: number; rejected: number; head: number }
  | { type: "changes"; changes: StoredChange[]; head: number }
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

/** Last writer wins: accept a change only if it is newer than what the hub holds for that key. */
export function isNewer(incoming: string, existing: string | undefined): boolean {
  return existing === undefined || incoming > existing;
}
