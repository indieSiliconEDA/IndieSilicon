//! Antenna check from OpenROAD's `check_antennas -verbose` report (`antenna.rpt`).
//!
//! Clean: `[INFO ANT-0002] Found 0 net violations.` and `[INFO ANT-0001] Found 0 pin violations.`
//! With violations the verbose report lists `Net:`, `Pin:`, `Layer:`, `Partial area ratio:` and
//! `Required ratio:` lines, and a `VIOLATED` marker per offending pin. This reads them the
//! way LibreLane's own antenna summary does.

use std::path::PathBuf;

use regex::Regex;
use serde::Serialize;
use serde_json::json;

use crate::{Check, CheckKind, CheckStatus};

/// Violations kept in `details`.
pub const KEEP: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AntennaViolation {
    pub net: String,
    pub pin: String,
    pub layer: String,
    pub partial_ratio: Option<f64>,
    pub required_ratio: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AntennaReport {
    /// The tool's own counts.
    pub net_violations: u64,
    pub pin_violations: u64,
    /// Worst first (largest partial/required ratio), at most [`KEEP`].
    pub violations: Vec<AntennaViolation>,
}

/// `Err` when the `Found N net violations` line is missing (an incomplete report).
pub fn parse(text: &str) -> Result<AntennaReport, String> {
    let found = |code: &str| -> Option<u64> {
        let re = Regex::new(&format!(r"ANT-{code}\]\s+Found (\d+)")).unwrap();
        re.captures(text).and_then(|c| c[1].parse().ok())
    };
    let nets = found("0002").ok_or("no `ANT-0002 Found N net violations` line")?;
    let pins = found("0001").unwrap_or(0);

    let field = |name: &str| Regex::new(&format!(r"^\s*{name}:?\s+([^\s(]+)")).unwrap();
    let (net_re, pin_re, layer_re) = (field("Net"), field("Pin"), field("Layer"));
    let part_re = Regex::new(r"^\s*Partial area ratio:\s+([\d.]+)").unwrap();
    let req_re = Regex::new(r"^\s*Required ratio:\s+([\d.]+)").unwrap();
    let (mut net, mut pin, mut layer) = (String::new(), String::new(), String::new());
    let (mut part, mut req) = (None, None);
    let mut violations = Vec::new();
    for line in text.lines() {
        if let Some(c) = net_re.captures(line) {
            net = c[1].to_string();
        }
        if let Some(c) = pin_re.captures(line) {
            pin = c[1].to_string();
        }
        if let Some(c) = layer_re.captures(line) {
            layer = c[1].to_string();
        }
        if let Some(c) = part_re.captures(line) {
            part = c[1].parse().ok();
        }
        if let Some(c) = req_re.captures(line) {
            req = c[1].parse().ok();
        }
        if line.contains("VIOLATED") {
            violations.push(AntennaViolation {
                net: net.clone(),
                pin: pin.clone(),
                layer: layer.clone(),
                partial_ratio: part,
                required_ratio: req,
            });
        }
    }
    let ratio = |v: &AntennaViolation| match (v.partial_ratio, v.required_ratio) {
        (Some(p), Some(r)) if r > 0.0 => p / r,
        _ => 0.0,
    };
    violations.sort_by(|a, b| ratio(b).total_cmp(&ratio(a)));
    violations.truncate(KEEP);
    Ok(AntennaReport {
        net_violations: nets,
        pin_violations: pins,
        violations,
    })
}

pub fn check(r: &AntennaReport, sources: Vec<PathBuf>) -> Check {
    let bad = r.net_violations > 0 || r.pin_violations > 0;
    let summary = if bad {
        format!(
            "{} nets and {} pins violate the antenna rules",
            r.net_violations, r.pin_violations
        )
    } else {
        "no antenna violations".to_string()
    };
    let status = if bad {
        CheckStatus::Fail
    } else {
        CheckStatus::Pass
    };
    let mut c = Check::new(CheckKind::Antenna, status, summary);
    c.details = json!({
        "net_violations": r.net_violations,
        "pin_violations": r.pin_violations,
        "worst": r.violations,
    });
    c.source_reports = sources;
    c
}
