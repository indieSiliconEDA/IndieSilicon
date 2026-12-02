// Matching names from the elaboration index with names in a waveform.
//
// The index is rooted at the module slang elaborated from (`[sim] top`, a testbench, by default), and
// a simulation's waveform is rooted at the simulator's top. They are the same in the usual sim flow
// (`tb_counter.dut.count` on both sides). They differ when the waveform comes from somewhere else, for
// example a cocotb run rooted at the DUT (`counter.count`) while the index is rooted at the testbench.
// Matching then goes by the longest common tail of the path.

const parts = (p: string) => p.split(".");

/** How many trailing components two hierarchical names share. */
export function commonTail(a: string, b: string): number {
  const x = parts(a);
  const y = parts(b);
  let n = 0;
  while (n < x.length && n < y.length && x[x.length - 1 - n] === y[y.length - 1 - n]) n++;
  return n;
}

/**
 * The waveform names that are the signal at `indexPath`. An exact match wins. Otherwise the names
 * sharing the longest tail with it, provided that tail covers the signal and at least one instance
 * (two components). A bare leaf match is accepted only in the one case where it is evidence enough:
 * the waveform has a single candidate and either side's signal sits directly in its top scope
 * (`counter.count` against `tb.dut.count`), where the differing top name explains the mismatch.
 */
export function alignToWave(indexPath: string, waveNames: string[]): string[] {
  if (waveNames.includes(indexPath)) return [indexPath];
  let best = 0;
  let found: string[] = [];
  for (const w of waveNames) {
    const n = commonTail(indexPath, w);
    if (n > best) {
      best = n;
      found = [w];
    } else if (n === best && n > 0) {
      found.push(w);
    }
  }
  if (best === 0) return [];
  if (best >= 2) return found;
  const atTopScope = (p: string) => parts(p).length === 2;
  return waveNames.length === 1 && (atTopScope(indexPath) || atTopScope(found[0]!)) ? found : [];
}

/** The last component of a hierarchical name. */
export const leafOf = (path: string) => path.slice(path.lastIndexOf(".") + 1);
