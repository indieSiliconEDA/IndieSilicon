//! The waveform tools: `list_signals` and `read_waveform`, on `indie-wave`.
//!
//! A waveform is chosen either by run (`op`, optionally `run_id`: the latest run of that
//! operation, default `sim`) or by project-relative `path` to a `.vcd`/`.fst` file. Both go
//! through the same containment and secret-path checks as `read_file`.

use std::path::{Path, PathBuf};

use indie_toolhost::{CancelToken, ToolResult};
use indie_wave::{Radix, SummaryOptions, Waveform, Window};
use serde::Deserialize;
use serde_json::{Value, json};
use walkdir::WalkDir;

use super::files::resolve;
use super::ops::locate_run;
use super::util::{MAX_OUTPUT_BYTES, cap_with_marker, parse_input, truncation_marker};
use crate::Workspace;

/// Waveform files above this size are refused: a query decodes the value data in memory.
const MAX_WAVE_BYTES: u64 = 512 * 1024 * 1024;
const DEFAULT_SIGNAL_LIMIT: u32 = 100;
const MAX_SIGNAL_LIMIT: u32 = 500;
const MAX_QUERY_SIGNALS: usize = 32;
const DEFAULT_ROWS: u32 = 40;
const MAX_ROWS: u32 = 200;
/// How many other waveforms in the same run are named in the output.
const MAX_OTHERS: usize = 8;
/// How deep below a run directory waveforms are looked for (`sim_build/x.fst`,
/// `bmc/engine_0/trace.vcd`, `work/strategies/<partition>/sby/.../engine_0/trace.vcd`).
const SEARCH_DEPTH: usize = 12;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListSignalsInput {
    op: Option<String>,
    run_id: Option<String>,
    path: Option<String>,
    filter: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadWaveformInput {
    op: Option<String>,
    run_id: Option<String>,
    path: Option<String>,
    signals: Vec<String>,
    from: Option<String>,
    to: Option<String>,
    max_rows: Option<u32>,
    radix: Option<String>,
}

/// An opened waveform and where it came from.
pub(super) struct Opened {
    pub wave: Waveform,
    /// Project-relative, '/'-separated.
    pub rel: String,
    /// Other waveforms in the same run (project-relative), for the output.
    others: Vec<String>,
}

pub(super) fn list_signals(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    let args: ListSignalsInput = match parse_input("list_signals", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let limit = match args.limit {
        None => DEFAULT_SIGNAL_LIMIT,
        Some(l) if (1..=MAX_SIGNAL_LIMIT).contains(&l) => l,
        Some(_) => {
            return ToolResult::error(format!(
                "invalid input for 'list_signals': limit must be between 1 and {MAX_SIGNAL_LIMIT}"
            ));
        }
    } as usize;
    if args.filter.as_ref().is_some_and(|f| f.len() > 200) {
        return ToolResult::error("invalid input for 'list_signals': filter is too long");
    }
    let mut opened = match open_wave(
        ws,
        args.op.as_deref(),
        args.run_id.as_deref(),
        args.path.as_deref(),
    ) {
        Ok(o) => o,
        Err(e) => return e,
    };
    if cancel.is_cancelled() {
        return ToolResult::error("cancelled");
    }
    let info = opened.wave.info();
    let all = opened.wave.signals(args.filter.as_deref());
    let range = match opened.wave.time_range() {
        Ok(r) => r,
        Err(e) => return ToolResult::error(format!("{}: {e}", opened.rel)),
    };

    let mut text = format!(
        "waveform: {} ({}{}, {} signals, {})\n",
        opened.rel,
        info.format,
        info.timescale
            .as_ref()
            .map_or(String::new(), |t| format!(", timescale {t}")),
        info.signal_count,
        range.map_or("no value changes".to_string(), |(a, b)| format!(
            "changes from {a} to {b}"
        )),
    );
    text.push_str(&others_line(&opened.others));
    match &args.filter {
        Some(f) if !f.is_empty() => text.push_str(&format!(
            "signals matching '{f}': {} of {}\n",
            all.len(),
            info.signal_count
        )),
        _ => text.push_str(&format!("signals: {}\n", all.len())),
    }
    for s in all.iter().take(limit) {
        text.push_str(&format!(
            "  {}{} {} {}\n",
            s.name,
            s.range.as_ref().map_or(String::new(), |r| format!(" {r}")),
            s.kind,
            if s.encoding == "bits" {
                format!("{} bit(s)", s.width)
            } else {
                s.encoding.to_string()
            }
        ));
    }
    if all.len() > limit {
        text.push_str(&format!(
            "{} (narrow `filter` or raise `limit`)\n",
            truncation_marker(all.len() - limit)
        ));
    }
    if all.is_empty() {
        text.push_str("  (none: try a shorter filter, or a glob such as '*.count')\n");
    }
    let data = json!({
        "file": opened.rel,
        "format": info.format,
        "timescale": info.timescale,
        "signal_count": info.signal_count,
        "time_range_fs": range.map(|(a, b)| json!([a.fs(), b.fs()])),
        "matched": all.len(),
        "signals": all.iter().take(limit).collect::<Vec<_>>(),
    });
    ToolResult::ok(cap_with_marker(
        text.trim_end(),
        usize::MAX,
        MAX_OUTPUT_BYTES,
    ))
    .with_data(data)
}

pub(super) fn read_waveform(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    let args: ReadWaveformInput = match parse_input("read_waveform", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args.signals.is_empty() || args.signals.len() > MAX_QUERY_SIGNALS {
        return ToolResult::error(format!(
            "invalid input for 'read_waveform': give 1 to {MAX_QUERY_SIGNALS} signal names \
             (use list_signals to find them; '*' and '?' work as wildcards)"
        ));
    }
    if args.signals.iter().any(|s| s.is_empty() || s.len() > 300) {
        return ToolResult::error(
            "invalid input for 'read_waveform': a signal name must be 1 to 300 characters",
        );
    }
    let rows = match args.max_rows {
        None => DEFAULT_ROWS,
        Some(r) if (1..=MAX_ROWS).contains(&r) => r,
        Some(_) => {
            return ToolResult::error(format!(
                "invalid input for 'read_waveform': max_rows must be between 1 and {MAX_ROWS}"
            ));
        }
    } as usize;
    let radix = match args.radix.as_deref().map(str::parse::<Radix>) {
        None => Radix::Auto,
        Some(Ok(r)) => r,
        Some(Err(e)) => {
            return ToolResult::error(format!("invalid input for 'read_waveform': {e}"));
        }
    };
    let mut opened = match open_wave(
        ws,
        args.op.as_deref(),
        args.run_id.as_deref(),
        args.path.as_deref(),
    ) {
        Ok(o) => o,
        Err(e) => return e,
    };
    if cancel.is_cancelled() {
        return ToolResult::error("cancelled");
    }
    let parse =
        |label: &str, text: &Option<String>| -> Result<Option<indie_wave::Time>, ToolResult> {
            match text {
            None => Ok(None),
            Some(t) => opened.wave.parse_time(t).map(Some).map_err(|e| {
                ToolResult::error(format!(
                    "invalid input for 'read_waveform': `{label}`: {e} (examples: '200ns', '1.5us')"
                ))
            }),
        }
        };
    let window = match (parse("from", &args.from), parse("to", &args.to)) {
        (Ok(from), Ok(to)) => Window { from, to },
        (Err(e), _) | (_, Err(e)) => return e,
    };
    if let (Some(a), Some(b)) = (window.from, window.to)
        && a > b
    {
        return ToolResult::error("invalid input for 'read_waveform': `from` is after `to`");
    }
    let options = SummaryOptions {
        max_rows: rows,
        radix,
    };
    let table = match opened.wave.summarize(&args.signals, window, &options) {
        Ok(t) => t,
        Err(e) => return ToolResult::error(format!("{}: {e}", opened.rel)),
    };
    let mut text = format!("waveform: {}\n", opened.rel);
    text.push_str(&others_line(&opened.others));
    text.push_str(&table);
    let data = json!({
        "file": opened.rel,
        "signals": args.signals,
        "from_fs": window.from.map(|t| t.fs()),
        "to_fs": window.to.map(|t| t.fs()),
    });
    ToolResult::ok(cap_with_marker(
        text.trim_end(),
        usize::MAX,
        MAX_OUTPUT_BYTES,
    ))
    .with_data(data)
}

fn others_line(others: &[String]) -> String {
    if others.is_empty() {
        return String::new();
    }
    let shown: Vec<&str> = others.iter().take(MAX_OTHERS).map(String::as_str).collect();
    let more = if others.len() > MAX_OTHERS {
        format!(", and {} more", others.len() - MAX_OTHERS)
    } else {
        String::new()
    };
    format!(
        "other waveforms in this run (pass one as `path`): {}{more}\n",
        shown.join(", ")
    )
}

/// Finds and opens the requested waveform.
pub(super) fn open_wave(
    ws: &Workspace,
    op: Option<&str>,
    run_id: Option<&str>,
    path: Option<&str>,
) -> Result<Opened, ToolResult> {
    if path.is_some() && (op.is_some() || run_id.is_some()) {
        return Err(ToolResult::error(
            "give either `path` (a .vcd/.fst file) or `op`/`run_id` (a recorded run), not both",
        ));
    }
    let (file, rel, others) = match path {
        Some(p) => {
            let (full, rel) = resolve(ws, p)?;
            (full, rel, Vec::new())
        }
        None => {
            let op = op.unwrap_or("sim");
            let (dir, id) = locate_run(ws, op, run_id)?;
            let rel_dir = format!("runs/{op}/{id}");
            let mut found = find_waveforms(&dir);
            if found.is_empty() {
                return Err(ToolResult::error(format!(
                    "no waveform (.vcd/.fst) in {rel_dir}. A simulation needs $dumpfile/$dumpvars \
                     in its testbench; cocotb tests need `waves = true` under [test]; failing \
                     formal checks write a trace.vcd"
                )));
            }
            let rels: Vec<String> = found
                .iter()
                .map(|f| {
                    let tail = f.strip_prefix(&dir).unwrap_or(f);
                    format!("{rel_dir}/{}", tail.to_string_lossy().replace('\\', "/"))
                })
                .collect();
            let first = found.remove(0);
            (first, rels[0].clone(), rels[1..].to_vec())
        }
    };
    let ext_ok = file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vcd") || e.eq_ignore_ascii_case("fst"));
    if !ext_ok {
        return Err(ToolResult::error(format!(
            "'{rel}' is not a waveform: only .vcd and .fst files are supported"
        )));
    }
    let meta = std::fs::metadata(&file)
        .map_err(|_| ToolResult::error(format!("no such waveform file: '{rel}'")))?;
    if !meta.is_file() {
        return Err(ToolResult::error(format!("'{rel}' is not a file")));
    }
    if meta.len() > MAX_WAVE_BYTES {
        return Err(ToolResult::error(format!(
            "'{rel}' is {} MB, over the {} MB limit for waveform queries",
            meta.len() / (1024 * 1024),
            MAX_WAVE_BYTES / (1024 * 1024)
        )));
    }
    let wave = Waveform::open(&file).map_err(|e| ToolResult::error(format!("'{rel}': {e}")))?;
    Ok(Opened { wave, rel, others })
}

/// Waveform files under a run directory, the conventional names first, then by path.
/// Symlinks are not followed.
fn find_waveforms(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = WalkDir::new(dir)
        .max_depth(SEARCH_DEPTH)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("vcd") || e.eq_ignore_ascii_case("fst"))
        })
        .collect();
    let rank = |p: &PathBuf| {
        let conventional = p.parent() == Some(dir)
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| matches!(n, "waves.fst" | "waves.vcd" | "dump.vcd"));
        usize::from(!conventional)
    };
    found.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    found
}
