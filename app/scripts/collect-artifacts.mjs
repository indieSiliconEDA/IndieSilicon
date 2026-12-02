// Copies the bundles Tauri built to predictable names (and their updater signatures, if any):
//
//   IndieSilicon-<version>-windows-x64-setup.exe
//   IndieSilicon-<version>-linux-x86_64.rpm | .deb | .AppImage
//   IndieSilicon-<version>-macos-arm64.dmg
//
//   node scripts/collect-artifacts.mjs --label windows-x64 --out dist-release [--bundle-dir <dir>]
//
// <version> comes from tauri.conf.json. The bundle directory defaults to
// $CARGO_TARGET_DIR/release/bundle (or <repo>/target/release/bundle).

import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
};
const label = arg("--label");
const out = arg("--out");
if (!label || !out) throw new Error("usage: collect-artifacts.mjs --label <windows-x64|linux-x86_64|macos-arm64> --out <dir>");
const version = JSON.parse(readFileSync(join(app, "src-tauri", "tauri.conf.json"), "utf8")).version;
const bundleDir = arg("--bundle-dir") ?? join(process.env.CARGO_TARGET_DIR ?? join(app, "..", "target"), "release", "bundle");

// bundle folder -> [extension Tauri writes, suffix of the published name]
const KINDS = [
  ["nsis", ".exe", "-setup.exe"],
  ["rpm", ".rpm", ".rpm"],
  ["deb", ".deb", ".deb"],
  ["appimage", ".AppImage", ".AppImage"],
  ["dmg", ".dmg", ".dmg"],
  ["macos", ".app.tar.gz", ".app.tar.gz"],
];

mkdirSync(out, { recursive: true });
const copied = [];
for (const [dir, ext, suffix] of KINDS) {
  const d = join(bundleDir, dir);
  if (!existsSync(d)) continue;
  for (const f of readdirSync(d).filter((f) => f.endsWith(ext))) {
    const name = `IndieSilicon-${version}-${label}${suffix}`;
    copyFileSync(join(d, f), join(out, name));
    copied.push(name);
    if (existsSync(join(d, f + ".sig"))) {
      copyFileSync(join(d, f + ".sig"), join(out, name + ".sig"));
      copied.push(name + ".sig");
    }
  }
}
if (copied.length === 0) throw new Error(`no bundles found under ${bundleDir}`);
console.log(copied.join("\n"));
