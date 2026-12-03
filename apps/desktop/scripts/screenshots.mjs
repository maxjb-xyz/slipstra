// Screenshots of every screen with sample data, for reviewing UI changes.
//   pnpm dev   (in apps/desktop), then:
//   node scripts/screenshots.mjs [http://localhost:1420] [out-dir]
// The Tauri bridge is replaced by scripts/mock-tauri.js, so no agent is needed.
import { mkdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Playwright isn't a dependency: use any install, e.g. NODE_PATH=$(npm root -g).
const { chromium } = createRequire(import.meta.url)("playwright");
const here = dirname(fileURLToPath(import.meta.url));
const base = process.argv[2] ?? "http://localhost:1420";
const out = process.argv[3] ?? join(here, "..", "screenshots");
mkdirSync(out, { recursive: true });
const mock = readFileSync(join(here, "mock-tauri.js"), "utf8");

const nav = (label) => async (page) => {
  await page
    .locator(".sidebar")
    .getByRole("button", { name: new RegExp(`^${label}`) })
    .first()
    .click();
};
const click = (name) => async (page) => {
  await page.getByRole("button", { name }).first().click();
};

const SHOTS = [
  ["overview", "home", []],
  ["my-setup", "home", [nav("My Setup")]],
  ["my-setup-files", "home", [nav("My Setup"), click(/^Files/)]],
  ["devices", "home", [nav("Devices")]],
  [
    "timeline",
    "home",
    [
      nav("Timeline"),
      async (p) =>
        p
          .getByText(/Changed here|Look changed|Look and settings/)
          .first()
          .click(),
    ],
  ],
  ["clipboard", "home", [nav("Clipboard")]],
  ["updates", "home", [nav("Updates")]],
  ["settings", "home", [nav("Settings")]],
  ["move-start", "home", [nav("Move")]],
  ["move-approve", "pending", [nav("Move")]],
  ["move-review", "review", [nav("Move")]],
  ["move-review-details", "review", [nav("Move"), click(/Choose what comes over/), click(/^Apps/)]],
  ["move-transfer", "running", [nav("Move")]],
  ["move-finish", "done", [nav("Move")]],
  ["signed-out", "signed-out", []],
  [
    "sign-in-code",
    "signed-out",
    [
      async (p) => {
        await p.fill("input[type=email]", "max@example.com");
        await p.getByRole("button", { name: /Continue|Email me/ }).click();
      },
    ],
  ],
];

// macOS look by default: the page sees a Mac user agent, and the traffic lights the window
// draws (tauri.conf.json trafficLightPosition) are painted on, since a browser has none.
// OS=windows or OS=linux for those frames (MAC=0 is OS=linux).
const os = process.env.OS ?? (process.env.MAC === "0" ? "linux" : "mac");
const mac = os === "mac";
const UA = {
  mac: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
  windows:
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
  linux: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)",
}[os];
const LIGHTS = `(() => {
  const draw = () => {
    if (document.getElementById("fake-lights")) return;
    const d = document.createElement("div");
    d.id = "fake-lights";
    d.style.cssText = "position:fixed;left:18px;top:20px;display:flex;gap:8px;z-index:9999;pointer-events:none";
    for (const c of ["#ff5f57", "#febc2e", "#28c840"]) {
      const b = document.createElement("span");
      b.style.cssText = "width:12px;height:12px;border-radius:50%;background:" + c + ";box-shadow:inset 0 0 0 0.5px rgba(0,0,0,.25)";
      d.append(b);
    }
    document.body.append(d);
  };
  addEventListener("DOMContentLoaded", draw);
})();`;

const browser = await chromium.launch();
for (const [name, scene, steps] of SHOTS) {
  const page = await browser.newPage({
    viewport: { width: 1280, height: 800 },
    deviceScaleFactor: 2,
    userAgent: UA,
  });
  await page.addInitScript(mock);
  if (mac) await page.addInitScript(LIGHTS);
  await page.goto(`${base}/?scene=${scene}`);
  await page.waitForTimeout(600);
  let ok = true;
  for (const s of steps) {
    try {
      await s(page);
      await page.waitForTimeout(350);
    } catch {
      ok = false;
      break;
    }
  }
  if (!ok) {
    console.log(`skip ${name}: screen not reachable`);
    await page.close();
    continue;
  }
  await page.mouse.move(0, 799);
  await page.screenshot({ path: join(out, `${name}.png`) });
  console.log(`saved ${name}`);
  await page.close();
}
await browser.close();
