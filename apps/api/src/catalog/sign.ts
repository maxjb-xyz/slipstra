/**
 * Catalog signatures. The agent installs what the catalog names, so it only trusts a
 * catalog signed with the catalog key: the Worker holds the private key as the secret
 * `CATALOG_SIGNING_KEY` (an Ed25519 JWK), and the public key is built into the agent from
 * `catalog/signing-key.pub`. `pnpm --filter @slipstra/api catalog:keygen` makes a pair.
 */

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
