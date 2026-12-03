/**
 * The public package indexes the catalog is built from, and a parser for one record of
 * each. A parser returns null for records Slipstra shouldn't offer: deprecated or disabled
 * Homebrew packages, Flatpak runtimes and add-ons, AUR packages that build from a VCS head
 * or that few people use, and records whose package id isn't a plain name.
 */

import { bytes, type Chunks, jsonArrayObjects, tarFiles, text, xmlElements } from "./stream";

export type Source = "brew_cask" | "brew" | "winget" | "flatpak" | "pacman" | "aur";

export const SOURCES: Source[] = ["brew_cask", "brew", "winget", "flatpak", "pacman", "aur"];

/** One package from one index. */
export interface Pkg {
  source: Source;
  /** What the package manager installs it by: a cask token, a winget id, a Flatpak id. */
  id: string;
  /** Display names, most official first. */
  names: string[];
  homepage?: string;
  /** macOS `.app` bundle names the package installs, e.g. "Visual Studio Code.app". */
  bundles?: string[];
  /** AUR votes, used to skip packages few people use. */
  votes?: number;
  /** winget's latest version, which locates the package's manifest. */
  version?: string;
}

/** Package ids that are safe to hand to a package manager as one argument. */
const PLAIN_ID: Record<Source, RegExp> = {
  brew_cask: /^[a-z0-9][a-z0-9@._+-]{0,99}$/,
  brew: /^[a-z0-9][a-z0-9@._+-]{0,99}$/,
  winget: /^[A-Za-z0-9][A-Za-z0-9._+-]{0,127}$/,
  flatpak: /^[A-Za-z][A-Za-z0-9_-]*(\.[A-Za-z0-9_-]+){2,}$/,
  pacman: /^[a-z0-9@_+][a-z0-9@._+-]{0,99}$/,
  aur: /^[a-z0-9@_+][a-z0-9@._+-]{0,99}$/,
};

export function plainId(source: Source, id: string): boolean {
  return PLAIN_ID[source].test(id);
}

const str = (v: unknown): string | undefined =>
  typeof v === "string" && v.trim() ? v.trim() : undefined;

function pkg(p: Pkg): Pkg | null {
  if (!plainId(p.source, p.id)) return null;
  const names = [...new Set(p.names.map((n) => n.trim()).filter(Boolean))];
  if (names.length === 0) names.push(p.id);
  return { ...p, names };
}

/** One cask from `https://formulae.brew.sh/api/cask.json`. */
export function parseCask(o: Record<string, unknown>): Pkg | null {
  const token = str(o.token);
  if (!token || o.deprecated === true || o.disabled === true) return null;
  // Casks from other taps would need `brew tap` first.
  if (typeof o.tap === "string" && o.tap !== "homebrew/cask") return null;
  const names = Array.isArray(o.name) ? o.name.filter((n) => typeof n === "string") : [];
  const bundles: string[] = [];
  for (const a of Array.isArray(o.artifacts) ? o.artifacts : []) {
    const apps = (a as { app?: unknown })?.app;
    if (!Array.isArray(apps)) continue;
    for (const entry of apps) {
      // Either "Name.app", or "Name.app" followed by {"target": "Other Name.app"}: the
      // source is installed under the target's name, so the target replaces it.
      if (typeof entry === "string") bundles.push(entry.split("/").pop() ?? entry);
      else if (entry && typeof entry === "object" && "target" in entry) {
        const t = str((entry as { target: unknown }).target);
        if (t) bundles.splice(-1, 1, t.split("/").pop() ?? t);
      }
    }
  }
  return pkg({
    source: "brew_cask",
    id: token,
    names: names as string[],
    homepage: str(o.homepage),
    bundles: bundles.filter((b) => b.endsWith(".app")),
  });
}

/** One formula from `https://formulae.brew.sh/api/formula.json`. */
export function parseFormula(o: Record<string, unknown>): Pkg | null {
  const name = str(o.name);
  if (!name || o.deprecated === true || o.disabled === true) return null;
  if (typeof o.tap === "string" && o.tap !== "homebrew/core") return null;
  return pkg({ source: "brew", id: name, names: [name], homepage: str(o.homepage) });
}

/**
 * One package from the winget index at `svrooij/winget-pkgs-index` (`index.v2.json`), a
 * copy of winget's own source refreshed every few hours: `{Name, PackageId, Version, Tags}`.
 * It has no homepage; `wingetHomepages` adds those from the package manifests.
 */
export function parseWinget(o: Record<string, unknown>): Pkg | null {
  const id = str(o.PackageId);
  const name = str(o.Name);
  if (!id || !name) return null;
  return pkg({ source: "winget", id, names: [name], version: str(o.Version) });
}

const decodeXml = (s: string) =>
  s
    .replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, "$1")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(Number(n)))
    .replace(/&amp;/g, "&")
    .trim();

/** One `<component>` from Flathub's AppStream (`appstream.xml.gz`). */
export function parseFlathubComponent(xml: string): Pkg | null {
  const type = /^<component[^>]*\stype="([^"]+)"/.exec(xml)?.[1];
  if (type !== "desktop-application" && type !== "desktop") return null;
  const bundle = /<bundle type="flatpak"[^>]*>app\/([^/<]+)\//.exec(xml)?.[1];
  const rawId = /<id>([^<]+)<\/id>/.exec(xml)?.[1];
  const id = bundle ?? rawId?.replace(/\.desktop$/, "");
  // The untranslated name: the first <name> without xml:lang.
  const name = /<name>([^<]*)<\/name>/.exec(xml)?.[1];
  const homepage = /<url type="homepage">([^<]+)<\/url>/.exec(xml)?.[1];
  if (!id || !name) return null;
  return pkg({
    source: "flatpak",
    id: decodeXml(id),
    names: [decodeXml(name)],
    homepage: homepage ? decodeXml(homepage) : undefined,
  });
}

/** The `desc` file of one package in a pacman sync database (`extra.db`). */
export function parsePacmanDesc(desc: string): Pkg | null {
  const fields = new Map<string, string[]>();
  let key = "";
  for (const line of desc.split("\n")) {
    const m = /^%([A-Z0-9]+)%$/.exec(line.trim());
    if (m?.[1]) {
      key = m[1];
      fields.set(key, []);
    } else if (key && line.trim()) {
      fields.get(key)?.push(line.trim());
    }
  }
  const name = fields.get("NAME")?.[0];
  if (!name || /-debug$/.test(name)) return null;
  return pkg({ source: "pacman", id: name, names: [name], homepage: fields.get("URL")?.[0] });
}

/** The fewest votes an AUR package needs to be offered at all. */
export const AUR_MIN_VOTES = 10;

/** One package from `https://aur.archlinux.org/packages-meta-v1.json.gz`. */
export function parseAur(o: Record<string, unknown>): Pkg | null {
  const name = str(o.Name);
  const votes = typeof o.NumVotes === "number" ? o.NumVotes : 0;
  if (!name || votes < AUR_MIN_VOTES) return null;
  // Orphaned, flagged out of date, or built from a moving VCS head: not offered.
  if (o.Maintainer === null || (o.OutOfDate !== null && o.OutOfDate !== undefined)) return null;
  if (/-(git|svn|hg|bzr|nightly|debug)$/.test(name)) return null;
  return pkg({ source: "aur", id: name, names: [name], homepage: str(o.URL), votes });
}

/** Where each index lives. */
export const URLS = {
  cask: "https://formulae.brew.sh/api/cask.json",
  formula: "https://formulae.brew.sh/api/formula.json",
  winget: "https://raw.githubusercontent.com/svrooij/winget-pkgs-index/main/index.v2.json",
  flathub: "https://dl.flathub.org/repo/appstream/x86_64/appstream.xml.gz",
  pacman: ["core", "extra"].map(
    (repo) => `https://geo.mirror.pkgbuild.com/${repo}/os/x86_64/${repo}.db.tar.gz`,
  ),
  aur: "https://aur.archlinux.org/packages-meta-v1.json.gz",
} as const;

/** The fewest packages each index must yield; fewer means the download or format broke. */
export const MIN_COUNT: Record<Source, number> = {
  brew_cask: 4000,
  brew: 5000,
  winget: 8000,
  flatpak: 1500,
  pacman: 8000,
  aur: 3000,
};

export type Fetch = (url: string) => Promise<Response>;

async function body(fetcher: Fetch, url: string): Promise<ReadableStream<Uint8Array>> {
  const res = await fetcher(url).catch((e: unknown) => {
    throw new Error(`${url}: ${e instanceof Error ? e.message : String(e)}`);
  });
  if (!res.ok || !res.body) throw new Error(`${url}: HTTP ${res.status}`);
  return res.body;
}

async function collect<T>(it: AsyncIterable<T | null>): Promise<T[]> {
  const out: T[] = [];
  for await (const x of it) if (x) out.push(x);
  return out;
}

async function* mapAsync<A, B>(it: AsyncIterable<A>, f: (a: A) => B): AsyncIterable<B> {
  for await (const a of it) yield f(a);
}

const objects = async (fetcher: Fetch, url: string, gzip = false) =>
  jsonArrayObjects(text(await body(fetcher, url), gzip) as Chunks);

/** Read every index. Throws if any is unreachable or yields fewer packages than expected. */
export async function readAll(
  fetcher: Fetch,
  min: Record<Source, number> = MIN_COUNT,
): Promise<Record<Source, Pkg[]>> {
  const pacman = async () => {
    const out: Pkg[] = [];
    for (const url of URLS.pacman) {
      const files = tarFiles(bytes(await body(fetcher, url), true));
      for await (const f of files) {
        if (!f.name.endsWith("/desc")) continue;
        const p = parsePacmanDesc(new TextDecoder().decode(f.data));
        if (p) out.push(p);
      }
    }
    return out;
  };
  const [brew_cask, brew, winget, flatpak, pac, aur] = await Promise.all([
    objects(fetcher, URLS.cask).then((it) => collect(mapAsync(it, parseCask))),
    objects(fetcher, URLS.formula).then((it) => collect(mapAsync(it, parseFormula))),
    objects(fetcher, URLS.winget).then((it) => collect(mapAsync(it, parseWinget))),
    body(fetcher, URLS.flathub).then((b) =>
      collect(mapAsync(xmlElements(text(b, true), "component"), parseFlathubComponent)),
    ),
    pacman(),
    objects(fetcher, URLS.aur, true).then((it) => collect(mapAsync(it, parseAur))),
  ]);
  const all: Record<Source, Pkg[]> = { brew_cask, brew, winget, flatpak, pacman: pac, aur };
  for (const s of SOURCES) {
    if (all[s].length < min[s]) {
      throw new Error(`${s}: only ${all[s].length} packages, expected at least ${min[s]}`);
    }
  }
  return all;
}
