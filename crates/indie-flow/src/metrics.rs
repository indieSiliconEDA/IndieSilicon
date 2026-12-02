//! Normalised flow metrics (ADR-013).
//!
//! Every engine reports its numbers under its own names and units. `FlowMetrics` fixes the
//! names and units that the UI, run history and signoff use. Units: area in um^2, utilisation
//! in percent (0 to 100), slack and delays in ns, wirelength in um, power in mW, IR drop in mV.
//!
//! Both tables were confirmed row by row against real runs: LibreLane 3.1.0.dev6 (spm on sky130A,
//! task 6A) and OpenROAD-flow-scripts (aes on ASAP7, task 6B). The notes on each table say what
//! the real output looked like.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FlowMetrics {
    /// Standard-cell area in um^2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_um2: Option<f64>,
    /// Core utilisation in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub util_pct: Option<f64>,
    /// Worst setup slack in ns (negative = violated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wns_ns: Option<f64>,
    /// Total negative setup slack in ns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tns_ns: Option<f64>,
    /// Worst hold slack in ns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whs_ns: Option<f64>,
    /// Routed wirelength in um.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wirelength_um: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drc_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antenna_violations: Option<u64>,
    /// Total power in mW.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_mw: Option<f64>,
    /// Worst IR drop in mV.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ir_drop_mv: Option<f64>,
    /// Anything else an engine reports, under the engine's own names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

/// The well-known keys, in display order.
pub const KEYS: &[&str] = &[
    "area_um2",
    "util_pct",
    "wns_ns",
    "tns_ns",
    "whs_ns",
    "wirelength_um",
    "drc_count",
    "antenna_violations",
    "power_mw",
    "ir_drop_mv",
];

impl FlowMetrics {
    pub fn is_empty(&self) -> bool {
        *self == FlowMetrics::default()
    }

    /// Sets a well-known key from a number. Returns false for an unknown key.
    pub fn set(&mut self, key: &str, value: f64) -> bool {
        match key {
            "area_um2" => self.area_um2 = Some(value),
            "util_pct" => self.util_pct = Some(value),
            "wns_ns" => self.wns_ns = Some(value),
            "tns_ns" => self.tns_ns = Some(value),
            "whs_ns" => self.whs_ns = Some(value),
            "wirelength_um" => self.wirelength_um = Some(value),
            "drc_count" => self.drc_count = Some(value.max(0.0).round() as u64),
            "antenna_violations" => self.antenna_violations = Some(value.max(0.0).round() as u64),
            "power_mw" => self.power_mw = Some(value),
            "ir_drop_mv" => self.ir_drop_mv = Some(value),
            _ => return false,
        }
        true
    }

    /// A well-known key as a number.
    pub fn get(&self, key: &str) -> Option<f64> {
        match key {
            "area_um2" => self.area_um2,
            "util_pct" => self.util_pct,
            "wns_ns" => self.wns_ns,
            "tns_ns" => self.tns_ns,
            "whs_ns" => self.whs_ns,
            "wirelength_um" => self.wirelength_um,
            "drc_count" => self.drc_count.map(|v| v as f64),
            "antenna_violations" => self.antenna_violations.map(|v| v as f64),
            "power_mw" => self.power_mw,
            "ir_drop_mv" => self.ir_drop_mv,
            _ => None,
        }
    }

    /// Takes every value `other` has, so later steps overwrite earlier ones.
    pub fn merge(&mut self, other: &FlowMetrics) {
        for key in KEYS {
            if let Some(v) = other.get(key) {
                self.set(key, v);
            }
        }
        for (k, v) in &other.extra {
            self.extra.insert(k.clone(), v.clone());
        }
    }

    /// Maps a flat `{name: number}` object (LibreLane or ORFS `metrics.json`) through `table`.
    /// Names missing from the object, or not numeric, are skipped. Nothing is guessed: a name
    /// that is not in the table is ignored.
    pub fn from_flat(flat: &Map<String, Value>, table: &[MetricMap]) -> FlowMetrics {
        let mut m = FlowMetrics::default();
        for row in table {
            if let Some(v) = flat.get(row.source).and_then(Value::as_f64) {
                m.set(row.key, v * row.scale);
            }
        }
        m
    }

    /// The metrics as a JSON object (what goes into `run.json` under `metrics`).
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// One row of a mapping table: our key, the engine's metric name, and the factor that converts
/// the engine's unit to ours (`ours = theirs * scale`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricMap {
    pub key: &'static str,
    pub source: &'static str,
    pub scale: f64,
    /// Whether the row was checked on a real run. ORFS rows start `false`.
    pub confirmed: bool,
}

/// A row checked against real output.
const fn confirmed(key: &'static str, source: &'static str, scale: f64) -> MetricMap {
    MetricMap {
        key,
        source,
        scale,
        confirmed: true,
    }
}

/// LibreLane 3.x `metrics.json` (the final state of a run). Every row is confirmed against
/// LibreLane 3.1.0.dev6, spm on sky130A (task 6A).
///
/// What the real run showed:
/// * Names without a `__corner:` suffix are already the aggregate over all corners: `ws` is
///   the minimum over the corners (4.693 = the `max_ss_100C_1v60` value), so no corner has to
///   be picked here. The per-corner variants stay in LibreLane's own `metrics.json`.
/// * `design__instance__area` also counts fill and tap cells once they are inserted (it equals
///   the core area at the end), so the standard-cell area is `design__instance__area__stdcell`.
///   That name only exists from the floorplan on; before it, `design__instance__area` is the
///   cell area (the LibreLane flow applies that fallback, see `map_raw_metrics`).
/// * `design__instance__utilization` is a fraction (0.7067), power is in watts (0.00167) and IR
///   drop in volts (0.000673): the scales below convert to percent, mW and mV.
/// * `route__drc_errors` is the router's count at the last iteration; signoff DRC lives in
///   `magic__drc_error__count` and `klayout__drc_error__count` (kept under `extra`).
/// * Some values are `inf` (`timing__setup_r2r__ws` of a corner without register-to-register
///   paths). LibreLane's own `metrics.json` writes them as bare `Infinity`, which is not JSON:
///   a reader must tolerate it. The shim sends such values as the string `"inf"`.
pub const LIBRELANE_METRICS: &[MetricMap] = &[
    confirmed("area_um2", "design__instance__area__stdcell", 1.0),
    confirmed("util_pct", "design__instance__utilization", 100.0),
    confirmed("wns_ns", "timing__setup__ws", 1.0),
    confirmed("tns_ns", "timing__setup__tns", 1.0),
    confirmed("whs_ns", "timing__hold__ws", 1.0),
    confirmed("wirelength_um", "route__wirelength", 1.0),
    confirmed("drc_count", "route__drc_errors", 1.0),
    confirmed("antenna_violations", "antenna__violating__nets", 1.0),
    confirmed("power_mw", "power__total", 1000.0),
    confirmed("ir_drop_mv", "ir__drop__worst", 1000.0),
];

/// ORFS's per-stage metric files (`logs/<platform>/<design>/base/N_*.json`), confirmed against
/// `aes` on ASAP7 with the ORFS commit in `orfs::ORFS_COMMIT` (task 6B).
///
/// What the real run showed:
/// * ORFS prefixes every name with the stage that wrote it (`synth__`, `floorplan__`,
///   `detailedplace__`, `cts__`, `globalroute__`, `detailedroute__`, `finish__`). The table names
///   the last stage; `orfs::stage_metrics` swaps the prefix so every step reports the same keys.
///   The route rows are the exception: they exist only in the detailed-route file.
/// * Timing (`ws`, `tns`) is in the platform's unit, not ns: ASAP7 reports ps (a value of -8.07
///   is -0.00807 ns). The unit is `run__flow__platform__time_units` (`1ps`), written from the
///   floorplan on; `orfs::stage_metrics` applies it, so the scale here stays 1.
/// * `design__instance__utilization` is a fraction (0.719), power is in watts (0.0186) and
///   wirelength in um. `design__instance__area` adds nothing to the `__stdcell` figure without
///   macros; the stdcell name is used as in LibreLane's table.
/// * `detailedroute__route__drc_errors` is the router's final count (the per-iteration values are
///   `...__iter:N`). There is no IR drop: ORFS needs a separate PSM step for it.
pub const ORFS_METRICS: &[MetricMap] = &[
    confirmed("area_um2", "finish__design__instance__area__stdcell", 1.0),
    confirmed("util_pct", "finish__design__instance__utilization", 100.0),
    confirmed("wns_ns", "finish__timing__setup__ws", 1.0),
    confirmed("tns_ns", "finish__timing__setup__tns", 1.0),
    confirmed("whs_ns", "finish__timing__hold__ws", 1.0),
    confirmed("wirelength_um", "detailedroute__route__wirelength", 1.0),
    confirmed("drc_count", "detailedroute__route__drc_errors", 1.0),
    confirmed(
        "antenna_violations",
        "detailedroute__antenna__violating__nets",
        1.0,
    ),
    confirmed("power_mw", "finish__power__total", 1000.0),
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tables_use_known_unique_keys_and_every_row_is_confirmed() {
        for table in [LIBRELANE_METRICS, ORFS_METRICS] {
            let mut seen = std::collections::HashSet::new();
            for r in table {
                assert!(KEYS.contains(&r.key), "{}", r.key);
                assert!(r.confirmed, "{}: confirmed by 6A and 6B", r.source);
                assert!(r.scale > 0.0);
                assert!(seen.insert(r.key), "duplicate key {}", r.key);
            }
        }
    }

    #[test]
    fn from_flat_applies_scale_and_skips_missing_and_non_numeric() {
        let flat = json!({
            "design__instance__area__stdcell": 1234.5,
            "design__instance__utilization": 0.42,
            "timing__setup__ws": "n/a",
            "route__drc_errors": 3,
            "power__total": 0.0025,
            "something__else": 1
        });
        let m = FlowMetrics::from_flat(flat.as_object().unwrap(), LIBRELANE_METRICS);
        assert_eq!(m.area_um2, Some(1234.5));
        assert!((m.util_pct.unwrap() - 42.0).abs() < 1e-9);
        assert_eq!(m.wns_ns, None);
        assert_eq!(m.drc_count, Some(3));
        assert!((m.power_mw.unwrap() - 2.5).abs() < 1e-9);
        assert!(m.extra.is_empty());
    }

    #[test]
    fn merge_overwrites_only_what_the_other_has() {
        let mut a = FlowMetrics {
            area_um2: Some(1.0),
            wns_ns: Some(-0.5),
            ..Default::default()
        };
        let mut b = FlowMetrics {
            wns_ns: Some(0.2),
            ..Default::default()
        };
        b.extra.insert("x".into(), json!(1));
        a.merge(&b);
        assert_eq!(a.area_um2, Some(1.0));
        assert_eq!(a.wns_ns, Some(0.2));
        assert_eq!(a.extra["x"], json!(1));
    }

    #[test]
    fn json_omits_unset_keys_and_round_trips() {
        let mut m = FlowMetrics::default();
        assert!(m.is_empty());
        assert_eq!(m.to_json(), json!({}));
        assert!(m.set("drc_count", 7.0));
        assert!(!m.set("nope", 1.0));
        assert_eq!(m.to_json(), json!({"drc_count": 7}));
        let back: FlowMetrics = serde_json::from_value(m.to_json()).unwrap();
        assert_eq!(back, m);
        for k in KEYS {
            let mut m = FlowMetrics::default();
            assert!(m.set(k, 1.0));
            assert_eq!(m.get(k), Some(1.0), "{k}");
        }
    }
}
