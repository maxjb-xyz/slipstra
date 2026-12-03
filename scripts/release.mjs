// Tags the next release and pushes the tag; the Release workflow does the rest and
// takes the version from the tag, so no files need bumping.
//   pnpm release           next patch (0.1.3 -> 0.1.4)
//   pnpm release minor     0.1.3 -> 0.2.0
//   pnpm release major     0.1.3 -> 1.0.0
//   pnpm release 0.1.4     exactly this version
//   add --dry-run to see what it would do
import { execFileSync } from "node:child_process";

const args = process.argv.slice(2);
const dryRun = args.includes("--dry-run");
const bump = args.find((a) => a !== "--dry-run") ?? "patch";

const git = (...a) => execFileSync("git", a, { encoding: "utf8" }).trim();
const fail = (msg) => {
  console.error(msg);
  process.exit(1);
};

git("fetch", "--quiet", "--tags", "origin", "main");
const branch = git("rev-parse", "--abbrev-ref", "HEAD");
if (branch !== "main") fail(`Switch to main first (you're on ${branch}).`);
if (git("rev-parse", "HEAD") !== git("rev-parse", "origin/main")) {
  fail("Your main isn't the same as GitHub's. Run `git pull` (and push anything new) first.");
}

const tags = git("tag", "--list", "v*")
  .split("\n")
  .map((t) => t.match(/^v(\d+)\.(\d+)\.(\d+)$/))
  .filter(Boolean)
  .map((m) => m.slice(1).map(Number))
  .sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2]);
const [major, minor, patch] = tags.at(-1) ?? [0, 0, 0];

let version;
if (bump === "patch") version = `${major}.${minor}.${patch + 1}`;
else if (bump === "minor") version = `${major}.${minor + 1}.0`;
else if (bump === "major") version = `${major + 1}.0.0`;
else if (/^v?\d+\.\d+\.\d+$/.test(bump)) version = bump.replace(/^v/, "");
else fail(`Use patch, minor, major or a version like 0.1.4 (got "${bump}").`);

const tag = `v${version}`;
if (git("tag", "--list", tag)) {
  fail(`${tag} already exists. To redo it: git push origin :refs/tags/${tag} && git tag -d ${tag}`);
}

console.log(`Releasing ${tag} from ${git("log", "-1", "--format=%h %s")}`);
if (dryRun) process.exit(0);
git("tag", "-a", tag, "-m", `Slipstra ${version}`);
execFileSync("git", ["push", "origin", tag], { stdio: "inherit" });
console.log(`Building: https://github.com/maxjb-xyz/slipstra/actions/workflows/release.yml`);
