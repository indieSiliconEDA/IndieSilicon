//! LVS from Netgen's comparison report (`lvs.netgen.rpt`): the verdict on its `Final result:`
//! line, device and net counts of both circuits, and the lines it marks as mismatches.

use std::path::PathBuf;

use regex::Regex;
use serde_json::json;

use crate::{Check, CheckKind, CheckStatus};

/// Mismatch lines kept in `details`.
pub const KEEP: usize = 10;

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// `Circuits match uniquely.` or `match correctly` (symmetric, not unique).
    Match { unique: bool },
    /// Anything else Netgen said: `do not match`, property or pin errors.
    Mismatch(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LvsReport {
    pub verdict: Verdict,
    /// (layout, schematic) of the top circuit.
    pub devices: Option<(u64, u64)>,
    pub nets: Option<(u64, u64)>,
    pub mismatches: Vec<String>,
}

/// `Err` when the report has no `Final result:` (Netgen did not finish).
pub fn parse(text: &str) -> Result<LvsReport, String> {
    let after = text
        .rfind("Final result:")
        .map(|i| &text[i + "Final result:".len()..])
        .ok_or("no `Final result:` line: Netgen did not finish")?;
    let line = after
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && *l != ".")
        .unwrap_or("");
    let low = line.to_lowercase();
    let verdict = if low.contains("match uniquely") && !low.contains("error") {
        Verdict::Match { unique: true }
    } else if low.contains("match correctly") && !low.contains("error") {
        Verdict::Match { unique: false }
    } else if line.is_empty() {
        return Err("empty `Final result:`".into());
    } else {
        Verdict::Mismatch(line.trim_end_matches('.').to_string())
    };
    // The report has `Number of devices: 426 | Number of devices: 426` rows (the last is the top
    // cell); Netgen's log has `Circuit 1 contains 426 devices, Circuit 2 contains ...`.
    let pair = |what: &str| -> Option<(u64, u64)> {
        let rows = format!(r"Number of {what}:\s+(\d+)[^|\n]*\|\s*Number of {what}:\s+(\d+)");
        let logs = format!(r"Circuit 1 contains (\d+) {what},\s+Circuit 2 contains (\d+) {what}");
        [rows, logs].iter().find_map(|re| {
            let c = Regex::new(re).unwrap().captures_iter(text).last()?;
            Some((c[1].parse().ok()?, c[2].parse().ok()?))
        })
    };
    let mismatches = text
        .lines()
        .filter(|l| l.to_lowercase().contains("mismatch"))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .take(KEEP)
        .collect();
    Ok(LvsReport {
        verdict,
        devices: pair("devices"),
        nets: pair("nets"),
        mismatches,
    })
}

pub fn check(r: &LvsReport, sources: Vec<PathBuf>) -> Check {
    let counts = |p: Option<(u64, u64)>| p.map_or("?".into(), |(a, b)| format!("{a} vs {b}"));
    let (status, summary) = match &r.verdict {
        Verdict::Match { unique } => (
            CheckStatus::Pass,
            format!(
                "layout matches schematic{} ({} devices, {} nets)",
                if *unique { "" } else { " (non-unique)" },
                r.devices.map_or("?".into(), |d| d.0.to_string()),
                r.nets.map_or("?".into(), |n| n.0.to_string()),
            ),
        ),
        Verdict::Mismatch(why) => (
            CheckStatus::Fail,
            format!(
                "{why}; devices {}, nets {}",
                counts(r.devices),
                counts(r.nets)
            ),
        ),
    };
    let mut c = Check::new(CheckKind::Lvs, status, summary);
    c.details = json!({
        "result": match &r.verdict { Verdict::Match { .. } => "match", Verdict::Mismatch(_) => "mismatch" },
        "unique": matches!(r.verdict, Verdict::Match { unique: true }),
        "devices": r.devices.map(|(l, s)| json!({"layout": l, "schematic": s})),
        "nets": r.nets.map(|(l, s)| json!({"layout": l, "schematic": s})),
        "top_mismatches": r.mismatches,
    });
    c.source_reports = sources;
    c
}
