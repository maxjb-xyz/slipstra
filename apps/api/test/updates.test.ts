import { describe, expect, it } from "vitest";
import { releaseFileKey, withDownloadLinks } from "../src/updates";

describe("release files", () => {
  it("only serve plain file names from the releases folder", () => {
    expect(releaseFileKey("Slipstra_0.1.0_aarch64.app.tar.gz")).toBe(
      "releases/Slipstra_0.1.0_aarch64.app.tar.gz",
    );
    expect(releaseFileKey("../blobs/x")).toBeNull();
    expect(releaseFileKey("a/b")).toBeNull();
    expect(releaseFileKey(".hidden")).toBeNull();
    expect(releaseFileKey("latest.json")).toBe("releases/latest.json");
  });

  it("turn file names into links on this API and leave full URLs alone", () => {
    const m = withDownloadLinks(
      {
        version: "0.2.0",
        notes: "x",
        platforms: {
          "darwin-aarch64": { url: "Slipstra 0.2.0.app.tar.gz", signature: "s1" },
          "linux-x86_64": { url: "https://cdn.example.com/a.AppImage", signature: "s2" },
        },
      },
      "https://api.example.com",
    );
    expect(m.platforms["darwin-aarch64"]).toEqual({
      url: "https://api.example.com/v1/updates/files/Slipstra%200.2.0.app.tar.gz",
      signature: "s1",
    });
    expect(m.platforms["linux-x86_64"]?.url).toBe("https://cdn.example.com/a.AppImage");
    expect(m.version).toBe("0.2.0");
    expect(m.notes).toBe("x");
  });
});
