// Builds the `indie` CLI in release mode and copies it where Tauri expects a sidecar:
// app/src-tauri/binaries/indie-<target triple>[.exe]. Run it before `tauri build --config
// src-tauri/tauri.bundle.conf.json` (the overlay that lists the sidecar; the base config does not,
// so `cargo build`, `cargo test` and clippy work without this step).
//
//   node scripts/prepare-sidecar.mjs [--target <triple>]
//
// CARGO_TARGET_DIR is honoured. No shell string is built: every command is an argument vector.

import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const run = (cmd, args) => {
  const r = spawnSync(cmd, args, { cwd: root, stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed (${r.status})`);
  return r.stdout;
};

const i = process.argv.indexOf("--target");
const host = /^host: (.+)$/m.exec(run("rustc", ["-vV"]))?.[1];
const triple = i > 0 ? process.argv[i + 1] : host;
if (!triple) throw new Error("cannot tell the target triple; pass --target");
const exe = triple.includes("windows") ? ".exe" : "";

const cargoArgs = ["build", "--release", "-p", "indie-cli", ...(i > 0 ? ["--target", triple] : [])];
run("cargo", cargoArgs);
const targetDir = process.env.CARGO_TARGET_DIR ?? join(root, "target");
const built = join(targetDir, ...(i > 0 ? [triple] : []), "release", `indie${exe}`);
const dest = join(root, "app", "src-tauri", "binaries", `indie-${triple}${exe}`);
mkdirSync(dirname(dest), { recursive: true });
copyFileSync(built, dest);
console.log(`sidecar: ${dest}`);
