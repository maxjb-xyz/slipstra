/**
 * Accounts and devices (ADR 0002, sign-in decided 2026-12-01).
 *
 * 1. Sign in with a one-time code sent by email (Resend).
 * 2. The first device on an account is approved at once and creates the vault.
 *    Every later device starts `pending`: it can see its own status and nothing else.
 * 3. An approved device approves it by uploading the profile key wrapped to the new device's
 *    public key, after the person checks that both screens show the same fingerprint. Or the
 *    new device proves it holds the recovery code.
 *
 * The server never sees the profile key, codes or tokens; it stores SHA-256 hashes.
 */
import { z } from "zod";

export const CODE_TTL_MS = 10 * 60 * 1000;
export const CODE_RESEND_MS = 30 * 1000;
export const MAX_CODE_ATTEMPTS = 5;

export const Email = z
  .string()
  .trim()
  .toLowerCase()
  .max(254)
  .regex(/^[^\s@]+@[^\s@]+\.[^\s@]+$/, "enter a valid email address");

/** Length of an older computer's X25519-only public key. */
export const X25519_PUBLIC_LEN = 32;
/** Length of a hybrid device public key: X25519 (32) then ML-KEM-768 (1184). */
export const HYBRID_PUBLIC_LEN = 32 + 1184;

/** The bytes of a base64 device public key, or null if it isn't one of the two sizes. */
export function publicKeyBytes(b64: string): Uint8Array | null {
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(b64) || b64.length > 2000) return null;
  let bytes: Uint8Array;
  try {
    bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
  return bytes.length === X25519_PUBLIC_LEN || bytes.length === HYBRID_PUBLIC_LEN ? bytes : null;
}

/**
 * Device public keys: hybrid X25519 + ML-KEM-768 from current versions, X25519 alone from
 * older ones. An older computer can still sign in; approving computers won't wrap the profile
 * key to it until it updates and registers a hybrid key.
 */
const PublicKey = z
  .string()
  .refine((k) => publicKeyBytes(k) !== null, "expected a base64 device public key");

export const DeviceInfo = z.object({
  name: z.string().trim().min(1).max(64),
  os: z.enum(["windows", "macos", "linux"]),
  publicKey: PublicKey,
});

export const StartBody = z.object({ email: Email });
export const VerifyBody = z.object({
  email: Email,
  code: z.string().regex(/^[0-9]{6}$/, "the code is 6 digits"),
  device: DeviceInfo,
});
// A hybrid wrapped key is 1593 base64 characters; an older X25519-only one is 128.
export const ApproveBody = z.object({ wrappedKey: z.string().min(40).max(2048) });
export const PublicKeyBody = z.object({ publicKey: PublicKey });
export const VerifierBody = z.object({ verifier: z.string().regex(/^[0-9a-f]{64}$/) });

export async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** Codes are hashed with the email so a leaked table row can't be replayed for another address. */
export function hashCode(email: string, code: string): Promise<string> {
  return sha256Hex(`slipstra/v1/email-code\0${email}\0${code}`);
}

export function newCode(): string {
  // Rejection sampling keeps every 6-digit code equally likely.
  const buf = new Uint32Array(1);
  for (;;) {
    crypto.getRandomValues(buf);
    const n = buf[0] as number;
    if (n < 4_294_000_000) return String(n % 1_000_000).padStart(6, "0");
  }
}

/** A device token: `sd_` + 32 random bytes, base64url. */
export function newToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return `sd_${btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "")}`;
}

export function bearer(header: string | undefined): string | null {
  const m = /^Bearer (sd_[A-Za-z0-9_-]{43})$/.exec(header ?? "");
  return m ? (m[1] as string) : null;
}

export function newId(prefix: string): string {
  return `${prefix}_${crypto.randomUUID().replace(/-/g, "")}`;
}

/** Outcome of checking a submitted code against the stored row. */
export type CodeCheck = "ok" | "missing" | "expired" | "too_many_attempts" | "wrong";

export function checkCode(
  row: { code_hash: string; expires_at: number; attempts: number } | null,
  submittedHash: string,
  now: number,
): CodeCheck {
  if (!row) return "missing";
  if (row.attempts >= MAX_CODE_ATTEMPTS) return "too_many_attempts";
  if (now > row.expires_at) return "expired";
  return timingSafeEqual(row.code_hash, submittedHash) ? "ok" : "wrong";
}

export function timingSafeEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

export interface EmailEnv {
  RESEND_API_KEY?: string;
  EMAIL_FROM?: string;
  /** Local development only: print codes to the log instead of sending them. */
  DEV_LOG_EMAIL_CODES?: string;
}

export async function sendCode(env: EmailEnv, email: string, code: string): Promise<void> {
  if (env.DEV_LOG_EMAIL_CODES === "true") {
    console.log(`[dev] sign-in code for ${email}: ${code}`);
    return;
  }
  if (!env.RESEND_API_KEY || !env.EMAIL_FROM) {
    throw new Error("email sending isn't configured");
  }
  const res = await fetch("https://api.resend.com/emails", {
    method: "POST",
    headers: {
      Authorization: `Bearer ${env.RESEND_API_KEY}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({
      from: env.EMAIL_FROM,
      to: [email],
      subject: `${code} is your Slipstra code`,
      text: `Your Slipstra sign-in code is ${code}.\n\nIt works for 10 minutes. If you didn't ask for it, you can ignore this email.`,
    }),
  });
  if (!res.ok) throw new Error(`Resend returned ${res.status}`);
}

/**
 * Whether a device may replace its registered public key with `next`. Only to move to a hybrid
 * key that keeps the same X25519 half (so the device proves continuity with what the person
 * may already have compared), and never while a wrapped key is waiting for pickup, which was
 * made for the old key.
 */
export function checkPublicKeyChange(
  device: { public_key: string; status: string; wrapped_key: string | null },
  next: string,
): string | null {
  if (device.status === "revoked") return "sign in again";
  if (device.wrapped_key !== null) return "pick up the profile key first";
  const old = publicKeyBytes(device.public_key);
  const now = publicKeyBytes(next);
  if (!old || !now || now.length !== HYBRID_PUBLIC_LEN) return "expected a hybrid public key";
  for (let i = 0; i < X25519_PUBLIC_LEN; i++) {
    if (old[i] !== now[i]) return "the new key must keep this computer's X25519 key";
  }
  return null;
}
