import { describe, expect, it } from "vitest";
import { blobKey } from "../src/blobs";

describe("blob keys", () => {
  const id = "a".repeat(64);

  it("put the kind first so lifecycle rules can expire it", () => {
    expect(blobKey("clip", "acct_1", id)).toBe(`clip/acct_1/${id}`);
  });

  it("refuse unknown kinds and ids that aren't 64 hex characters", () => {
    expect(blobKey("file", "acct_1", id)).toBe(`file/acct_1/${id}`);
    expect(blobKey("files", "acct_1", id)).toBeNull();
    expect(blobKey("clip", "acct_1", "A".repeat(64))).toBeNull();
    expect(blobKey("clip", "acct_1", "../x")).toBeNull();
    expect(blobKey("clip", "acct_1", "a".repeat(63))).toBeNull();
  });
});
