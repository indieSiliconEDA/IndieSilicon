//! Static timing: per-corner worst slack, TNS, violating endpoints, worst paths with their
//! stages, and the max slew / capacitance / fanout violations (OpenROAD `report_checks`,
//! `report_check_types`, as LibreLane's `OpenROAD.STAPostPNR` writes them per corner).

use std::path::PathBuf;

use regex::Regex;
use serde::Serialize;
use serde_json::json;

use super::{not_run, num, signed};
use crate::{Check, CheckKind, CheckStatus};

/// How many worst paths and violators go into `details`.
pub const KEEP: usize = 5;

/// `ws.max.rpt`, `tns.min.rpt`, ...: the value of the last `<corner>: <number>` line. These
/// files hold exact values, unlike the `summary.rpt` table, whose wide cells are cut with `...`.
pub fn parse_slack_file(text: &str) -> Option<f64> {
    let re = Regex::new(r"^\s*\S+:\s+(\S+)\s*$").unwrap();
    text.lines()
        .rev()
        .find_map(|l| re.captures(l).and_then(|c| num(&c[1])))
}

/// Violating endpoints from `violator_list.rpt` (`[setup ...] a -> b : -0.3`), as (setup, hold).
pub fn count_violators(text: &str) -> (usize, usize) {
    let mut setup = 0;
    let mut hold = 0;
    for l in text.lines() {
        if l.starts_with("[setup") {
            setup += 1;
        } else if l.starts_with("[hold") {
            hold += 1;
        }
    }
    (setup, hold)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stage {
    pub pin: String,
    /// The cell, or `in`/`out` for a port.
    pub cell: String,
    /// `rise` or `fall`.
    pub edge: String,
    pub fanout: Option<u32>,
    pub cap_pf: Option<f64>,
    pub slew_ns: f64,
    pub delay_ns: f64,
    pub arrival_ns: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimingPath {
    pub startpoint: String,
    pub endpoint: String,
    pub group: String,
    /// `max` (setup) or `min` (hold).
    pub kind: String,
    pub slack_ns: f64,
    pub met: bool,
    /// From the start of the path to the data arrival time.
    pub stages: Vec<Stage>,
}

/// The paths of a `report_checks` report (`max.rpt`, `min.rpt`).
pub fn parse_paths(text: &str) -> Vec<TimingPath> {
    let mut paths = Vec::new();
    let mut cur: Option<TimingPath> = None;
    let mut in_data = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Startpoint:") {
            cur = Some(TimingPath {
                startpoint: first_word(rest),
                endpoint: String::new(),
                group: String::new(),
                kind: String::new(),
                slack_ns: f64::NAN,
                met: false,
                stages: Vec::new(),
            });
            in_data = true;
            continue;
        }
        let Some(p) = cur.as_mut() else { continue };
        if let Some(rest) = t.strip_prefix("Endpoint:") {
            p.endpoint = first_word(rest);
        } else if let Some(rest) = t.strip_prefix("Path Group:") {
            p.group = rest.trim().to_string();
        } else if let Some(rest) = t.strip_prefix("Path Type:") {
            p.kind = rest.trim().to_string();
        } else if t.ends_with("data arrival time") {
            in_data = false;
        } else if t.ends_with("slack (MET)") || t.ends_with("slack (VIOLATED)") {
            p.met = t.ends_with("(MET)");
            p.slack_ns = t
                .split_whitespace()
                .next()
                .and_then(num)
                .unwrap_or(f64::NAN);
            if let Some(done) = cur.take().filter(|p| p.slack_ns.is_finite()) {
                paths.push(done);
            }
        } else if let Some(s) = in_data.then(|| parse_stage(t)).flatten() {
            p.stages.push(s);
        }
    }
    paths
}

fn first_word(s: &str) -> String {
    s.split_whitespace().next().unwrap_or("").to_string()
}

/// `1 0.002790 0.032181 0.016573 2.016573 ^ rst (in)` (fanout, cap, slew, delay, time) or
/// `0.050852 0.000233 2.180110 ^ fanout48/A (cell)` (slew, delay, time).
fn parse_stage(line: &str) -> Option<Stage> {
    let tok: Vec<&str> = line.split_whitespace().collect();
    let d = tok.iter().position(|t| *t == "^" || *t == "v")?;
    if (d != 3 && d != 5) || tok.len() < d + 3 || !tok[d + 2].starts_with('(') {
        return None;
    }
    let n: Vec<f64> = tok[..d].iter().map(|t| num(t)).collect::<Option<_>>()?;
    let (fanout, cap, rest) = if d == 5 {
        (Some(n[0] as u32), Some(n[1]), &n[2..])
    } else {
        (None, None, &n[..])
    };
    Some(Stage {
        pin: tok[d + 1].to_string(),
        cell: tok[d + 2]
            .trim_matches(|c| c == '(' || c == ')')
            .to_string(),
        edge: if tok[d] == "^" { "rise" } else { "fall" }.to_string(),
        fanout,
        cap_pf: cap,
        slew_ns: rest[0],
        delay_ns: rest[1],
        arrival_ns: rest[2],
    })
}

/// The `n` paths with the smallest slack, worst first.
pub fn worst_paths(mut paths: Vec<TimingPath>, n: usize) -> Vec<TimingPath> {
    paths.sort_by(|a, b| a.slack_ns.total_cmp(&b.slack_ns));
    paths.truncate(n);
    paths
}

/// Everything known about one corner of the final STA.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CornerTiming {
    pub corner: String,
    pub setup_ws: Option<f64>,
    pub setup_tns: Option<f64>,
    pub hold_ws: Option<f64>,
    pub hold_tns: Option<f64>,
    pub setup_violations: Option<usize>,
    pub hold_violations: Option<usize>,
    pub setup_paths: Vec<TimingPath>,
    pub hold_paths: Vec<TimingPath>,
}

/// One `Sta` check for a corner. `Fail` when a worst slack or TNS is negative or any violating
/// endpoint was listed; `NotRun` when no worst slack was read at all.
pub fn corner_check(t: &CornerTiming, sources: Vec<PathBuf>) -> Check {
    let mut c = if t.setup_ws.is_none() && t.hold_ws.is_none() {
        not_run(
            CheckKind::Sta,
            Some(&t.corner),
            "no worst-slack report for this corner",
        )
    } else {
        let neg = |v: Option<f64>| v.is_some_and(|v| v < 0.0);
        let setup_bad = neg(t.setup_ws) || neg(t.setup_tns) || t.setup_violations.unwrap_or(0) > 0;
        let hold_bad = neg(t.hold_ws) || neg(t.hold_tns) || t.hold_violations.unwrap_or(0) > 0;
        let part = |name: &str, bad: bool, ws: Option<f64>, tns: Option<f64>, n: Option<usize>| {
            let ws_s = ws.map_or("unknown".to_string(), |v| format!("{} ns", signed(v)));
            if bad {
                let mut s = format!("{name} violated: worst slack {ws_s}");
                if let Some(v) = tns {
                    s += &format!(", TNS {} ns", signed(v));
                }
                if let Some(n) = n {
                    s += &format!(", {n} endpoints");
                }
                s
            } else {
                format!("{name} met: worst slack {ws_s}")
            }
        };
        let summary = format!(
            "{}; {}",
            part(
                "setup",
                setup_bad,
                t.setup_ws,
                t.setup_tns,
                t.setup_violations
            ),
            part("hold", hold_bad, t.hold_ws, t.hold_tns, t.hold_violations)
        );
        let status = if setup_bad || hold_bad {
            CheckStatus::Fail
        } else {
            CheckStatus::Pass
        };
        let mut c = Check::new(CheckKind::Sta, status, summary).scoped(&t.corner);
        c.details = json!({
            "corner": t.corner,
            "setup": {"worst_slack_ns": t.setup_ws, "tns_ns": t.setup_tns,
                      "violating_endpoints": t.setup_violations, "worst_paths": t.setup_paths},
            "hold": {"worst_slack_ns": t.hold_ws, "tns_ns": t.hold_tns,
                     "violating_endpoints": t.hold_violations, "worst_paths": t.hold_paths},
        });
        c
    };
    c.source_reports = sources;
    c
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuleViolation {
    pub pin: String,
    pub limit: f64,
    pub value: f64,
    pub slack: f64,
}

/// `report_check_types -max_slew -max_cap -max_fanout -violators` of one corner (`checks.rpt`).
/// The lists keep the first [`KEEP`] violators; the counts are the tool's own.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DesignRules {
    pub slew_count: u64,
    pub cap_count: u64,
    pub fanout_count: u64,
    pub slew: Vec<RuleViolation>,
    pub cap: Vec<RuleViolation>,
    pub fanout: Vec<RuleViolation>,
}

/// `None` when the report lacks the `max ... violation count N` lines (a truncated report).
pub fn parse_design_rules(text: &str) -> Option<DesignRules> {
    let count = |what: &str| -> Option<u64> {
        let re = Regex::new(&format!(r"(?m)^max {what} violation count (\d+)")).unwrap();
        re.captures(text).and_then(|c| c[1].parse().ok())
    };
    let mut r = DesignRules {
        slew_count: count("slew")?,
        fanout_count: count("fanout")?,
        cap_count: count("cap")?,
        ..Default::default()
    };
    let row = Regex::new(r"^(\S+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+\(VIOLATED\)").unwrap();
    let mut section = "";
    for line in text.lines() {
        let t = line.trim();
        match t {
            "max slew" => section = "slew",
            "max fanout" => section = "fanout",
            "max capacitance" => section = "cap",
            _ if t.starts_with("===") => section = "",
            _ => {
                let Some(c) = row.captures(t) else { continue };
                let v = RuleViolation {
                    pin: c[1].to_string(),
                    limit: num(&c[2]).unwrap_or(f64::NAN),
                    value: num(&c[3]).unwrap_or(f64::NAN),
                    slack: num(&c[4]).unwrap_or(f64::NAN),
                };
                let list = match section {
                    "slew" => &mut r.slew,
                    "fanout" => &mut r.fanout,
                    "cap" => &mut r.cap,
                    _ => continue,
                };
                if list.len() < KEEP {
                    list.push(v);
                }
            }
        }
    }
    Some(r)
}

/// The one `MaxSlewCapFanout` check over all corners. `Fail` when any readable corner has a
/// violation; otherwise `NotRun` when there are no corners or a corner's report is missing.
pub fn design_rules_check(
    corners: &[(String, Option<DesignRules>)],
    sources: Vec<PathBuf>,
) -> Check {
    let missing: Vec<&str> = corners
        .iter()
        .filter(|(_, r)| r.is_none())
        .map(|(c, _)| c.as_str())
        .collect();
    let (mut slew, mut cap, mut fanout) = (0, 0, 0);
    let mut per_corner = Vec::new();
    let mut worst: Option<(&str, u64)> = None;
    for (corner, r) in corners {
        let Some(r) = r else { continue };
        slew += r.slew_count;
        cap += r.cap_count;
        fanout += r.fanout_count;
        let n = r.slew_count + r.cap_count + r.fanout_count;
        if worst.is_none_or(|(_, w)| n > w) {
            worst = Some((corner, n));
        }
        per_corner.push(
            json!({"corner": corner, "max_slew": r.slew_count, "max_cap": r.cap_count,
                               "max_fanout": r.fanout_count, "slew": r.slew, "cap": r.cap,
                               "fanout": r.fanout}),
        );
    }
    let mut c = if slew + cap + fanout > 0 {
        Check::new(
            CheckKind::MaxSlewCapFanout,
            CheckStatus::Fail,
            format!(
                "{slew} max slew, {cap} max cap, {fanout} max fanout violations over all corners (most in {})",
                worst.map_or("", |w| w.0)
            ),
        )
    } else if corners.is_empty() {
        not_run(
            CheckKind::MaxSlewCapFanout,
            None,
            "no STA corner reports found",
        )
    } else if !missing.is_empty() {
        not_run(
            CheckKind::MaxSlewCapFanout,
            None,
            format!(
                "no slew/cap/fanout report for corner(s): {}",
                missing.join(", ")
            ),
        )
    } else {
        Check::new(
            CheckKind::MaxSlewCapFanout,
            CheckStatus::Pass,
            format!(
                "no max slew, cap or fanout violations in {} corners",
                corners.len()
            ),
        )
    };
    c.details = json!({"max_slew": slew, "max_cap": cap, "max_fanout": fanout,
                       "corners": per_corner, "corners_without_report": missing});
    c.source_reports = sources;
    c
}
