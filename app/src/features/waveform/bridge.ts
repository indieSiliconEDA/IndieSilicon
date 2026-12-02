// The waveform feature's Tauri bridge. Like the agent feature's, it lives inside the feature (the
// shell's `ipc/bridge.ts` is frozen), validates what Rust returns, and can be swapped in tests
// with `setWaveformBridge`.

import { convertFileSrc, invoke } from "@tauri-apps/api/core";

/** The URI scheme Rust serves waveforms from (`app/src-tauri/src/waveform.rs`). */
export const WAVEFORM_SCHEME = "indiewave";

/** A waveform file the viewer may fetch, as `waveform_open` returns it. */
export interface WaveformFile {
  token: string;
  name: string;
  /** Relative to the project root, forward slashes. */
  rel: string;
  size: number;
  format: "vcd" | "fst";
  /** `1ps`; a tick of the file is this long. Missing when the header declares none. */
  timescale?: string;
}

export interface WaveformBridge {
  /** Registers a VCD/FST of the open project (absolute or project-relative path). */
  open(root: string, path: string): Promise<WaveformFile>;
  /** Hierarchical names of the signals called `name` in a registered file. */
  findSignals(file: WaveformFile, name: string): Promise<string[]>;
  /** The top-level scope's own signals (the testbench ports), what the viewer shows when it opens. */
  topSignals(file: WaveformFile): Promise<string[]>;
  /** The URL the viewer fetches the file from. */
  urlFor(file: WaveformFile): string;
  /** Whether the vendored Surfer build is present (`npm run fetch:surfer`). */
  viewerAvailable(): Promise<boolean>;
}

export function parseWaveformFile(v: unknown): WaveformFile {
  const o = v as Record<string, unknown> | null;
  if (!o || typeof o !== "object") throw new Error("waveform_open: expected an object");
  const str = (k: string) => {
    if (typeof o[k] !== "string") throw new Error(`waveform_open.${k}: expected a string`);
    return o[k] as string;
  };
  const format = str("format");
  if (format !== "vcd" && format !== "fst") throw new Error(`waveform_open.format: unexpected "${format}"`);
  if (typeof o["size"] !== "number") throw new Error("waveform_open.size: expected a number");
  const timescale = o["timescale"];
  if (timescale !== undefined && typeof timescale !== "string") throw new Error("waveform_open.timescale: expected a string");
  return { token: str("token"), name: str("name"), rel: str("rel"), size: o["size"], format, ...(timescale ? { timescale } : {}) };
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriWaveformBridge: WaveformBridge = {
  open: async (root, path) => parseWaveformFile(await call("waveform_open", { root, path })),
  findSignals: async (file, name) => {
    const r = await call("waveform_find_signals", { token: file.token, name });
    if (!Array.isArray(r) || r.some((x) => typeof x !== "string")) throw new Error("waveform_find_signals: expected a list of names");
    return r as string[];
  },
  topSignals: async (file) => {
    const r = await call("waveform_top_signals", { token: file.token });
    if (!Array.isArray(r) || r.some((x) => typeof x !== "string")) throw new Error("waveform_top_signals: expected a list of names");
    return r as string[];
  },
  // `convertFileSrc` gives `indiewave://localhost/<encoded>` (`http://indiewave.localhost/...` on Windows).
  urlFor: (file) => convertFileSrc(`${file.token}/${file.name}`, WAVEFORM_SCHEME),
  viewerAvailable: async () => {
    try {
      const r = await fetch(VIEWER_WASM, { method: "HEAD" });
      // A dev server answers unknown paths with index.html (200); check the type too.
      return r.ok && !(r.headers.get("content-type") ?? "").includes("text/html");
    } catch {
      return false;
    }
  },
};

/** Where the viewer's host page and its WebAssembly module are served from (app/public/surfer). */
export const VIEWER_URL = "/surfer/index.html";
export const VIEWER_WASM = "/surfer/surfer_bg.wasm";

let current: WaveformBridge = tauriWaveformBridge;

export const waveformBridge: WaveformBridge = {
  open: (r, p) => current.open(r, p),
  findSignals: (f, n) => current.findSignals(f, n),
  topSignals: (f) => current.topSignals(f),
  urlFor: (f) => current.urlFor(f),
  viewerAvailable: () => current.viewerAvailable(),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setWaveformBridge(b: WaveformBridge): WaveformBridge {
  const prev = current;
  current = b;
  return prev;
}
