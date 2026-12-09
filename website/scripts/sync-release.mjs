// Developer script, run by the site owner at build time (never in a visitor's browser):
//   npm run sync:release
// Reads the public GitHub release `v<version>` of `repo` (unauthenticated REST API) and writes sizes and SHA-256 values
// into src/release.generated.json, which the site imports. SHA-256 values come from the release's SHA256SUMS asset.
// A private repo's assets need a login, so this (and the download links) work only for a public repo.
import { writeFileSync } from "node:fs";
import { siteConfig } from "../src/site.config.ts";
import { assetName, isPlaceholderRepo, parseSha256Sums, tag } from "../src/lib/downloads.ts";

const fail = (m) => {
  console.error(`sync:release failed: ${m}`);
  process.exit(1);
};
const { repo, version } = siteConfig;
if (isPlaceholderRepo(repo)) fail(`repo is "${repo}", a placeholder. Set the real owner/name in src/site.config.ts first.`);

const get = async (url, accept) => {
  let r;
  try {
    r = await fetch(url, { headers: { Accept: accept, "User-Agent": "indiesilicon-site-sync", ...(process.env.GITHUB_TOKEN && url.startsWith("https://api.github.com/") ? { Authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {}) }, redirect: "follow" });
  } catch (e) {
    fail(`could not reach ${url}: ${e.message}`);
  }
  return r;
};

const res = await get(`https://api.github.com/repos/${repo}/releases/tags/${tag(version)}`, "application/vnd.github+json");
if (res.status === 404) fail(`there is no published release ${tag(version)} in ${repo}. Create it first (a draft release or a private repo is invisible here), or fix \`version\`.`);
if (!res.ok) fail(`GitHub answered ${res.status} for the release ${tag(version)}.`);
const rel = await res.json();
const byName = new Map(rel.assets.map((a) => [a.name, a]));

const sumsAsset = byName.get("SHA256SUMS");
if (!sumsAsset) fail(`release ${tag(version)} has no SHA256SUMS asset.`);
const sumsRes = await get(sumsAsset.browser_download_url, "application/octet-stream");
if (!sumsRes.ok) fail(`could not download SHA256SUMS (${sumsRes.status}).`);
const sums = parseSha256Sums(await sumsRes.text());

const assets = {};
let missing = 0;
for (const t of siteConfig.downloads.filter((d) => d.enabled)) {
  const file = assetName(t, version);
  const a = byName.get(file);
  if (!a || !sums[file]) {
    console.error(`  missing: ${file} (${a ? "not listed in SHA256SUMS" : "not attached to the release"})`);
    missing++;
    continue;
  }
  assets[file] = { size: a.size, sha256: sums[file], updated: a.updated_at };
  console.log(`  ${file}: ${a.size} bytes, ${sums[file]}`);
}
if (missing) fail(`${missing} expected asset(s) missing. Nothing was written.`);
writeFileSync(new URL("../src/release.generated.json", import.meta.url), JSON.stringify({ tag: tag(version), repo, assets }, null, 2) + "\n");
console.log(`wrote src/release.generated.json for ${repo} ${tag(version)}`);
