/**
 * Slipstra's own updates. The release workflow puts signed builds in R2 under `releases/` and
 * writes `releases/latest.json` last, in the Tauri updater's manifest format, with bare file
 * names as URLs. The API serves that manifest with the names turned into download links on
 * this API, so updates work whatever the repository's visibility and before anyone signs in.
 * Signatures, not this server, are what the app trusts: it only installs a build signed
 * with the updater key.
 */

export const MANIFEST_KEY = "releases/latest.json";

/** The R2 key for a release file, or null for a name that isn't a plain file name. */
export function releaseFileKey(name: string): string | null {
  if (!/^[A-Za-z0-9][A-Za-z0-9._+-]{0,199}$/.test(name)) return null;
  return `releases/${name}`;
}

interface Platform {
  url: string;
  signature: string;
}

interface Manifest {
  version: string;
  platforms: Record<string, Platform>;
  [key: string]: unknown;
}

/** The manifest with each file name turned into a link under `origin`. */
export function withDownloadLinks(manifest: Manifest, origin: string): Manifest {
  const platforms: Record<string, Platform> = {};
  for (const [target, p] of Object.entries(manifest.platforms ?? {})) {
    const url = /^https?:\/\//.test(p.url)
      ? p.url
      : `${origin}/v1/updates/files/${encodeURIComponent(p.url)}`;
    platforms[target] = { ...p, url };
  }
  return { ...manifest, platforms };
}
