import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { type Catalog, type GeneratedApp, generate, sane } from "../src/catalog/generate";
import {
  dropWingetCopies,
  flavour,
  homepageKeys,
  kind,
  loose,
  node,
  normalize,
  type Overrides,
  related,
} from "../src/catalog/match";
import {
  CATALOG_KEY,
  envelope,
  HOMEPAGES_KEY,
  openEnvelope,
  type RunResult,
  run,
} from "../src/catalog/publish";
import { keygen, keygenPq, sign, signPq, verify, verifyPq } from "../src/catalog/sign";
import {
  type Fetch,
  parseAur,
  parseCask,
  parseFlathubComponent,
  parsePacmanDesc,
  parseWinget,
  readAll,
  type Source,
  URLS,
} from "../src/catalog/sources";
import { jsonArrayObjects, tarFiles, xmlElements } from "../src/catalog/stream";
import { homepageFromManifest, manifestDir } from "../src/catalog/winget";

const FIXTURES = join(__dirname, "fixtures/catalog");
const fixture = (name: string) => readFileSync(join(FIXTURES, name));

/**
 * The homepages the generator read from winget's manifests for the fixture packages, on the
 * same day as the index records (null: the manifest has none). The rest answer 404.
 */
const MANIFESTS: Record<string, string | null> = JSON.parse(
  fixture("winget-homepages.json").toString(),
);

const WINGET_VERSIONS = Object.fromEntries(
  (JSON.parse(fixture("winget.json").toString()) as { PackageId: string; Version: string }[]).map(
    (p) => [p.PackageId, p.Version],
  ),
);

function fakeFetch(opts: { broken?: string } = {}): Fetch & { calls: string[] } {
  const files: Record<string, string> = {
    [URLS.cask]: "cask.json",
    [URLS.formula]: "formula.json",
    [URLS.winget]: "winget.json",
    [URLS.flathub]: "appstream.xml.gz",
    [URLS.aur]: "aur.json.gz",
    [URLS.pacman[0] as string]: "core.db.tar.gz",
    [URLS.pacman[1] as string]: "extra.db.tar.gz",
  };
  const calls: string[] = [];
  const f = async (url: string) => {
    calls.push(url);
    if (url === opts.broken) return new Response("down", { status: 503 });
    const file = files[url];
    if (file) return new Response(fixture(file));
    for (const [id, home] of Object.entries(MANIFESTS)) {
      const dir = manifestDir(id, WINGET_VERSIONS[id] ?? "");
      if (url === `${dir}/${id}.locale.en-US.yaml`) {
        const homepage = home ? `PackageUrl: ${home}\n` : "";
        return new Response(`PackageIdentifier: ${id}\nPackageLocale: en-US\n${homepage}`);
      }
    }
    return new Response("404: Not Found", { status: 404 });
  };
  return Object.assign(f, { calls });
}

const NO_MIN = Object.fromEntries(
  ["brew_cask", "brew", "winget", "flatpak", "pacman", "aur"].map((s) => [s, 1]),
) as Record<Source, number>;

const NONE: Overrides = { never_match: [], exclude: [], same_app: [] };

async function fixturePackages() {
  const packages = await readAll(fakeFetch(), NO_MIN);
  // The homepages the Worker would have looked up.
  packages.winget = packages.winget.map((p) =>
    MANIFESTS[p.id] ? { ...p, homepage: MANIFESTS[p.id] ?? undefined } : p,
  );
  return packages;
}

const byPackage = (apps: GeneratedApp[], source: Source, id: string) =>
  apps.find((a) => a.packages[source] === id);

async function* chunked(text: string, size: number) {
  for (let i = 0; i < text.length; i += size) yield text.slice(i, i + size);
}

describe("stream readers", () => {
  it("splits a JSON array at any chunk boundary, braces in strings included", async () => {
    const doc = JSON.stringify([{ a: 'x{y}[z]"' }, { b: [1, { c: 2 }] }, 3, { d: "\\" }]);
    for (const size of [1, 2, 3, 7, 1000]) {
      const out = [];
      for await (const o of jsonArrayObjects(chunked(doc, size))) out.push(o);
      expect(out).toEqual([{ a: 'x{y}[z]"' }, { b: [1, { c: 2 }] }, { d: "\\" }]);
    }
  });

  it("rejects a cut-off array", async () => {
    const read = async () => {
      for await (const _ of jsonArrayObjects(chunked('[{"a":1},{"b"', 4))) {
      }
    };
    await expect(read()).rejects.toThrow(/ended early/);
  });

  it("splits XML elements across chunks", async () => {
    const doc = "<x><component type='a'>1</component><componentx/><component>2</component></x>";
    for (const size of [1, 5, 1000]) {
      const out = [];
      for await (const e of xmlElements(chunked(doc, size), "component")) out.push(e);
      expect(out).toEqual(["<component type='a'>1</component>", "<component>2</component>"]);
    }
  });

  it("reads pacman's database tar a byte at a time", async () => {
    const gz = fixture("extra.db.tar.gz");
    const raw = new Uint8Array(
      await new Response(
        new Blob([gz]).stream().pipeThrough(new DecompressionStream("gzip")),
      ).arrayBuffer(),
    );
    async function* bytes() {
      for (let i = 0; i < raw.length; i += 1) yield raw.subarray(i, i + 1);
    }
    const names = [];
    for await (const f of tarFiles(bytes())) names.push(f.name);
    expect(names.some((n) => /^code-[^/]+\/desc$/.test(n))).toBe(true);
    expect(names.every((n) => n.endsWith("/desc"))).toBe(true);
  });
});

describe("index parsers", () => {
  it("reads casks, their app bundles, and skips deprecated or third-party ones", () => {
    const casks = JSON.parse(fixture("cask.json").toString());
    const vscode = parseCask(casks[0]);
    expect(vscode).toMatchObject({
      id: "visual-studio-code",
      names: ["Microsoft Visual Studio Code", "VS Code"],
      bundles: ["Visual Studio Code.app"],
    });
    // `"app": ["Telegram.app", {"target": "Telegram Desktop.app"}]` installs one bundle.
    expect(parseCask(casks[2])?.bundles).toEqual(["Telegram Desktop.app"]);
    const parsed = casks
      .map(parseCask)
      .filter(Boolean)
      .map((p: { id: string }) => p.id);
    // Deprecated in favour of `intellij-idea`.
    expect(parsed).not.toContain("intellij-idea-ce");
    expect(parseCask({ ...casks[0], tap: "someone/tap" })).toBeNull();
  });

  it("reads Flathub apps and skips runtimes", async () => {
    const out = [];
    const xml = await new Response(
      new Blob([fixture("appstream.xml.gz")]).stream().pipeThrough(new DecompressionStream("gzip")),
    ).text();
    for await (const c of xmlElements(chunked(xml, 64), "component")) {
      const p = parseFlathubComponent(c);
      if (p) out.push(p);
    }
    expect(out.find((p) => p.id === "org.kde.krita")).toMatchObject({
      // The untranslated name, though a translation comes first.
      names: ["Krita"],
      homepage: "https://www.krita.org/",
    });
    expect(out.map((p) => p.id)).not.toContain("org.freedesktop.Platform");
  });

  it("reads pacman desc files and skips debug packages", () => {
    const desc = "%NAME%\nripgrep\n\n%URL%\nhttps://github.com/BurntSushi/ripgrep\n\n";
    expect(parsePacmanDesc(desc)).toMatchObject({
      id: "ripgrep",
      homepage: "https://github.com/BurntSushi/ripgrep",
    });
    expect(parsePacmanDesc(desc.replace("ripgrep\n\n%URL", "ripgrep-debug\n\n%URL"))).toBeNull();
  });

  it("only offers AUR packages that are maintained, wanted and not VCS builds", () => {
    const base = { Name: "zoom", NumVotes: 600, OutOfDate: null, Maintainer: "y", URL: "x" };
    expect(parseAur(base)?.id).toBe("zoom");
    expect(parseAur({ ...base, NumVotes: 3 })).toBeNull();
    expect(parseAur({ ...base, Maintainer: null })).toBeNull();
    expect(parseAur({ ...base, OutOfDate: 1700000000 })).toBeNull();
    expect(parseAur({ ...base, Name: "zoom-git" })).toBeNull();
  });

  it("refuses package ids that aren't plain names", () => {
    expect(parseWinget({ Name: "x", PackageId: "--source evil" })).toBeNull();
    expect(parseWinget({ Name: "x", PackageId: "-x" })).toBeNull();
    expect(parseCask({ token: "a b", name: ["A"] })).toBeNull();
    expect(parseAur({ Name: "$(rm)", NumVotes: 99, OutOfDate: null, Maintainer: "m" })).toBeNull();
  });

  it("reads homepages from winget manifests", () => {
    expect(homepageFromManifest("PackageUrl: https://zoom.us/\nPublisherUrl: https://x\n")).toBe(
      "https://zoom.us/",
    );
    expect(homepageFromManifest("PublisherUrl: 'https://kde.org'\n")).toBe("https://kde.org");
    expect(homepageFromManifest("License: MIT\n")).toBeNull();
    expect(manifestDir("BurntSushi.ripgrep.MSVC", "15.1.0")).toBe(
      "https://raw.githubusercontent.com/microsoft/winget-pkgs/master/manifests/b/BurntSushi/ripgrep/MSVC/15.1.0",
    );
  });
});

describe("names and homepages", () => {
  it("normalizes like the agent does", () => {
    expect(normalize("Python 3.12.1 (64-bit)")).toBe("python");
    expect(normalize("PowerShell 7-x64")).toBe("powershell");
    expect(loose("Telegram Desktop")).toBe("telegram");
    expect(loose("Telegram for macOS")).toBe("telegram");
  });

  it("keys homepages by repository on code hosts and by path on vendor sites", () => {
    expect(homepageKeys("https://github.com/BurntSushi/ripgrep/").exact).toEqual([
      "github.com/burntsushi/ripgrep",
    ]);
    expect(homepageKeys("https://github.com/").exact).toEqual([]);
    expect(homepageKeys("https://www.google.com/chrome/")).toEqual({
      exact: ["google.com/chrome", "google.com"],
      site: "google.com",
    });
    expect(homepageKeys("https://foo.github.io/bar").site).toBe("foo.github.io");
    expect(homepageKeys("not a url").exact).toEqual([]);
    expect(homepageKeys("ftp://x.org/").exact).toEqual([]);
  });
});

describe("telling packages apart", () => {
  const pkg = (source: Source, id: string, name = id) => ({ source, id, names: [name] });

  it("reads the release channel from the id, and from the name", () => {
    expect(flavour(pkg("brew_cask", "firefox@developer-edition"))).toBe("dev");
    expect(flavour(pkg("winget", "Mozilla.Firefox.DeveloperEdition"))).toBe("dev");
    expect(flavour(pkg("pacman", "firefox-developer-edition"))).toBe("dev");
    expect(flavour(pkg("aur", "telegram-desktop-dev-bin"))).toBe("dev");
    expect(flavour(pkg("winget", "JetBrains.GoLand.EAP"))).toBe("eap");
    expect(flavour(pkg("flatpak", "com.google.ChromeDev"))).toBe("dev");
    expect(flavour(pkg("winget", "OBSProject.OBSStudio.Pre-release"))).toBe("beta");
    expect(flavour(pkg("flatpak", "org.mozilla.firefox", "Firefox Nightly"))).toBe("nightly");
    // Versions, domains and words that only start like a channel are the release.
    expect(flavour(pkg("brew_cask", "geogebra@5"))).toBe("");
    expect(flavour(pkg("flatpak", "dev.zed.Zed"))).toBe("");
    expect(flavour(pkg("winget", "Microsoft.DevToys"))).toBe("");
  });

  it("knows fonts and libraries from apps", () => {
    expect(kind(pkg("brew_cask", "font-go"))).toBe("font");
    expect(kind(pkg("pacman", "ttf-liberation"))).toBe("font");
    expect(kind(pkg("pacman", "go"))).toBe("app");
    expect(kind(pkg("pacman", "python-kaitaistruct"))).toBe("lib");
    expect(kind(pkg("brew", "libgnt"))).toBe("lib");
    expect(kind(pkg("aur", "qmmp-plugin-pack"))).toBe("lib");
    expect(kind(pkg("pacman", "libreoffice-fresh"))).toBe("app");
  });

  it("keeps one of winget's copies of an app", () => {
    const ids = [
      "Mozilla.Firefox",
      ...["de", "fr", "en-GB", "pt-BR", "ca-valencia"].map((l) => `Mozilla.Firefox.${l}`),
      "BurntSushi.ripgrep.GNU",
      "BurntSushi.ripgrep.MSVC",
      "Google.Chrome",
      "Google.Chrome.EXE",
      "GitHub.cli",
      "Foo.Bar",
      "Foo.Bar.cli",
    ];
    const kept = dropWingetCopies(ids.map((id) => pkg("winget", id))).map((p) => p.id);
    expect(kept).toEqual([
      "Mozilla.Firefox",
      "BurntSushi.ripgrep.MSVC",
      "Google.Chrome",
      "GitHub.cli",
      "Foo.Bar",
      "Foo.Bar.cli",
    ]);
  });

  it("only trusts two different homepages that name the same project or owner", () => {
    expect(related("https://lite-xl.com", "https://github.com/lite-xl/lite-xl")).toBe(true);
    expect(related("https://www.mozilla.org/firefox/", "https://www.firefox.com/")).toBe(true);
    expect(
      related("https://vshulcz.github.io/deja-vu/", "https://github.com/vshulcz/deja-vu"),
    ).toBe(true);
    // Two people's repositories, two vendors' pages, two sites: different apps.
    expect(related("https://github.com/AdventDevInc/kudu", "https://github.com/pythops/kudu")).toBe(
      false,
    );
    expect(related("https://softorino.com/beamer/", "https://kalkmancode.co.uk/beamer")).toBe(
      false,
    );
    expect(related("https://cindori.com/sensei", "https://github.com/globulario/sensei")).toBe(
      false,
    );
  });

  it("keeps a trailing + in names", () => {
    const options = node(pkg("brew_cask", "logi-options+", "Logitech Options+"));
    const old = node(pkg("winget", "Logitech.Options", "Logitech Options"));
    expect([...options.names]).not.toEqual([...old.names]);
  });
});

describe("matching real packages", () => {
  it("matches the same app across every index, confidently", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    const vscode = byPackage(catalog.apps, "brew_cask", "visual-studio-code");
    expect(vscode?.packages).toEqual({
      brew_cask: "visual-studio-code",
      winget: "Microsoft.VisualStudioCode",
      flatpak: "com.visualstudio.code",
      aur: "visual-studio-code-bin",
    });
    expect(Object.values(vscode?.confidence ?? {}).every((c) => c >= 0.8)).toBe(true);
    expect(vscode?.bundles).toEqual(["Visual Studio Code.app"]);
    expect(vscode?.id).toBe("visual-studio-code");

    const rg = byPackage(catalog.apps, "brew", "ripgrep");
    expect(rg?.packages).toEqual({
      brew: "ripgrep",
      winget: "BurntSushi.ripgrep.MSVC",
      pacman: "ripgrep",
    });
    expect(rg?.confidence.winget).toBeGreaterThanOrEqual(0.8);
  });

  it("doesn't mistake Code - OSS for Visual Studio Code", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    expect(catalog.apps.some((a) => a.packages.pacman === "code")).toBe(false);
  });

  it("keeps apps that share a vendor's domain apart", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    const chrome = byPackage(catalog.apps, "winget", "Google.Chrome");
    const earth = byPackage(catalog.apps, "winget", "Google.EarthPro");
    expect(chrome?.packages).toMatchObject({
      brew_cask: "google-chrome",
      flatpak: "com.google.Chrome",
      aur: "google-chrome",
    });
    expect(earth?.packages).toMatchObject({
      brew_cask: "google-earth-pro",
      aur: "google-earth-pro",
    });

    // winget has Firefox in 100 languages and Mozilla's pages are shared by every channel.
    const firefox = byPackage(catalog.apps, "winget", "Mozilla.Firefox");
    expect(firefox?.packages).toMatchObject({
      brew_cask: "firefox",
      flatpak: "org.mozilla.firefox",
      pacman: "firefox",
    });
    expect(firefox?.confidence.brew_cask).toBeGreaterThanOrEqual(0.8);
    const dev = byPackage(catalog.apps, "winget", "Mozilla.Firefox.DeveloperEdition");
    expect(dev?.packages.brew_cask).toBe("firefox@developer-edition");
    expect(dev?.packages.pacman).toBe("firefox-developer-edition");

    // KDE apps all live under apps.kde.org; each keeps its own page.
    const kate = byPackage(catalog.apps, "winget", "KDE.Kate");
    expect(kate?.packages).toMatchObject({ flatpak: "org.kde.kate", pacman: "kate" });
    expect(byPackage(catalog.apps, "winget", "KDE.Krita")?.packages.flatpak).toBe("org.kde.krita");
  });

  it("picks the right one of two casks with the same name", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    const telegram = byPackage(catalog.apps, "winget", "Telegram.TelegramDesktop");
    expect(telegram?.packages).toMatchObject({
      brew_cask: "telegram-desktop",
      flatpak: "org.telegram.desktop",
      pacman: "telegram-desktop",
    });
    expect(byPackage(catalog.apps, "brew_cask", "telegram")).toBeUndefined();
  });

  it("matches by name alone only when the name is unique, and never confidently", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    // Several apps are called "Notes": none is matched to GNOME's Notes.
    expect(catalog.apps.some((a) => a.packages.flatpak === "org.gnome.Notes")).toBe(false);
    // jq's winget homepage isn't the others': matched by name and publisher, left for review.
    const jq = byPackage(catalog.apps, "brew", "jq");
    expect(jq?.packages).toMatchObject({ winget: "jqlang.jq", pacman: "jq" });
    expect(jq?.confidence.winget).toBeLessThan(0.8);
    expect(jq?.confidence.pacman).toBeGreaterThanOrEqual(0.8);
  });

  it("keeps beta, nightly and developer channels apart from the release", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    const chrome = byPackage(catalog.apps, "brew_cask", "google-chrome");
    expect(chrome?.packages).toMatchObject({ winget: "Google.Chrome", aur: "google-chrome" });
    expect(byPackage(catalog.apps, "brew_cask", "google-chrome@beta")?.packages).toMatchObject({
      winget: "Google.Chrome.Beta",
      aur: "google-chrome-beta",
    });
    const vscode = byPackage(catalog.apps, "brew_cask", "visual-studio-code");
    expect(vscode?.packages.winget).toBe("Microsoft.VisualStudioCode");
    expect(
      byPackage(catalog.apps, "brew_cask", "visual-studio-code@insiders")?.packages,
    ).toMatchObject({
      winget: "Microsoft.VisualStudioCode.Insiders",
    });
    for (const app of catalog.apps) {
      const channels = new Set(
        Object.entries(app.packages).map(([source, id]) =>
          flavour({ source: source as Source, id, names: [] }),
        ),
      );
      expect([app.id, channels.size]).toEqual([app.id, 1]);
    }
  });

  it("leaves out single-OS apps and libraries", async () => {
    const { catalog } = generate(await fixturePackages(), NONE, null, new Date(0));
    expect(catalog.apps.some((a) => a.packages.flatpak === "org.kde.kwrite")).toBe(false);
    expect(catalog.apps.some((a) => a.packages.pacman === "openssl")).toBe(false);
  });

  it("follows overrides", async () => {
    const overrides: Overrides = {
      never_match: [
        ["brew_cask:zoom", "winget:Zoom.Zoom"],
        ["brew_cask:zoom", "flatpak:us.zoom.Zoom"],
      ],
      exclude: ["aur:google-chrome"],
      same_app: [["brew_cask:signal", "winget:OpenWhisperSystems.Signal"]],
    };
    const { catalog } = generate(await fixturePackages(), overrides, null, new Date(0));
    const zoom = byPackage(catalog.apps, "winget", "Zoom.Zoom");
    expect(zoom?.packages.brew_cask).toBeUndefined();
    expect(byPackage(catalog.apps, "brew_cask", "zoom")?.packages.winget).not.toBe("Zoom.Zoom");
    expect(byPackage(catalog.apps, "winget", "Google.Chrome")?.packages.aur).toBeUndefined();
    expect(byPackage(catalog.apps, "brew_cask", "signal")?.confidence.winget).toBe(1);
  });

  it("keeps each app's id from the last catalog", async () => {
    const packages = await fixturePackages();
    const first = generate(packages, NONE, null, new Date(0)).catalog;
    const renamed: Catalog = {
      ...first,
      apps: first.apps.map((a) =>
        a.packages.winget === "Microsoft.VisualStudioCode" ? { ...a, id: "vs-code" } : a,
      ),
    };
    const second = generate(packages, NONE, renamed, new Date(1)).catalog;
    expect(byPackage(second.apps, "winget", "Microsoft.VisualStudioCode")?.id).toBe("vs-code");
    expect(second.apps.map((a) => a.id).sort()).toEqual(renamed.apps.map((a) => a.id).sort());
  });
});

describe("publishing", () => {
  it("refuses a catalog that shrank or came back nearly empty", () => {
    const apps = (n: number) =>
      Array.from({ length: n }, (_, i) => ({ id: `a${i}` }) as GeneratedApp);
    const cat = (n: number): Catalog => ({ format: 1, generated_at: "", apps: apps(n) });
    expect(sane(cat(10), null, 5)).toBeNull();
    expect(sane(cat(3), null, 5)).toMatch(/only 3/);
    expect(sane(cat(70), cat(100), 5)).toMatch(/too far below/);
    expect(sane(cat(90), cat(100), 5)).toBeNull();
  });

  it("keeps the signature and the catalog in one object", () => {
    const body = new TextEncoder().encode('{"format":1}');
    const opened = openEnvelope(envelope("c2ln+/=", body));
    expect(opened?.signature).toBe("c2ln+/=");
    expect(new TextDecoder().decode(opened?.body)).toBe('{"format":1}');
    expect(openEnvelope(new TextEncoder().encode('{"format":1}'))).toBeNull();
    expect(openEnvelope(new TextEncoder().encode("not base64!\n{}"))).toBeNull();
    expect(opened?.pqSignature).toBeUndefined();
    const both = openEnvelope(envelope("c2ln", body, "cHE="));
    expect(both?.signature).toBe("c2ln");
    expect(both?.pqSignature).toBe("cHE=");
    expect(new TextDecoder().decode(both?.body)).toBe('{"format":1}');
    expect(openEnvelope(new TextEncoder().encode("c2ln cHE= more\n{}"))).toBeNull();
  });

  it("signs with ML-DSA-65 too, and a changed byte or key fails the check", () => {
    const { seed, publicKey } = keygenPq();
    const data = new TextEncoder().encode('{"format":1}');
    const sig = signPq(seed, data);
    expect(atob(sig).length).toBe(3309);
    expect(verifyPq(publicKey, data, sig)).toBe(true);
    expect(verifyPq(publicKey, new TextEncoder().encode('{"format":2}'), sig)).toBe(false);
    expect(verifyPq(keygenPq().publicKey, data, sig)).toBe(false);
    expect(verifyPq(publicKey, data, "bm9wZQ==")).toBe(false);
  });

  it("signs, and a changed byte fails the check", async () => {
    const { privateJwk, publicKey } = await keygen();
    const data = new TextEncoder().encode('{"format":1}');
    const sig = await sign(privateJwk, data);
    expect(await verify(publicKey, data, sig)).toBe(true);
    expect(await verify(publicKey, new TextEncoder().encode('{"format":2}'), sig)).toBe(false);
  });

  function memoryBucket() {
    const store = new Map<string, { data: Uint8Array; meta: Record<string, string> }>();
    const bucket = {
      async get(key: string) {
        const o = store.get(key);
        if (!o) return null;
        return {
          customMetadata: o.meta,
          json: async () => JSON.parse(new TextDecoder().decode(o.data)),
          arrayBuffer: async () => o.data.slice().buffer,
        };
      },
      async put(
        key: string,
        v: string | Uint8Array,
        opts?: { customMetadata?: Record<string, string> },
      ) {
        const data = typeof v === "string" ? new TextEncoder().encode(v) : v;
        store.set(key, { data, meta: opts?.customMetadata ?? {} });
      },
    };
    return { store, bucket: bucket as unknown as R2Bucket };
  }

  it("keeps the last catalog when a run fails, and the homepages it looked up", async () => {
    const { privateJwk } = await keygen();
    const { store, bucket } = memoryBucket();
    const env = { BLOBS: bucket, CATALOG_SIGNING_KEY: privateJwk };
    // The fixtures make far fewer apps than the real bar.
    const small = await run(env, fakeFetch(), new Date(0), { minCounts: NO_MIN });
    expect(small).toMatchObject({ published: false });
    expect(small.problem).toMatch(/expected at least/);
    expect(store.has(CATALOG_KEY)).toBe(false);
    const cache = JSON.parse(new TextDecoder().decode(store.get(HOMEPAGES_KEY)?.data));
    expect(cache["Zoom.Zoom"]).toEqual({ v: "7.2.51704", url: "https://zoom.us/" });
    expect(cache["Google.Chrome.Canary"]).toEqual({
      v: WINGET_VERSIONS["Google.Chrome.Canary"],
      url: null,
    });

    const opts = { minCounts: NO_MIN, minApps: 5 };
    expect((await run(env, fakeFetch(), new Date(0), opts)).published).toBe(true);
    const before = store.get(CATALOG_KEY);
    const down: RunResult = await run(env, fakeFetch({ broken: URLS.flathub }), new Date(1), opts);
    expect(down.published).toBe(false);
    expect(down.problem).toMatch(/503/);
    expect(store.get(CATALOG_KEY)).toBe(before);
    // With the real minimums, the fixture indexes count as broken downloads.
    const real = await run(env, fakeFetch(), new Date(2));
    expect(real.problem).toMatch(/only \d+ packages/);
    expect(store.get(CATALOG_KEY)).toBe(before);
  });

  it("publishes when the catalog is big enough, with a signature over the stored bytes", async () => {
    const { privateJwk, publicKey } = await keygen();
    const pq = keygenPq();
    const { store, bucket } = memoryBucket();
    const result = await run(
      { BLOBS: bucket, CATALOG_SIGNING_KEY: privateJwk, CATALOG_SIGNING_KEY_MLDSA: pq.seed },
      fakeFetch(),
      new Date(0),
      { minCounts: NO_MIN, minApps: 5 },
    );
    expect(result.problem).toBeUndefined();
    expect(result.published).toBe(true);
    const stored = store.get(CATALOG_KEY);
    expect(stored).toBeDefined();
    if (!stored) return;
    const opened = openEnvelope(stored.data);
    expect(opened).not.toBeNull();
    if (!opened) return;
    expect(await verify(publicKey, opened.body, opened.signature)).toBe(true);
    expect(opened.pqSignature && verifyPq(pq.publicKey, opened.body, opened.pqSignature)).toBe(
      true,
    );
    const catalog = JSON.parse(new TextDecoder().decode(opened.body)) as Catalog;
    expect(catalog.format).toBe(1);
    expect(byPackage(catalog.apps, "winget", "Zoom.Zoom")?.packages.brew_cask).toBe("zoom");

    // Without the signing key nothing is published.
    const unsigned = await run({ BLOBS: memoryBucket().bucket }, fakeFetch(), new Date(0), {
      minCounts: NO_MIN,
      minApps: 5,
    });
    expect(unsigned).toMatchObject({ published: false, problem: "CATALOG_SIGNING_KEY isn't set" });
  });
});
