import { describe, expect, it } from "vitest";
import { isNewer, parseClientMessage } from "../src/protocol";

const change = { key: "k1", version: "1764615600000-0000-laptop", ciphertext: "AAAA" };

describe("sync protocol", () => {
  it("parses a push", () => {
    const msg = parseClientMessage(JSON.stringify({ type: "push", changes: [change] }));
    expect(msg).toEqual({ type: "push", changes: [change] });
  });

  it("parses a pull", () => {
    expect(parseClientMessage('{"type":"pull","since":12}')).toEqual({ type: "pull", since: 12 });
  });

  it("rejects bad input", () => {
    expect(parseClientMessage("not json")).toEqual({ error: "invalid JSON" });
    expect("error" in parseClientMessage('{"type":"push","changes":[]}')).toBe(true);
    expect(
      "error" in
        parseClientMessage(
          JSON.stringify({ type: "push", changes: [{ ...change, version: "x" }] }),
        ),
    ).toBe(true);
  });

  it("keeps only newer versions", () => {
    expect(isNewer("1764615600000-0001-a", undefined)).toBe(true);
    expect(isNewer("1764615600000-0001-a", "1764615600000-0000-b")).toBe(true);
    expect(isNewer("1764615600000-0000-a", "1764615600000-0000-a")).toBe(false);
    expect(isNewer("1764615599999-0009-a", "1764615600000-0000-b")).toBe(false);
  });
});
