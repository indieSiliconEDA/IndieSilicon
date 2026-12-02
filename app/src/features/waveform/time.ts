// Times for the viewer. Surfer's cursor and viewport commands take whole ticks of the waveform's
// own timescale (a file with `$timescale 1ps` counts in picoseconds), but people think in `200ns`.
// All arithmetic is in BigInt femtoseconds, so nothing is rounded on the way.

const UNIT_FS: Record<string, bigint> = {
  fs: 1n,
  ps: 1_000n,
  ns: 1_000_000n,
  us: 1_000_000_000n,
  ms: 1_000_000_000_000n,
  s: 1_000_000_000_000_000n,
};

/** The length of one tick in femtoseconds. `1ps`, `10 ns` and `100us` are valid; undefined means 1ns (what `indie wave` assumes). */
export function tickFemtoseconds(timescale: string | undefined | null): bigint {
  if (!timescale) return UNIT_FS["ns"]!;
  const m = /^\s*(\d+)\s*(fs|ps|ns|us|ms|s)\s*$/.exec(timescale);
  if (!m) throw new Error(`unrecognised timescale "${timescale}"`);
  const n = BigInt(m[1]!);
  if (n === 0n) throw new Error(`unrecognised timescale "${timescale}"`);
  return n * UNIT_FS[m[2]!]!;
}

/**
 * Turns text such as `200ns`, `1.5 us` or `1200` into ticks. A bare number is already ticks.
 * Throws a readable error for anything else, or when the time is not a whole number of ticks
 * (`1500ps` in a 1ns file is 1.5 ticks).
 */
export function parseTimeToTicks(text: string, timescale: string | undefined | null): bigint {
  const m = /^\s*(\d+)(?:\.(\d+))?\s*(fs|ps|ns|us|ms|s)?\s*$/i.exec(text);
  if (!m) throw new Error(`"${text.trim()}" is not a time; try 200ns, 1.5us or a tick count`);
  const whole = BigInt(m[1]!);
  const frac = m[2] ?? "";
  const unit = m[3]?.toLowerCase();
  if (!unit) {
    if (frac) throw new Error("a tick count must be a whole number");
    return whole;
  }
  const scale = 10n ** BigInt(frac.length);
  const numerator = (whole * scale + (frac ? BigInt(frac) : 0n)) * UNIT_FS[unit]!;
  const denominator = scale * tickFemtoseconds(timescale);
  if (numerator % denominator !== 0n) {
    throw new Error(`${text.trim()} is not a whole number of ticks (one tick is ${timescale ?? "1ns"})`);
  }
  return numerator / denominator;
}

/** Ticks as people read them: the largest unit that divides the time exactly (2000 ticks of 1ps is 2ns, 1200 is 1200ps). */
export function formatTicks(ticks: bigint, timescale: string | undefined | null): string {
  const fs = ticks * tickFemtoseconds(timescale);
  const order: [string, bigint][] = [
    ["s", UNIT_FS["s"]!],
    ["ms", UNIT_FS["ms"]!],
    ["us", UNIT_FS["us"]!],
    ["ns", UNIT_FS["ns"]!],
    ["ps", UNIT_FS["ps"]!],
    ["fs", 1n],
  ];
  if (fs === 0n) return "0";
  for (const [name, size] of order) {
    if (fs % size === 0n) return `${fs / size}${name}`;
  }
  return `${fs}fs`;
}
