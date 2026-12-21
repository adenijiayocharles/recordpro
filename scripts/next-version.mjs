// Works out the next release version from the existing `vX.Y.Z` tags and the
// labels on the merged PR. Used by .github/workflows/release.yml.
//   node scripts/next-version.mjs "<tags, one per line>" "<labels, comma separated>"

const TAG = /^v(\d+)\.(\d+)\.(\d+)$/;

const compare = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];

export function nextVersion(tags, labels) {
  let latest = null;
  for (const tag of tags) {
    const m = TAG.exec(tag.trim());
    if (!m) continue;
    const v = [Number(m[1]), Number(m[2]), Number(m[3])];
    if (!latest || compare(v, latest) > 0) latest = v;
  }
  if (!latest) return "0.1.0";
  const [major, minor, patch] = latest;
  if (labels.includes("major")) return `${major + 1}.0.0`;
  if (labels.includes("minor")) return `${major}.${minor + 1}.0`;
  return `${major}.${minor}.${patch + 1}`;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const tags = (process.argv[2] ?? "").split("\n");
  const labels = (process.argv[3] ?? "").split(",").map((l) => l.trim());
  console.log(nextVersion(tags, labels));
}
