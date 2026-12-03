/**
 * Homepages of winget packages. winget's index has no homepage, so they come from each
 * package's manifest in `microsoft/winget-pkgs`, one request per package. Only packages
 * that could match something are looked up, a limited number per run, and the answers are
 * kept between runs: a homepage is only fetched again when the package's version changes.
 */

import type { Fetch, Pkg } from "./sources";

export interface HomepageCache {
  /** By package id: the version it was read from, and the homepage (null when it had none). */
  [id: string]: { v: string; url: string | null };
}

const RAW = "https://raw.githubusercontent.com/microsoft/winget-pkgs/master/manifests";

/** The folder of one version of a package: `manifests/m/Mozilla/Firefox/133.0`. */
export function manifestDir(id: string, version: string): string {
  const parts = id.split(".").map(encodeURIComponent).join("/");
  return `${RAW}/${id[0]?.toLowerCase()}/${parts}/${encodeURIComponent(version)}`;
}

/** `PackageUrl`, else `PublisherUrl`, from a locale manifest. */
export function homepageFromManifest(yaml: string): string | null {
  const field = (name: string) => {
    const m = new RegExp(`^${name}:\\s*['"]?([^'"\\s#]+)`, "m").exec(yaml);
    return m?.[1] ?? null;
  };
  return field("PackageUrl") ?? field("PublisherUrl");
}

async function getText(fetcher: Fetch, url: string): Promise<string | null> {
  const res = await fetcher(url);
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
  return res.text();
}

/** The homepage of one version of a package, or null when its manifests don't say. */
export async function fetchHomepage(
  fetcher: Fetch,
  id: string,
  version: string,
): Promise<string | null> {
  const dir = manifestDir(id, version);
  const enUs = await getText(fetcher, `${dir}/${encodeURIComponent(id)}.locale.en-US.yaml`);
  if (enUs) return homepageFromManifest(enUs);
  // Packages whose default locale isn't en-US name it in the version manifest.
  const versionManifest = await getText(fetcher, `${dir}/${encodeURIComponent(id)}.yaml`);
  const locale =
    versionManifest && /^DefaultLocale:\s*['"]?([A-Za-z-]+)/m.exec(versionManifest)?.[1];
  if (!locale) return null;
  const text = await getText(fetcher, `${dir}/${encodeURIComponent(id)}.locale.${locale}.yaml`);
  return text ? homepageFromManifest(text) : null;
}

/**
 * Look up the homepages of `wanted` packages that the cache doesn't have for their current
 * version, at most `limit` of them. A failed lookup leaves the old answer in place.
 */
export async function refreshHomepages(
  fetcher: Fetch,
  packages: Pkg[],
  wanted: Set<string>,
  cache: HomepageCache,
  limit: number,
): Promise<{ cache: HomepageCache; fetched: number; failed: number }> {
  const next: HomepageCache = { ...cache };
  const todo = packages
    .filter((p) => wanted.has(p.id))
    .filter((p) => p.version && next[p.id]?.v !== p.version)
    .slice(0, limit);
  let fetched = 0;
  let failed = 0;
  const queue = [...todo];
  // A few at a time: GitHub's raw host is generous, but not unlimited.
  const workers = Array.from({ length: 6 }, async () => {
    for (let p = queue.shift(); p; p = queue.shift()) {
      const version = p.version;
      if (!version) continue;
      try {
        next[p.id] = { v: version, url: await fetchHomepage(fetcher, p.id, version) };
        fetched++;
      } catch {
        failed++;
      }
    }
  });
  await Promise.all(workers);
  // Forget packages that left the index.
  const present = new Set(packages.map((p) => p.id));
  for (const id of Object.keys(next)) if (!present.has(id)) delete next[id];
  return { cache: next, fetched, failed };
}

/** The winget packages with their cached homepages filled in. */
export function withHomepages(packages: Pkg[], cache: HomepageCache): Pkg[] {
  return packages.map((p) => {
    const url = cache[p.id]?.url;
    return url ? { ...p, homepage: url } : p;
  });
}
