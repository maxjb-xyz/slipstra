// Writes the updater manifest from the per-platform entries collect-release.mjs made.
// Usage: node release-manifest.mjs <dir with *.json entries> <version> > latest.json
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const [dir, version] = process.argv.slice(2);
const platforms = {};
for (const f of readdirSync(dir).filter((f) => f.endsWith(".json"))) {
  const { key, url, signature } = JSON.parse(readFileSync(join(dir, f), "utf8"));
  platforms[key] = { url, signature };
}
for (const needed of ["darwin-aarch64", "darwin-x86_64", "linux-x86_64", "windows-x86_64"]) {
  if (!platforms[needed]) throw new Error(`no ${needed} build`);
}
// Bundle-specific keys are looked up first; give the default ones explicit names too.
platforms["linux-x86_64-appimage"] = platforms["linux-x86_64"];
platforms["windows-x86_64-nsis"] = platforms["windows-x86_64"];
process.stdout.write(
  `${JSON.stringify(
    {
      version,
      notes: `Slipstra ${version}`,
      pub_date: new Date().toISOString(),
      platforms,
    },
    null,
    2,
  )}\n`,
);
