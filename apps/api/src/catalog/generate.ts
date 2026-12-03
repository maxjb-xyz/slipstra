/**
 * Build the app catalog from the package indexes: match packages into apps, keep the ids
 * apps had in the last catalog, and leave out what can't help anyone move between systems.
 *
 * An app is published when it can be installed on at least two of Windows, macOS and Linux
 * and has a winget package, a Homebrew cask or a Flatpak: a library that only Homebrew and
 * Arch carry isn't something people move between computers.
 */

import {
  type Cluster,
  cluster,
  dropWingetCopies,
  edges,
  HIGH,
  indexes,
  type Node,
  node,
  type Overrides,
  pkgKey,
  type Reason,
} from "./match";
import { type Pkg, SOURCES, type Source } from "./sources";

export const FORMAT = 1;

/** One app in the published catalog, in the shape `slipstra_catalog` reads. */
export interface GeneratedApp {
  id: string;
  name: string;
  aliases?: string[];
  packages: Partial<Record<Source, string>>;
  /** How sure the generator is of each package, 0 to 1; at 0.8 and above it installs alone. */
  confidence: Partial<Record<Source, number>>;
  /** Why each package was matched. */
  reasons: Partial<Record<Source, Reason>>;
  homepage?: string;
  /** macOS `.app` names, to recognise the app on a Mac. */
  bundles?: string[];
}

export interface Catalog {
  format: number;
  generated_at: string;
  apps: GeneratedApp[];
}

export interface Report {
  packages: Record<Source, number>;
  apps: number;
  /** Apps with a package for each OS. */
  per_os: { windows: number; macos: number; linux: number; all_three: number };
  /** Packages by confidence band. */
  confidence: { high: number; review: number };
  reasons: Record<string, number>;
}

/** Each app's sticky id from the last catalog, by `source:id` of each of its packages. */
export function previousIds(previous: Catalog | null): Map<string, string> {
  const out = new Map<string, string>();
  for (const app of previous?.apps ?? []) {
    for (const [source, id] of Object.entries(app.packages)) {
      if (id) out.set(`${source}:${id}`, app.id);
    }
  }
  return out;
}

const OS_OF: Record<Source, "windows" | "macos" | "linux"> = {
  winget: "windows",
  brew_cask: "macos",
  brew: "macos",
  flatpak: "linux",
  pacman: "linux",
  aur: "linux",
};

/** Name and homepage come from the most curated index that has the app. */
const PREFERENCE: Source[] = ["brew_cask", "flatpak", "winget", "brew", "pacman", "aur"];

export function slug(s: string): string {
  return s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
}

function bySource(c: Cluster): Map<Source, Node> {
  const m = new Map<Source, Node>();
  for (const n of c.members.values()) m.set(n.pkg.source, n);
  return m;
}

/** Whether an app made of these packages is worth publishing. */
export function publishable(sources: Set<Source>): boolean {
  const oses = new Set([...sources].map((s) => OS_OF[s]));
  const anchor = sources.has("winget") || sources.has("brew_cask") || sources.has("flatpak");
  return oses.size >= 2 && anchor;
}

/** Build the catalog from every index's packages. */
export function generate(
  packages: Record<Source, Pkg[]>,
  overrides: Overrides,
  previous: Catalog | null,
  now: Date,
): { catalog: Catalog; report: Report } {
  const excluded = new Set(overrides.exclude);
  const nodes = SOURCES.flatMap((s) =>
    s === "winget" ? dropWingetCopies(packages[s]) : packages[s],
  )
    .filter((p) => !excluded.has(pkgKey(p)))
    .map(node);
  const ix = indexes(nodes);
  const clusters = cluster(nodes, edges(nodes, ix, overrides), overrides);

  const prev = previousIds(previous);
  const taken = new Set<string>();
  const apps: GeneratedApp[] = [];
  const reasons: Record<string, number> = {};
  let high = 0;
  let review = 0;

  // Apps that keep an id from last time claim it first, the best-supported claim winning.
  const drafts = clusters
    .map((c) => ({ c, members: bySource(c) }))
    .filter((d) => publishable(new Set(d.members.keys())))
    .map((d) => {
      const votes = new Map<string, number>();
      for (const n of d.members.values()) {
        const id = prev.get(n.key);
        if (id) votes.set(id, (votes.get(id) ?? 0) + 1);
      }
      const sticky = [...votes.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1));
      return { ...d, sticky: sticky[0] };
    })
    .sort((a, b) => (b.sticky?.[1] ?? 0) - (a.sticky?.[1] ?? 0));

  for (const { c, members, sticky } of drafts) {
    const first = PREFERENCE.map((s) => members.get(s)).find((n): n is Node => !!n);
    if (!first) continue;
    const name = first.pkg.names[0] ?? first.pkg.id;
    let id = sticky && !taken.has(sticky[0]) ? sticky[0] : "";
    if (!id) {
      const base =
        slug(members.get("brew_cask")?.pkg.id ?? "") ||
        slug(members.get("brew")?.pkg.id ?? "") ||
        slug(name) ||
        slug(first.pkg.id);
      id = base;
      for (let i = 2; taken.has(id) || !id; i++) id = `${base}-${i}`;
    }
    taken.add(id);

    const app: GeneratedApp = { id, name, packages: {}, confidence: {}, reasons: {} };
    for (const [source, n] of members) {
      const conf = Math.round((c.confidence.get(n.key) ?? 0) * 100) / 100;
      app.packages[source] = n.pkg.id;
      app.confidence[source] = conf;
      const reason = c.reasons.get(n.key);
      if (reason) {
        app.reasons[source] = reason;
        reasons[reason] = (reasons[reason] ?? 0) + 1;
      }
      if (conf >= HIGH) high++;
      else review++;
    }
    // Homebrew can't have both; a cask is the app people see.
    if (app.packages.brew_cask && app.packages.brew) {
      delete app.packages.brew;
      delete app.confidence.brew;
      delete app.reasons.brew;
    }
    const aliases = [...new Set([...members.values()].flatMap((n) => n.pkg.names))]
      .filter((n) => n !== name && n.length >= 2)
      .slice(0, 6);
    if (aliases.length) app.aliases = aliases;
    const homepage = PREFERENCE.map((s) => members.get(s)?.pkg.homepage).find(Boolean);
    if (homepage) app.homepage = homepage;
    const bundles = members.get("brew_cask")?.pkg.bundles;
    if (bundles?.length) app.bundles = bundles;
    apps.push(app);
  }
  apps.sort((a, b) => (a.id < b.id ? -1 : 1));

  const has = (a: GeneratedApp, os: string) =>
    Object.keys(a.packages).some((s) => OS_OF[s as Source] === os);
  const report: Report = {
    packages: Object.fromEntries(SOURCES.map((s) => [s, packages[s].length])) as Record<
      Source,
      number
    >,
    apps: apps.length,
    per_os: {
      windows: apps.filter((a) => has(a, "windows")).length,
      macos: apps.filter((a) => has(a, "macos")).length,
      linux: apps.filter((a) => has(a, "linux")).length,
      all_three: apps.filter((a) => has(a, "windows") && has(a, "macos") && has(a, "linux")).length,
    },
    confidence: { high, review },
    reasons,
  };
  return {
    catalog: { format: FORMAT, generated_at: now.toISOString(), apps },
    report,
  };
}

/**
 * Whether a new catalog is safe to replace the last one: an index that came back half
 * empty, or a matching change that loses many apps at once, keeps the old catalog.
 */
export function sane(next: Catalog, previous: Catalog | null, minApps: number): string | null {
  if (next.apps.length < minApps) {
    return `only ${next.apps.length} apps, expected at least ${minApps}`;
  }
  if (previous && next.apps.length < previous.apps.length * 0.8) {
    return `${next.apps.length} apps is too far below the last catalog's ${previous.apps.length}`;
  }
  return null;
}
