import { describe, expect, it } from "vitest";
import {
  bearer,
  checkCode,
  hashCode,
  MAX_CODE_ATTEMPTS,
  newCode,
  newToken,
  StartBody,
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
