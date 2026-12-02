/**
 * Encrypted blobs in R2: clipboard images (`clip`) and chunks of synced files (`file`). The agent encrypts each
 * blob with the profile key and names it with a keyed hash, so R2 holds only ciphertext under
 * ids it can't link to content.
 *
 * Keys are `<kind>/<account id>/<blob id>`. Kind comes first so an R2 lifecycle rule can expire
 * a whole kind: clipboard blobs (`clip/`) are deleted after 8 days, a day past the history's
 * 7-day limit.
 */

export const BLOB_KINDS = ["clip", "file"] as const;
export type BlobKind = (typeof BLOB_KINDS)[number];

/** 8 MiB of content plus the encryption overhead. */
export const MAX_BLOB_BYTES = 8 * 1024 * 1024 + 64;

/** The R2 key for a blob, or null when the kind or id isn't valid. */
export function blobKey(kind: string, accountId: string, id: string): string | null {
  if (!(BLOB_KINDS as readonly string[]).includes(kind)) return null;
  if (!/^[0-9a-f]{64}$/.test(id)) return null;
  return `${kind}/${accountId}/${id}`;
}
