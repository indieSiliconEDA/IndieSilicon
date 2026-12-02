#!/usr/bin/env node
// Downloads the pinned Surfer WebAssembly build into app/public/surfer/ and verifies it.
//
// Surfer does not publish its WASM build as a release asset. The one versioned, immutable
// copy is inside the Surfer VS Code extension (a .vsix, which is a zip) on Open VSX. The pin
// is in scripts/surfer.lock.json: the .vsix URL and its SHA-256, plus the SHA-256 of every
// file taken out of it. Nothing is trusted that does not match.
//
//   node scripts/fetch-surfer.mjs                 fetch if missing or different, verify, exit 1 on failure
//   node scripts/fetch-surfer.mjs --soft          like the above, but a failed download only warns
//                                                 (used by `npm run dev`, so offline work still starts)
//   node scripts/fetch-surfer.mjs --check         verify what is on disk, never touch the network
//   node scripts/fetch-surfer.mjs --write-lock    after bumping "url"/"sha256" in the lock file, record
//                                                 the hashes of the extracted files
//
// Why not commit the files: surfer_bg.wasm is about 15 MB. See docs/status/3D-waveform-panel.md.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateRawSync } from "node:zlib";

const here = dirname(fileURLToPath(import.meta.url));
const lockPath = join(here, "surfer.lock.json");
const outDir = join(here, "..", "public", "surfer");

/** Paths inside the .vsix that we use, and where they land in `outDir`. Nothing else is read. */
const WANTED = {
  "extension/surfer/surfer.js": "surfer.js",
  "extension/surfer/surfer_bg.wasm": "surfer_bg.wasm",
  "extension/LICENSE.txt": "LICENSE.txt",
};

export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/**
 * Reads the entries of a zip archive held in memory. Returns a Map of name -> Buffer.
 * Supports stored and deflated entries (all a .vsix uses). Only names in `wanted` are inflated.
 */
export function readZip(buf, wanted) {
  const EOCD = 0x06054b50;
  const CEN = 0x02014b50;
  const LOC = 0x04034b50;
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === EOCD) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("not a zip file (no end-of-central-directory record)");
  const count = buf.readUInt16LE(eocd + 10);
  let p = buf.readUInt32LE(eocd + 16);
  const out = new Map();
  for (let n = 0; n < count; n++) {
    if (buf.readUInt32LE(p) !== CEN) throw new Error("corrupt zip central directory");
    const method = buf.readUInt16LE(p + 10);
    const compressed = buf.readUInt32LE(p + 20);
    const size = buf.readUInt32LE(p + 24);
    const nameLen = buf.readUInt16LE(p + 28);
    const extraLen = buf.readUInt16LE(p + 30);
    const commentLen = buf.readUInt16LE(p + 32);
    const localOffset = buf.readUInt32LE(p + 42);
    const name = buf.toString("utf8", p + 46, p + 46 + nameLen);
    p += 46 + nameLen + extraLen + commentLen;
    if (!wanted.includes(name)) continue;
    if (buf.readUInt32LE(localOffset) !== LOC) throw new Error(`corrupt zip entry ${name}`);
    const dataStart = localOffset + 30 + buf.readUInt16LE(localOffset + 26) + buf.readUInt16LE(localOffset + 28);
    const raw = buf.subarray(dataStart, dataStart + compressed);
    let data;
    if (method === 0) data = Buffer.from(raw);
    else if (method === 8) data = inflateRawSync(raw);
    else throw new Error(`${name}: unsupported zip compression method ${method}`);
    if (data.length !== size) throw new Error(`${name}: size mismatch after extraction`);
    out.set(name, data);
  }
  return out;
}

function readLock() {
  return JSON.parse(readFileSync(lockPath, "utf8"));
}

/** Names of files in outDir whose content differs from the lock (or are missing). */
function stale(lock) {
  const bad = [];
  for (const [file, hash] of Object.entries(lock.files ?? {})) {
    const path = join(outDir, file);
    if (!existsSync(path) || sha256(readFileSync(path)) !== hash) bad.push(file);
  }
  return bad;
}

async function download(url) {
  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) throw new Error(`GET ${url}: HTTP ${res.status}`);
  return Buffer.from(await res.arrayBuffer());
}

async function main() {
  const args = new Set(process.argv.slice(2));
  const lock = readLock();
  const soft = args.has("--soft");

  if (args.has("--check")) {
    const bad = stale(lock);
    if (bad.length) {
      console.error(`surfer: missing or different from the pin: ${bad.join(", ")} (run: npm run fetch:surfer)`);
      process.exit(1);
    }
    console.log(`surfer ${lock.version}: files match the pin`);
    return;
  }

  if (!args.has("--write-lock") && lock.files && stale(lock).length === 0) {
    console.log(`surfer ${lock.version}: already in public/surfer (hashes match)`);
    return;
  }

  try {
    console.log(`surfer: downloading ${lock.url}`);
    const vsix = await download(lock.url);
    const got = sha256(vsix);
    if (got !== lock.sha256) {
      throw new Error(`the download's SHA-256 is ${got}, the pin says ${lock.sha256}. Refusing to use it.`);
    }
    const entries = readZip(vsix, Object.keys(WANTED));
    const files = {};
    for (const [inside, name] of Object.entries(WANTED)) {
      const data = entries.get(inside);
      if (!data) throw new Error(`${inside} is not in the archive`);
      files[name] = sha256(data);
    }
    if (args.has("--write-lock")) {
      lock.files = files;
      writeFileSync(lockPath, JSON.stringify(lock, null, 2) + "\n");
      console.log("surfer: lock file updated with the hashes of the extracted files");
    } else {
      for (const [name, hash] of Object.entries(files)) {
        if (lock.files?.[name] !== hash) throw new Error(`${name}: extracted hash ${hash} differs from the pin`);
      }
    }
    mkdirSync(outDir, { recursive: true });
    for (const [inside, name] of Object.entries(WANTED)) writeFileSync(join(outDir, name), entries.get(inside));
    console.log(`surfer ${lock.version}: wrote ${Object.keys(WANTED).join(", ")} to public/surfer`);
  } catch (e) {
    const message = `surfer: ${e instanceof Error ? e.message : String(e)}`;
    if (soft) {
      console.warn(`${message}\nsurfer: continuing without it; the waveform viewer will say it is missing. Retry: npm run fetch:surfer`);
      return;
    }
    console.error(message);
    process.exit(1);
  }
}

// Only run when executed directly, so tests can import `readZip`.
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  await main();
}
