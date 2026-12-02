// Public setup pages and Discover.
//
// A published setup is an unencrypted copy of the parts of someone's setup they chose to
// share. Only things that say nothing personal are accepted: catalog app ids, Chrome
// extension ids, light or dark mode, named OS settings, Steam games and command-line tool
// names. Files, paths, app settings, SSH keys and anything else are refused here, whatever
// the app sends.

import { z } from "zod";

const Label = z.string().trim().min(1).max(100);

const AppItem = z.object({
  id: z.string().regex(/^app:[a-z0-9-]{1,64}$/),
  category: z.literal("app"),
  label: Label,
  value: z.object({}).strict(),
});
const ExtensionItem = z.object({
  id: z.string().regex(/^extension:chrome:[a-p]{32}$/),
  category: z.literal("extension"),
  label: Label,
  value: z.object({ browser: z.literal("chrome"), name: Label }).strict(),
});
const LookItem = z.object({
  id: z.literal("look:dark-mode"),
  category: z.literal("look"),
  label: Label,
  value: z.object({ dark: z.boolean() }).strict(),
});
const SettingItem = z.object({
  id: z.string().regex(/^setting:[a-z0-9-]{1,64}$/),
  category: z.literal("setting"),
  label: Label,
  value: z.object({ on: z.boolean() }).strict(),
});
const SteamItem = z.object({
  id: z.string().regex(/^steam:\d{1,10}$/),
  category: z.literal("app"),
  label: Label,
  value: z.object({ appId: z.number().int().nonnegative(), name: Label }).strict(),
});
const ToolItem = z.object({
  id: z.string().regex(/^tool:(cargo|npm):[@a-zA-Z0-9._/-]{1,214}$/),
  category: z.literal("dev"),
  label: Label,
  value: z
    .object({
      manager: z.enum(["cargo", "npm"]),
      name: z.string().regex(/^(@[a-z0-9._-]+\/)?[a-zA-Z0-9][a-zA-Z0-9._-]*$/),
    })
    .strict(),
});

export const PublicItem = z.union([
  AppItem,
  ExtensionItem,
  LookItem,
  SettingItem,
  SteamItem,
  ToolItem,
]);
export type PublicItem = z.infer<typeof PublicItem>;

export const PublishBody = z.object({
  title: z.string().trim().min(1).max(80),
  description: z.string().trim().max(500).default(""),
  items: z.array(PublicItem).min(1).max(300),
});

/** The most setups one account can publish. */
export const MAX_SETUPS_PER_ACCOUNT = 20;

/** A short, unguessable id for a setup's link. */
export function newSetupId(): string {
  const alphabet = "abcdefghijkmnpqrstuvwxyz23456789";
  const bytes = crypto.getRandomValues(new Uint8Array(12));
  return Array.from(bytes, (b) => alphabet[b % alphabet.length]).join("");
}

export const SETUP_ID = /^[a-z2-9]{12}$/;

const escapeHtml = (s: string) =>
  s.replace(
    /[&<>"']/g,
    (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch] ?? ch,
  );

const GROUPS: [string, (i: PublicItem) => boolean][] = [
  ["Apps", (i) => i.id.startsWith("app:")],
  ["Developer tools", (i) => i.id.startsWith("tool:")],
  ["Browser extensions", (i) => i.id.startsWith("extension:")],
  ["Games", (i) => i.id.startsWith("steam:")],
  ["Look and settings", (i) => i.id.startsWith("look:") || i.id.startsWith("setting:")],
];

function detail(i: PublicItem): string {
  if ("dark" in i.value) return i.value.dark ? "Dark" : "Light";
  if ("on" in i.value) return i.value.on ? "On" : "Off";
  if ("manager" in i.value) return i.value.manager;
  return "";
}

/** The public page for a setup. Everything shown is escaped. */
export function renderSetupPage(setup: {
  id: string;
  title: string;
  description: string;
  items: PublicItem[];
}): string {
  const sections = GROUPS.map(([name, test]) => {
    const rows = setup.items.filter(test);
    if (!rows.length) return "";
    const lis = rows
      .map((i) => {
        const d = detail(i);
        return `<li>${escapeHtml(i.label)}${d ? ` <span class="muted">${escapeHtml(d)}</span>` : ""}</li>`;
      })
      .join("");
    return `<h2>${escapeHtml(name)}</h2><ul>${lis}</ul>`;
  }).join("");
  const title = escapeHtml(setup.title);
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title} · Slipstra setup</title>
<style>
body{font:16px/1.5 system-ui,sans-serif;max-width:720px;margin:40px auto;padding:0 20px;color:#1c1c1e}
h1{margin-bottom:4px}h2{font-size:15px;text-transform:uppercase;letter-spacing:.04em;color:#6e6e73;margin-top:28px}
ul{padding-left:18px}.muted{color:#6e6e73}.try{background:#f2f2f7;border-radius:10px;padding:14px 16px;margin-top:24px}
code{background:#fff;padding:2px 6px;border-radius:6px}
@media (prefers-color-scheme:dark){body{background:#000;color:#f5f5f7}.try{background:#1c1c1e}code{background:#2c2c2e}}
</style>
</head>
<body>
<h1>${title}</h1>
${setup.description ? `<p>${escapeHtml(setup.description)}</p>` : ""}
<p class="muted">${setup.items.length} items, shared with Slipstra.</p>
${sections}
<div class="try"><strong>Try it on your computer.</strong> In Slipstra, open Discover and paste this page's link, or run <code>slipstra setup try ${escapeHtml(setup.id)}</code>. You'll see exactly what would change before anything does, and each change can be undone.</div>
</body>
</html>`;
}
