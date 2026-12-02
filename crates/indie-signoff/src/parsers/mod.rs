//! Report parsers, one module per check family. Each is a pure function from report text to
//! plain data, plus a function that turns that data into a [`Check`]. Reading files and picking
//! which report belongs to which check is [`crate::collect`]'s job. Nothing here decides
//! readiness: that is [`crate::manufacturing_ready`].
//!
//! Layout of the reports (LibreLane 3.x, `<step>` = `NN-<tool>-<name>`):
//!
//! | check | report |
//! |---|---|
//! | STA | `<step openroad-stapostpnr>/<corner>/{ws,tns}.{max,min}.rpt`, `violator_list.rpt`, `max.rpt`, `min.rpt` |
//! | max slew/cap/fanout | `<step openroad-stapostpnr>/<corner>/checks.rpt` |
//! | power | `<step openroad-stapostpnr>/<corner>/power.rpt` |
//! | DRC | `<step magic-drc>/reports/drc.magic.rpt`, `<step klayout-drc>/reports/drc.klayout.lyrdb` |
//! | LVS | `<step netgen-lvs>/reports/lvs.netgen.rpt` |
//! | antenna | last `<step openroad-checkantennas*>/reports/antenna.rpt` |
//! | IR drop | `<step openroad-irdropreport>/irdrop.rpt` |

pub mod antenna;
pub mod drc;
pub mod lvs;
pub mod power;
pub mod sta;

use crate::{Check, CheckKind, CheckStatus};

/// A check whose report is missing or unreadable. Never a pass.
pub fn not_run(kind: CheckKind, scope: Option<&str>, why: impl Into<String>) -> Check {
    let mut c = Check::new(kind, CheckStatus::NotRun, why);
    c.scope = scope.map(str::to_string);
    c
}

/// Parses a decimal number as the EDA tools print it (`-0.617`, `8.07e-04`, `+1.2`).
pub(crate) fn num(s: &str) -> Option<f64> {
    s.trim()
        .trim_start_matches('+')
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// `+4.703` / `-0.842`: slack with an explicit sign for summaries.
pub(crate) fn signed(v: f64) -> String {
    format!("{v:+.3}")
}
