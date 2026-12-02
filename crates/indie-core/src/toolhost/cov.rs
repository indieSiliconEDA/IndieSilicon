//! The `read_coverage` tool: per-file line coverage and the uncovered lines of one file, from
//! the `coverage.json` a Verilator simulation run writes (`simulate` with `coverage: true`).

use std::path::Path;

use indie_toolhost::ToolResult;
use indie_tools::coverage::{Coverage, FileCoverage};
use serde::Deserialize;
use serde_json::{Value, json};

use super::files::resolve;
use super::ops::{display_path, locate_run};
use super::util::{MAX_OUTPUT_BYTES, cap_with_marker, clip_line, parse_input, truncation_marker};
use crate::Workspace;

const DEFAULT_SOURCE_LINES: u32 = 40;
const MAX_SOURCE_LINES: u32 = 200;
const MAX_FILES_LISTED: usize = 100;
/// Source files larger than this are not excerpted.
const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadCoverageInput {
    op: Option<String>,
    run_id: Option<String>,
    file: Option<String>,
    max_lines: Option<u32>,
}

pub(super) fn read_coverage(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ReadCoverageInput = match parse_input("read_coverage", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let max_lines = match args.max_lines {
        None => DEFAULT_SOURCE_LINES,
        Some(n) if (1..=MAX_SOURCE_LINES).contains(&n) => n,
        Some(_) => {
            return ToolResult::error(format!(
                "invalid input for 'read_coverage': max_lines must be between 1 and {MAX_SOURCE_LINES}"
            ));
        }
    } as usize;
    let op = args.op.as_deref().unwrap_or("sim");
    let (dir, id) = match locate_run(ws, op, args.run_id.as_deref()) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let rel_dir = format!("runs/{op}/{id}");
    let json_path = dir.join("coverage.json");
    let text = match std::fs::read_to_string(&json_path) {
        Ok(t) => t,
        Err(_) => {
            return ToolResult::error(format!(
                "{rel_dir} has no coverage data. Run `simulate` with coverage=true (coverage \
                 needs [sim] simulator = \"verilator\"), then read the new run"
            ));
        }
    };
    let cov: Coverage = match serde_json::from_str(&text) {
        Ok(c) => c,
        Err(e) => {
            return ToolResult::error(format!("{rel_dir}/coverage.json is not valid: {e}"));
        }
    };
    let result = match &args.file {
        None => summary(ws, &cov, &rel_dir),
        Some(f) => one_file(ws, &cov, &rel_dir, f, max_lines),
    };
    match result {
        Ok((text, data)) => ToolResult::ok(cap_with_marker(
            text.trim_end(),
            usize::MAX,
            MAX_OUTPUT_BYTES,
        ))
        .with_data(data),
        Err(e) => e,
    }
}

fn rel_name(ws: &Workspace, f: &FileCoverage) -> String {
    display_path(ws, &f.path.to_string_lossy()).replace('\\', "/")
}

fn summary(ws: &Workspace, cov: &Coverage, rel_dir: &str) -> Result<(String, Value), ToolResult> {
    let mut files: Vec<&FileCoverage> = cov.files.iter().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut text = format!(
        "coverage of {rel_dir}: {:.1}% ({}/{} instrumented lines hit, {} file(s))\n\
         Instrumentation covers lines, branches and signal toggles; a signal declaration line \
         counts as hit only if the signal toggled.\n",
        cov.total_pct,
        cov.lines_hit(),
        cov.lines_found(),
        files.len()
    );
    for f in files.iter().take(MAX_FILES_LISTED) {
        text.push_str(&format!(
            "  {}  {:.1}%  {}/{}\n",
            rel_name(ws, f),
            f.line_pct,
            f.lines_hit(),
            f.lines_found()
        ));
    }
    if files.len() > MAX_FILES_LISTED {
        text.push_str(&format!(
            "  {}\n",
            truncation_marker(files.len() - MAX_FILES_LISTED)
        ));
    }
    text.push_str("Pass `file` to see the uncovered lines of one of these files.\n");
    let data = json!({
        "run": rel_dir,
        "total_pct": cov.total_pct,
        "lines_found": cov.lines_found(),
        "lines_hit": cov.lines_hit(),
        "files": files.iter().map(|f| json!({
            "path": rel_name(ws, f),
            "line_pct": f.line_pct,
            "lines_found": f.lines_found(),
            "lines_hit": f.lines_hit(),
        })).collect::<Vec<_>>(),
    });
    Ok((text, data))
}

fn one_file(
    ws: &Workspace,
    cov: &Coverage,
    rel_dir: &str,
    file: &str,
    max_lines: usize,
) -> Result<(String, Value), ToolResult> {
    let (full, rel) = resolve(ws, file)?;
    let entry = cov.files.iter().find(|f| rel_name(ws, f) == rel);
    let Some(entry) = entry else {
        let known: Vec<String> = cov.files.iter().map(|f| rel_name(ws, f)).collect();
        return Err(ToolResult::error(format!(
            "no coverage for '{rel}' in {rel_dir}. Files with coverage: {}",
            if known.is_empty() {
                "none".to_string()
            } else {
                known.join(", ")
            }
        )));
    };
    let uncovered: Vec<u32> = entry
        .lines
        .iter()
        .filter(|(_, hits)| **hits == 0)
        .map(|(l, _)| *l)
        .collect();
    let mut text = format!(
        "{rel}: {:.1}% ({}/{} instrumented lines hit) in {rel_dir}\n",
        entry.line_pct,
        entry.lines_hit(),
        entry.lines_found()
    );
    if uncovered.is_empty() {
        text.push_str("every instrumented line was hit\n");
    } else {
        text.push_str(&format!(
            "uncovered lines ({}): {}\n",
            uncovered.len(),
            ranges(&uncovered)
        ));
        if let Some(source) = read_source(&full) {
            let lines: Vec<&str> = source.lines().collect();
            for l in uncovered.iter().take(max_lines) {
                let src = lines.get(*l as usize - 1).copied().unwrap_or("");
                text.push_str(&format!("  {l:>5} | {}\n", clip_line(src.trim_end(), 200)));
            }
            if uncovered.len() > max_lines {
                text.push_str(&format!(
                    "  {} (raise `max_lines`)\n",
                    truncation_marker(uncovered.len() - max_lines)
                ));
            }
        }
    }
    let data = json!({
        "run": rel_dir,
        "path": rel,
        "line_pct": entry.line_pct,
        "lines_found": entry.lines_found(),
        "lines_hit": entry.lines_hit(),
        "uncovered_lines": uncovered,
    });
    Ok((text, data))
}

fn read_source(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SOURCE_BYTES {
        return None;
    }
    std::fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `[3, 4, 5, 9]` -> `3-5, 9`.
fn ranges(lines: &[u32]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let start = lines[i];
        let mut end = start;
        while i + 1 < lines.len() && lines[i + 1] == end + 1 {
            i += 1;
            end = lines[i];
        }
        out.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
        i += 1;
    }
    out.join(", ")
}

#[cfg(test)]
mod tests {
    use super::ranges;

    #[test]
    fn consecutive_lines_collapse_into_ranges() {
        assert_eq!(ranges(&[3, 4, 5, 9, 11, 12]), "3-5, 9, 11-12");
        assert_eq!(ranges(&[7]), "7");
        assert_eq!(ranges(&[]), "");
    }
}
