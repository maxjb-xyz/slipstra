// Writes one version into every file that carries the app's version, so a release
// takes its version from the tag and nobody has to bump files by hand.
//   node .github/scripts/set-version.mjs 0.1.4
import { readFileSync, writeFileSync } from "node:fs";

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version ?? "")) {
  console.error(`Usage: set-version.mjs X.Y.Z (got "${version ?? ""}")`);
  process.exit(1);
}

const edit = (file, change) => {
  const before = readFileSync(file, "utf8");
  const after = change(before);
  if (after === before && !before.includes(version)) {
    throw new Error(`Couldn't find the version in ${file}`);
  }
  writeFileSync(file, after);
};

// The workspace version every crate inherits.
edit("Cargo.toml", (s) =>
  s.replace(/(\[workspace\.package\][^[]*?\nversion = )"[^"]*"/, `$1"${version}"`),
);

// Cargo.lock records the workspace crates' versions too, and the build uses --locked.
// Workspace crates are the slipstra-* packages with no `source` line.
edit("Cargo.lock", (s) =>
  s
    .split("\n[[package]]\n")
    .map((block) =>
      /^name = "slipstra[^"]*"\n/.test(block) && !/\nsource = /.test(block)
        ? block.replace(/\nversion = "[^"]*"/, `\nversion = "${version}"`)
        : block,
    )
    .join("\n[[package]]\n"),
);

for (const file of ["apps/desktop/src-tauri/tauri.conf.json", "apps/desktop/package.json"]) {
  edit(file, (s) => s.replace(/("version":\s*)"[^"]*"/, `$1"${version}"`));
}

console.log(`Version set to ${version}`);
