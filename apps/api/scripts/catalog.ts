/**
 * Build the app catalog on this computer, against the real package indexes.
 *
 *   pnpm --filter @slipstra/api catalog keygen     once: make the signing keys
 *   pnpm --filter @slipstra/api catalog publish    build, sign and upload it to R2
 *   pnpm --filter @slipstra/api catalog generate   build it into .catalog/ only, to look at
 *
 * `publish` is how the catalog gets out until the Worker's cron can run (it needs the
 * Workers Paid plan). It downloads every index fresh, keeps the app ids of the catalog
 * already in R2, signs with the keys from `keygen`, checks the signatures against
 * catalog/signing-key.pub and catalog/signing-key-mldsa65.pub, and uploads with wrangler, which needs `wrangler login` once.
 * Nothing is uploaded if any step fails, so the catalog already published stays.
 *
 * `generate` caches every download in `--dir` (delete the folder for fresh copies) and
 * writes `catalog.json`, `report.json` and `review.tsv`: every match below the
 * install-without-asking bar, for a person to check by eye.
 */

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { HIGH } from "../src/catalog/match";
import { CATALOG_KEY, type CatalogEnv, openEnvelope, run } from "../src/catalog/publish";
import { keygen, keygenPq, verify, verifyPq } from "../src/catalog/sign";

const API_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const PUBLIC_KEY_FILE = resolve(API_DIR, "../../catalog/signing-key.pub");
const PQ_PUBLIC_KEY_FILE = resolve(API_DIR, "../../catalog/signing-key-mldsa65.pub");

const args = process.argv.slice(2);
const flag = (name: string, fallback: string) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? (args[i + 1] ?? fallback) : fallback;
};
const has = (name: string) => args.includes(`--${name}`);

/** Where `keygen` keeps the private key: outside the repository, readable only by you. */
const keyFile = () => flag("key", join(homedir(), ".slipstra", "catalog-signing-key.jwk"));
const pqKeyFile = () =>
  flag("pq-key", join(homedir(), ".slipstra", "catalog-signing-key-mldsa65.seed"));

function fail(message: string): never {
  console.error(`\n${message}`);
  process.exit(1);
}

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
        arrayBuffer: async () => data.buffer.slice(data.byteOffset, data.byteOffset + data.length),
      };
    },
    async put(key: string, value: string | Uint8Array, opts?: { customMetadata?: object }) {
      writeFileSync(file(key), value);
      writeFileSync(`${file(key)}.meta`, JSON.stringify(opts?.customMetadata ?? {}));
      return null;
    },
  } as unknown as R2Bucket;
}

/**
 * fetch, with answers kept in `dir`. With `onlyManifests`, only winget manifests are kept:
 * they live at paths that name a version, so they never change, while the indexes do.
 */
function cachedFetch(dir: string, onlyManifests = false) {
  mkdirSync(dir, { recursive: true });
  return async (url: string): Promise<Response> => {
    const name = createHash("sha256").update(url).digest("hex").slice(0, 24);
    const path = join(dir, name);
    const keep = !onlyManifests || url.includes("/microsoft/winget-pkgs/");
    if (keep && existsSync(path)) {
      const { status } = JSON.parse(readFileSync(`${path}.status`, "utf8"));
      return new Response(status === 200 ? readFileSync(path) : null, { status });
    }
    const res = await fetch(url, { headers: { "User-Agent": "slipstra-catalog-generator" } });
    const body = res.ok ? Buffer.from(await res.arrayBuffer()) : Buffer.alloc(0);
    // Server errors aren't kept, so the next run tries again.
    if (keep && (res.ok || res.status === 404)) {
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
    // A throwaway key: this run only signs into the local folder.
    CATALOG_SIGNING_KEY: (await keygen()).privateJwk,
  };
  const started = Date.now();
  const result = await run(env, cachedFetch(join(dir, "http")));
  console.log(JSON.stringify({ ...result, seconds: (Date.now() - started) / 1000 }, null, 2));
  const stored = await env.BLOBS.get(CATALOG_KEY);
  const opened = stored && openEnvelope(new Uint8Array(await stored.arrayBuffer()));
  if (!opened) return;
  const catalog = JSON.parse(new TextDecoder().decode(opened.body)) as {
    apps: {
      id: string;
      name: string;
      packages: Record<string, string>;
      confidence: Record<string, number>;
      reasons: Record<string, string>;
    }[];
  };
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

/** wrangler, from this package, against the real (remote) bucket. */
function wrangler(...wargs: string[]) {
  return spawnSync("pnpm", ["exec", "wrangler", ...wargs], {
    cwd: API_DIR,
    stdio: ["ignore", "inherit", "inherit"],
    shell: process.platform === "win32",
  });
}

async function publishCommand() {
  const dir = flag("dir", ".catalog");
  const bucket = flag("bucket", "slipstra-blobs");
  const privateJwk =
    process.env.CATALOG_SIGNING_KEY ??
    (existsSync(keyFile()) ? readFileSync(keyFile(), "utf8").trim() : null);
  if (!privateJwk)
    fail(`No signing key at ${keyFile()}. Run: pnpm --filter @slipstra/api catalog keygen`);
  const publicKey = readFileSync(PUBLIC_KEY_FILE, "utf8").trim();
  if (publicKey === "none") fail(`${PUBLIC_KEY_FILE} has no key yet. Run keygen first.`);
  // Once the ML-DSA public key is committed, agents built with it need that signature too.
  const pqPublicKey = readFileSync(PQ_PUBLIC_KEY_FILE, "utf8").trim();
  const pqSeed =
    process.env.CATALOG_SIGNING_KEY_MLDSA ??
    (existsSync(pqKeyFile()) ? readFileSync(pqKeyFile(), "utf8").trim() : undefined);
  if (pqPublicKey !== "none" && !pqSeed)
    fail(
      `No ML-DSA signing key at ${pqKeyFile()}. Run: pnpm --filter @slipstra/api catalog keygen`,
    );

  // The catalog already published, so every app keeps its id.
  const r2 = join(dir, "r2");
  const bucketStore = folderBucket(r2);
  const current = join(r2, CATALOG_KEY.replace(/\//g, "__"));
  console.log("Reading the published catalog from R2, to keep app ids…");
  const got = wrangler(
    "r2",
    "object",
    "get",
    `${bucket}/${CATALOG_KEY}`,
    "--file",
    current,
    "--remote",
  );
  if (got.status !== 0) {
    if (!has("first")) {
      fail(
        "Couldn't read the published catalog. If nothing is published yet, run again with --first.",
      );
    }
    console.log("Nothing published yet: starting fresh.");
  }

  console.log("Building from the package indexes (a couple of minutes)…");
  const env: CatalogEnv = {
    BLOBS: bucketStore,
    CATALOG_SIGNING_KEY: privateJwk,
    CATALOG_SIGNING_KEY_MLDSA: pqSeed,
    CATALOG_WINGET_LOOKUPS: flag("lookups", "5000"),
  };
  const result = await run(env, cachedFetch(join(dir, "http"), true));
  console.log(JSON.stringify(result.report ?? {}, null, 2));
  if (!result.published) fail(`Not published: ${result.problem}`);

  const signed = readFileSync(current);
  const opened = openEnvelope(new Uint8Array(signed));
  if (!opened || !(await verify(publicKey, opened.body, opened.signature))) {
    fail(
      "The signature doesn't match catalog/signing-key.pub: agents would refuse it. Not uploaded.",
    );
  }
  if (
    pqPublicKey !== "none" &&
    !(opened.pqSignature && verifyPq(pqPublicKey, opened.body, opened.pqSignature))
  ) {
    fail(
      "The ML-DSA signature doesn't match catalog/signing-key-mldsa65.pub: agents would refuse it. Not uploaded.",
    );
  }
  console.log("Uploading…");
  const put = wrangler(
    "r2",
    "object",
    "put",
    `${bucket}/${CATALOG_KEY}`,
    "--file",
    current,
    "--content-type",
    "application/octet-stream",
    "--remote",
  );
  if (put.status !== 0) fail("Upload failed. The catalog already published is unchanged.");
  console.log(`\nPublished ${result.report?.apps} apps. Agents pick it up within six hours.`);
}

/** Write a private key readable only by this user. */
function writePrivate(file: string, text: string) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, text, { mode: 0o600 });
  chmodSync(file, 0o600);
}

/** Makes whichever of the two keys doesn't exist yet (both with --force). */
async function keygenCommand() {
  const force = has("force");
  const file = keyFile();
  const pqFile = pqKeyFile();
  const made: string[] = [];
  if (!existsSync(file) || force) {
    const { privateJwk, publicKey } = await keygen();
    writePrivate(file, privateJwk);
    writeFileSync(PUBLIC_KEY_FILE, `${publicKey}\n`);
    console.log(`Ed25519 private key: ${file} (keep it; don't commit it)`);
    made.push("catalog/signing-key.pub");
  }
  if (!existsSync(pqFile) || force) {
    const { seed, publicKey } = keygenPq();
    writePrivate(pqFile, seed);
    writeFileSync(PQ_PUBLIC_KEY_FILE, `${publicKey}\n`);
    console.log(`ML-DSA-65 private key: ${pqFile} (keep it; don't commit it)`);
    made.push("catalog/signing-key-mldsa65.pub");
  }
  if (!made.length) {
    fail(
      `${file} and ${pqFile} already exist. A new key means a new release before agents trust it; use --force if you mean it.`,
    );
  }
  console.log(`Public keys written to ${made.join(" and ")}: commit them.`);
  console.log("Agents trust the catalog from the first release built with those public keys.");
  console.log("For the Worker's cron later:");
  console.log(
    `  pnpm --filter @slipstra/api exec wrangler secret put CATALOG_SIGNING_KEY < ${file}`,
  );
  console.log(
    `  pnpm --filter @slipstra/api exec wrangler secret put CATALOG_SIGNING_KEY_MLDSA < ${pqFile}`,
  );
}

const command = args[0];
if (command === "generate") await generateCommand();
else if (command === "publish") await publishCommand();
else if (command === "keygen") await keygenCommand();
else {
  console.error(
    "usage: catalog keygen | catalog publish [--first] [--bucket slipstra-blobs] | catalog generate [--dir .catalog]",
  );
  process.exit(1);
}
