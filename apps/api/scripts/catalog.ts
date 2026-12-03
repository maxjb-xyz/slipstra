/**
 * Run the app catalog generator on this computer, against the real package indexes.
 *
 *   pnpm --filter @slipstra/api catalog generate [--dir .catalog] [--lookups 5000]
 *   pnpm --filter @slipstra/api catalog keygen
 *
 * `generate` downloads every index into `--dir` once (delete the folder to fetch fresh
 * copies), keeps a stand-in for the R2 bucket there, and writes `catalog.json`,
 * `report.json` and `review.tsv`: every match below the install-without-asking bar, for a
 * person to check by eye. Running it again keeps app ids, as the Worker does.
 */

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { HIGH } from "../src/catalog/match";
import { type CatalogEnv, run } from "../src/catalog/publish";
import { keygen } from "../src/catalog/sign";

const args = process.argv.slice(2);
const flag = (name: string, fallback: string) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? (args[i + 1] ?? fallback) : fallback;
};

/** Enough of R2 for the generator, kept in a folder. */
function folderBucket(dir: string): R2Bucket {
  mkdirSync(dir, { recursive: true });
  const file = (key: string) => join(dir, key.replace(/\//g, "__"));
  return {
    async get(key: string) {
      if (!existsSync(file(key))) return null;
      const data = readFileSync(file(key));
      const meta = existsSync(`${file(key)}.meta`)
        ? JSON.parse(readFileSync(`${file(key)}.meta`, "utf8"))
        : {};
      return {
        customMetadata: meta,
        json: async () => JSON.parse(data.toString("utf8")),
        text: async () => data.toString("utf8"),
      };
    },
    async put(key: string, value: string | Uint8Array, opts?: { customMetadata?: object }) {
      writeFileSync(file(key), value);
      writeFileSync(`${file(key)}.meta`, JSON.stringify(opts?.customMetadata ?? {}));
      return null;
    },
  } as unknown as R2Bucket;
}

/** fetch, with every answer kept in `dir` so a second run reads nothing from the network. */
function cachedFetch(dir: string) {
  mkdirSync(dir, { recursive: true });
  return async (url: string): Promise<Response> => {
    const name = createHash("sha256").update(url).digest("hex").slice(0, 24);
    const path = join(dir, name);
    if (existsSync(path)) {
      const { status } = JSON.parse(readFileSync(`${path}.status`, "utf8"));
      return new Response(status === 200 ? readFileSync(path) : null, { status });
    }
    const res = await fetch(url, { headers: { "User-Agent": "slipstra-catalog-generator" } });
    const body = res.ok ? Buffer.from(await res.arrayBuffer()) : Buffer.alloc(0);
    // Server errors aren't kept, so the next run tries again.
    if (res.ok || res.status === 404) {
      writeFileSync(path, body);
      writeFileSync(`${path}.status`, JSON.stringify({ status: res.status, url }));
    }
    return new Response(res.ok ? body : null, { status: res.status });
  };
}

async function generateCommand() {
  const dir = flag("dir", ".catalog");
  const env: CatalogEnv = {
    BLOBS: folderBucket(join(dir, "r2")),
    CATALOG_WINGET_LOOKUPS: flag("lookups", "5000"),
    // A throwaway key: this run only needs a signature to publish into the local folder.
    CATALOG_SIGNING_KEY: (await keygen()).privateJwk,
  };
  const started = Date.now();
  const result = await run(env, cachedFetch(join(dir, "http")));
  console.log(JSON.stringify({ ...result, seconds: (Date.now() - started) / 1000 }, null, 2));
  const stored = await env.BLOBS.get("catalog/apps-v1.json");
  if (!stored) return;
  const catalog = await stored.json<{
    apps: {
      id: string;
      name: string;
      packages: Record<string, string>;
      confidence: Record<string, number>;
      reasons: Record<string, string>;
    }[];
  }>();
  writeFileSync(join(dir, "catalog.json"), JSON.stringify(catalog, null, 2));
  writeFileSync(join(dir, "report.json"), JSON.stringify(result.report, null, 2));
  const rows = ["app\tname\tsource\tpackage\tconfidence\treason\tother packages"];
  for (const app of catalog.apps) {
    for (const [source, conf] of Object.entries(app.confidence)) {
      if (conf >= HIGH) continue;
      const others = Object.entries(app.packages)
        .filter(([s]) => s !== source)
        .map(([s, p]) => `${s}:${p}`)
        .join(" ");
      rows.push(
        [app.id, app.name, source, app.packages[source], conf, app.reasons[source], others].join(
          "\t",
        ),
      );
    }
  }
  writeFileSync(join(dir, "review.tsv"), `${rows.join("\n")}\n`);
  console.log(`wrote ${dir}/catalog.json, report.json and review.tsv`);
}

async function keygenCommand() {
  const { privateJwk, publicKey } = await keygen();
  console.log("Public key, for catalog/signing-key.pub:\n");
  console.log(publicKey);
  console.log("\nPrivate key, for the Worker (keep it secret, don't commit it):\n");
  console.log(privateJwk);
  console.log(
    "\nSet it with: pnpm --filter @slipstra/api exec wrangler secret put CATALOG_SIGNING_KEY",
  );
}

const command = args[0];
if (command === "generate") await generateCommand();
else if (command === "keygen") await keygenCommand();
else {
  console.error("usage: catalog generate [--dir .catalog] [--lookups N] | catalog keygen");
  process.exit(1);
}
