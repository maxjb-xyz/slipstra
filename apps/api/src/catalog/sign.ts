/**
 * Catalog signatures. The agent installs what the catalog names, so it only trusts a
 * catalog signed with the catalog keys. There are two, and a catalog carries a signature
 * from each once both exist (a hybrid signature: forging it takes breaking both):
 *
 * - **Ed25519**: the private key is `CATALOG_SIGNING_KEY` (a JWK), the public key is built
 *   into the agent from `catalog/signing-key.pub`;
 * - **ML-DSA-65** (FIPS 204, post-quantum): the private key is `CATALOG_SIGNING_KEY_MLDSA`
 *   (its 32-byte seed in base64), the public key comes from
 *   `catalog/signing-key-mldsa65.pub`. An agent built with that key refuses a catalog
 *   without a valid ML-DSA signature.
 *
 * `pnpm --filter @slipstra/api catalog keygen` makes the keys. ML-DSA is
 * `@noble/post-quantum`, so it runs the same in Node and in the Worker with no flags; the
 * agent checks it with aws-lc-rs.
 */

import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

const ALG = { name: "Ed25519" } as const;

const b64 = (bytes: ArrayBuffer | Uint8Array) => {
  const u = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let s = "";
  for (const b of u) s += String.fromCharCode(b);
  return btoa(s);
};

const unb64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

/** Sign `data` with a private key in JWK form; the signature in standard base64. */
export async function sign(privateJwk: string, data: Uint8Array): Promise<string> {
  const key = await crypto.subtle.importKey("jwk", JSON.parse(privateJwk), ALG, false, ["sign"]);
  return b64(await crypto.subtle.sign(ALG, key, data));
}

/** Check a signature against a raw public key, both in standard base64. */
export async function verify(publicKey: string, data: Uint8Array, signature: string) {
  const key = await crypto.subtle.importKey("raw", unb64(publicKey), ALG, false, ["verify"]);
  return crypto.subtle.verify(ALG, key, unb64(signature), data);
}

/** A new key pair: the private key as a JWK string, the public key as base64 of its 32 bytes. */
export async function keygen(): Promise<{ privateJwk: string; publicKey: string }> {
  const pair = (await crypto.subtle.generateKey(ALG, true, ["sign", "verify"])) as CryptoKeyPair;
  const jwk = await crypto.subtle.exportKey("jwk", pair.privateKey);
  const raw = (await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer;
  return { privateJwk: JSON.stringify(jwk), publicKey: b64(raw) };
}

/** Sign `data` with the ML-DSA-65 key made from `seed` (base64 of 32 bytes). */
export function signPq(seed: string, data: Uint8Array): string {
  const { secretKey } = ml_dsa65.keygen(unb64(seed.trim()));
  return b64(ml_dsa65.sign(data, secretKey));
}

/** Check an ML-DSA-65 signature against a public key, both in standard base64. */
export function verifyPq(publicKey: string, data: Uint8Array, signature: string): boolean {
  try {
    return ml_dsa65.verify(unb64(signature), data, unb64(publicKey.trim()));
  } catch {
    return false;
  }
}

/** A new ML-DSA-65 key pair: the 32-byte seed and the 1952-byte public key, in base64. */
export function keygenPq(): { seed: string; publicKey: string } {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const { publicKey } = ml_dsa65.keygen(seed);
  return { seed: b64(seed), publicKey: b64(publicKey) };
}
