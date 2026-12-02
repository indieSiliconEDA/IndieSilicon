//! `indie wave`: list and query signals in a VCD/FST waveform.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use indie_wave::{Radix, SummaryOptions, Waveform, Window};

use super::Ctx;

/// Inspect waveforms from simulation runs.
///
/// TARGET is a .vcd/.fst file, a run directory, or an operation name such as `sim`; by
/// default the latest `sim` run's waveform. Times take a unit (200ns, 1.5us); a bare number
/// counts ticks of the file's timescale.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie wave --list\n  \
indie wave --list count\n  \
indie wave -s tb_counter.count -s tb_counter.en --from 0 --to 200ns\n  \
indie wave runs/sim/20260101-120000 -s 'tb_counter.dut.*' --max-changes 20\n  \
indie --json wave waves.fst -s tb_counter.count --from 100ns --to 150ns")]
pub struct Args {
    /// Waveform file, run directory or operation name (default: the latest sim run).
    pub target: Option<PathBuf>,
    /// List signals (optionally only those matching FILTER: a substring, or a glob with `*`/`?`).
    #[arg(long, value_name = "FILTER", num_args = 0..=1, default_missing_value = "")]
    pub list: Option<String>,
    /// Signal to show (hierarchical name; `*`/`?` globs allowed). Repeatable.
    #[arg(short = 's', long = "signal", value_name = "NAME")]
    pub signals: Vec<String>,
    /// Window start (inclusive).
    #[arg(long, value_name = "TIME")]
    pub from: Option<String>,
    /// Window end (inclusive).
    #[arg(long, value_name = "TIME")]
    pub to: Option<String>,
    /// Most changes shown per signal (0 = no limit); the output says when it truncates.
    #[arg(long, default_value_t = 100, value_name = "N")]
    pub max_changes: usize,
    /// Number format for the text table: auto, bin, hex or dec.
    #[arg(long, default_value = "auto", value_name = "RADIX")]
    pub radix: Radix,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let path = resolve_target(&ctx.dir, args.target.as_deref())?;
    let mut wave = Waveform::open(&path)?;
    let info = wave.info();

    if let Some(filter) = &args.list {
        let filter = (!filter.is_empty()).then_some(filter.as_str());
        let signals = wave.signals(filter);
        if ctx.json {
            print_json(serde_json::json!({
                "ok": true, "file": path, "info": info,
                "count": signals.len(), "signals": signals,
            }));
        } else {
            println!(
                "{} ({}{}), {} of {} signal(s)",
                path.display(),
                info.format,
                info.timescale
                    .as_ref()
                    .map_or(String::new(), |t| format!(", timescale {t}")),
                signals.len(),
                info.signal_count
            );
            for s in &signals {
                let shape = match (s.encoding, &s.range) {
                    ("bits", Some(r)) => format!("{}{}", s.width, r),
                    ("bits", None) => s.width.to_string(),
                    (e, _) => e.to_string(),
                };
                println!("  {:<40} {:<10} {}", s.name, shape, s.kind);
            }
        }
        return Ok(true);
    }

    if args.signals.is_empty() {
        // Nothing to query: describe the file.
        let range = wave.time_range()?;
        if ctx.json {
            print_json(serde_json::json!({
                "ok": true, "file": path, "info": info,
                "start_fs": range.map(|r| r.0.fs()), "end_fs": range.map(|r| r.1.fs()),
            }));
        } else {
            println!("{}", path.display());
            println!("  format     {}", info.format);
            if let Some(t) = &info.timescale {
                println!("  timescale  {t}");
            }
            println!("  signals    {}", info.signal_count);
            if let Some((a, b)) = range {
                println!("  time       {a} .. {b}");
            }
            println!("  (use --list to see signals, -s NAME to show their changes)");
        }
        return Ok(true);
    }

    let from = args
        .from
        .as_deref()
        .map(|t| wave.parse_time(t))
        .transpose()?;
    let to = args.to.as_deref().map(|t| wave.parse_time(t)).transpose()?;
    if let (Some(f), Some(t)) = (from, to)
        && f > t
    {
        bail!("--from ({f}) is after --to ({t})");
    }

    if ctx.json {
        let signals = wave.values(&args.signals, from, to, args.max_changes)?;
        print_json(serde_json::json!({
            "ok": true, "file": path, "info": info,
            "window": { "from_fs": from.map(|t| t.fs()), "to_fs": to.map(|t| t.fs()) },
            "signals": signals,
        }));
    } else {
        let opts = SummaryOptions {
            max_rows: if args.max_changes == 0 {
                usize::MAX
            } else {
                args.max_changes
            },
            radix: args.radix,
        };
        print!(
            "{}",
            wave.summarize(&args.signals, Window { from, to }, &opts)?
        );
    }
    Ok(true)
}

fn print_json(v: serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
}

const WAVE_NAMES: [&str; 3] = ["waves.fst", "waves.vcd", "dump.vcd"];

/// Finds the waveform file to open (paths are relative to `-C <dir>`).
fn resolve_target(base: &Path, target: Option<&Path>) -> Result<PathBuf> {
    let Some(target) = target else {
        return latest_wave(base, "sim");
    };
    let joined = base.join(target);
    if joined.is_file() {
        return Ok(joined);
    }
    if joined.is_dir() {
        return wave_in_dir(&joined);
    }
    // A bare operation name: the latest run of that operation.
    if target.components().count() == 1
        && let Some(op) = target.to_str()
        && let Ok(p) = latest_wave(base, op)
    {
        return Ok(p);
    }
    bail!(
        "`{}` is not a waveform file, a run directory or an operation with a recorded run",
        target.display()
    )
}

/// The waveform of the most recent run of `op` in the project containing `base`.
fn latest_wave(base: &Path, op: &str) -> Result<PathBuf> {
    let project = indie_project::Project::discover(base)
        .context("no waveform given and not inside an indie project (pass a .vcd/.fst file)")?;
    let op_dir = project.runs_dir().join(op);
    let latest = std::fs::read_to_string(op_dir.join("latest")).with_context(|| {
        format!("no `{op}` run yet (run `indie {op}` first, or pass a waveform file)")
    })?;
    wave_in_dir(&op_dir.join(latest.trim()))
}

fn wave_in_dir(dir: &Path) -> Result<PathBuf> {
    for name in WAVE_NAMES {
        let p = dir.join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("vcd" | "fst")))
        .collect();
    found.sort();
    found.into_iter().next().with_context(|| {
        format!(
            "no waveform (.vcd/.fst) in {} (did the testbench call $dumpfile?)",
            dir.display()
        )
    })
}
