import { describe, expect, it } from "vitest";
import { newSetupId, PublishBody, renderSetupPage, SETUP_ID } from "../src/setups";

const app = { id: "app:firefox", category: "app", label: "Firefox", value: {} };

describe("publishing a setup", () => {
  it("accepts the shareable kinds of item", () => {
    const body = PublishBody.parse({
      title: " My desk ",
      items: [
        app,
        {
          id: `extension:chrome:${"a".repeat(32)}`,
          category: "extension",
          label: "uBlock",
          value: { browser: "chrome", name: "uBlock" },
        },
        { id: "look:dark-mode", category: "look", label: "Dark mode", value: { dark: true } },
        { id: "setting:tap-to-click", category: "setting", label: "Tap", value: { on: true } },
        { id: "steam:413150", category: "app", label: "Game", value: { appId: 413150, name: "G" } },
        {
          id: "tool:npm:@biomejs/biome",
          category: "dev",
          label: "biome",
          value: { manager: "npm", name: "@biomejs/biome" },
        },
      ],
    });
    expect(body.title).toBe("My desk");
    expect(body.description).toBe("");
    expect(body.items).toHaveLength(6);
  });

  it("refuses files, keys, paths and extra fields", () => {
    const bad = [
      { id: "ssh_key:id_ed25519", category: "dev", label: "k", value: {} },
      { id: "file:.gitconfig", category: "file", label: "f", value: { path: "/home/me" } },
      { ...app, value: { path: "/home/me" } },
      { ...app, id: "app:../x" },
      {
        id: "tool:npm:-rf",
        category: "dev",
        label: "x",
        value: { manager: "npm", name: "-rf" },
      },
    ];
    for (const item of bad) {
      expect(PublishBody.safeParse({ title: "t", items: [item] }).success).toBe(false);
    }
    expect(PublishBody.safeParse({ title: "t", items: [] }).success).toBe(false);
    expect(PublishBody.safeParse({ title: "", items: [app] }).success).toBe(false);
  });
});

describe("setup pages", () => {
  it("have short ids that match the route check", () => {
    const seen = new Set<string>();
    for (let i = 0; i < 100; i++) {
      const id = newSetupId();
      expect(id).toMatch(SETUP_ID);
      seen.add(id);
    }
    expect(seen.size).toBe(100);
  });

  it("escape everything people wrote", () => {
    const html = renderSetupPage({
      id: "abcdefghijkm",
      title: "<script>alert(1)</script>",
      description: 'a "quote" & more',
      items: [{ ...app, label: "<img src=x>" } as never],
    });
    expect(html).not.toContain("<script>");
    expect(html).not.toContain("<img");
    expect(html).toContain("&lt;script&gt;");
    expect(html).toContain("&quot;quote&quot; &amp; more");
    expect(html).toContain("slipstra setup try abcdefghijkm");
  });
});
