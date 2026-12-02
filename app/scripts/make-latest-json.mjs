// Writes latest.json for the Tauri updater from the signed bundles in a folder (the release
// job runs it only when the .sig files exist, which means signing was configured).
//
//   node scripts/make-latest-json.mjs --dir dist-release --repo owner/name --tag v0.1.0
//
// Platforms: windows-x86_64 (the NSIS setup), linux-x86_64 (the AppImage; the updater cannot
// replace an rpm or deb install, those are updated by installing the new package),
// darwin-aarch64 (the .app.tar.gz).

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
};
const dir = arg("--dir");
const repo = arg("--repo");
const tag = arg("--tag");
if (!dir || !repo || !tag) throw new Error("usage: make-latest-json.mjs --dir <dir> --repo <owner/name> --tag <vX.Y.Z>");
const v = tag.replace(/^v/, "");

const WANT = {
  "windows-x86_64": `IndieSilicon-${v}-windows-x64-setup.exe`,
  "linux-x86_64": `IndieSilicon-${v}-linux-x86_64.AppImage`,
  "darwin-aarch64": `IndieSilicon-${v}-macos-arm64.app.tar.gz`,
};
const platforms = {};
for (const [platform, file] of Object.entries(WANT)) {
  if (!existsSync(join(dir, file + ".sig"))) continue;
  platforms[platform] = {
    signature: readFileSync(join(dir, file + ".sig"), "utf8").trim(),
    url: `https://github.com/${repo}/releases/download/${tag}/${file}`,
  };
}
if (Object.keys(platforms).length === 0) throw new Error(`no .sig files in ${dir}`);
writeFileSync(join(dir, "latest.json"), JSON.stringify({ version: v, pub_date: new Date().toISOString(), platforms }, null, 2) + "\n");
console.log(`latest.json: ${Object.keys(platforms).join(", ")}`);
