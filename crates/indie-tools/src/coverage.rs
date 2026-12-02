//! Verilator coverage: parses the lcov `.info` file written by
//! `verilator_coverage --write-info` into a per-file, per-line hit map.
//!
//! Verilator emits only `SF:` / `DA:` / `end_of_record` lines. Line and toggle points are both
//! reported as `DA:<line>,<hits>` (toggle points sit on the signal declaration line). Other
//! lcov record types (`FN`, `BRDA`, `LF`, `LH`, ...) are ignored, and the counts are always
//! recomputed from the `DA` lines.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diag::PathMapper;

/// Hit counts for one source file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileCoverage {
    /// Host path.
    pub path: PathBuf,
    /// Instrumented line number to hit count. Zero means the line was never hit.
    pub lines: BTreeMap<u32, u64>,
    /// Percentage (0 to 100) of instrumented lines with at least one hit.
    pub line_pct: f64,
}

impl FileCoverage {
    fn new(path: PathBuf, lines: BTreeMap<u32, u64>) -> Self {
        let mut f = Self {
            path,
            lines,
            line_pct: 0.0,
        };
        f.line_pct = pct(f.lines_hit(), f.lines_found());
        f
    }

    /// Instrumented lines.
    pub fn lines_found(&self) -> usize {
        self.lines.len()
    }

    /// Instrumented lines hit at least once.
    pub fn lines_hit(&self) -> usize {
        self.lines.values().filter(|h| **h > 0).count()
    }
}

/// Coverage of one simulation run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    pub files: Vec<FileCoverage>,
    /// Hit lines over instrumented lines across all files (0 when nothing is instrumented).
    pub total_pct: f64,
}

impl Coverage {
    pub fn new(files: Vec<FileCoverage>) -> Self {
        let mut c = Self {
            files,
            total_pct: 0.0,
        };
        c.recompute();
        c
    }

    pub fn lines_found(&self) -> usize {
        self.files.iter().map(FileCoverage::lines_found).sum()
    }

    pub fn lines_hit(&self) -> usize {
        self.files.iter().map(FileCoverage::lines_hit).sum()
    }

    /// Drops files for which `drop` returns true (e.g. the testbench) and updates the total.
    pub fn remove_files(&mut self, drop: impl Fn(&Path) -> bool) {
        self.files.retain(|f| !drop(&f.path));
        self.recompute();
    }

    fn recompute(&mut self) {
        self.total_pct = pct(self.lines_hit(), self.lines_found());
    }

    /// The compact form stored in `metrics.coverage` (no per-line data).
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "total_pct": self.total_pct,
            "lines_found": self.lines_found(),
            "lines_hit": self.lines_hit(),
            "files": self.files.iter().map(|f| serde_json::json!({
                "path": f.path,
                "line_pct": f.line_pct,
                "lines_found": f.lines_found(),
                "lines_hit": f.lines_hit(),
            })).collect::<Vec<_>>(),
        })
    }
}

fn pct(hit: usize, found: usize) -> f64 {
    if found == 0 {
        return 0.0;
    }
    // One decimal is plenty for a gutter or a table, and keeps the JSON readable.
    (hit as f64 * 1000.0 / found as f64).round() / 10.0
}

/// Parses lcov text. `map_path` turns a path printed by the tool (a WSL or container path,
/// or one relative to the compile directory) into a host path. Files that appear in several
/// records are merged by summing hit counts per line. Files come out in first-seen order.
pub fn parse_lcov(text: &str, map_path: PathMapper<'_>) -> Coverage {
    let mut order: Vec<PathBuf> = Vec::new();
    let mut by_path: BTreeMap<PathBuf, BTreeMap<u32, u64>> = BTreeMap::new();
    let mut current: Option<PathBuf> = None;

    for line in text.lines() {
        let line = line.trim();
        if let Some(sf) = line.strip_prefix("SF:") {
            let path = map_path(sf.trim());
            if !by_path.contains_key(&path) {
                order.push(path.clone());
                by_path.insert(path.clone(), BTreeMap::new());
            }
            current = Some(path);
        } else if line == "end_of_record" {
            current = None;
        } else if let Some(da) = line.strip_prefix("DA:") {
            let Some(path) = &current else { continue };
            // `DA:<line>,<hits>[,<checksum>]`
            let mut parts = da.split(',');
            let (Some(n), Some(h)) = (parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(n), Ok(h)) = (n.trim().parse::<u32>(), h.trim().parse::<u64>()) else {
                continue;
            };
            let slot = by_path
                .entry(path.clone())
                .or_default()
                .entry(n)
                .or_insert(0);
            *slot = slot.saturating_add(h);
        }
    }

    Coverage::new(
        order
            .into_iter()
            .map(|p| {
                let lines = by_path.remove(&p).unwrap_or_default();
                FileCoverage::new(p, lines)
            })
            .collect(),
    )
}

/// A per-file percentage table for terminals. `display` shortens each path for display.
pub fn format_table(cov: &Coverage, display: &dyn Fn(&Path) -> String) -> String {
    let rows: Vec<(String, String, String)> = cov
        .files
        .iter()
        .map(|f| {
            (
                display(&f.path),
                format!("{:.1}%", f.line_pct),
                format!("{}/{}", f.lines_hit(), f.lines_found()),
            )
        })
        .collect();
    let total = (
        "total".to_string(),
        format!("{:.1}%", cov.total_pct),
        format!("{}/{}", cov.lines_hit(), cov.lines_found()),
    );
    let w_name = rows
        .iter()
        .chain([&total])
        .map(|r| r.0.chars().count())
        .max()
        .unwrap_or(0)
        .max("file".len());
    let w_pct = rows
        .iter()
        .chain([&total])
        .map(|r| r.1.len())
        .max()
        .unwrap_or(0)
        .max("lines".len());
    let mut out = format!("{:<w_name$}  {:>w_pct$}  hit\n", "file", "lines");
    for r in &rows {
        out.push_str(&format!("{:<w_name$}  {:>w_pct$}  {}\n", r.0, r.1, r.2));
    }
    out.push_str(&format!(
        "{}\n{:<w_name$}  {:>w_pct$}  {}\n",
        "-".repeat(w_name + w_pct + 8),
        total.0,
        total.1,
        total.2
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wsl_map(p: &str) -> PathBuf {
        PathBuf::from(p.replace("/mnt/f/", "F:/"))
    }

    #[test]
    fn parses_multiple_files_with_zero_hit_lines_and_wsl_paths() {
        let text = include_str!("../tests/fixtures/coverage_wsl.info");
        let c = parse_lcov(text, &wsl_map);
        assert_eq!(c.files.len(), 2, "{c:#?}");

        let counter = &c.files[0];
        assert_eq!(counter.path, Path::new("F:/proj/rtl/counter.v"));
        assert_eq!(counter.lines.len(), 9);
        assert_eq!(counter.lines[&6], 43);
        assert_eq!(counter.lines[&9], 0, "zero-hit line is kept");
        assert_eq!(counter.lines_hit(), 8);
        assert!(
            (counter.line_pct - 88.9).abs() < 1e-9,
            "{}",
            counter.line_pct
        );

        let tb = &c.files[1];
        assert_eq!(tb.path, Path::new("F:/proj/tb/tb_counter.v"));
        assert_eq!(tb.lines.len(), 23);
        assert_eq!(tb.lines_hit(), 16);

        // 8 + 16 hit of 9 + 23 instrumented.
        assert_eq!(c.lines_found(), 32);
        assert_eq!(c.lines_hit(), 24);
        assert!((c.total_pct - 75.0).abs() < 1e-9, "{}", c.total_pct);
    }

    #[test]
    fn repeated_records_merge_and_junk_is_ignored() {
        let text = "TN:\nSF:/a.v\nFN:3,top\nDA:1,2\nDA:2,0\nDA:oops\nDA:3,x\nLF:2\nLH:1\nBRDA:1,0,0,1\nend_of_record\n\
                    SF:/b.v\nDA:5,0,abcdef\nend_of_record\n\
                    SF:/a.v\nDA:1,3\nDA:2,1\nend_of_record\n";
        let c = parse_lcov(text, &|p: &str| PathBuf::from(p));
        assert_eq!(c.files.len(), 2);
        assert_eq!(c.files[0].path, Path::new("/a.v"));
        assert_eq!(c.files[0].lines[&1], 5);
        assert_eq!(c.files[0].lines[&2], 1);
        assert_eq!(c.files[0].line_pct, 100.0);
        assert_eq!(c.files[1].lines[&5], 0);
        assert_eq!(c.files[1].line_pct, 0.0);
    }

    #[test]
    fn da_outside_a_record_and_empty_input_are_harmless() {
        let c = parse_lcov("DA:1,1\n", &|p: &str| PathBuf::from(p));
        assert!(c.files.is_empty());
        assert_eq!(c.total_pct, 0.0);
        assert_eq!(parse_lcov("", &|p: &str| PathBuf::from(p)).files.len(), 0);
    }

    #[test]
    fn removing_files_updates_the_total() {
        let text = include_str!("../tests/fixtures/coverage_wsl.info");
        let mut c = parse_lcov(text, &wsl_map);
        c.remove_files(|p| p.ends_with("tb_counter.v"));
        assert_eq!(c.files.len(), 1);
        assert!((c.total_pct - 88.9).abs() < 1e-9);
    }

    #[test]
    fn json_round_trips_and_summary_has_no_line_maps() {
        let c = parse_lcov(
            include_str!("../tests/fixtures/coverage_wsl.info"),
            &wsl_map,
        );
        let back: Coverage = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        let s = c.summary();
        assert_eq!(s["files"].as_array().unwrap().len(), 2);
        assert!(s["files"][0].get("lines").is_none());
        assert_eq!(s["files"][0]["lines_hit"], 8);
    }

    #[test]
    fn table_lists_each_file_and_the_total() {
        let c = parse_lcov(
            include_str!("../tests/fixtures/coverage_wsl.info"),
            &wsl_map,
        );
        let t = format_table(&c, &|p| {
            p.strip_prefix("F:/proj").unwrap().display().to_string()
        });
        assert!(t.contains("rtl/counter.v"), "{t}");
        assert!(t.contains("88.9%"), "{t}");
        assert!(t.contains("8/9"), "{t}");
        let last = t.lines().last().unwrap();
        assert!(last.starts_with("total") && last.contains("75.0%"), "{t}");
    }
}
