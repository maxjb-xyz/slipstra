// Writes one version into every file that carries the app's version, so a release
// takes its version from the tag and nobody has to bump files by hand.
//   node .github/scripts/set-version.mjs 0.1.4
import { readFileSync, writeFileSync } from "node:fs";

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version ?? "")) {
  console.error(`Usage: set-version.mjs X.Y.Z (got "${version ?? ""}")`);
  process.exit(1);
}

// Edits with LF line endings and writes the file back with whatever it had: on Windows,
// git checks files out with CRLF.
const edit = (file, change) => {
  const raw = readFileSync(file, "utf8");
  const crlf = raw.includes("\r\n");
  const before = crlf ? raw.replace(/\r\n/g, "\n") : raw;
  const changed = change(before);
  const after = crlf ? changed.replace(/\n/g, "\r\n") : changed;
  if (!changed.includes(`"${version}"`)) throw new Error(`Couldn't set the version in ${file}`);
  writeFileSync(file, after);
};

// The workspace version every crate inherits.
edit("Cargo.toml", (s) =>
  s.replace(/(\[workspace\.package\][^[]*?\nversion = )"[^"]*"/, `$1"${version}"`),
);

// Cargo.lock records the workspace crates' versions too, and the build uses --locked.
// Workspace crates are the slipstra-* packages with no `source` line.
edit("Cargo.lock", (s) => {
  let crates = 0;
  const out = s
    .split("\n[[package]]\n")
    .map((block) => {
      if (!/^name = "slipstra[^"]*"\n/.test(block) || /\nsource = /.test(block)) return block;
      crates++;
      return block.replace(/\nversion = "[^"]*"/, `\nversion = "${version}"`);
    })
    .join("\n[[package]]\n");
  if (crates === 0) throw new Error("Found no workspace crates in Cargo.lock");
  return out;
});

for (const file of ["apps/desktop/src-tauri/tauri.conf.json", "apps/desktop/package.json"]) {
  edit(file, (s) => s.replace(/("version":\s*)"[^"]*"/, `$1"${version}"`));
}

console.log(`Version set to ${version}`);
