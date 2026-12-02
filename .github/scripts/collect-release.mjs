// Gathers one build's release files into `out/`: the installers people download first, and
// the updater bundle plus its signature, described in `out/<platform>.json` for the
// manifest. Usage: node collect-release.mjs <bundle dir> <version> <os> <arch>
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";

const [bundleDir, version, os, arch] = process.argv.slice(2);
if (!bundleDir || !version || !os || !arch) {
  console.error("usage: collect-release.mjs <bundle dir> <version> <os> <arch>");
  process.exit(2);
}
const out = "out";
mkdirSync(out, { recursive: true });

function find(dir, test) {
  const d = join(bundleDir, dir);
  if (!existsSync(d)) return [];
  return readdirSync(d)
    .filter(test)
    .map((f) => join(d, f));
}

function keep(path, name) {
  copyFileSync(path, join(out, name));
  console.log(`${path} -> ${name}`);
  return name;
}

/** An updater bundle and its signature, as one manifest platform entry. */
function updater(key, path, ext) {
  const sig = `${path}.sig`;
  if (!existsSync(sig))
    throw new Error(`${path} has no signature: is TAURI_SIGNING_PRIVATE_KEY set?`);
  const name = keep(path, `Slipstra_${version}_${key}.${ext}`);
  const entry = { url: name, signature: readFileSync(sig, "utf8").trim() };
  writeFileSync(join(out, `${key}.json`), JSON.stringify({ key, ...entry }));
}

const one = (paths, what) => {
  if (paths.length !== 1) throw new Error(`expected one ${what}, found ${paths.length}`);
  return paths[0];
};

if (os === "darwin") {
  updater(
    `darwin-${arch}`,
    one(
      find("macos", (f) => f.endsWith(".app.tar.gz")),
      "app bundle",
    ),
    "app.tar.gz",
  );
  keep(
    one(
      find("dmg", (f) => f.endsWith(".dmg")),
      "disk image",
    ),
    `Slipstra_${version}_${arch}.dmg`,
  );
} else if (os === "linux") {
  const appimage = one(
    find("appimage", (f) => f.endsWith(".AppImage")),
    "AppImage",
  );
  updater(`linux-${arch}`, appimage, "AppImage");
  const deb = one(
    find("deb", (f) => f.endsWith(".deb")),
    "deb package",
  );
  if (existsSync(`${deb}.sig`)) updater(`linux-${arch}-deb`, deb, "deb");
  else keep(deb, `Slipstra_${version}_${arch}.deb`);
} else if (os === "windows") {
  updater(
    `windows-${arch}`,
    one(
      find("nsis", (f) => f.endsWith("-setup.exe")),
      "installer",
    ),
    "setup.exe",
  );
} else {
  throw new Error(`unknown os ${os}`);
}
