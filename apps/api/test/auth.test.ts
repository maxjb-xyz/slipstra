import { describe, expect, it } from "vitest";
import {
  ApproveBody,
  bearer,
  checkCode,
  checkPublicKeyChange,
  checkRotation,
  DAY_MS,
  emailDay,
  HYBRID_PUBLIC_LEN,
  hashCode,
  MAX_CODE_ATTEMPTS,
  MAX_DAILY_FAILURES,
  MAX_DAILY_SENDS,
  newCode,
  newToken,
  publicKeyBytes,
  RevokeBody,
  StartBody,
  sendRefusal,
  TOKEN_IDLE_MS,
  tokenExpired,
  VerifyBody,
} from "../src/auth";

const device = { name: "Laptop", os: "macos", publicKey: `${"A".repeat(43)}=` };

describe("sign-in codes", () => {
  it("are six digits", () => {
    for (let i = 0; i < 200; i++) expect(newCode()).toMatch(/^[0-9]{6}$/);
  });

  it("hash with the email so a row can't be reused for another address", async () => {
    expect(await hashCode("a@x.com", "123456")).not.toBe(await hashCode("b@x.com", "123456"));
    expect(await hashCode("a@x.com", "123456")).toBe(await hashCode("a@x.com", "123456"));
  });

  it("are checked for expiry, attempts and value", async () => {
    const now = 1_000_000;
    const row = {
      code_hash: await hashCode("a@x.com", "111111"),
      expires_at: now + 1,
      attempts: 0,
    };
    expect(checkCode(row, await hashCode("a@x.com", "111111"), now)).toBe("ok");
    expect(checkCode(row, await hashCode("a@x.com", "222222"), now)).toBe("wrong");
    expect(checkCode(row, row.code_hash, now + 2)).toBe("expired");
    expect(checkCode({ ...row, attempts: MAX_CODE_ATTEMPTS }, row.code_hash, now)).toBe(
      "too_many_attempts",
    );
    expect(checkCode(null, row.code_hash, now)).toBe("missing");
  });
});

describe("device tokens", () => {
  it("parse only from a well-formed bearer header", () => {
    const t = newToken();
    expect(t).toMatch(/^sd_[A-Za-z0-9_-]{43}$/);
    expect(bearer(`Bearer ${t}`)).toBe(t);
    expect(bearer(t)).toBeNull();
    expect(bearer("Bearer sd_short")).toBeNull();
    expect(bearer(undefined)).toBeNull();
  });
});

describe("request bodies", () => {
  it("normalize emails and validate devices", () => {
    expect(StartBody.parse({ email: "  Max@Example.COM " })).toEqual({ email: "max@example.com" });
    expect(StartBody.safeParse({ email: "nope" }).success).toBe(false);
    expect(VerifyBody.safeParse({ email: "a@x.com", code: "123456", device }).success).toBe(true);
    expect(VerifyBody.safeParse({ email: "a@x.com", code: "12345", device }).success).toBe(false);
    expect(
      VerifyBody.safeParse({ email: "a@x.com", code: "123456", device: { ...device, os: "ios" } })
        .success,
    ).toBe(false);
  });
});

const b64 = (bytes: Uint8Array) => btoa(String.fromCharCode(...bytes));
const key = (len: number, fill: number) => b64(new Uint8Array(len).fill(fill));

describe("device public keys", () => {
  const legacy = key(32, 7);
  const hybrid = b64(Uint8Array.from({ length: HYBRID_PUBLIC_LEN }, (_, i) => (i < 32 ? 7 : 9)));

  it("accept X25519-only and hybrid keys, nothing else", () => {
    expect(publicKeyBytes(legacy)?.length).toBe(32);
    expect(publicKeyBytes(hybrid)?.length).toBe(HYBRID_PUBLIC_LEN);
    expect(publicKeyBytes(key(64, 1))).toBeNull();
    expect(publicKeyBytes("not base64!")).toBeNull();
    expect(
      VerifyBody.safeParse({
        email: "a@x.com",
        code: "123456",
        device: { ...device, publicKey: hybrid },
      }).success,
    ).toBe(true);
  });

  it("can move to a hybrid key only when it keeps the X25519 half", () => {
    const dev = { public_key: legacy, status: "approved", wrapped_key: null };
    expect(checkPublicKeyChange(dev, hybrid)).toBeNull();
    expect(checkPublicKeyChange({ ...dev, status: "pending" }, hybrid)).toBeNull();
    const otherX = b64(Uint8Array.from({ length: HYBRID_PUBLIC_LEN }, () => 9));
    expect(checkPublicKeyChange(dev, otherX)).toMatch(/X25519/);
    expect(checkPublicKeyChange(dev, key(32, 8))).toMatch(/hybrid/);
    expect(checkPublicKeyChange({ ...dev, wrapped_key: "x" }, hybrid)).toMatch(/pick up/);
    expect(checkPublicKeyChange({ ...dev, status: "revoked" }, hybrid)).toMatch(/sign in/);
  });

  it("leave room for a hybrid wrapped key", () => {
    expect(
      ApproveBody.safeParse({ wrappedKey: `${"A".repeat(1593)}.${"B".repeat(44)}` }).success,
    ).toBe(true);
    expect(ApproveBody.safeParse({ wrappedKey: "A".repeat(4096) }).success).toBe(false);
  });
});

describe("daily limits per address", () => {
  const now = 10 * DAY_MS;

  it("start a fresh day after 24 hours", () => {
    expect(emailDay(null, now)).toEqual({ day_start: now, day_sends: 0, day_failures: 0 });
    const row = { day_start: now - 1000, day_sends: 3, day_failures: 2 };
    expect(emailDay(row, now)).toEqual(row);
    expect(emailDay({ ...row, day_start: now - DAY_MS }, now).day_sends).toBe(0);
  });

  it("stop sending codes after too many, or after too many wrong ones", () => {
    const day = { day_start: now, day_sends: 0, day_failures: 0 };
    expect(sendRefusal(day)).toBeNull();
    expect(sendRefusal({ ...day, day_sends: MAX_DAILY_SENDS })).toMatch(/tomorrow/);
    expect(sendRefusal({ ...day, day_failures: MAX_DAILY_FAILURES })).toMatch(/tomorrow/);
  });

  it("refuse even the right code once the day's wrong ones run out", async () => {
    const row = {
      code_hash: await hashCode("a@x.com", "111111"),
      expires_at: now + 1,
      attempts: 0,
      day_start: now - 1000,
      day_failures: MAX_DAILY_FAILURES,
    };
    expect(checkCode(row, row.code_hash, now)).toBe("too_many_today");
    expect(checkCode({ ...row, day_start: now - DAY_MS }, row.code_hash, now)).toBe("ok");
  });
});

describe("idle device tokens", () => {
  it("stop working after 90 days unused", () => {
    const d = { last_seen_at: null, created_at: 0 };
    expect(tokenExpired(d, TOKEN_IDLE_MS)).toBe(false);
    expect(tokenExpired(d, TOKEN_IDLE_MS + 1)).toBe(true);
    expect(tokenExpired({ ...d, last_seen_at: TOKEN_IDLE_MS }, TOKEN_IDLE_MS + 1)).toBe(false);
  });
});

describe("changing the profile key on removal", () => {
  const id = (n: number) => `dev_${String(n).padStart(32, "0")}`;
  const rotation = { fromEpoch: 0, epoch: 1, wraps: [{ deviceId: id(3) }] };
  const approved = [id(1), id(2), id(3)];

  it("must start from the current epoch and go up by one", () => {
    expect(checkRotation(rotation, 0, id(2), id(1), approved)).toBeNull();
    expect(checkRotation(rotation, 1, id(2), id(1), approved)).toMatch(/meanwhile/);
    expect(checkRotation({ ...rotation, epoch: 2 }, 0, id(2), id(1), approved)).toMatch(/next/);
  });

  it("only wraps for other approved computers, once each", () => {
    const w = (n: number) => ({ deviceId: id(n) });
    expect(checkRotation({ ...rotation, wraps: [w(2)] }, 0, id(2), id(1), approved)).toMatch(
      /wrong/,
    );
    expect(checkRotation({ ...rotation, wraps: [w(1)] }, 0, id(2), id(1), approved)).toMatch(
      /wrong/,
    );
    expect(checkRotation({ ...rotation, wraps: [w(9)] }, 0, id(2), id(1), approved)).toMatch(
      /approved/,
    );
    expect(checkRotation({ ...rotation, wraps: [w(3), w(3)] }, 0, id(2), id(1), approved)).toMatch(
      /two/,
    );
  });

  it("is optional in the request body", () => {
    expect(RevokeBody.safeParse({}).success).toBe(true);
    expect(RevokeBody.safeParse({ rotation: null }).success).toBe(true);
    expect(
      RevokeBody.safeParse({
        rotation: {
          fromEpoch: 0,
          epoch: 1,
          keyring: "A".repeat(100),
          verifier: "a".repeat(64),
          wraps: [{ deviceId: id(3), wrappedKey: "A".repeat(1593) }],
        },
      }).success,
    ).toBe(true);
  });
});

describe("ApproveBody", () => {
  it("needs the wrap tag an up-to-date app adds", () => {
    const wrapped = "A".repeat(1600);
    expect(ApproveBody.safeParse({ wrappedKey: `${wrapped}.${"B".repeat(44)}` }).success).toBe(
      true,
    );
    expect(ApproveBody.safeParse({ wrappedKey: wrapped }).success).toBe(false);
  });
});
