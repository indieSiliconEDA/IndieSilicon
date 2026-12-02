//! Power (OpenSTA `report_power`, per corner) and static IR drop (OpenROAD PSM, `irdrop.rpt`).
//! Both are informational in the gate (ADR-013): power never fails, IR drop fails only above
//! [`IR_DROP_LIMIT_PCT`].

use std::path::PathBuf;

use regex::Regex;
use serde::Serialize;
use serde_json::json;

use super::num;
use crate::{Check, CheckKind, CheckStatus};

/// Worst IR drop, in percent of the supply voltage, above which `IrDrop` fails. A common
/// signoff rule of thumb, not a PDK number: neither LibreLane nor the PDKs define a limit.
pub const IR_DROP_LIMIT_PCT: f64 = 5.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PowerGroup {
    pub group: String,
    pub internal_w: f64,
    pub switching_w: f64,
    pub leakage_w: f64,
    pub total_w: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PowerReport {
    pub corner: String,
    pub groups: Vec<PowerGroup>,
    /// The `Total` row.
    pub total: PowerGroup,
}

/// `power.rpt`: a table of `Sequential`, `Combinational`, `Clock`, ... and `Total` rows, watts.
pub fn parse_power(text: &str) -> Result<PowerReport, String> {
    let corner = Regex::new(r"=+\s*(\S+) Corner")
        .unwrap()
        .captures(text)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let mut groups = Vec::new();
    let mut total = None;
    for line in text.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.len() < 5
            || ![
                "Sequential",
                "Combinational",
                "Clock",
                "Macro",
                "Pad",
                "Total",
            ]
            .contains(&t[0])
        {
            continue;
        }
        let n: Option<Vec<f64>> = t[1..5].iter().map(|s| num(s)).collect();
        let Some(n) = n else { continue };
        let g = PowerGroup {
            group: t[0].to_string(),
            internal_w: n[0],
            switching_w: n[1],
            leakage_w: n[2],
            total_w: n[3],
        };
        if t[0] == "Total" {
            total = Some(g);
        } else {
            groups.push(g);
        }
    }
    let total = total.ok_or("no `Total` row in the power report")?;
    Ok(PowerReport {
        corner,
        groups,
        total,
    })
}

/// One `Power` check for the chosen corner (the caller picks the typical one); `details` has
/// every corner's total. Informational: always `Pass` for a parsed report.
pub fn power_check(chosen: &PowerReport, all: &[PowerReport], sources: Vec<PathBuf>) -> Check {
    let t = &chosen.total;
    let pct = |w: f64| {
        if t.total_w > 0.0 {
            100.0 * w / t.total_w
        } else {
            0.0
        }
    };
    // LibreLane's `power__total` metric is the worst corner, so name it next to the typical one.
    let worst = all
        .iter()
        .max_by(|a, b| a.total.total_w.total_cmp(&b.total.total_w));
    let summary = format!(
        "{:.3} mW at {} (internal {:.0}%, switching {:.0}%, leakage {:.1}%){}",
        t.total_w * 1e3,
        chosen.corner,
        pct(t.internal_w),
        pct(t.switching_w),
        pct(t.leakage_w),
        worst
            .filter(|w| w.corner != chosen.corner)
            .map_or(String::new(), |w| format!(
                "; worst {:.3} mW at {}",
                w.total.total_w * 1e3,
                w.corner
            ))
    );
    let mut c = Check::new(CheckKind::Power, CheckStatus::Pass, summary).scoped(&chosen.corner);
    c.details = json!({
        "corner": chosen.corner,
        "total_w": t.total_w, "internal_w": t.internal_w,
        "switching_w": t.switching_w, "leakage_w": t.leakage_w,
        "groups": chosen.groups,
        "corners": all.iter().map(|r| json!({"corner": r.corner, "total_w": r.total.total_w})).collect::<Vec<_>>(),
    });
    c.source_reports = sources;
    c
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetIrDrop {
    pub net: String,
    pub corner: String,
    pub total_power_w: f64,
    pub supply_v: f64,
    pub worst_voltage_v: f64,
    pub average_voltage_v: f64,
    pub average_drop_v: f64,
    pub worst_drop_v: f64,
    pub percent: f64,
}

/// `irdrop.rpt`: one `IR report` block per power net.
pub fn parse_irdrop(text: &str) -> Result<Vec<NetIrDrop>, String> {
    let mut out = Vec::new();
    for block in text.split("########## IR report").skip(1) {
        let get = |key: &str| -> Option<f64> {
            let re = Regex::new(&format!(r"(?m)^{key}\s*:\s*(\S+)")).unwrap();
            re.captures(block).and_then(|c| num(&c[1]))
        };
        let text_of = |key: &str| {
            Regex::new(&format!(r"(?m)^{key}\s*:\s*(\S+)"))
                .unwrap()
                .captures(block)
                .map(|c| c[1].to_string())
        };
        let (Some(net), Some(corner)) = (text_of("Net"), text_of("Corner")) else {
            continue;
        };
        let fields = (
            get("Total power"),
            get("Supply voltage"),
            get("Worstcase voltage"),
            get("Average voltage"),
            get("Average IR drop"),
            get("Worstcase IR drop"),
            get("Percentage drop"),
        );
        if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f), Some(g)) = fields {
            out.push(NetIrDrop {
                net,
                corner,
                total_power_w: a,
                supply_v: b,
                worst_voltage_v: c,
                average_voltage_v: d,
                average_drop_v: e,
                worst_drop_v: f,
                percent: g,
            });
        }
    }
    if out.is_empty() {
        return Err("no complete `IR report` block".into());
    }
    Ok(out)
}

/// The `IrDrop` check. `Fail` when any net's drop exceeds `limit_pct` of the supply.
pub fn irdrop_check(nets: &[NetIrDrop], limit_pct: f64, sources: Vec<PathBuf>) -> Check {
    let worst = nets
        .iter()
        .max_by(|a, b| a.worst_drop_v.total_cmp(&b.worst_drop_v))
        .expect("parse_irdrop never returns an empty list");
    let bad = nets.iter().any(|n| n.percent > limit_pct);
    let summary = format!(
        "worst drop {:.3} mV ({:.2}%) on {}{}",
        worst.worst_drop_v * 1e3,
        worst.percent,
        worst.net,
        if bad {
            format!(", over the {limit_pct}% limit")
        } else {
            String::new()
        }
    );
    let status = if bad {
        CheckStatus::Fail
    } else {
        CheckStatus::Pass
    };
    let mut c = Check::new(CheckKind::IrDrop, status, summary);
    c.details = json!({"limit_percent": limit_pct, "nets": nets});
    c.source_reports = sources;
    c
}
