import { describe, expect, it } from "vitest";
import { canRecordSnapshot, isNewer, parseClientMessage } from "../src/protocol";

const op = { key: "a".repeat(64), version: "1764615600000-0000-laptop", ciphertext: "AAAA" };

describe("sync protocol", () => {
  it("parses push, pull and snapshot", () => {
    expect(parseClientMessage(JSON.stringify({ type: "push", ops: [op] }))).toEqual({
      type: "push",
      ops: [op],
    });
    expect(parseClientMessage('{"type":"pull","since":12}')).toEqual({ type: "pull", since: 12 });
    const snap = { type: "snapshot", snapshot: { seq: 5, blob: "snapshots/abc.bin" } };
    expect(parseClientMessage(JSON.stringify(snap))).toEqual(snap);
  });

  it("rejects bad input", () => {
    expect(parseClientMessage("not json")).toEqual({ error: "invalid JSON" });
    expect("error" in parseClientMessage('{"type":"push","ops":[]}')).toBe(true);
    // Keys must be opaque HMACs, not readable item ids.
    expect(
      "error" in
        parseClientMessage(JSON.stringify({ type: "push", ops: [{ ...op, key: "app:vscode" }] })),
    ).toBe(true);
    expect(
      "error" in
        parseClientMessage(JSON.stringify({ type: "push", ops: [{ ...op, version: "x" }] })),
    ).toBe(true);
    expect(
      "error" in
        parseClientMessage(
          JSON.stringify({ type: "snapshot", snapshot: { seq: 1, blob: "../etc/passwd" } }),
        ),
    ).toBe(true);
  });

  it("keeps only newer versions", () => {
    expect(isNewer("1764615600000-0001-a", undefined)).toBe(true);
    expect(isNewer("1764615600000-0001-a", "1764615600000-0000-b")).toBe(true);
    expect(isNewer("1764615600000-0000-a", "1764615600000-0000-a")).toBe(false);
    expect(isNewer("1764615599999-0009-a", "1764615600000-0000-b")).toBe(false);
  });

  it("only moves snapshots forward and never past the head", () => {
    const s = (seq: number) => ({ seq, blob: "snapshots/x" });
    expect(canRecordSnapshot(s(5), undefined, 10)).toBe(true);
    expect(canRecordSnapshot(s(11), undefined, 10)).toBe(false);
    expect(canRecordSnapshot(s(5), s(5), 10)).toBe(false);
    expect(canRecordSnapshot(s(4), s(5), 10)).toBe(false);
    expect(canRecordSnapshot(s(8), s(5), 10)).toBe(true);
  });
});
