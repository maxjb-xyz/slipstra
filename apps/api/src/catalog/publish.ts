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
import { node, type Overrides } from "./match";
import { sign } from "./sign";
import { type Fetch, readAll, type Source } from "./sources";
import { type HomepageCache, refreshHomepages, withHomepages } from "./winget";

export const CATALOG_KEY = "catalog/apps-v1.json";
export const REPORT_KEY = "catalog/report.json";
export const HOMEPAGES_KEY = "catalog/winget-homepages.json";

/** Fewer apps than this means something upstream broke. */
export const MIN_APPS = 300;

export interface CatalogEnv {
  BLOBS: R2Bucket;
  /** Ed25519 private key as a JWK. Without it the catalog is built but not published. */
  CATALOG_SIGNING_KEY?: string;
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
    const wanted = candidates(packages.winget.map(node), others);
    const cache = (await readJson<HomepageCache>(env.BLOBS, HOMEPAGES_KEY)) ?? {};
    const limit = Number(env.CATALOG_WINGET_LOOKUPS ?? "250") || 250;
    const refreshed = await refreshHomepages(fetcher, packages.winget, wanted, cache, limit);
    await env.BLOBS.put(HOMEPAGES_KEY, JSON.stringify(refreshed.cache));
    packages.winget = withHomepages(packages.winget, refreshed.cache);

    const previous = await readJson<Catalog>(env.BLOBS, CATALOG_KEY);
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
    await env.BLOBS.put(CATALOG_KEY, bytes, {
      httpMetadata: { contentType: "application/json" },
      customMetadata: { signature, generated_at: catalog.generated_at },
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
