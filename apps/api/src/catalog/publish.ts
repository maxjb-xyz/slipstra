/**
 * The scheduled job that rebuilds the app catalog and the route that serves it.
 *
 * Every run reads all the indexes, looks up a batch of winget homepages, matches, checks
 * the result and, only if every step worked, replaces `catalog/apps-v1.json` in R2 with a
 * signed copy. Any failure leaves the last good catalog in place, and the agent keeps its
 * own last good copy and the catalog built into it, so a broken run never reaches anyone.
 */

import overridesJson from "../../../../catalog/match-overrides.json";
import { type Catalog, generate, type Report, sane } from "./generate";
import { dropWingetCopies, node, type Overrides } from "./match";
import { sign, signPq } from "./sign";
import { type Fetch, readAll, type Source } from "./sources";
import { type HomepageCache, refreshHomepages, withHomepages } from "./winget";

/**
 * The published catalog: one object holding the signatures (base64) on its first line and the
 * catalog's JSON after it, so the two can never be out of step, whether the cron or
 * `pnpm --filter @slipstra/api catalog publish` on a computer wrote it. The first line is the
 * Ed25519 signature, then a space and the ML-DSA-65 one when there is one.
 */
export const CATALOG_KEY = "catalog/apps-v1.signed";

/** The signature line, then the catalog's bytes. */
export function envelope(signature: string, body: Uint8Array, pqSignature?: string): Uint8Array {
  const head = new TextEncoder().encode(
    pqSignature ? `${signature} ${pqSignature}\n` : `${signature}\n`,
  );
  const out = new Uint8Array(head.length + body.length);
  out.set(head);
  out.set(body, head.length);
  return out;
}

/** The signature and the catalog's bytes from a published object, or null if malformed. */
export function openEnvelope(
  bytes: Uint8Array,
): { signature: string; pqSignature?: string; body: Uint8Array } | null {
  const nl = bytes.indexOf(10);
  if (nl <= 0) return null;
  const [signature, pqSignature, ...rest] = new TextDecoder()
    .decode(bytes.subarray(0, nl))
    .trim()
    .split(" ");
  const base64 = /^[A-Za-z0-9+/]+=*$/;
  if (!signature || !base64.test(signature) || rest.length) return null;
  if (pqSignature !== undefined && !base64.test(pqSignature)) return null;
  return { signature, ...(pqSignature ? { pqSignature } : {}), body: bytes.subarray(nl + 1) };
}

/** The catalog published last, for its app ids. */
async function readPublished(bucket: R2Bucket): Promise<Catalog | null> {
  const obj = await bucket.get(CATALOG_KEY);
  if (!obj) return null;
  const opened = openEnvelope(new Uint8Array(await obj.arrayBuffer()));
  if (!opened) return null;
  try {
    return JSON.parse(new TextDecoder().decode(opened.body)) as Catalog;
  } catch {
    return null;
  }
}
export const REPORT_KEY = "catalog/report.json";
export const HOMEPAGES_KEY = "catalog/winget-homepages.json";

/** Fewer apps than this means something upstream broke. */
export const MIN_APPS = 300;

export interface CatalogEnv {
  BLOBS: R2Bucket;
  /** Ed25519 private key as a JWK. Without it the catalog is built but not published. */
  CATALOG_SIGNING_KEY?: string;
  /** ML-DSA-65 seed in base64: when set, the catalog also carries a post-quantum signature. */
  CATALOG_SIGNING_KEY_MLDSA?: string;
  /** winget homepages looked up per run; each costs one to three requests. */
  CATALOG_WINGET_LOOKUPS?: string;
}

export const overrides: Overrides = {
  never_match: (overridesJson.never_match ?? []) as [string, string][],
  exclude: overridesJson.exclude ?? [],
  same_app: overridesJson.same_app ?? [],
};

async function readJson<T>(bucket: R2Bucket, key: string): Promise<T | null> {
  const obj = await bucket.get(key);
  if (!obj) return null;
  try {
    return (await obj.json()) as T;
  } catch {
    return null;
  }
}

export interface RunResult {
  published: boolean;
  problem?: string;
  report?: Report;
  homepages?: { fetched: number; failed: number };
}

/** Rebuild the catalog; never throws, so a failed run is logged and nothing else changes. */
export async function run(
  env: CatalogEnv,
  fetcher: Fetch,
  now = new Date(),
  opts: { minCounts?: Record<Source, number>; minApps?: number } = {},
): Promise<RunResult> {
  try {
    const packages = await readAll(fetcher, opts.minCounts);

    // winget homepages: only packages that could match something are worth a lookup.
    const others = [
      ...packages.brew_cask,
      ...packages.brew,
      ...packages.flatpak,
      ...packages.pacman,
      ...packages.aur,
    ].map(node);
    const wanted = candidates(dropWingetCopies(packages.winget).map(node), others);
    const cache = (await readJson<HomepageCache>(env.BLOBS, HOMEPAGES_KEY)) ?? {};
    const limit = Number(env.CATALOG_WINGET_LOOKUPS ?? "250") || 250;
    const refreshed = await refreshHomepages(fetcher, packages.winget, wanted, cache, limit);
    await env.BLOBS.put(HOMEPAGES_KEY, JSON.stringify(refreshed.cache));
    packages.winget = withHomepages(packages.winget, refreshed.cache);

    const previous = await readPublished(env.BLOBS);
    const { catalog, report } = generate(packages, overrides, previous, now);
    const homepages = { fetched: refreshed.fetched, failed: refreshed.failed };
    await env.BLOBS.put(
      REPORT_KEY,
      JSON.stringify({ ...report, homepages, at: now.toISOString() }),
    );

    const problem = sane(catalog, previous, opts.minApps ?? MIN_APPS);
    if (problem) return { published: false, problem, report, homepages };
    if (!env.CATALOG_SIGNING_KEY) {
      return { published: false, problem: "CATALOG_SIGNING_KEY isn't set", report, homepages };
    }
    const bytes = new TextEncoder().encode(JSON.stringify(catalog));
    const signature = await sign(env.CATALOG_SIGNING_KEY, bytes);
    const pqSignature = env.CATALOG_SIGNING_KEY_MLDSA
      ? signPq(env.CATALOG_SIGNING_KEY_MLDSA, bytes)
      : undefined;
    await env.BLOBS.put(CATALOG_KEY, envelope(signature, bytes, pqSignature), {
      customMetadata: { generated_at: catalog.generated_at },
    });
    return { published: true, report, homepages };
  } catch (e) {
    return { published: false, problem: e instanceof Error ? e.message : String(e) };
  }
}

/** winget ids that share a name with a package of another index. */
export function candidates(
  winget: ReturnType<typeof node>[],
  others: ReturnType<typeof node>[],
): Set<string> {
  const names = new Set<string>();
  for (const n of others) {
    for (const x of n.names) names.add(x);
    for (const x of n.looseNames) names.add(`~${x}`);
    for (const x of n.idNames) names.add(x);
  }
  const out = new Set<string>();
  for (const w of winget) {
    const hit =
      [...w.names].some((x) => names.has(x)) ||
      [...w.looseNames].some((x) => names.has(`~${x}`)) ||
      w.idNames.some((x) => names.has(x));
    if (hit) out.add(w.pkg.id);
  }
  return out;
}
