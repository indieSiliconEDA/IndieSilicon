// Writes app/src-tauri/tauri.release.conf.json: the sidecar overlay (tauri.bundle.conf.json) plus,
// when signing is configured, the updater section. The base tauri.conf.json never carries a
// public key or an endpoint, so development and unsigned builds have no updater.
//
//   node scripts/make-release-config.mjs [--tag v0.1.0] [--repo owner/name]
//
// Environment: TAURI_UPDATER_PUBKEY (the public key, the content of the .pub file). Without it
// the updater is left out and the build is unsigned. Never put the private key in a file: Tauri
// reads TAURI_SIGNING_PRIVATE_KEY (and _PASSWORD) from the environment at build time.
//
// With --tag it also checks that the tag equals the version in tauri.conf.json and Cargo.toml.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
};
const json = (p) => JSON.parse(readFileSync(p, "utf8"));

const base = json(join(app, "src-tauri", "tauri.conf.json"));
const overlay = json(join(app, "src-tauri", "tauri.bundle.conf.json"));

const tag = arg("--tag");
if (tag) {
  const cargo = /^version = "(.+)"$/m.exec(readFileSync(join(app, "..", "Cargo.toml"), "utf8"))?.[1];
  const want = tag.replace(/^v/, "");
  if (base.version !== want || cargo !== want) {
    throw new Error(`tag ${tag} does not match tauri.conf.json (${base.version}) and Cargo.toml (${cargo})`);
  }
}

const out = { ...overlay };
delete out.$schema;
const pubkey = process.env.TAURI_UPDATER_PUBKEY?.trim();
const repo = arg("--repo") ?? process.env.GITHUB_REPOSITORY;
if (pubkey) {
  if (!repo) throw new Error("--repo (or GITHUB_REPOSITORY) is needed for the update endpoint");
  out.bundle = { ...out.bundle, createUpdaterArtifacts: true };
  out.plugins = { updater: { pubkey, endpoints: [`https://github.com/${repo}/releases/latest/download/latest.json`] } };
}
writeFileSync(join(app, "src-tauri", "tauri.release.conf.json"), JSON.stringify(out, null, 2) + "\n");
console.log(pubkey ? "release config: updater on (signed updates)" : "release config: no updater (unsigned build)");
