/**
 * Matching packages across indexes into apps.
 *
 * Two packages are the same app when the evidence says so, scored from 0 to 1:
 *
 * - The homepage is the strongest signal. Homepages are compared as keys: the host
 *   (`code.visualstudio.com`), the host plus first path segment (`google.com/chrome`), and
 *   for code-hosting sites the repository (`github.com/burntsushi/ripgrep`). A key that
 *   several packages of one index share (`apps.kde.org`, `github.com`, `microsoft.com`) says
 *   little on its own, so it only counts together with the name.
 * - Names are compared normalized ("Python 3.12 (64-bit)" is "python"), and loosely, without
 *   words like "desktop" or "for mac" ("Telegram Desktop" is "telegram").
 * - Package ids that spell the name (`visual-studio-code`, `com.visualstudio.code`) help.
 * - A name that several packages of one index share is ambiguous and never enough alone.
 *
 * Packages join greedily, strongest pair first, and an app holds at most one package per
 * index. Each package's confidence is its strongest link to the rest of its app.
 */

import type { Pkg, Source } from "./sources";

/** At or above this, a match installs without asking. */
export const HIGH = 0.8;
/** Below this, a match isn't published at all. */
export const PUBLISH = 0.5;

/** The same rules as `slipstra_catalog::normalize` in Rust, so names match the same way. */
export function normalize(name: string): string {
  let depth = 0;
  let cleaned = "";
  for (const c of name) {
    if (c === "(" || c === "[") depth++;
    else if (c === ")" || c === "]") depth = Math.max(0, depth - 1);
    else if (depth === 0) cleaned += c;
  }
  let out = "";
  for (const word of cleaned.split(/\s+/).filter(Boolean)) {
    const versionish = /[0-9]/.test(word) && /^[0-9.\-xv]+$/.test(word);
    if (versionish || /^x(64|86)$/i.test(word)) continue;
    out += word.toLowerCase().replace(/[^a-z0-9]/g, "");
  }
  return out;
}

const LOOSE_WORDS = new Set([
  "desktop",
  "app",
  "application",
  "client",
  "for",
  "mac",
  "macos",
  "osx",
  "windows",
  "linux",
  "the",
]);

/** The name without words that differ between platforms: "Telegram Desktop" → "telegram". */
export function loose(name: string): string {
  const words = name
    .replace(/[()[\]]/g, " ")
    .split(/[\s\-_:]+/)
    .filter((w) => w && !LOOSE_WORDS.has(w.toLowerCase()));
  return normalize(words.join(" "));
}

/**
 * The parts of a package id that spell the app's name: `ripgrep` in `BurntSushi.ripgrep.MSVC`,
 * `krita` in `org.kde.krita`.
 */
export function idNames(p: Pkg): string[] {
  const parts = p.id.split(".");
  const skip = p.source === "winget" ? 1 : p.source === "flatpak" ? 2 : 0;
  if (skip === 0) return [idName(p)].filter((x) => x.length >= 3);
  return [...new Set(parts.slice(skip).map(normalize))].filter((x) => x.length >= 3);
}

/** The part of a package id that spells the app's name. */
export function idName(p: Pkg): string {
  switch (p.source) {
    case "winget":
    case "flatpak":
      return normalize(p.id.split(".").pop() ?? p.id);
    case "aur":
      return normalize(p.id.replace(/-(bin|appimage)$/, ""));
    default:
      // `python@3.12` is python; `firefox@developer-edition` is its own app.
      return normalize(p.id.replace(/@[0-9.]+$/, ""));
  }
}

const CODE_HOSTS = new Set([
  "github.com",
  "gitlab.com",
  "codeberg.org",
  "bitbucket.org",
  "git.sr.ht",
  "sr.ht",
  "gitee.com",
  "launchpad.net",
  "invent.kde.org",
  "gitlab.gnome.org",
  "gitlab.freedesktop.org",
]);

/** Two-label public suffixes common in homepages; enough to find the site of a host. */
const TWO_LABEL_SUFFIXES = new Set([
  "co.uk",
  "org.uk",
  "com.au",
  "co.jp",
  "com.br",
  "com.cn",
  "co.kr",
  "github.io",
  "gitlab.io",
  "sourceforge.net",
  "sourceforge.io",
  "readthedocs.io",
]);

/** The keys a homepage is compared by, most specific first. Empty when it isn't a URL. */
export function homepageKeys(url: string | undefined): { exact: string[]; site?: string } {
  if (!url) return { exact: [] };
  let u: URL;
  try {
    u = new URL(url.trim());
  } catch {
    return { exact: [] };
  }
  if (u.protocol !== "https:" && u.protocol !== "http:") return { exact: [] };
  const host = u.hostname.toLowerCase().replace(/^www\./, "");
  const segs = u.pathname
    .split("/")
    .filter(Boolean)
    .map((s) => s.toLowerCase().replace(/\.git$/, ""));
  if (CODE_HOSTS.has(host)) {
    // Only the repository identifies anything here.
    return segs.length >= 2 ? { exact: [`${host}/${segs[0]}/${segs[1]}`] } : { exact: [] };
  }
  if (host === "sourceforge.net") {
    return segs[0] === "projects" && segs[1]
      ? { exact: [`sourceforge.net/${segs[1]}`] }
      : { exact: [] };
  }
  const labels = host.split(".");
  const lastTwo = labels.slice(-2).join(".");
  const site = TWO_LABEL_SUFFIXES.has(lastTwo) ? labels.slice(-3).join(".") : lastTwo;
  const exact = segs[0] ? [`${host}/${segs[0]}`, host] : [host];
  return { exact, site };
}

/** A package with what it is matched by, worked out once. */
export interface Node {
  key: string;
  pkg: Pkg;
  names: Set<string>;
  looseNames: Set<string>;
  idName: string;
  idNames: string[];
  exact: string[];
  site?: string;
}

export const pkgKey = (p: Pkg) => `${p.source}:${p.id}`;

export function node(p: Pkg): Node {
  const { exact, site } = homepageKeys(p.homepage);
  return {
    key: pkgKey(p),
    pkg: p,
    names: new Set(p.names.map(normalize).filter((n) => n.length >= 2)),
    looseNames: new Set(p.names.map(loose).filter((n) => n.length >= 2)),
    idName: idName(p),
    idNames: idNames(p),
    exact,
    site,
  };
}

/** How many packages of each index share each key, to tell telling keys from common ones. */
export class Counts {
  private m = new Map<string, number>();
  add(source: Source, key: string) {
    const k = `${source}\u0000${key}`;
    this.m.set(k, (this.m.get(k) ?? 0) + 1);
  }
  get(source: Source, key: string): number {
    return this.m.get(`${source}\u0000${key}`) ?? 0;
  }
}

export interface Indexes {
  homepage: Counts;
  name: Counts;
}

export function indexes(nodes: Node[]): Indexes {
  const homepage = new Counts();
  const name = new Counts();
  for (const n of nodes) {
    for (const k of new Set([...n.exact, ...(n.site ? [`site:${n.site}`] : [])])) {
      homepage.add(n.pkg.source, k);
    }
    for (const k of new Set([...n.names, ...[...n.looseNames].map((l) => `~${l}`)])) {
      name.add(n.pkg.source, k);
    }
  }
  return { homepage, name };
}

const intersects = (a: Iterable<string>, b: Set<string>) => {
  for (const x of a) if (b.has(x)) return true;
  return false;
};

/** Why two packages were matched, for the report and for people checking a match. */
export type Reason =
  | "homepage+name"
  | "homepage"
  | "shared-homepage+name"
  | "shared-homepage+loose-name"
  | "name+publisher"
  | "name+id"
  | "name";

export interface Score {
  score: number;
  reason: Reason;
}

/**
 * How sure we are that `a` and `b`, from different indexes, are the same app. `publisherHint`
 * is true when a winget id's publisher appears in the other package's homepage site.
 */
export function score(a: Node, b: Node, ix: Indexes): Score | null {
  const strict = intersects(a.names, b.names);
  const looseName = strict || intersects(a.looseNames, b.looseNames);
  const ids =
    a.idNames.some((x) => b.idNames.includes(x) || b.names.has(x)) ||
    b.idNames.some((x) => a.names.has(x));
  const common = [...a.names].filter((x) => b.names.has(x));
  const uniqueName =
    common.length > 0 &&
    common.some((x) => ix.name.get(a.pkg.source, x) === 1 && ix.name.get(b.pkg.source, x) === 1);

  const sharedExact = a.exact.filter((k) => b.exact.includes(k));
  const uniqueHomepage = sharedExact.some(
    (k) => ix.homepage.get(a.pkg.source, k) === 1 && ix.homepage.get(b.pkg.source, k) === 1,
  );
  const sameSite = !!a.site && a.site === b.site;

  if (uniqueHomepage) {
    if (looseName || ids) return { score: 0.97, reason: "homepage+name" };
    return { score: 0.75, reason: "homepage" };
  }
  if (sharedExact.length > 0 || sameSite) {
    if (strict) return { score: 0.9, reason: "shared-homepage+name" };
    if (looseName && ids) return { score: 0.85, reason: "shared-homepage+loose-name" };
    if (looseName || ids) return { score: 0.7, reason: "shared-homepage+loose-name" };
    return null;
  }
  // No homepage in common. A unique, identical name is still worth something, more when the
  // ids agree or a winget publisher is the other's site, less when both homepages are known
  // and disagree.
  if (!uniqueName) return null;
  const bothKnown = a.exact.length > 0 && b.exact.length > 0;
  const publisher = publisherHint(a, b) || publisherHint(b, a);
  if (publisher) return { score: bothKnown ? 0.7 : 0.82, reason: "name+publisher" };
  if (ids) return { score: bothKnown ? 0.6 : 0.7, reason: "name+id" };
  return bothKnown ? null : { score: 0.6, reason: "name" };
}

/** Whether `a` is a winget package whose publisher (`Mozilla` in `Mozilla.Firefox`) is `b`'s site. */
function publisherHint(a: Node, b: Node): boolean {
  if (a.pkg.source !== "winget" || !b.site) return false;
  const publisher = normalize(a.pkg.id.split(".")[0] ?? "");
  const siteName = normalize(b.site.split(".")[0] ?? "");
  return publisher.length >= 3 && publisher === siteName;
}

/** A pair a person has said is wrong, or one package that must never be offered. */
export interface Overrides {
  /** Pairs of `source:id` that are never the same app. */
  never_match: [string, string][];
  /** `source:id` packages never published. */
  exclude: string[];
  /** Packages that are one app no matter what, at full confidence. */
  same_app: string[][];
}

/** Which slot of an app a package fills. Homebrew casks and formulae are both "the Mac". */
const slot = (s: Source) => (s === "brew_cask" ? "brew" : s);

export interface Cluster {
  members: Map<string, Node>;
  /** Confidence of each member, by key. */
  confidence: Map<string, number>;
  reasons: Map<string, Reason>;
}

export interface Edge {
  a: Node;
  b: Node;
  score: number;
  reason: Reason;
}

/**
 * Candidate pairs: packages that share a homepage key or a name, from different indexes.
 * Buckets bigger than `maxBucket` (all of github.com, say) are skipped.
 */
export function edges(nodes: Node[], ix: Indexes, overrides: Overrides, maxBucket = 40): Edge[] {
  const buckets = new Map<string, Node[]>();
  const put = (k: string, n: Node) => {
    const b = buckets.get(k);
    if (b) b.push(n);
    else buckets.set(k, [n]);
  };
  for (const n of nodes) {
    for (const k of n.exact) put(`h:${k}`, n);
    for (const k of n.names) put(`n:${k}`, n);
    for (const k of n.looseNames) put(`l:${k}`, n);
    for (const k of n.idNames) put(`n:${k}`, n);
  }
  const never = new Set(overrides.never_match.map(([x, y]) => [x, y].sort().join("|")));
  const seen = new Set<string>();
  const out: Edge[] = [];
  for (const bucket of buckets.values()) {
    if (bucket.length < 2 || bucket.length > maxBucket) continue;
    for (let i = 0; i < bucket.length; i++) {
      for (let j = i + 1; j < bucket.length; j++) {
        const a = bucket[i] as Node;
        const b = bucket[j] as Node;
        if (slot(a.pkg.source) === slot(b.pkg.source)) continue;
        const pair = [a.key, b.key].sort().join("|");
        if (seen.has(pair) || never.has(pair)) continue;
        seen.add(pair);
        const s = score(a, b, ix);
        if (s && s.score >= PUBLISH) out.push({ a, b, ...s });
      }
    }
  }
  return demoteAmbiguous(out);
}

/**
 * When a package matches two packages of the same other index about equally well, neither
 * match can be trusted: both drop below the publishing bar.
 */
export function demoteAmbiguous(list: Edge[]): Edge[] {
  const best = new Map<string, number[]>();
  const keyOf = (n: Node, other: Node) => `${n.key}>${slot(other.pkg.source)}`;
  for (const e of list) {
    for (const [n, o] of [
      [e.a, e.b],
      [e.b, e.a],
    ] as const) {
      const k = keyOf(n, o);
      const arr = best.get(k);
      if (arr) arr.push(e.score);
      else best.set(k, [e.score]);
    }
  }
  const ambiguous = (n: Node, o: Node, s: number) => {
    const scores = (best.get(keyOf(n, o)) ?? []).sort((x, y) => y - x);
    const top = scores[0] ?? 0;
    // Only the best match counts, and only if nothing else comes close.
    return s >= top - 0.05 && scores.filter((x) => x >= top - 0.05).length > 1;
  };
  return list.map((e) =>
    ambiguous(e.a, e.b, e.score) || ambiguous(e.b, e.a, e.score)
      ? { ...e, score: Math.min(e.score, PUBLISH - 0.01) }
      : e,
  );
}

/** Group packages into apps, strongest pairs first, at most one package per index each. */
export function cluster(nodes: Node[], list: Edge[], overrides: Overrides): Cluster[] {
  const of = new Map<string, Cluster>();
  const byKey = new Map(nodes.map((n) => [n.key, n]));
  const make = (n: Node): Cluster => {
    const c: Cluster = {
      members: new Map([[n.key, n]]),
      confidence: new Map(),
      reasons: new Map(),
    };
    of.set(n.key, c);
    return c;
  };
  const never = new Map<string, Set<string>>();
  for (const [x, y] of overrides.never_match) {
    never.set(x, (never.get(x) ?? new Set()).add(y));
    never.set(y, (never.get(y) ?? new Set()).add(x));
  }
  const forbidden = (x: Cluster, y: Cluster) =>
    [...x.members.keys()].some((k) => [...(never.get(k) ?? [])].some((o) => y.members.has(o)));
  const slots = (c: Cluster) => new Set([...c.members.values()].map((m) => slot(m.pkg.source)));
  const merge = (x: Cluster, y: Cluster) => {
    for (const [k, m] of y.members) {
      x.members.set(k, m);
      of.set(k, x);
    }
    for (const [k, v] of y.confidence) x.confidence.set(k, Math.max(v, x.confidence.get(k) ?? 0));
    for (const [k, v] of y.reasons) if (!x.reasons.has(k)) x.reasons.set(k, v);
  };
  const raise = (c: Cluster, n: Node, s: number, r: Reason) => {
    if (s > (c.confidence.get(n.key) ?? 0)) {
      c.confidence.set(n.key, s);
      c.reasons.set(n.key, r);
    }
  };

  // Packages a person said are one app come first, at full confidence.
  for (const group of overrides.same_app) {
    const members = group.map((k) => byKey.get(k)).filter((n): n is Node => !!n);
    const first = members[0];
    if (!first) continue;
    const c = of.get(first.key) ?? make(first);
    for (const n of members) {
      const other = of.get(n.key);
      if (other && other !== c) merge(c, other);
      else if (!other) {
        c.members.set(n.key, n);
        of.set(n.key, c);
      }
      c.confidence.set(n.key, 1);
    }
  }

  const sorted = list.filter((e) => e.score >= PUBLISH).sort((x, y) => y.score - x.score);
  for (const e of sorted) {
    const ca = of.get(e.a.key) ?? make(e.a);
    const cb = of.get(e.b.key) ?? make(e.b);
    if (ca === cb) {
      raise(ca, e.a, e.score, e.reason);
      raise(ca, e.b, e.score, e.reason);
      continue;
    }
    const sa = slots(ca);
    if ([...slots(cb)].some((s) => sa.has(s)) || forbidden(ca, cb)) continue;
    merge(ca, cb);
    raise(ca, e.a, e.score, e.reason);
    raise(ca, e.b, e.score, e.reason);
  }
  return [...new Set(of.values())].filter((c) => c.members.size >= 2);
}
