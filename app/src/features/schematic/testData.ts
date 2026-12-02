// Test helper: the fixtures in `fixtures/` as parsed data. The netlists are real Yosys `write_json`
// output of the schematic pass; the indexes are written by a Rust test from them (see
// `app/src-tauri/src/schematic.rs`). Only tests import this file.

import { parseData, parseIndex } from "./parse.ts";
import type { SchematicData } from "./types.ts";

const files = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });

function fixture(name: string): unknown {
  const v = files[`./fixtures/${name}`];
  if (v === undefined) throw new Error(`missing fixture ${name}`);
  return v;
}

/** The counter template: one module, an adder, two muxes and a register. */
export const counterData = (): SchematicData => parseData({ index: fixture("counter.index.json"), netlist: fixture("counter.netlist.json") });

/** A wrapper `wrap` that instantiates `counter` (parametrised, so Yosys renames the module). */
export const wrapData = (): SchematicData => parseData({ index: fixture("wrap.index.json"), netlist: fixture("wrap.netlist.json") });

/** The whole `schematic_generate` response (record and counter data), as Rust serialises it. */
export const generatedFixture = (): unknown => fixture("generated.json");

export const rawIndex = (name: "counter" | "wrap") => parseIndex(fixture(`${name}.index.json`));
